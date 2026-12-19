package studio.combat.paper.engine;

import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.model.Vec3;
import studio.combat.replay.InputRecorder;
import studio.combat.replay.ReplayRecorder;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.Decision;
import studio.combat.sim.Input;
import studio.combat.sim.Outcome;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;
import studio.combat.sim.WorldView;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.Consumer;

public final class CombatSession {
    public enum State { RUNNING, FINISHED, STOPPED, CLOSED }

    static final class Participant {
        final UUID id;
        final String name;
        final String alias;
        String actor;
        boolean poseMode;
        String prevControl;
        int sinceTick;
        boolean deathNotified;
        String poseHold;
        boolean resync;
        String lastPoseNotice;
        String inherited;

        Participant(UUID id, String name, String alias) { this.id = id; this.name = name; this.alias = alias; }
    }

    public record SkillRow(int index, String id, String name, String target, int cooldownLeft, int gcdLeft, String cost, double range,
                           boolean charge, String blocker) {}

    private final String id;
    private final ScenarioSource source;
    private final Encounter enc;
    private final long seed;
    private final SceneTransform tf;
    private final Simulation sim;
    private final ReplayRecorder recorder;
    private final InputRecorder inputRecorder;
    private final Rerun.Trail trail;
    private final Presenter presenter;
    private final Stage stage;
    private final FxRouter fx;
    private final CoreCaps caps;
    private final SessionConfig cfg;
    private final PlayerPort port;
    private final LiveCombat live;
    private final Consumer<String> log;
    private final SessionStats stats = new SessionStats();
    private final Map<UUID, Participant> participants = new LinkedHashMap<>();
    private final List<Object> controlHistory = new ArrayList<>();
    private final Map<UUID, String> aliases = new LinkedHashMap<>();
    private final long createdAtMillis = System.currentTimeMillis();
    private static final java.util.concurrent.atomic.AtomicLong SERIALS = new java.util.concurrent.atomic.AtomicLong();
    private final long serial = SERIALS.incrementAndGet();

    private State state = State.RUNNING;
    private String result = "running";
    private String closeReason;
    private int lingerLeft;
    private boolean coreClosed;
    private String coreCloseError;
    private int externalInputs, poseSubmits;
    private int residualEntities = -1, fxStoppedOnCleanup;
    private String error;
    private boolean stepFailed;
    private final AtomicReference<Map<String, Object>> verifyMemo = new AtomicReference<>();
    private final SessionAi ai;
    private Runnable onClosed = () -> {};
    private Map<String, UUID> endedPlates = Map.of();
    private Ended ended;

    private record Ended(int tick, String digest, Outcome outcome, List<Object> actorRows, Map<String, Object> replay, List<Object> inputs,
                         int inputsSkipped, List<String> trail) {}

    private CombatSession(String id, ScenarioSource source, Encounter enc, long seed, SceneTransform tf, Stage stage, FxSink sink, FxMap map,
                          CoreCaps caps, SessionConfig cfg, PlayerPort port, Consumer<String> log, AiBundle aiBundle, SessionAi.Ledger ledger, LiveRules rules) {
        this.id = id;
        this.source = source;
        this.enc = enc;
        this.seed = seed;
        this.tf = tf;
        this.stage = stage;
        this.caps = caps;
        this.cfg = cfg;
        this.port = port;
        this.log = log;
        this.sim = new Simulation(enc, SimOptions.defaults().withSeed(seed));
        this.live = rules == null ? null : new LiveCombat(rules, (LivePlayerPort) port, sim, tf, seed, log);
        this.recorder = cfg.record() ? new ReplayRecorder(sim, 100) : null;
        this.inputRecorder = new InputRecorder(sim);
        this.trail = new Rerun.Trail(sim);
        this.fx = new FxRouter(sink, map, cfg.fxMaxActive(), cfg.fxMaxPerTick(), "studio_combat:" + id, msg -> log.accept("[" + id + "] " + msg));
        this.presenter = new Presenter(tf, stage, fx, cfg, new Presenter.Controllers() {
            @Override public String controllerName(String actorId) {
                Participant p = controllerOf(actorId);
                return p == null ? null : p.name;
            }

            @Override public boolean hideBody(String actorId) {
                Participant p = controllerOf(actorId);
                return p != null && p.poseMode && (live != null || p.poseHold == null);
            }
        });
        sim.addListener(presenter);
        this.ai = aiBundle == null ? null : new SessionAi(aiBundle, sim, ledger, a -> controllerOf(a) != null);
    }

    public static CombatSession open(String id, ScenarioSource source, Long seed, String world, double ox, double oy, double oz, Stage stage,
                                     FxSink sink, FxMap map, CoreCaps caps, SessionConfig cfg, PlayerPort port, Consumer<String> log) {
        return open(id, source, seed, world, ox, oy, oz, stage, sink, map, caps, cfg, port, log, null, SessionAi.Ledger.NONE);
    }

