package studio.combat.ai.sim;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.function.Supplier;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.DecisionContext;
import studio.combat.ai.api.DecisionPolicy;
import studio.combat.ai.api.DecisionTrace;
import studio.combat.ai.api.Intent;
import studio.combat.ai.api.IntentResult;
import studio.combat.ai.api.Limits;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.api.SelfState;
import studio.combat.ai.api.SkillView;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.perception.Perceiver;
import studio.combat.ai.perception.PerceptionConfig;
import studio.combat.ai.perception.WorldFrame;
import studio.combat.ai.team.Blackboard;
import studio.combat.ai.team.TeamCoordinator;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;
import studio.combat.ai.utility.UtilityBrain;

/**
 * 参考竞技场模拟器（规则层的最小实现，仅用于本库自测与实验）。
 * 每 tick：记录公开帧 → 队伍分工 → 到点的单位感知并决策 → 规则裁决意图 → 施放结算 → 移动 → 预警爆发 → 死亡/阶段。
 * 策略只拿到 Observation，只返回 Intent；本类是唯一写世界的地方。
 */
public final class ArenaSim {
    public static final int TPS = 20;

    /** 运行选项。variantFromTick>0 时 overrides 只从该 tick 起生效（反事实用）。 */
    public record Options(long seed, Overrides overrides, int variantFromTick, Integer maxTicks,
                          boolean recordObservations, boolean keepTraces, boolean keepReplay, int frameStride,
                          Supplier<Registry> registry) {
        public static Options of(long seed) {
            return new Options(seed, Overrides.NONE, 0, null, false, true, true, 1, Registry::withBuiltins);
        }
        public Options withOverrides(Overrides o, int fromTick) {
            return new Options(seed, o, fromTick, maxTicks, recordObservations, keepTraces, keepReplay, frameStride, registry);
        }
        public Options withMaxTicks(Integer t) {
            return new Options(seed, overrides, variantFromTick, t, recordObservations, keepTraces, keepReplay, frameStride, registry);
        }
        public Options light() {
            return new Options(seed, overrides, variantFromTick, maxTicks, false, false, false, frameStride, registry);
        }
        public Options withObservations() {
            return new Options(seed, overrides, variantFromTick, maxTicks, true, true, keepReplay, frameStride, registry);
        }
        public Options withRegistry(Supplier<Registry> r) {
            return new Options(seed, overrides, variantFromTick, maxTicks, recordObservations, keepTraces, keepReplay, frameStride, r);
        }
    }

    public record Result(String outcome, int ticks, Map<String, Object> summary, Map<String, Object> replay,
                         List<DecisionTrace> decisions, Map<String, Stats> stats) {}

    private record BrainSlot(int fromTick, DecisionPolicy policy, AgentProfile profile) {}

    private static final class Hazard {
        PerceivedHazard pub;
        String ownerTeam;
        Set<String> insideAtPublish = new HashSet<>();
    }

    private final class Actor {
        final String id, team, role, name;
        Vec3 pos;
        double yaw, hp, maxHp, speed;
        boolean alive = true;
        List<String> skills;
        final Map<String, Integer> readyTick = new TreeMap<>();
        String castSkill, castTarget;
        Vec3 castPoint;
        int castEnd;
        double shield;
        int shieldUntil;
        String tauntedBy;
        int tauntUntil;
        final Map<String, Double> threat = new TreeMap<>();
        int stunUntil = -1;
        String action = "idle", actionTarget;
        String face;
        List<Vec3> waypoints = new ArrayList<>();
        IntentResult lastResult = IntentResult.NONE;
        Perceiver perceiver;
        List<BrainSlot> brains = new ArrayList<>();
        List<Scenario.PhaseSpec> phases = List.of();
        int phaseIndex;
        int nextThink;
        int expireTick = -1;
        String owner;
        String template;
        final Stats stats = new Stats();

        Actor(Scenario.ActorSpec s, String id, String owner) {
            this.id = id;
            this.team = s.team();
            this.role = s.role();
            this.name = s.name();
            this.pos = s.pos();
            this.yaw = s.yaw();
            this.maxHp = s.maxHp();
            this.hp = Math.min(s.hp(), s.maxHp());
            this.speed = Math.max(0, Math.min(1.0, s.speed()));
            this.skills = s.skills();
            this.owner = owner;
        }

