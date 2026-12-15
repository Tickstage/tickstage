package studio.combat.ai.bridge.runtime;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.function.Consumer;
import studio.combat.ai.api.CandidateTrace;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.DecisionContext;
import studio.combat.ai.api.Intent;
import studio.combat.ai.api.IntentResult;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.SelfState;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.perception.PerceptionConfig;
import studio.combat.ai.perception.Perceiver;
import studio.combat.ai.team.Blackboard;
import studio.combat.ai.team.TeamCoordinator;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;
import studio.combat.ai.utility.UtilityBrain;
import studio.combat.model.Encounter;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.DecisionPolicy;
import studio.combat.sim.Rng;
import studio.combat.sim.Simulation;
import studio.combat.sim.WorldView;

/**
 * 按 {@link RuntimeConfig} 把 combat-ai 策略接到一个 core {@link Simulation} 上。core 是唯一结算源：
 * 这里只把意图交给 core，并从 core 的事件流读回裁决、施法阶段、打断和效果，挂到产生它的那条决策上。
 *
 * <p>防作弊约束：策略只看 {@link Observation}（tick − 反应延迟那一帧的公开投影 + 自身状态 + 本队黑板）；
 * 宿主从不用世界真值替策略改选择，也不预先调用 {@code WorldView.check}。core 的拒绝只通过下一次观察的
 * {@code lastResult} 反馈给本人。队伍分工读延迟帧，只在本队 AI 成员之间分配；被拒或被打断的认领立即撤回。
 */
public final class AiRuntime implements CombatListener {
    public static final String LEDGER_FORMAT = "studio.combat.ai.ledger";
    private static final int SETTLE_WINDOW = 120;

    public enum Level { NONE, SUMMARY, FULL }

    /**
     * @param actors      只保留这些角色的记录原文（null = 全部）；计数总是全量
     * @param traces      保留候选打分追踪
     * @param obsHash     给每条记录算观察指纹（whatif 用来判断分歧原因）
     * @param capture     抓取某角色在 ≥ tick 的第一次决策的完整观察（单次观察重算用）
     * @param compact     长时间托管（如 Paper 服务器）：定期清掉已消失召唤物的运行时状态，把它们的计数并入
     *                    「主人.模板.*」一行。不影响任何决策与结算（digest 不变），只改变 perActor 的分行
     * @param maxKeptRecords 账本最多保留多少条记录原文（0 = 不限）；超出时丢最早的，计数仍全量
     */
    public record Options(Level level, Set<String> actors, boolean traces, boolean obsHash, Capture capture,
                          boolean compact, int maxKeptRecords) {
        public Options(Level level, Set<String> actors, boolean traces, boolean obsHash, Capture capture) {
            this(level, actors, traces, obsHash, capture, false, 0);
        }

        public static Options of(Level l) { return new Options(l, null, false, false, null); }
    }

    public record Capture(String actor, int tick) {}

    /** 被抓取的一次决策：原始观察、随机种子、当时生效的档案。 */
    public record Captured(Observation obs, long rngSeed, RuntimeConfig.ProfileRef profile, String phase, DecisionRecord record,
                           studio.combat.ai.api.DecisionTrace trace) {}

    private record Delivery(DecisionRecord rec, String caster, String ability, int arrive, String kind) {}

    private record AreaCtx(String caster, String ability, int tick, DecisionRecord rec, boolean exact) {}

    private final class Agent {
        final String id, team;
        final RuntimeConfig.Binding binding;
        final Map<String, AgentProfile> profiles = new HashMap<>();
        final Map<String, UtilityBrain> brains = new HashMap<>();
        Perceiver perceiver;
        DecisionPolicy core;
        IntentResult last = IntentResult.NONE;
        int n;
        DecisionRecord casting, latest;
        final ArrayDeque<DecisionRecord> released = new ArrayDeque<>();

        Agent(String id, String team, RuntimeConfig.Binding b) {
            this.id = id;
            this.team = team;
            this.binding = b;
        }