    public static CombatSession open(String id, ScenarioSource source, Long seed, String world, double ox, double oy, double oz, Stage stage,
                                     FxSink sink, FxMap map, CoreCaps caps, SessionConfig cfg, PlayerPort port, Consumer<String> log,
                                     AiBundle ai, SessionAi.Ledger ledger) {
        if (ai != null && !source.json().equals(ai.encounterText()))
            throw new IllegalArgumentException("场景 " + source.name() + " 与 AI 配置 " + ai.name() + " 引用的 encounter（" + ai.encounterPath()
                    + "）不是同一份文本，拒绝开局");
        Encounter enc = EncounterLoader.load(source.json());
        long s = seed != null ? seed : ai != null ? ai.cfg().seed : enc.seed();
        SceneTransform tf = new SceneTransform(world, ox, oy, oz, enc.arena().center());
        return new CombatSession(id, source, enc, s, tf, stage, sink, map, caps, cfg, port, log, ai, ledger == null ? SessionAi.Ledger.NONE : ledger, null);
    }

    public static CombatSession openLive(String id, ProjectRegistry.Project project, Long seed, String world, double x, double y,
                                         double z, Stage stage, FxSink sink, CoreCaps caps, SessionConfig cfg, LivePlayerPort port, Consumer<String> log) {
        Encounter enc = EncounterLoader.load(project.source().json());
        return new CombatSession(id, project.source(), enc, seed == null ? enc.seed() : seed, new SceneTransform(world, x, y, z, enc.arena().center()),
                stage, sink, project.fx(), caps, cfg, port, log, null, SessionAi.Ledger.NONE, project.rules());
    }

    public boolean live() { return live != null; }

    public boolean attack(UUID player, String target, double base, double cooldown) {
        Participant p = participants.get(player);
        if (state != State.RUNNING || live == null || p == null || !live.attack(player, p.actor, p.alias, target, base, cooldown)) return false;
        externalInputs++;
        return true;
    }

    public void onClosed(Runnable r) { this.onClosed = r; }


    public void tick() {
        switch (state) {
            case RUNNING -> runTick();
            case FINISHED, STOPPED -> {
                if (--lingerLeft <= 0) cleanup(state == State.FINISHED ? "linger_end" : "stop_linger_end");
            }
            case CLOSED -> {}
        }
    }

    private void runTick() {
        int t = sim.tick();
        try {
            feedPlayers(t);
            long a = System.nanoTime();
            stepFailed = true;
            sim.step();
            stepFailed = false;
            long b = System.nanoTime();
            presenter.render(sim, t);
            long c = System.nanoTime();
            stats.record(b - a, c - b, stage.entitiesCreatedThisTick(), stage.particlesThisTick());
            if (live != null) live.apply(presenter.lastEvents(), participants::containsKey);
            relay();
            if (cfg.actionBarEvery() > 0 && t % cfg.actionBarEvery() == 0) actionBars();
        } catch (RuntimeException ex) {
            error = ex.toString();
            log.accept("[" + id + "] tick " + t + " 出错，回收本局：" + ex);
            endRun(State.STOPPED, "error");
            cleanup("error");
            return;
        }
        if (sim.finished()) {
            Outcome o = sim.outcome();
            endRun(State.FINISHED, "finished");
            String msg = "§6[战斗 " + id + "] 结束：" + (o.winner() == null ? "无胜者" : o.winner() + " 获胜") + "（" + o.reason() + "，"
                    + o.durationTicks() + " tick，digest " + o.digest() + "）";
            for (Participant p : participants.values()) port.message(p.id, msg);
            log.accept(msg.replaceAll("§.", ""));
            lingerLeft = cfg.lingerTicks();
            if (lingerLeft <= 0) cleanup("finished");
        }
    }

    private void endRun(State s, String why) {
        for (Participant p : participants.values()) if (p.actor != null) history(p, "end", why);
        if (ai != null) {
            try {
                ai.finish(sim);
            } catch (RuntimeException ex) {
                log.accept("[" + id + "] AI 关账失败（统计取当时值，不导出决策账本）：" + ex);
            }
        }
        ended = new Ended(sim.tick(), sim.digest(), sim.outcome(), actorRows(), recorder == null ? null : recorder.toJson(), inputRecorder.toJson(),
                inputRecorder.skipped(), trail.digests());
        endedPlates = selfHiddenPlates();
        state = s;
        result = why;
        presenter.freeze();
        if (live != null) live.close();
        for (Participant p : participants.values()) p.actor = null;
        closeCore();
    }

    private void closeCore() {
        if (coreClosed || !caps.close()) return;
        coreClosed = true;
        try {
            caps.close(sim);
        } catch (RuntimeException ex) {
            coreCloseError = ex.toString();
            log.accept("[" + id + "] Simulation.close() 失败：" + ex);
        }
    }