        BrainSlot brain(int tick) {
            BrainSlot b = brains.get(0);
            for (BrainSlot s : brains) if (s.fromTick() <= tick) b = s;
            return b;
        }

        PerceivedActor publicView(int tick) {
            return new PerceivedActor(id, team, role, name, pos, yaw, Math.max(0, hp), maxHp, action, actionTarget,
                    alive, true, tick, "sight");
        }
    }

    private final Scenario scenario;
    private final Map<String, Object> json;
    private final Options opt;
    private final GridMap map;
    private final Limits limits;
    private final Map<String, SkillDef> skills = new TreeMap<>();
    private final Map<String, Object> templates;
    private final Map<String, Actor> actors = new TreeMap<>();
    private final Map<String, Blackboard> boards = new TreeMap<>();
    private final Map<String, TeamCoordinator> coordinators = new TreeMap<>();
    private final Map<Integer, WorldFrame> history = new HashMap<>();
    private final List<Hazard> hazards = new ArrayList<>();
    private final List<Object> events = new ArrayList<>();
    private final List<Object> frames = new ArrayList<>();
    private final List<DecisionTrace> traces = new ArrayList<>();
    private final Registry registry;
    private final String partyTeam;
    private int hazardSeq;
    private int summonSeq;
    private int tick;

    public ArenaSim(Scenario scenario, Options opt) {
        this.scenario = scenario;
        this.opt = opt;
        this.json = scenario.json();
        opt.overrides().applyToScenario(json);
        this.map = GridMap.fromJson(J.obj(json.get("map"), "map"));
        Limits l = Limits.fromJson(J.objOr(json, "limits"));
        int mt = opt.maxTicks() != null ? opt.maxTicks() : J.integer(json, "maxTicks", l.maxTicks());
        this.limits = l.withMaxTicks(mt);
        this.registry = opt.registry().get();
        J.objOr(json, "skills").forEach((k, v) -> skills.put(k, SkillDef.fromJson(k, J.obj(v, k))));
        this.templates = J.objOr(json, "templates");
        J.objOr(json, "teams").forEach((k, v) -> coordinators.put(k, TeamCoordinator.fromJson(J.obj(v, k))));
        this.partyTeam = J.str(json, "playerTeam", "party");
        List<Object> list = J.arrOr(json, "actors");
        if (list.size() > limits.maxActors()) throw new IllegalArgumentException("too many actors: " + list.size());
        for (Object o : list) {
            Scenario.ActorSpec s = Scenario.ActorSpec.fromJson(J.obj(o, "actor"));
            Actor a = new Actor(s, s.id(), null);
            a.phases = s.phases();
            attachBrains(a, s.profile());
            actors.put(a.id, a);
            boards.computeIfAbsent(a.team, k -> new Blackboard());
        }
    }

    private int stableHash(String s) {
        int h = 0;
        for (int i = 0; i < s.length(); i++) h = h * 31 + s.charAt(i);
        return h & 0x7fffffff;
    }

    @SuppressWarnings("unchecked")
    private void attachBrains(Actor a, Map<String, Object> profileJson) {
        Map<String, Object> base = (Map<String, Object>) J.deepCopy(profileJson);
        List<BrainSlot> slots = new ArrayList<>();
        Map<String, Object> variant = (Map<String, Object>) J.deepCopy(profileJson);
        int hits = opt.overrides().applyToProfile(variant, a.id, a.role);
        if (opt.variantFromTick() <= 0) {
            slots.add(slot(0, variant));
        } else {
            slots.add(slot(0, base));
            if (hits > 0) slots.add(slot(opt.variantFromTick(), variant));
        }
        a.brains = slots;
        PerceptionConfig pc = slots.get(0).profile().perception();
        a.perceiver = a.perceiver == null ? new Perceiver(a.id, pc) : a.perceiver.withConfig(pc);
        int interval = slots.get(0).profile().thinkIntervalTicks();
        a.nextThink = Math.max(a.nextThink, tick + stableHash(a.id) % interval);
    }

    private BrainSlot slot(int from, Map<String, Object> profileJson) {
        AgentProfile p = AgentProfile.fromJson(profileJson, registry);
        return new BrainSlot(from, new UtilityBrain(p, registry), p);
    }

    // ------------------------------------------------------------------ run