        AgentProfile profile(RuntimeConfig.ProfileRef r) {
            return profiles.computeIfAbsent(r.path(), k -> AgentProfile.fromJson(r.json(), registry));
        }

        UtilityBrain brain(RuntimeConfig.ProfileRef r) {
            return brains.computeIfAbsent(r.path(), k -> new UtilityBrain(profile(r), registry));
        }

        void perceive(PerceptionConfig c) {
            if (perceiver == null) perceiver = new Perceiver(id, c);
            else if (!perceiver.config().equals(c)) perceiver = perceiver.withConfig(c);
        }
    }

    private final RuntimeConfig cfg;
    private final Simulation sim;
    private final Encounter enc;
    private final CoreFrames frames;
    private final Registry registry = Registry.withBuiltins();
    private final Options opts;
    final Ledger ledger;
    private final Map<String, Agent> agents = new TreeMap<>();
    private final Map<String, Blackboard> boards = new TreeMap<>();
    private final Map<String, TeamCoordinator> coordinators = new TreeMap<>();
    private final Map<String, Integer> deathTick = new HashMap<>();
    private final Map<String, Integer> goneTick = new HashMap<>();
    private final Map<String, Integer> phaseEntered = new HashMap<>();
    private final Map<Long, Delivery> deliveries = new TreeMap<>();
    private final List<DecisionRecord> open = new ArrayList<>();
    private final List<Object> teamEvents = new ArrayList<>();
    private DecisionRecord pending;
    private AreaCtx area;
    private int coordinatedTick = -1;
    private long seq;
    private Captured captured;
    private Consumer<DecisionRecord> hook;
    private boolean finished;

    public AiRuntime(RuntimeConfig cfg, Simulation sim, Options opts) {
        this.cfg = cfg;
        this.sim = sim;
        this.enc = cfg.encounter;
        this.opts = opts;
        this.frames = new CoreFrames(enc, cfg.projection);
        this.ledger = new Ledger(opts.level(), opts.actors(), opts.traces(), opts.maxKeptRecords());
        cfg.teams.forEach((k, v) -> coordinators.put(k, v.build()));
        sim.addListener(this);
        frames.record(-1, sim);
        for (ActorView a : sim.allActors()) {
            RuntimeConfig.Binding b = cfg.actors.get(a.id());
            if (b != null && b.anyAi()) attach(a.id(), a.team(), b);
        }
    }

    /** 每产生一条决策就回调（whatif 逐 tick 对齐两次运行用）。 */
    public AiRuntime onDecision(Consumer<DecisionRecord> h) {
        this.hook = h;
        return this;
    }

    public Captured captured() { return captured; }

    /** 该角色截至目前最近的一条 AI 决策（core 策略角色为 null）。 */
    public DecisionRecord latest(String actor) {
        Agent a = agents.get(actor);
        return a == null ? null : a.latest;
    }

    public List<DecisionRecord> records() { return List.copyOf(ledger.kept); }

    public List<String> aiActors() { return new ArrayList<>(agents.keySet()); }

    private void attach(String id, String team, RuntimeConfig.Binding b) {
        agents.put(id, new Agent(id, team, b));
        sim.setPolicy(id, this::decide);
    }

    // ================================================================== decisions