    public String stop(boolean force) {
        if (state == State.CLOSED) return "本局已回收（" + closeReason + "）";
        if (state == State.RUNNING) {
            endRun(State.STOPPED, force ? "forced" : "stopped");
            lingerLeft = force ? 0 : cfg.stopLingerTicks();
            for (Participant p : participants.values()) port.message(p.id, "§e[战斗 " + id + "] 已被管理员" + (force ? "强制" : "") + "停止");
        }
        if (force || lingerLeft <= 0) {
            cleanup(force ? "forced" : "stopped");
            return "已" + (force ? "强制" : "") + "停止并回收，停在 tick " + ticksProcessed();
        }
        return "已停止于 tick " + ticksProcessed() + "，最终帧保留 " + lingerLeft + " tick 后回收（stop " + id + " force 可立即回收）";
    }

    public void cleanup(String reason) {
        if (state == State.CLOSED) return;
        if (state == State.RUNNING) {
            endRun(State.STOPPED, "aborted:" + reason);
        }
        state = State.CLOSED;
        closeReason = reason;
        closeCore();
        try {
            fxStoppedOnCleanup = fx.stopAll();
        } catch (RuntimeException ex) {
            log.accept("[" + id + "] 停止特效出错：" + ex);
        }
        try {
            presenter.dispose();
        } catch (RuntimeException ex) {
            log.accept("[" + id + "] 移除实体出错：" + ex);
        }
        residualEntities = stage.liveEntities();
        for (Participant p : participants.values()) port.message(p.id, "§7[战斗 " + id + "] 场景已回收（" + reason + "）");
        participants.clear();
        try {
            onClosed.run();
        } catch (RuntimeException ex) {
            log.accept("[" + id + "] onClosed 出错：" + ex);
        }
    }


    private Participant controllerOf(String actorId) {
        for (Participant p : participants.values()) if (actorId.equals(p.actor)) return p;
        return null;
    }

    public boolean hasParticipant(UUID u) { return participants.containsKey(u); }

    public String join(UUID u) { return join(u, null); }

    public String join(UUID u, String requested) {
        if (state != State.RUNNING) return "§c本局不在进行中";
        if (participants.containsKey(u)) return "§7你已在本局中";
        if (live != null && !live.rules.slots().isEmpty() && requested == null) {
            requested = takeable().stream().findFirst().orElse(null);
            if (requested == null) return "§c没有可用的玩家槽位";
        }
        Participant p = new Participant(u, port.name(u), aliases.computeIfAbsent(u, k -> "player#" + (aliases.size() + 1)));
        participants.put(u, p);
        history(p, "join", null);
        if (requested != null) {
            String message = take(u, requested, false);
            if (p.actor == null) {
                leave(u, "绑定失败");
                return message;
            }
            return "§a已加入战斗 " + id + "。" + message;
        }
        return "§a已加入战斗 " + id + "。/scb take <角色> 接管一名角色，/scb skills 查看技能，/scb leave 退出。可接管："
                + String.join(", ", takeable());
    }

    public List<String> takeable() {
        List<String> l = new ArrayList<>();
        if (state != State.RUNNING) return l;
        for (ActorView v : sim.actors())
            if ((live == null || live.rules.slots().isEmpty() || live.rules.slots().containsKey(v.id()))
                    && v.owner() == null && v.alive() && controllerOf(v.id()) == null) l.add(v.id());
        return l;
    }

    public void disconnect(UUID player) {
        if (live != null && hasParticipant(player)) live.disconnect(player);
        leave(player, "离线");
    }

    public String leave(UUID u, String reason) {
        Participant p = participants.get(u);
        if (p == null) return "§7你不在本局中";
        String returned = p.actor;
        if (returned != null) dropControl(p, reason);
        history(p, "leave", reason);
        participants.remove(u);
        return "§7已退出战斗 " + id + "（" + reason + "）" + (returned != null ? "，" + returned + " 已交还 AI" : "");
    }