    public Result run() {
        int maxTicks = limits.maxTicks();
        String outcome = "timeout";
        for (tick = 0; tick < maxTicks; tick++) {
            if (Thread.currentThread().isInterrupted()) {
                outcome = "aborted";
                break;
            }
            WorldFrame frame = publicFrame(tick);
            history.put(tick, frame);
            history.remove(tick - PerceptionConfig.MAX_REACTION_DELAY - 2);
            if (opt.keepReplay() && tick % Math.max(1, opt.frameStride()) == 0) frames.add(frameJson(frame));
            coordinate();
            think();
            resolveCasts();
            move();
            detonate();
            outcome = housekeeping();
            if (outcome != null) break;
            outcome = "timeout";
        }
        int end = Math.min(tick + 1, maxTicks);
        if (opt.keepReplay()) frames.add(frameJson(publicFrame(end)));
        events.add(J.map("tick", end, "type", "outcome", "result", outcome));
        return buildResult(outcome, end);
    }

    private WorldFrame publicFrame(int t) {
        List<PerceivedActor> pa = new ArrayList<>();
        for (Actor a : actors.values()) pa.add(a.publicView(t));
        List<PerceivedHazard> ph = new ArrayList<>();
        for (Hazard h : hazards) if (h.pub.publishTick() <= t) ph.add(h.pub);
        return new WorldFrame(t, pa, ph);
    }