    private studio.combat.sim.Decision decide(studio.combat.sim.DecisionContext ctx) {
        settlePending();
        ActorView me = ctx.self();
        WorldView w = ctx.world();
        int tick = ctx.tick();
        Agent ag = agents.get(me.id());
        RuntimeConfig.ProfileRef ref = ag.binding.profileFor(me.phase());
        if (ref == null) {
            // 该阶段明确交给 core 内置策略
            if (ag.core == null) ag.core = studio.combat.ai.Policies.builtin(me.def().brain().policy());
            ledger.stats(me.id()).coreDecisions++;
            return ag.core.decide(ctx);
        }
        if (me.castAbility() != null) return new studio.combat.sim.Decision.Hold(null, "channeling " + me.castAbility());
        coordinate(tick, w);
        AgentProfile prof = ag.profile(ref);
        UtilityBrain brain = ag.brain(ref);
        ag.perceive(prof.perception());
        Blackboard board = boards.computeIfAbsent(me.team(), k -> new Blackboard());
        int own = 0;
        for (ActorView a : w.actors()) if (me.id().equals(a.owner()) && a.alive()) own++;
        SelfState self = frames.self(me, w, tick, own, phaseEntered.getOrDefault(me.id(), me.spawnTick()));
        Observation obs = ag.perceiver.observe(tick, 20, t -> frames.frameAt(t, w), self, board.view(tick), frames.map(), ag.last);
        if (prof.perception().shareSightings()) ag.perceiver.lastVisibleEnemies().forEach(board::postSighting);
        long rngSeed = ctx.rng().nextLong();
        Decision d = brain.decide(obs, new DecisionContext(new SplittableRandom(rngSeed), cfg.limits));

        Intent intent = d.intent();
        CandidateTrace ch = d.trace().chosen();
        String forced = me.forcedFocus();
        Map<String, Object> constraint = forced != null && ag.binding.obeyForcedTarget()
                ? forceTarget(me, self, obs, forced, intent, ch) : null;
        boolean rewritten = constraint != null && constraint.containsKey("_intent");
        if (rewritten) {
            intent = (Intent) constraint.remove("_intent");
            if (!d.claims().isEmpty()) constraint.put("claimsSkipped", true);
        }
        // 意图被宿主改写时，原计划的认领不成立：清掉本人旧认领、不写新的
        board.applyClaims(me.id(), tick, rewritten ? List.of() : d.claims());

        String label = ch == null ? "idle" : ch.label();
        studio.combat.sim.Decision out = translate(me, intent, label);
        Map<String, Object> pt = null;
        String tgt = ch == null ? null : ch.target();
        if (tgt != null) {
            PerceivedActor p = tgt.equals(me.id()) ? null : obs.actor(tgt);
            pt = p == null ? J.map("id", tgt, "self", tgt.equals(me.id()) ? true : null, "known", tgt.equals(me.id()) ? null : false)
                    : J.map("id", tgt, "alive", p.alive(), "hpRatio", Math.round(p.hpRatio() * 1000) / 1000.0,
                    "seenTick", p.lastSeenTick(), "source", p.source(), "visible", p.visible());
        }
        String kind = out.kind();
        String ability = out instanceof studio.combat.sim.Decision.Cast c ? c.ability() : null;
        String target = out instanceof studio.combat.sim.Decision.Cast c ? c.target() : null;
        DecisionRecord r = new DecisionRecord(seq++, me.id(), ag.n++, tick, obs.perceivedTick(), me.phase(), d.trace().policy()
                + (me.phase() == null ? "" : "@" + me.phase()), d.trace().duty(), ch == null ? null : ch.optionId(), tgt, label,
                d.intent().describe(), ch == null ? 0 : ch.score(), d.trace().claims(), pt, constraint, kind, ability, target, rngSeed);
        r.forcedFocus = forced;
        if (opts.traces()) r.trace = d.trace();
        if (opts.obsHash()) r.obsHash = String.format("%016x", Rng.fnv(Json.writeCompact(obs.toJson())));
        if (opts.capture() != null && captured == null && opts.capture().actor().equals(me.id()) && tick >= opts.capture().tick()) {
            captured = new Captured(obs, rngSeed, ref, me.phase(), r, d.trace());
        }
        pending = r;
        ag.latest = r;
        if (hook != null) hook.accept(r);
        return out;
    }