    public String take(UUID u, String actorId, boolean skillsOnly) {
        Participant p = participants.get(u);
        if (p == null) return "§c先 /scb join " + id;
        if (state != State.RUNNING) return "§c本局不在进行中";
        if (live != null) {
            if (skillsOnly) return "§c真实战斗必须同步玩家位置";
            if (!live.rules.slots().isEmpty() && !live.rules.slots().containsKey(actorId)) return "§c不是玩家槽位 " + actorId;
            if (actorId.equals(p.actor)) return "§7你已接管 " + actorId;
        }
        ActorView v = sim.actor(actorId);
        if (v == null || v.removedTick() >= 0) return "§c没有角色 " + actorId + "，可接管：" + String.join(", ", takeable());
        if (v.owner() != null) return "§c召唤物不能接管";
        if (!v.alive()) return "§c" + actorId + " 已倒下";
        Participant other = controllerOf(actorId);
        if (other != null && other != p) return "§c" + actorId + " 已被 " + other.name + " 接管";
        if (!skillsOnly && !caps.pose())
            return "§c当前核心没有 Simulation.submitPose，无法用玩家位置驱动角色，接管已拒绝（AI 继续战斗）。"
                    + "可用 /scb take " + actorId + " skills 仅接管技能选择（位置仍由 AI 控制）。";
        PlayerPort.Pose pose = port.pose(u);
        if (pose == null || !pose.world().equals(tf.world()) || !enc.arena().contains(tf.toScene(pose.x(), pose.y(), pose.z()), -cfg.leaveDistance()))
            return String.format("§c请先走进场地再接管（世界 %s，原点 %.1f %.1f %.1f）", tf.world(), tf.ox(), tf.oy(), tf.oz());
        if (live != null && (pose.dead() || !enc.arena().contains(tf.toScene(pose.x(), pose.y(), pose.z()), 0)))
            return "§c请存活并站在战斗场地内";
        String switched = "";
        if (p.actor != null && !p.actor.equals(actorId)) switched = dropControl(p, "换接管角色") + "\n";
        if (live != null) {
            try {
                live.bind(v, u);
            } catch (RuntimeException ex) {
                live.release(actorId);
                return "§c绑定失败 " + ex.getMessage();
            }
        }
        String mode = live != null ? "scripted" : skillsOnly ? "mixed" : cfg.takeoverControl();
        p.prevControl = p.actor == null ? v.control() : p.prevControl;
        submitControl(actorId, mode, p.alias + " take");
        p.actor = actorId;
        p.poseMode = !skillsOnly;
        p.sinceTick = sim.tick();
        p.deathNotified = false;
        p.poseHold = null;
        p.resync = false;
        p.lastPoseNotice = null;
        p.inherited = v.castAbility() != null && !"recovery".equals(v.castStage()) ? v.castAbility() : null;
        history(p, "take", skillsOnly ? "skills-only/mixed" : "pose/" + mode);
        return switched + "§a已接管 " + actorId + "（" + (skillsOnly ? "仅技能，位置由 AI 控制" : "位置跟随你，控制模式 " + mode)
                + "）。/scb skills 选技能，/scb cast <技能>，/scb release 松手，/scb cancel 中止，/scb untake 交还 AI" + inheritedAction(v);
    }

    private String inheritedAction(ActorView v) {
        String ab = v.castAbility();
        if (ab == null) return "";
        int t = sim.tick(), end = v.castStageEndTick();
        Encounter.AbilityDef d = enc.abilities().get(ab);
        Encounter.Charge ch = d == null ? null : d.charge();
        StringBuilder b = new StringBuilder("\n§e注意：").append(v.id()).append(" 正在执行 AI 发起的 ").append(ab).append("，当前 tick ").append(t).append("，");
        switch (String.valueOf(v.castStage())) {
            case "windup" -> {
                b.append("前摇到 tick ").append(end);
                if (ch != null) b.append("，随后蓄力：tick ").append(end + ch.minTicks()).append(" 起可 /scb release，tick ").append(end + ch.maxTicks()).append(" 自动释放");
                else b.append(" 时自动释放");
                b.append("；释放前可 /scb cancel 中止");
            }
            case "charge" -> {
                int min = ch == null ? 0 : end - ch.maxTicks() + ch.minTicks();
                b.append("正在蓄力：").append(t >= min ? "现在即可 /scb release" : "tick " + min + " 起可 /scb release")
                        .append("，tick ").append(end).append(" 自动释放；释放前可 /scb cancel 中止");
            }
            default -> b.append("处于收招（").append(v.castStage()).append("），到 tick ").append(end).append(" 结束，不能中止");
        }
        b.append("。接管不会中止这次施法，也不重置冷却");
        int ready = v.cooldownReadyTick(ab);
        if (ready > t) b.append("（").append(ab).append(" 冷却到 tick ").append(ready).append("）");
        if (v.gcdReadyTick() > t) b.append("，公共冷却到 tick ").append(v.gcdReadyTick());
        return b.append("。").toString();
    }

    public String untake(UUID u, String reason) {
        Participant p = participants.get(u);
        if (p == null || p.actor == null) return "§7你没有接管角色";
        return dropControl(p, reason);
    }

    public void untakeAndNotify(UUID u, String reason) {
        Participant p = participants.get(u);
        if (p == null || p.actor == null) return;
        port.message(u, dropControl(p, reason));
    }

    private String dropControl(Participant p, String reason) {
        String actor = p.actor;
        if (state == State.RUNNING) submitControl(actor, p.prevControl == null ? "auto" : p.prevControl, p.alias + " untake");
        if (live != null) live.release(actor);
        history(p, "untake", reason);
        p.actor = null;
        p.inherited = null;
        return "§7" + actor + " 已交还 AI（" + reason + "）";
    }