    private void event(String type, Object... kv) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("tick", tick);
        m.put("type", type);
        for (int i = 0; i + 1 < kv.length; i += 2) if (kv[i + 1] != null) m.put((String) kv[i], kv[i + 1]);
        events.add(m);
    }

    private void coordinate() {
        for (var e : boards.entrySet()) {
            Blackboard b = e.getValue();
            b.forgetSightingsOlderThan(tick - 200);
            TeamCoordinator c = coordinators.get(e.getKey());
            if (c == null) continue;
            List<PerceivedActor> members = new ArrayList<>();
            for (Actor a : actors.values()) if (a.team.equals(e.getKey())) members.add(a.publicView(tick));
            List<String> changes = c.assign(members, b);
            if (!changes.isEmpty()) event("duty_change", "team", e.getKey(), "changes", changes);
        }
    }

    private SelfState selfState(Actor a) {
        List<SkillView> sv = new ArrayList<>();
        for (String s : a.skills) {
            SkillDef d = skills.get(s);
            sv.add(d.view(a.readyTick.getOrDefault(s, 0) - tick));
        }
        Map<String, Double> extras = new TreeMap<>();
        a.threat.forEach((k, v) -> extras.put("threat." + k, v));
        if (!a.phases.isEmpty()) extras.put("phase", (double) a.phaseIndex + 1);
        if (a.tauntedBy != null && a.tauntUntil >= tick) extras.put("tauntedBy." + a.tauntedBy, 1.0);
        if (a.shield > 0 && a.shieldUntil >= tick) extras.put("shield", a.shield);
        return new SelfState(a.id, a.team, a.role, a.name, a.pos, a.yaw, a.hp, a.maxHp, a.alive, a.speed, a.castSkill,
                a.castSkill == null ? 0 : a.castEnd - tick, sv, extras);
    }

    private void think() {
        for (Actor a : new ArrayList<>(actors.values())) {
            if (!a.alive || a.castSkill != null || a.stunUntil >= tick || tick < a.nextThink) continue;
            BrainSlot slot = a.brain(tick);
            if (a.perceiver.config() != slot.profile().perception()) a.perceiver = a.perceiver.withConfig(slot.profile().perception());
            Blackboard board = boards.get(a.team);
            BoardView view = board.view(tick);
            Observation obs = a.perceiver.observe(tick, TPS, history::get, selfState(a), view, map, a.lastResult);
            if (slot.profile().perception().shareSightings()) a.perceiver.lastVisibleEnemies().forEach(board::postSighting);
            Decision d;
            try {
                d = slot.policy().decide(obs, new DecisionContext(DecisionContext.derive(opt.seed(), a.id, tick), limits));
            } catch (RuntimeException ex) {
                d = new Decision(new Intent.Idle("policy_error"), null, List.of());
                event("policy_error", "actor", a.id, "error", ex.getClass().getSimpleName() + ": " + ex.getMessage());
            }
            a.nextThink = tick + slot.profile().thinkIntervalTicks();
            a.stats.decisions++;
            a.stats.reactionDelaySum += obs.reactionDelay();
            DecisionTrace tr = d.trace();
            String label = tr != null && tr.chosen() != null ? tr.chosen().label() : null;
            if (label != null) Stats.inc(a.stats.options, tr.chosen().optionId());
            board.applyClaims(a.id, tick, d.claims());
            a.lastResult = apply(a, d.intent(), label);
            if (a.lastResult.rejected()) Stats.inc(a.stats.rejectedIntents, a.lastResult.reason());
            if (tr != null && opt.keepTraces()) {
                if (opt.recordObservations()) tr = tr.withObservation(obs.toJson());
                traces.add(tr);
            }
        }
    }

    // ------------------------------------------------------------------ rules

    private IntentResult apply(Actor a, Intent intent, String label) {
        return switch (intent) {
            case Intent.Idle i -> {
                a.waypoints = new ArrayList<>();
                a.face = i.face();
                yield new IntentResult(tick, label, i.describe(), "accepted", null);
            }
            case Intent.MoveTo m -> {
                if (m.waypoints().isEmpty() || m.waypoints().size() > 256) {
                    yield new IntentResult(tick, label, m.describe(), "rejected", "bad_path");
                }
                for (Vec3 w : m.waypoints()) {
                    if (!Double.isFinite(w.x()) || !Double.isFinite(w.z()) || !map.walkableAt(w)) {
                        yield new IntentResult(tick, label, m.describe(), "rejected", "bad_waypoint");
                    }
                }
                a.waypoints = new ArrayList<>(m.waypoints());
                a.face = m.face();
                yield new IntentResult(tick, label, m.describe(), "accepted", null);
            }
            case Intent.Cast c -> {
                String reason = validateCast(a, c);
                if (reason != null) {
                    event("cast_rejected", "actor", a.id, "skill", c.skillId(), "target", c.targetId(), "reason", reason);
                    yield new IntentResult(tick, label, c.describe(), "rejected", reason);
                }
                startCast(a, c);
                yield new IntentResult(tick, label, c.describe(), "accepted", null);
            }
        };
    }

    private String validateCast(Actor a, Intent.Cast c) {
        SkillDef s = skills.get(c.skillId());
        if (s == null || !a.skills.contains(c.skillId())) return "unknown_skill";
        if (a.castSkill != null) return "busy";
        if (a.readyTick.getOrDefault(s.id(), 0) > tick) return "cooldown";
        switch (s.targetType()) {
            case "enemy", "ally" -> {
                Actor t = c.targetId() == null ? null : actors.get(c.targetId());
                if (t == null) return "no_target";
                if (!t.alive) return "target_dead";
                boolean enemy = !t.team.equals(a.team);
                if (s.targetType().equals("enemy") != enemy) return "invalid_target";
                if (a.pos.flatDist(t.pos) > s.range() + 0.25) return "out_of_range";
                if (s.requiresLos() && !map.lineOfSight(a.pos, t.pos)) return "no_line_of_sight";
                if (enemy && a.tauntedBy != null && a.tauntUntil >= tick && !a.tauntedBy.equals(t.id)
                        && actors.get(a.tauntedBy) != null && actors.get(a.tauntedBy).alive) return "taunted";
            }
            case "ground" -> {
                if (c.point() == null) return "no_target";
                if (a.pos.flatDist(c.point()) > s.range() + 0.25) return "out_of_range";
                if (s.requiresLos() && !map.lineOfSight(a.pos, c.point())) return "no_line_of_sight";
            }
            default -> {}
        }
        if (s.kind().equals("summon")) {
            long alive = actors.values().stream().filter(x -> x.alive && a.id.equals(x.owner)
                    && s.summonTemplate() != null && s.summonTemplate().equals(x.template)).count();
            if (alive >= s.summonMaxAlive()) return "summon_cap";
            if (summonSeq >= limits.maxSummons()) return "summon_cap";
        }
        if ((s.kind().equals("ground_hazard") || s.kind().equals("self_hazard")) && hazards.size() >= limits.maxHazards()) {
            return "hazard_cap";
        }
        return null;
    }

    private void startCast(Actor a, Intent.Cast c) {
        SkillDef s = skills.get(c.skillId());
        a.readyTick.put(s.id(), tick + s.cooldownTicks());
        a.waypoints = new ArrayList<>();
        a.castSkill = s.id();
        a.castTarget = c.targetId();
        a.castPoint = c.point();
        a.castEnd = tick + s.castTicks();
        a.action = "cast:" + s.id();
        a.actionTarget = c.targetId();
        Vec3 look = c.point() != null ? c.point() : (c.targetId() != null ? actors.get(c.targetId()).pos : null);
        if (look != null && look.flatDist(a.pos) > 1e-6) a.yaw = Vec3.yawTowards(a.pos, look);
        Stats.inc(a.stats.casts, s.id());
        event("cast_start", "actor", a.id, "skill", s.id(), "target", c.targetId(),
                "point", c.point() == null ? null : c.point().toList(), "endTick", a.castEnd);
        if (s.kind().equals("ground_hazard") || s.kind().equals("self_hazard")) {
            Vec3 center = s.kind().equals("self_hazard") ? a.pos : c.point();
            Hazard h = new Hazard();
            h.ownerTeam = a.team;
            h.pub = new PerceivedHazard("hz" + (++hazardSeq), a.id, s.id(), s.shape(), center, s.radius(),
                    s.innerRadius(), tick, tick + s.castTicks() + s.hazardDelayTicks(), tick, s.power());
            for (Actor x : actors.values()) if (x.alive && !x.team.equals(a.team) && h.pub.contains(x.pos, 0)) h.insideAtPublish.add(x.id);
            hazards.add(h);
            event("hazard_publish", "hazard", h.pub.id(), "owner", a.id, "skill", s.id(), "center", center.toList(),
                    "radius", s.radius(), "detonateTick", h.pub.detonateTick());
        }
        if (s.castTicks() == 0) finishCast(a);
    }

    private void resolveCasts() {
        for (Actor a : new ArrayList<>(actors.values())) {
            if (a.alive && a.castSkill != null && a.castEnd <= tick) finishCast(a);
        }
    }

    private void finishCast(Actor a) {
        SkillDef s = skills.get(a.castSkill);
        Actor t = a.castTarget == null ? null : actors.get(a.castTarget);
        a.castSkill = null;
        a.action = "idle";
        a.actionTarget = null;
        if (t != null && (!t.alive || a.pos.flatDist(t.pos) > s.range() + 1.5)) {
            event("cast_fizzle", "actor", a.id, "skill", s.id(), "reason", t.alive ? "out_of_range" : "target_dead");
            a.lastResult = new IntentResult(tick, a.lastResult.option(), "cast:" + s.id(), "interrupted",
                    t.alive ? "out_of_range" : "target_dead");
            return;
        }
        switch (s.kind()) {
            case "damage" -> {
                dealDamage(a, t, s.power(), s.id());
                if (s.radius() > 0) {
                    for (Actor o : new ArrayList<>(actors.values())) {
                        if (o != t && o.alive && o.team.equals(t.team) && o.pos.flatDist(t.pos) <= s.radius()) {
                            dealDamage(a, o, s.power(), s.id());
                        }
                    }
                }
            }
            case "heal" -> heal(a, t, s.power());
            case "aoe_heal" -> {
                for (Actor o : actors.values()) {
                    if (o.alive && o.team.equals(a.team) && o.pos.flatDist(a.pos) <= s.radius()) heal(a, o, s.power());
                }
            }
            case "shield" -> {
                t.shield = s.power();
                t.shieldUntil = tick + s.durationTicks();
                a.stats.shieldingDone += s.power();
                event("shield", "actor", a.id, "target", t.id, "amount", s.power());
            }
            case "taunt" -> {
                t.tauntedBy = a.id;
                t.tauntUntil = tick + s.durationTicks();
                double top = t.threat.values().stream().mapToDouble(Double::doubleValue).max().orElse(0);
                t.threat.put(a.id, top + s.power());
                a.stats.taunts++;
                event("taunt", "actor", a.id, "target", t.id, "untilTick", t.tauntUntil);
            }
            case "summon" -> summon(a, s.summonTemplate(), s.summonCount());
            default -> {}
        }
        a.lastResult = new IntentResult(tick, a.lastResult.option(), "cast:" + s.id(), "completed", null);
    }

    private void dealDamage(Actor src, Actor t, double amount, String cause) {
        if (!t.alive) return;
        double dmg = amount;
        if (t.shield > 0 && t.shieldUntil >= tick) {
            double absorbed = Math.min(t.shield, dmg);
            t.shield -= absorbed;
            dmg -= absorbed;
        }
        t.hp -= dmg;
        t.stats.damageTaken += dmg;
        if (src != null) {
            src.stats.damageDealt += amount;
            t.threat.merge(src.id, amount, Double::sum);
        }
        event("damage", "source", src == null ? null : src.id, "target", t.id, "amount", dmg, "absorbed", amount - dmg,
                "cause", cause);
    }

    private void heal(Actor src, Actor t, double amount) {
        if (!t.alive) return;
        double h = Math.min(amount, t.maxHp - t.hp);
        t.hp += h;
        src.stats.healingDone += h;
        for (Actor e : actors.values()) {
            if (e.alive && !e.team.equals(src.team) && e.threat.containsKey(t.id)) e.threat.merge(src.id, h * 0.3, Double::sum);
        }
        event("heal", "source", src.id, "target", t.id, "amount", h);
    }

    private void summon(Actor owner, String template, int count) {
        Object tj = templates.get(template);
        if (tj == null) {
            event("summon_failed", "actor", owner.id, "reason", "unknown_template");
            return;
        }
        for (int i = 0; i < count && summonSeq < limits.maxSummons() && actors.size() < limits.maxActors(); i++) {
            Scenario.ActorSpec t = Scenario.ActorSpec.fromJson(J.obj(tj, template));
            String id = owner.id + "#" + template + (++summonSeq);
            Vec3 p = owner.pos.add(Vec3.forward(owner.yaw + 60 * summonSeq).scale(1.5));
            if (!map.walkableAt(p)) p = owner.pos;
            Scenario.ActorSpec spec = new Scenario.ActorSpec(id, t.team().isEmpty() ? owner.team : t.team(), t.role(),
                    t.name(), p, owner.yaw, t.maxHp(), t.hp(), t.speed(), t.skills(), t.profile(), t.phases(),
                    t.lifetimeTicks(), owner.id);
            Actor s = new Actor(spec, id, owner.id);
            s.template = template;
            s.expireTick = spec.lifetimeTicks() > 0 ? tick + spec.lifetimeTicks() : -1;
            s.nextThink = tick + 1;
            attachBrains(s, spec.profile());
            actors.put(s.id, s);
            boards.computeIfAbsent(s.team, k -> new Blackboard());
            owner.stats.summons++;
            event("summon", "actor", owner.id, "summon", s.id, "template", template, "pos", p.toList());
        }
    }

    private void move() {
        for (Actor a : actors.values()) {
            if (!a.alive || a.castSkill != null || a.stunUntil >= tick) continue;
            if (a.waypoints.isEmpty()) {
                if (a.action.equals("move")) a.action = "idle";
                turnToFace(a);
                continue;
            }
            Vec3 wp = a.waypoints.get(0);
            double d = a.pos.flatDist(wp);
            Vec3 next;
            if (d <= a.speed) {
                next = new Vec3(wp.x(), map.groundY(), wp.z());
                a.waypoints.remove(0);
            } else {
                Vec3 dir = new Vec3(wp.x() - a.pos.x(), 0, wp.z() - a.pos.z()).scale(1.0 / d);
                next = a.pos.add(dir.scale(a.speed));
            }
            if (!map.walkableAt(next)) {
                Vec3 sx = new Vec3(next.x(), next.y(), a.pos.z());
                Vec3 sz = new Vec3(a.pos.x(), next.y(), next.z());
                if (map.walkableAt(sx)) next = sx;
                else if (map.walkableAt(sz)) next = sz;
                else {
                    a.waypoints.clear();
                    a.lastResult = new IntentResult(tick, a.lastResult.option(), a.lastResult.intent(), "interrupted", "blocked");
                    Stats.inc(a.stats.rejectedIntents, "blocked");
                    continue;
                }
            }
            if (next.flatDist(a.pos) > 1e-9) a.yaw = Vec3.yawTowards(a.pos, next);
            a.pos = next;
            turnToFace(a);
            a.action = "move";
            a.actionTarget = null;
            a.stats.ticksMoving++;
        }
    }

    /** 规则：可边走边看（侧移），注视目标须存活；每 tick 最多转 TURN_DEG_PER_TICK。 */
    private static final double TURN_DEG_PER_TICK = 30;

    private void turnToFace(Actor a) {
        Actor f = a.face == null ? null : actors.get(a.face);
        if (f == null || !f.alive || f.pos.flatDist(a.pos) < 1e-6) return;
        double want = Vec3.yawTowards(a.pos, f.pos);
        double diff = Vec3.normYaw(want - a.yaw);
        a.yaw = Vec3.normYaw(a.yaw + Math.max(-TURN_DEG_PER_TICK, Math.min(TURN_DEG_PER_TICK, diff)));
    }

    private void detonate() {
        for (Hazard h : new ArrayList<>(hazards)) {
            if (h.pub.detonateTick() != tick) continue;
            Actor owner = actors.get(h.pub.ownerId());
            List<String> hit = new ArrayList<>();
            for (Actor x : new ArrayList<>(actors.values())) {
                if (!x.alive || x.team.equals(h.ownerTeam)) continue;
                if (h.pub.contains(x.pos, 0)) {
                    dealDamage(owner, x, h.pub.severity(), h.pub.skillId());
                    x.stats.hazardHits++;
                    hit.add(x.id);
                } else if (h.insideAtPublish.contains(x.id)) {
                    x.stats.hazardDodges++;
                    event("hazard_dodged", "actor", x.id, "hazard", h.pub.id());
                }
            }
            event("hazard_detonate", "hazard", h.pub.id(), "skill", h.pub.skillId(), "hit", hit);
        }
        hazards.removeIf(h -> h.pub.detonateTick() <= tick);
    }

    private String housekeeping() {
        for (Actor a : actors.values()) {
            if (a.alive && a.expireTick >= 0 && tick >= a.expireTick) {
                a.alive = false;
                a.action = "expired";
                boards.get(a.team).releaseAll(a.id);
                event("expire", "actor", a.id);
                continue;
            }
            if (a.alive && a.hp <= 0) {
                a.alive = false;
                a.hp = 0;
                a.castSkill = null;
                a.action = "dead";
                a.actionTarget = null;
                a.waypoints.clear();
                a.stats.deathTick = tick;
                boards.get(a.team).releaseAll(a.id);
                event("death", "actor", a.id);
            }
            if (a.stunUntil == tick) a.action = "idle";
        }
        for (Actor a : new ArrayList<>(actors.values())) {
            if (!a.alive || a.phases.isEmpty() || a.phaseIndex + 1 >= a.phases.size()) continue;
            Scenario.PhaseSpec next = a.phases.get(a.phaseIndex + 1);
            if (a.hp / a.maxHp > next.enterBelowHpRatio()) continue;
            a.phaseIndex++;
            a.skills = next.skills();
            a.castSkill = null;
            a.waypoints.clear();
            attachBrains(a, next.profile());
            if (next.stunTicks() > 0) {
                a.stunUntil = tick + next.stunTicks();
                a.action = "phase_shift";
                a.nextThink = a.stunUntil + 1;
            }
            event("phase_shift", "actor", a.id, "phase", next.id());
            if (next.summonTemplate() != null) summon(a, next.summonTemplate(), next.summonCount());
        }
        for (Actor a : actors.values()) {
            if (!a.alive) continue;
            a.stats.ticksAlive++;
            if (a.castSkill != null) a.stats.ticksCasting++;
            Actor boss = boss();
            if (boss != null && !a.team.equals(boss.team)) {
                double d = a.pos.flatDist(boss.pos);
                a.stats.distToBossSum += d;
                a.stats.distSamples++;
                if (d <= 3.5) a.stats.ticksNearBoss++;
            }
        }
        Actor boss = boss();
        if (boss != null && !boss.alive) return "victory";
        boolean partyAlive = actors.values().stream().anyMatch(a -> a.alive && a.team.equals(partyTeam) && a.owner == null);
        if (!partyAlive) return "defeat";
        return null;
    }

    private Actor boss() {
        for (Actor a : actors.values()) if ("boss".equals(a.role)) return a;
        return null;
    }

    // ------------------------------------------------------------------ output

    private Map<String, Object> frameJson(WorldFrame f) {
        List<Object> as = new ArrayList<>();
        for (PerceivedActor a : f.actors()) {
            as.add(J.map("id", a.id(), "team", a.team(), "role", a.role(), "name", a.name(),
                    "pos", List.of(Json.round(a.pos().x(), 4), Json.round(a.pos().y(), 4), Json.round(a.pos().z(), 4)),
                    "yaw", Json.round(a.yaw(), 2), "hp", Json.round(a.hp(), 2), "maxHp", a.maxHp(), "action", a.action(),
                    "alive", a.alive()));
        }
        List<Object> hz = new ArrayList<>();
        for (PerceivedHazard h : f.hazards()) {
            hz.add(J.map("id", h.id(), "owner", h.ownerId(), "skill", h.skillId(), "shape", h.shape(),
                    "center", h.center().toList(), "radius", h.radius(), "innerRadius", h.innerRadius(),
                    "publishTick", h.publishTick(), "detonateTick", h.detonateTick()));
        }
        return J.map("tick", f.tick(), "actors", as, "hazards", hz);
    }

    private Result buildResult(String outcome, int end) {
        Map<String, Stats> stats = new TreeMap<>();
        Map<String, Object> perActor = new TreeMap<>();
        Map<String, List<Stats>> byRole = new TreeMap<>();
        for (Actor a : actors.values()) {
            stats.put(a.id, a.stats);
            Map<String, Object> s = a.stats.toJson();
            Map<String, Object> m = J.map("team", a.team, "role", a.role, "name", a.name, "alive", a.alive,
                    "hp", Math.max(0, a.hp), "maxHp", a.maxHp, "summonedBy", a.owner);
            m.putAll(s);
            perActor.put(a.id, m);
            if (a.owner == null) byRole.computeIfAbsent(a.role, k -> new ArrayList<>()).add(a.stats);
        }
        Map<String, Object> roles = new TreeMap<>();
        byRole.forEach((r, l) -> roles.put(r, roleSummary(l)));
        Actor boss = boss();
        Map<String, Object> summary = J.map("format", "studio.combat.ai.summary", "version", 1,
                "scenario", scenario.id(), "seed", opt.seed(), "outcome", outcome, "ticks", end,
                "seconds", end / (double) TPS, "overrides", opt.overrides().entries().stream().map(Overrides.Entry::text).toList(),
                "variantFromTick", opt.variantFromTick() > 0 ? opt.variantFromTick() : null,
                "bossHpRatio", boss == null ? null : Math.max(0, boss.hp) / boss.maxHp,
                "bossPhase", boss == null || boss.phases.isEmpty() ? null : boss.phases.get(boss.phaseIndex).id(),
                "partyDeaths", actors.values().stream().filter(a -> a.team.equals(partyTeam) && a.owner == null && !a.alive).count(),
                "roles", roles, "actors", perActor);
        Map<String, Object> replay = null;
        if (opt.keepReplay()) {
            replay = J.map("format", "studio.combat.replay", "version", 1, "tps", TPS, "upAxis", "y",
                    "yawConvention", "degrees; 0 faces +Z, 90 faces -X", "scenario", scenario.id(), "seed", opt.seed(),
                    "ticks", end, "frameStride", Math.max(1, opt.frameStride()), "outcome", outcome,
                    "map", map.toJson(), "frames", frames, "events", events);
        }
        return new Result(outcome, end, summary, replay, traces, stats);
    }

    static Map<String, Object> roleSummary(List<Stats> l) {
        double n = l.size();
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("count", l.size());
        m.put("damageDealt", l.stream().mapToDouble(s -> s.damageDealt).sum() / n);
        m.put("healingDone", l.stream().mapToDouble(s -> s.healingDone).sum() / n);
        m.put("shieldingDone", l.stream().mapToDouble(s -> s.shieldingDone).sum() / n);
        m.put("damageTaken", l.stream().mapToDouble(s -> s.damageTaken).sum() / n);
        m.put("hazardHits", l.stream().mapToDouble(s -> s.hazardHits).sum() / n);
        m.put("hazardDodges", l.stream().mapToDouble(s -> s.hazardDodges).sum() / n);
        m.put("taunts", l.stream().mapToDouble(s -> s.taunts).sum() / n);
        m.put("summons", l.stream().mapToDouble(s -> s.summons).sum() / n);
        m.put("avgDistToBoss", l.stream().mapToDouble(Stats::avgDistToBoss).sum() / n);
        m.put("nearBossShare", l.stream().mapToDouble(s -> s.ticksAlive == 0 ? 0 : (double) s.ticksNearBoss / s.ticksAlive).sum() / n);
        m.put("movingShare", l.stream().mapToDouble(s -> s.ticksAlive == 0 ? 0 : (double) s.ticksMoving / s.ticksAlive).sum() / n);
        return m;
    }

    public GridMap map() { return map; }
}