    /**
     * core 的嘲讽/强制目标对 AI 同样生效：针对其他敌人的施法改打被强制目标（够得着就改目标，够不着就靠近），
     * 追向其他敌人的移动改为追被强制目标；看不见被强制目标就原地等待。躲避、走位等不指向敌人的意图不动。
     * 只用本人观察里的位置判断距离。返回 null 表示无需改写。
     */
    private Map<String, Object> forceTarget(ActorView me, SelfState self, Observation obs, String forced, Intent intent,
                                            CandidateTrace ch) {
        String original;
        double range;
        boolean cast;
        if (intent instanceof Intent.Cast c) {
            Encounter.AbilityDef ab = enc.abilities().get(c.skillId());
            if (ab == null || !"enemy".equals(ab.target()) || forced.equals(c.targetId())) return null;
            original = c.targetId();
            range = ab.range();
            cast = true;
        } else if (intent instanceof Intent.MoveTo && ch != null && ch.target() != null && !forced.equals(ch.target())) {
            PerceivedActor t = obs.actor(ch.target());
            if (t == null || t.team().equals(me.team())) return null;
            original = ch.target();
            range = 0;
            cast = false;
        } else {
            return null;
        }
        PerceivedActor f = obs.actor(forced);
        Map<String, Object> m = J.map("kind", "forced_target", "forcedBy", forced, "originalIntent", intent.describe(),
                "original", original);
        if (f != null && !f.alive()) {
            // 与 core 内置策略一致：嘲讽者已死（不可选中）时嘲讽不再约束目标；只记录、不改写
            m.put("applied", "released_target_dead");
            return m;
        }
        if (f == null) {
            m.put("applied", "hold_unseen");
            m.put("_intent", new Intent.Idle("forced_target_unseen", forced));
            return m;
        }
        // 与 core 一致：对单位施放量到目标体表（体型未投影时 radius = 0，等于中心距离）
        double dist = f.edgeDistFrom(self.pos());
        m.put("perceivedDistance", Math.round(dist * 100) / 100.0);
        if (cast && dist <= range + 0.5) {
            Intent.Cast c = (Intent.Cast) intent;
            m.put("applied", "retarget");
            m.put("_intent", new Intent.Cast(c.skillId(), forced, null));
        } else {
            m.put("applied", "approach");
            m.put("_intent", new Intent.MoveTo(List.of(f.pos()), "forced_target", forced));
        }
        return m;
    }

    private studio.combat.sim.Decision translate(ActorView me, Intent intent, String label) {
        String why = "ai:" + label;
        return switch (intent) {
            case Intent.Idle i -> new studio.combat.sim.Decision.Hold(i.face(), why + " (" + i.reason() + ")");
            case Intent.MoveTo m -> new studio.combat.sim.Decision.Move(frames.toWorld(m.waypoints().get(0)), m.face(), why);
            case Intent.Cast c -> {
                Encounter.AbilityDef ab = enc.abilities().get(c.skillId());
                String target = c.targetId();
                if (ab != null && "self".equals(ab.target())) target = me.id();
                Vec3 p = c.point();
                yield new studio.combat.sim.Decision.Cast(c.skillId(), target, p == null ? null : frames.toWorld(p), why);
            }
        };
    }

    /** 上一条决策已经被 core 同步处理完（没有 reject 事件就是被接受）。 */
    private void settlePending() {
        DecisionRecord r = pending;
        if (r == null) return;
        pending = null;
        if (!"pending".equals(r.verdict)) return;
        r.verdict = "accepted";
        r.verdictTick = r.tick;
        Agent ag = agents.get(r.actor);
        ag.last = new IntentResult(r.tick, r.option == null ? null : r.label, r.intent, "accepted", null);
        if (!"cast".equals(r.submitKind)) ledger.close(r);
        else if (r.castTick < 0) open.add(r);
    }