    private void submitControl(String actorId, String mode, String note) {
        sim.submit(new Input(sim.tick(), actorId, null, new Input.Director("control", actorId, null, null, null, null, mode, null), note));
        externalInputs++;
    }

    private void history(Participant p, String op, String detail) {
        Map<String, Object> h = new LinkedHashMap<>();
        h.put("tick", ticksProcessed());
        h.put("player", p.alias);
        h.put("op", op);
        if (p.actor != null) h.put("actor", p.actor);
        if (detail != null) h.put("detail", detail);
        controlHistory.add(h);
    }

    private void feedPlayers(int t) {
        for (Participant p : new ArrayList<>(participants.values())) {
            PlayerPort.Pose pose = port.pose(p.id);
            if (pose == null) { disconnect(p.id); continue; }
            if (p.actor == null) continue;
            if (!pose.world().equals(tf.world())) { untakeAndNotify(p.id, "离开了战斗世界"); continue; }
            if (pose.dead()) { untakeAndNotify(p.id, "玩家死亡"); continue; }
            Vec3 scene = tf.toScene(pose.x(), pose.y(), pose.z());
            if (!enc.arena().contains(scene, -cfg.leaveDistance())) { untakeAndNotify(p.id, "离开场地超过 " + cfg.leaveDistance() + " 格"); continue; }
            if (!p.poseMode) continue;
            ActorView v = sim.actor(p.actor);
            if (v == null || !v.alive() || "auto".equals(v.control())) continue;
            String hold = !enc.arena().contains(scene, 0) ? "outside_arena"
                    : v.transitioning() ? "transitioning" : v.hasFlag("stun") ? "stunned" : v.hasFlag("root") ? "rooted"
                    : p.resync && v.pos().distXZ(scene) > RESYNC_DISTANCE ? "desync" : null;
            if (hold != null) {
                if (!hold.equals("outside_arena")) p.resync = true;
                notePoseHold(p, hold, v);
                continue;
            }
            p.resync = false;
            p.poseHold = null;
            p.lastPoseNotice = null;
            try {
                caps.submitPose(sim, t, p.actor, scene, pose.yaw());
                poseSubmits++;
            } catch (RuntimeException ex) {
                untakeAndNotify(p.id, "核心拒绝位姿：" + ex.getMessage());
            }
        }
    }

    static final double RESYNC_DISTANCE = 0.9;

    private void notePoseHold(Participant p, String code, ActorView v) {
        p.poseHold = code;
        if (code.equals(p.lastPoseNotice)) return;
        p.lastPoseNotice = code;
        double[] w = tf.toWorld(v.pos());
        String why = switch (code) {
            case "outside_arena" -> "你在场地外，角色停在边缘";
            case "stunned", "rooted", "transitioning", "forced_motion" -> "角色正被模拟控制（" + code + "）";
            default -> "角色被模拟移动过（" + code + "）";
        };
        port.message(p.id, String.format("§e%s：位置跟随暂停，请走到角色所在处 (%.1f, %.1f) 1 格内继续", why, w[0], w[2]));
    }

    private void relay() {
        if (participants.isEmpty()) return;
        for (CombatEvent e : presenter.lastEvents()) {
            if (e.type().equals("phase")) {
                for (Participant p : participants.values()) port.message(p.id, "§d" + e.actor() + " 进入阶段「" + e.data().get("name") + "」");
                continue;
            }
            Participant p = e.actor() == null ? null : controllerOf(e.actor());
            if (p == null) continue;
            switch (e.type()) {
                case "reject" -> {
                    if ("pose".equals(e.data().get("source"))) {
                        p.resync = true;
                        ActorView v = sim.actor(e.actor());
                        if (v != null) notePoseHold(p, String.valueOf(e.data().get("code")), v);
                    } else if ("input".equals(e.data().get("source")))
                        port.message(p.id, "§c被拒绝 [" + e.data().get("code") + "] " + e.data().get("reason")
                                + (e.data().get("hint") != null ? " §7(" + e.data().get("hint") + ")" : ""));
                }
                case "interrupt" -> {
                    port.message(p.id, "§e施法 " + e.ability() + " 被打断：" + e.data().get("reason"));
                    if (e.ability() != null && e.ability().equals(p.inherited)) p.inherited = null;
                }
                case "release" -> {
                    if (e.ability() == null || !e.ability().equals(p.inherited)) break;
                    p.inherited = null;
                    ActorView v = sim.actor(e.actor());
                    int ready = v == null ? -1 : v.cooldownReadyTick(e.ability());
                    port.message(p.id, "§7接管前 AI 发起的 " + e.ability() + " 已在 tick " + e.tick() + " 释放"
                            + (ready > e.tick() ? "，冷却到 tick " + ready : ""));
                }
                case "death" -> {
                    if (!p.deathNotified) port.message(p.id, "§c" + e.actor() + " 倒下了（/scb untake 或换一名角色）");
                    p.deathNotified = true;
                    if (live != null) dropControl(p, "阵亡");
                }
                default -> {}
            }
        }
    }

    private void actionBars() {
        for (Participant p : participants.values()) {
            if (p.actor == null) continue;
            ActorView v = sim.actor(p.actor);
            if (v == null) continue;
            StringBuilder b = new StringBuilder("§b").append(v.id()).append(p.poseMode ? "" : " §7[仅技能]").append(" §f")
                    .append(Math.round(v.hp())).append("/").append(Math.round(v.maxHp()));
            if (v.shield() > 0) b.append(" §b盾").append(Math.round(v.shield()));
            for (Map.Entry<String, Double> r : v.resources().entrySet()) b.append(" §9").append(r.getKey()).append(' ').append(Math.round(r.getValue()));
            if (v.castAbility() != null) {
                b.append(" §6").append(v.castStage()).append(' ').append(v.castAbility());
                Double pr = sim.actionProgress(v);
                if (pr != null) b.append(' ').append(Math.round(pr * 100)).append('%');
            }
            if (!v.alive()) b.append(" §c倒下");
            if (p.poseHold != null) b.append(" §e[位置暂停 ").append(p.poseHold).append("]");
            port.actionBar(p.id, b.toString());
        }
    }


    public List<SkillRow> skills(UUID u) {
        Participant p = participants.get(u);
        if (p == null || p.actor == null) return List.of();
        ActorView v = sim.actor(p.actor);
        List<SkillRow> rows = new ArrayList<>();
        int t = sim.tick(), k = 1;
        for (String ab : v.abilities()) {
            Encounter.AbilityDef d = enc.abilities().get(ab);
            StringBuilder cost = new StringBuilder();
            for (Map.Entry<String, Double> c : d.cost().entrySet()) cost.append(cost.isEmpty() ? "" : ",").append(Math.round(c.getValue())).append(c.getKey());
            String blocker = null;
            if (!v.alive()) blocker = "dead";
            else if (v.castAbility() != null) blocker = "busy";
            else if (t < v.cooldownReadyTick(ab)) blocker = "cooldown";
            else if (d.triggersGcd() && t < v.gcdReadyTick()) blocker = "gcd";
            else for (Map.Entry<String, Double> c : d.cost().entrySet()) if (v.resource(c.getKey()) + 1e-9 < c.getValue()) blocker = "resource";
            rows.add(new SkillRow(k++, ab, d.name() == null ? ab : d.name(), d.target(), Math.max(0, v.cooldownReadyTick(ab) - t),
                    d.triggersGcd() ? Math.max(0, v.gcdReadyTick() - t) : 0, cost.toString(), d.range(), d.charge() != null, blocker));
        }
        return rows;
    }

    public String cast(UUID u, String ability, String target) {
        Participant p = participants.get(u);
        if (p == null || p.actor == null) return "§c先 /scb join 并 /scb take 一名角色";
        if (live != null && !live.canAct(u)) return "§c当前状态不能施法";
        if (state != State.RUNNING) return "§c本局不在进行中";
        ActorView me = sim.actor(p.actor);
        String abId = ability;
        if (ability.matches("\\d+")) {
            int i = Integer.parseInt(ability) - 1;
            if (i < 0 || i >= me.abilities().size()) return "§c序号超出范围 1.." + me.abilities().size();
            abId = me.abilities().get(i);
        }
        Encounter.AbilityDef ab = enc.abilities().get(abId);
        if (ab == null) return "§c没有技能 " + ability + "，当前可用：" + me.abilities();
        PlayerPort.Pose pose = port.pose(u);
        String reason = p.alias;
        Decision.Cast d = switch (ab.target()) {
            case "enemy", "ally" -> {
                String tid = target == null ? null : target.equals("@self") ? me.id() : target;
                if (tid == null) tid = lookTarget(me, pose, ab.target().equals("enemy"));
                yield new Decision.Cast(abId, tid, null, reason);
            }
            case "point" -> new Decision.Cast(abId, null, "@here".equals(target) ? me.pos() : lookPoint(me, pose), reason);
            case "self" -> new Decision.Cast(abId, me.id(), null, reason);
            default -> new Decision.Cast(abId, null, null, reason);
        };
        return submitChecked(me, d, "施放 " + abId + (d.target() != null ? " → " + d.target() : d.point() != null ? " → 点" + fmt(d.point()) : ""));
    }

    public String release(UUID u) { return simple(u, new Decision.Release("player release"), "松手释放"); }

    public String cancelCast(UUID u) { return simple(u, new Decision.Stop("player cancel"), "中止施法"); }