    /** 分工只读本队 AI 成员在延迟帧里的公开状态；每 tick 第一次决策前做一次，与同 tick 内的处理顺序无关。 */
    private void coordinate(int tick, WorldView w) {
        if (coordinatedTick == tick) return;
        coordinatedTick = tick;
        for (var e : coordinators.entrySet()) {
            String team = e.getKey();
            Integer cfgDelay = cfg.teams.get(team).infoDelayTicks();
            int delay = cfgDelay != null ? cfgDelay : Integer.MAX_VALUE;
            if (cfgDelay == null) {
                for (Agent a : agents.values())
                    if (a.team.equals(team) && a.perceiver != null) delay = Math.min(delay, a.perceiver.config().reactionDelayTicks());
                if (delay == Integer.MAX_VALUE) delay = PerceptionConfig.DEFAULT.reactionDelayTicks();
            }
            Blackboard b = boards.computeIfAbsent(team, k -> new Blackboard());
            b.forgetSightingsOlderThan(tick - 200);
            List<PerceivedActor> members = new ArrayList<>();
            for (PerceivedActor a : frames.frameAt(Math.max(0, tick - delay), w).actors())
                if (a.team().equals(team) && agents.containsKey(a.id())) members.add(a);
            List<String> changes = e.getValue().assign(members, b);
            if (!changes.isEmpty() && opts.level() == Level.FULL)
                teamEvents.add(J.map("tick", tick, "team", team, "infoTick", Math.max(0, tick - delay), "changes", changes));
        }
    }

    // ================================================================== events from core

    @Override
    public void onEvent(CombatEvent e) {
        String actor = e.actor();
        Agent ag = actor == null ? null : agents.get(actor);
        switch (e.type()) {
            case "reject" -> {
                DecisionRecord r = pending;
                if (r != null && r.actor.equals(actor) && "policy".equals(e.data().get("source"))) reject(r, e);
            }
            case "cast" -> {
                DecisionRecord r = pending;
                if (ag != null && r != null && r.actor.equals(actor) && e.ability().equals(r.submitAbility)) {
                    r.castTick = e.tick();
                    r.stage = "windup";
                    ag.casting = r;
                }
            }
            case "charge" -> { if (ag != null && ag.casting != null) ag.casting.stage = "charge"; }
            case "release" -> {
                if (ag != null && ag.casting != null && e.ability().equals(ag.casting.submitAbility)) {
                    DecisionRecord r = ag.casting;
                    r.releaseTick = e.tick();
                    r.stage = "released";
                    ag.casting = null;
                    ag.released.addFirst(r);
                    while (ag.released.size() > 8) ag.released.removeLast();
                    if (!open.contains(r)) open.add(r);
                    ag.last = new IntentResult(e.tick(), r.label, r.intent, "completed", null);
                }
            }
            case "interrupt" -> {
                if (ag != null && ag.casting != null && e.ability().equals(ag.casting.submitAbility)) {
                    DecisionRecord r = ag.casting;
                    ag.casting = null;
                    r.interruptTick = e.tick();
                    r.interruptReason = String.valueOf(e.data().get("reason"));
                    r.interruptStage = String.valueOf(e.data().get("stage"));
                    r.stage = "interrupted";
                    releaseClaims(r, "interrupted:" + r.interruptReason, e.tick());
                    if (r.submitTarget != null && goneTick.containsKey(r.submitTarget))
                        r.diagnosis = J.map("kind", "target_died_during_cast", "targetDiedAtTick", goneTick.get(r.submitTarget),
                                "targetGone", deathTick.containsKey(r.submitTarget) ? "death" : "despawn");
                    ag.last = new IntentResult(e.tick(), r.label, r.intent, "interrupted", r.interruptReason);
                    open.remove(r);
                    ledger.close(r);
                }
            }
            case "phase" -> { if (actor != null) phaseEntered.put(actor, e.tick()); }
            case "death", "despawn" -> {
                if (e.type().equals("death")) deathTick.putIfAbsent(actor, e.tick());
                goneTick.putIfAbsent(actor, e.tick());
                // 死掉或消失的成员不能继续占着认领（否则队友会一直让着一个不存在的治疗/控制）
                if (ag != null && boards.containsKey(ag.team)) boards.get(ag.team).releaseAll(actor);
            }
            case "projectile", "telegraph" -> {
                DecisionRecord r = attribute(actor, e.ability(), e.tick());
                Object id = e.data().get("id");
                Object dur = e.data().get("duration");
                if (r != null && id instanceof Number n)
                    deliveries.put(n.longValue(), new Delivery(r, actor, e.ability(), e.tick() + (dur instanceof Number d ? d.intValue() : 0), e.type()));
            }
            case "area" -> {
                Object id = e.data().get("id");
                Delivery d = id instanceof Number n ? deliveries.remove(n.longValue()) : null;
                DecisionRecord r = d != null ? d.rec() : attribute(actor, e.ability(), e.tick());
                area = r == null ? null : new AreaCtx(actor, e.ability(), e.tick(), r, d != null || r.releaseTick == e.tick());
                if (r != null && e.data().get("hits") instanceof List<?> l && l.isEmpty()) r.areaWhiffs++;
            }
            case "cancel" -> {
                Object ref = e.data().get("ref");
                Delivery d = ref instanceof Number n ? deliveries.remove(n.longValue()) : null;
                if (d != null) d.rec().cancel(String.valueOf(e.data().get("reason")));
            }
            case "hit", "heal", "shield", "status" -> effect(e);
            case "spawn" -> {
                String owner = (String) e.data().get("owner");
                DecisionRecord r = owner == null ? null : attribute(owner, null, e.tick());
                // 只认同 tick 释放产生的召唤；阶段切换 onEnter 之类的生成不是哪条决策的结果
                if (r != null && r.releaseTick != e.tick()) r = null;
                if (r != null) r.effect("spawn", 0, e.tick(), isLate(r, e.tick()), deathTick.containsKey(owner), r.releaseTick == e.tick());
                Object tmpl = e.data().get("template");
                RuntimeConfig.Binding b = tmpl == null ? null : cfg.templates.get(tmpl.toString());
                // 召唤物可能在生成的同一 tick 就做决策，所以在 spawn 事件里立即挂策略
                if (b != null && b.anyAi() && !agents.containsKey(actor)) attach(actor, String.valueOf(e.data().get("team")), b);
            }
            default -> {}
        }
    }

    private void reject(DecisionRecord r, CombatEvent e) {
        r.verdict = "rejected";
        r.code = String.valueOf(e.data().get("code"));
        r.message = String.valueOf(e.data().get("reason"));
        r.verdictTick = e.tick();
        pending = null;
        releaseClaims(r, "rejected:" + r.code, e.tick());
        if (r.submitTarget != null) {
            Integer died = goneTick.get(r.submitTarget);
            boolean perceivedAlive = r.perceivedTarget != null && Boolean.TRUE.equals(r.perceivedTarget.get("alive"));
            // 第 T 帧是 T-1 结束时的状态：T 当 tick 内的死亡在第 T 帧里仍显示存活；记忆中的目标以 seenTick 为准
            int seen = r.perceivedTarget != null && r.perceivedTarget.get("seenTick") instanceof Number n ? n.intValue() : r.perceivedTick;
            if (died != null && perceivedAlive && died >= seen)
                r.diagnosis = J.map("kind", "stale_perception", "targetDiedAtTick", died,
                        "targetGone", deathTick.containsKey(r.submitTarget) ? "death" : "despawn", "perceivedTick", r.perceivedTick,
                        "targetSeenTick", seen,
                        "decisionTick", r.tick, "note", "选择基于 perceivedTick 那一帧（目标仍活着）；目标在那之后死亡，core 拒绝。"
                                + "宿主没有用真值替策略改选择，结果经 lastResult 反馈到下一次决策");
        }
        agents.get(r.actor).last = new IntentResult(r.tick, r.option == null ? null : r.label, r.intent, "rejected", r.code);
        ledger.close(r);
    }