    private String simple(UUID u, Decision d, String what) {
        Participant p = participants.get(u);
        if (p == null || p.actor == null) return "§c先 /scb take 一名角色";
        if (live != null && !live.canAct(u)) return "§c当前状态不能施法";
        if (state != State.RUNNING) return "§c本局不在进行中";
        return submitChecked(sim.actor(p.actor), d, what);
    }

    private String submitChecked(ActorView me, Decision d, String what) {
        WorldView.Rejection r = sim.check(me.id(), d);
        boolean preemptable = r != null && r.code().equals("busy") && "mixed".equals(me.control())
                && (d instanceof Decision.Cast || d instanceof Decision.Move);
        if (r != null && !preemptable) return "§c不能" + what + "：[" + r.code() + "] " + r.message() + (r.hint() != null ? " §7(" + r.hint() + ")" : "");
        sim.submit(Input.actor(sim.tick(), me.id(), d));
        externalInputs++;
        return "§a已提交：" + what + "（tick " + sim.tick() + "）";
    }

    private String lookTarget(ActorView me, PlayerPort.Pose pose, boolean enemy) {
        String best = null;
        double bestAng = Math.toRadians(25);
        if (pose != null) {
            for (ActorView v : sim.actors()) {
                if (!v.alive() || !v.targetable() || v.id().equals(me.id()) || v.team().equals(me.team()) == enemy) continue;
                double[] w = tf.toWorld(v.pos());
                double dx = w[0] - pose.x(), dy = w[1] + 1.0 - pose.eyeY(), dz = w[2] - pose.z();
                double len = Math.sqrt(dx * dx + dy * dy + dz * dz);
                if (len < 1e-6) continue;
                double ang = Math.acos(Math.max(-1, Math.min(1, (dx * pose.lookX() + dy * pose.lookY() + dz * pose.lookZ()) / len)));
                if (ang < bestAng) { bestAng = ang; best = v.id(); }
            }
        }
        if (best != null) return best;
        if (!enemy) return me.id();
        double bestD = Double.MAX_VALUE;
        for (ActorView v : sim.actors()) {
            if (!v.alive() || !v.targetable() || v.team().equals(me.team())) continue;
            double dd = v.pos().distXZ(me.pos());
            if (dd < bestD) { bestD = dd; best = v.id(); }
        }
        return best;
    }

    private Vec3 lookPoint(ActorView me, PlayerPort.Pose pose) {
        if (pose != null && pose.lookY() < -1e-3) {
            double k = (tf.oy() - pose.eyeY()) / pose.lookY();
            if (k > 0 && k <= 48) return tf.toScene(pose.x() + pose.lookX() * k, tf.oy(), pose.z() + pose.lookZ() * k);
        }
        return me.pos().add(Vec3.forward(me.yaw()).mul(6));
    }

    private static String fmt(Vec3 p) { return String.format("(%.1f, %.1f)", p.x(), p.z()); }


    public String id() { return id; }
    public int ticksProcessed() { return ended != null ? ended.tick : sim.tick(); }
    public String digest() { return ended != null ? ended.digest : sim.digest(); }
    public Outcome outcome() { return ended != null ? ended.outcome : sim.outcome(); }
    public State state() { return state; }
    public String result() { return result; }
    public Simulation simulation() { return sim; }
    public Encounter encounter() { return enc; }
    public long seed() { return seed; }
    public SceneTransform transform() { return tf; }
    public ScenarioSource source() { return source; }
    public CoreCaps caps() { return caps; }
    public FxRouter fx() { return fx; }
    public Stage stage() { return stage; }
    public SessionStats stats() { return stats; }
    public boolean pureAuto() { return externalInputs == 0; }
    public int residualEntities() { return residualEntities; }
    public boolean coreClosed() { return coreClosed; }
    public List<UUID> participantIds() { return List.copyOf(participants.keySet()); }

    public Map<String, UUID> selfHiddenPlates() {
        if (state == State.CLOSED || participants.isEmpty()) return Map.of();
        Map<String, UUID> m = new LinkedHashMap<>();
        if (state == State.RUNNING) {
            for (Participant p : participants.values()) if (p.actor != null && p.poseMode) m.put(p.actor, p.id);
        } else {
            endedPlates.forEach((a, u) -> { if (participants.containsKey(u)) m.put(a, u); });
        }
        return m;
    }

    public String controlledBy(UUID u) {
        Participant p = participants.get(u);
        return p == null ? null : p.actor;
    }