    private void releaseClaims(DecisionRecord r, String why, int tick) {
        if (r.claims.isEmpty() || r.constraint != null && Boolean.TRUE.equals(r.constraint.get("claimsSkipped"))) return;
        Agent ag = agents.get(r.actor);
        Blackboard b = boards.get(ag.team);
        if (b != null) b.releaseAll(r.actor);
        r.claimRelease = why;
        r.claimReleaseTick = tick;
    }

    /** 迟到：效果落地时，施法者已经做了更新的决策。 */
    private boolean isLate(DecisionRecord r, int tick) {
        Agent ag = agents.get(r.actor);
        return tick > r.tick && ag != null && ag.latest != r;
    }

    /** 同一施法者同一技能最近一次已释放的记录（按释放顺序找；ability 为 null 时取最近释放）。 */
    private DecisionRecord attribute(String caster, String ability, int tick) {
        Agent ag = caster == null ? null : agents.get(caster);
        if (ag == null) return null;
        for (DecisionRecord r : ag.released)
            if (r.releaseTick <= tick && (ability == null || ability.equals(r.submitAbility))) return r;
        return null;
    }

    private void effect(CombatEvent e) {
        String caster = e.actor(), ability = e.ability();
        if (caster == null || ability == null || ability.startsWith("status:") || ability.startsWith("phase:")) return;
        if (!agents.containsKey(caster)) return;
        if ("shield".equals(e.type()) && !"gain".equals(e.data().get("op"))) return;
        if ("status".equals(e.type()) && !"apply".equals(e.data().get("op")) && !"refresh".equals(e.data().get("op"))) return;
        DecisionRecord r = null;
        boolean exact = false;
        if (area != null && area.caster().equals(caster) && area.ability().equals(ability) && area.tick() == e.tick()) {
            r = area.rec();
            exact = area.exact();
        }
        if (r == null) {
            for (Delivery d : deliveries.values())
                if ("projectile".equals(d.kind()) && d.arrive() == e.tick() && caster.equals(d.caster()) && ability.equals(d.ability())) {
                    r = d.rec();
                    exact = true;
                    break;
                }
        }
        if (r == null) {
            r = attribute(caster, ability, e.tick());
            exact = r != null && r.releaseTick == e.tick();
        }
        if (r == null) { ledger.unattributedEffects++; return; }
        double amt = e.data().get("amount") instanceof Number n ? n.doubleValue() : 0;
        r.effect(e.type(), amt, e.tick(), isLate(r, e.tick()), deathTick.containsKey(caster) && deathTick.get(caster) < e.tick(), exact);
    }

    @Override
    public void onTickEnd(int tick, WorldView world) {
        settlePending();
        frames.record(tick, world);
        if (opts.compact() && tick % COMPACT_EVERY == 0) compact(tick, world);
        area = null;
        deliveries.values().removeIf(d -> "projectile".equals(d.kind()) && d.arrive() < tick);
        for (Iterator<DecisionRecord> it = open.iterator(); it.hasNext(); ) {
            DecisionRecord r = it.next();
            if (r.releaseTick < 0 || tick - r.releaseTick < SETTLE_WINDOW) continue;
            boolean inflight = false;
            for (Delivery d : deliveries.values()) if (d.rec() == r) { inflight = true; break; }
            if (inflight && tick - r.releaseTick < 5 * SETTLE_WINDOW) continue;
            it.remove();
            ledger.close(r);
        }
    }

    private static final int COMPACT_EVERY = 200, COMPACT_AGE = 5 * SETTLE_WINDOW + 200;