    public Map<String, Object> status() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("session", id);
        m.put("state", state.name().toLowerCase());
        m.put("result", result);
        if (closeReason != null) m.put("closeReason", closeReason);
        m.put("mode", live == null ? "sandbox" : "live");
        if (live != null) m.put("skippedHealthEvents", live.skipped());
        m.put("scenario", source.name());
        m.put("encounter", enc.id());
        m.put("seed", seed);
        m.put("world", tf.world());
        m.put("origin", List.of(tf.ox(), tf.oy(), tf.oz()));
        m.put("tick", ticksProcessed());
        m.put("maxTicks", enc.maxTicks());
        m.put("digest", digest());
        Outcome o = outcome();
        if (o != null) {
            Map<String, Object> s = new LinkedHashMap<>();
            s.put("winner", o.winner());
            s.put("reason", o.reason());
            s.put("durationTicks", o.durationTicks());
            s.put("digest", o.digest());
            m.put("outcome", s);
        }
        m.put("pureAuto", pureAuto());
        m.put("externalInputs", externalInputs);
        m.put("poseSubmits", poseSubmits);
        m.put("recordedInputs", recordedInputs().size());
        m.put("rerunMode", rerunMode());
        m.put("actors", ended != null ? ended.actorRows : actorRows());
        List<Object> ps = new ArrayList<>();
        for (Participant p : participants.values()) ps.add(p.name + (p.actor != null ? "→" + p.actor : ""));
        m.put("participants", ps);
        if (ai != null) m.put("ai", ai.status(sim));
        m.put("core", caps.describe() + (coreClosed ? ", close() called" : ""));
        if (coreCloseError != null) m.put("coreCloseError", coreCloseError);
        if (error != null) m.put("error", error);
        return m;
    }

    private List<Object> actorRows() {
        List<Object> actors = new ArrayList<>();
        for (ActorView v : sim.actors()) {
            Map<String, Object> a = new LinkedHashMap<>();
            a.put("id", v.id());
            a.put("hp", Math.round(v.hp()));
            a.put("action", v.action());
            a.put("control", v.control());
            Participant p = controllerOf(v.id());
            if (p != null) a.put("player", p.name + (p.poseMode ? "" : " (skills-only)"));
            actors.add(a);
        }
        return actors;
    }

    public Map<String, Object> perf() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("perf", stats.toJson());
        Map<String, Object> e = new LinkedHashMap<>();
        e.put("live", stage.liveEntities());
        e.put("liveInteractions", stage.liveInteractions());
        e.put("liveDisplays", stage.liveEntities() - stage.liveInteractions());
        e.put("activeBossBars", stage.activeBossBars());
        e.put("chunkTicketsHeld", stage.chunkTickets());
        e.put("createdTotal", stage.entitiesCreated());
        e.put("residualAfterCleanup", residualEntities);
        e.put("fxActive", fx.active());
        e.put("fxStoppedOnCleanup", fxStoppedOnCleanup);
        m.put("entities", e);
        m.put("presenter", presenter.stats());
        m.put("fx", fx.stats());
        return m;
    }

    public String rerunMode() { return irreproducibleReason() != null ? "irreproducible" : pureAuto() ? "auto" : "external"; }

    private String irreproducibleReason() {
        if (stepFailed) return "tick " + ticksProcessed() + " 的 step 中途抛出异常（" + error + "），该 tick 只处理了一半";
        int skipped = ended != null ? ended.inputsSkipped : inputRecorder.skipped();
        if (skipped > 0) return skipped + " 条外部输入/位姿无法用场景格式表达（核心当时已拒绝），录制不完整";
        return null;
    }

    public SessionAi ai() { return ai; }

    public long serial() { return serial; }

    public SessionExport snapshot() {
        boolean done = state != State.RUNNING;
        Map<String, Object> replay = done ? ended.replay : recorder == null ? null : detach(recorder.toJson());
        List<Object> in = done ? ended.inputs : inputRecorder.toJson();
        List<String> tr = done ? ended.trail : trail.digests();
        return new SessionExport(id, source, enc.id(), seed, tf, result, closeReason, ticksProcessed(), digest(), outcome(), done, externalInputs,
                poseSubmits, done ? ended.inputsSkipped : inputRecorder.skipped(), controlHistory, in, tr, new ArrayList<>(aliases.values()),
                recorder != null, replay, caps.describe(), coreClosed, perf(), createdAtMillis, irreproducibleReason(), ai, verifyMemo);
    }

    private static Map<String, Object> detach(Map<String, Object> m) {
        Map<String, Object> out = new LinkedHashMap<>();
        m.forEach((k, v) -> out.put(k, v instanceof List<?> l ? new ArrayList<Object>(l) : v));
        return out;
    }

    private static java.nio.file.Path scratch() { return java.nio.file.Path.of(System.getProperty("java.io.tmpdir")); }

    public Map<String, String> exportDocuments() {
        try {
            return snapshot().documents(scratch());
        } catch (java.io.IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    public String offlineCommand() { return snapshot().offlineCommand(); }

    public String cliCommand() { return snapshot().cliCommand(); }

    public Map<String, Object> verify() {
        try {
            return snapshot().verify(scratch());
        } catch (java.io.IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    public List<Object> recordedInputs() { return ended != null ? ended.inputs : inputRecorder.toJson(); }
}