    /**
     * 清掉早已消失（移除超过 {@link #COMPACT_AGE} tick）的召唤物：它们不会再决策，所有记录也早已落账。
     * 计数并入「主人.模板.*」，死亡/消失时间表里过旧的条目一并删除。
     */
    private void compact(int tick, WorldView world) {
        for (Iterator<Map.Entry<String, Agent>> it = agents.entrySet().iterator(); it.hasNext(); ) {
            Map.Entry<String, Agent> e = it.next();
            ActorView a = world.actor(e.getKey());
            if (a == null || a.owner() == null || a.removedTick() < 0 || tick - a.removedTick() < COMPACT_AGE) continue;
            Agent ag = e.getValue();
            if (ag.casting != null || open.stream().anyMatch(r -> r.actor.equals(ag.id))) continue;
            it.remove();
            ledger.fold(ag.id, a.owner() + "." + (a.template() == null ? "summon" : a.template()) + ".*");
            phaseEntered.remove(ag.id);
        }
        deathTick.values().removeIf(t -> tick - t > COMPACT_AGE);
        goneTick.values().removeIf(t -> tick - t > COMPACT_AGE);
    }

    /** 当前挂着策略的角色数（含已死亡但尚未清理的召唤物）。 */
    public int agentCount() { return agents.size(); }

    /** 运行时为诊断保留的死亡/消失时间条目数。 */
    public int goneEntries() { return deathTick.size() + goneTick.size(); }

    /** 运行结束：未落定的记录按当时状态关账（读条没读完的是 unfinished）。 */
    public void finish() {
        if (finished) return;
        finished = true;
        settlePending();
        for (Agent a : agents.values()) if (a.casting != null && !open.contains(a.casting)) open.add(a.casting);
        for (DecisionRecord r : open) ledger.close(r);
        open.clear();
        // 记录按落账先后进入账本（移动立即落账、施法释放后还要等结算窗口），输出统一按决策顺序
        ledger.kept.sort(java.util.Comparator.comparingLong(r -> r.seq));
        ledger.notable.sort(java.util.Comparator.comparingLong(r -> r.seq));
    }

    // ================================================================== output

    public Map<String, Object> statsJson() {
        Map<String, Object> m = ledger.statsJson();
        @SuppressWarnings("unchecked") Map<String, Object> t = (Map<String, Object>) m.get("total");
        t.put("frameFallbacks", frames.fallbacks());
        return m;
    }

    public int frameFallbacks() { return frames.fallbacks(); }

    public List<Object> notableJson() {
        List<Object> l = new ArrayList<>();
        for (DecisionRecord r : ledger.notable) l.add(r.toJson(false));
        return l;
    }

    public List<Object> teamEvents() { return List.copyOf(teamEvents); }

    public Map<String, Object> ledgerJson(long seed) {
        List<Object> rs = new ArrayList<>();
        for (DecisionRecord r : ledger.kept) rs.add(r.toJson(opts.traces()));
        Map<String, Object> m = ledgerHead(seed);
        m.put("records", rs);
        return m;
    }

    /** 逐条流式写出账本（不在内存里拼整份 JSON），与 {@link #ledgerJson} 内容相同。 */
    public void writeLedger(java.nio.file.Path file, long seed) throws java.io.IOException {
        if (file.getParent() != null) java.nio.file.Files.createDirectories(file.getParent());
        try (java.io.Writer w = java.nio.file.Files.newBufferedWriter(file, java.nio.charset.StandardCharsets.UTF_8)) {
            String head = Json.writeCompact(ledgerHead(seed));
            w.write(head, 0, head.length() - 1);
            w.write(head.length() > 2 ? ",\"records\":[" : "\"records\":[");
            boolean first = true;
            for (DecisionRecord r : ledger.kept) {
                if (!first) w.write(',');
                first = false;
                w.write(Json.writeCompact(r.toJson(opts.traces())));
            }
            w.write("]}\n");
        }
    }

    private Map<String, Object> ledgerHead(long seed) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("format", LEDGER_FORMAT);
        m.put("version", 1);
        m.put("config", cfg.id);
        m.put("encounter", enc.id());
        m.put("seed", seed);
        m.put("fingerprint", cfg.fingerprintJson());
        m.put("level", opts.level().name().toLowerCase());
        m.put("actors", opts.actors() == null ? "all" : new ArrayList<>(opts.actors()));
        m.put("stats", statsJson());
        m.put("teamEvents", teamEvents);
        return m;
    }
}
