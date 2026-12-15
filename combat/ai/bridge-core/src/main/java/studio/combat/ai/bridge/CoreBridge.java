package studio.combat.ai.bridge;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.TreeMap;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.DecisionContext;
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
import studio.combat.ai.perception.Perceiver;
import studio.combat.ai.perception.PerceptionConfig;
import studio.combat.ai.perception.WorldFrame;
import studio.combat.ai.team.Blackboard;
import studio.combat.ai.team.TeamCoordinator;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;
import studio.combat.ai.utility.UtilityBrain;
import studio.combat.model.Effect;
import studio.combat.model.Encounter;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatListener;
import studio.combat.sim.DecisionPolicy;
import studio.combat.sim.Simulation;
import studio.combat.sim.TelegraphView;
import studio.combat.sim.WorldView;

/**
 * combat/core 适配器：把 core 的 {@link WorldView}（全知）投影成公开帧，交给 combat-ai 的感知层过滤，
 * 再把 UtilityBrain 的意图翻译成 core 的 {@link studio.combat.sim.Decision}。合法性仍由 core 裁决。
 * <p>
 * 每个 Simulation 一个实例：内部按 tick 记录公开帧（用于反应延迟），每队一块黑板，收集决策追踪。
 * core 的竞技场没有障碍，转换成网格时只把圆形场地以外的格标为墙；坐标在进出时平移到网格原点。
 */
public final class CoreBridge implements CombatListener {
    private final Encounter enc;
    private final GridMap map;
    private final double originX, originZ;
    private final Limits limits;
    private final Registry registry;
    private final Map<Integer, WorldFrame> history = new HashMap<>();
    private final Map<String, Blackboard> boards = new TreeMap<>();
    private final Map<String, TeamCoordinator> coordinators = new TreeMap<>();
    private final Map<String, Agent> agents = new TreeMap<>();
    private final List<DecisionTrace> traces = new ArrayList<>();
    private int coordinatedTick = -1;

    private final class Agent {
        final String id;
        final UtilityBrain brain;
        final AgentProfile profile;
        final Perceiver perceiver;
        IntentResult last = IntentResult.NONE;

        Agent(String id, AgentProfile p) {
            this.id = id;
            this.profile = p;
            this.brain = new UtilityBrain(p, registry);
            this.perceiver = new Perceiver(id, p.perception());
        }
    }

    public CoreBridge(Encounter enc, Limits limits, Registry registry) {
        this.enc = enc;
        this.limits = limits;
        this.registry = registry;
        Encounter.Arena a = enc.arena();
        int w = (int) Math.ceil(a.circle() ? 2 * a.radius() : a.width()) + 2;
        int d = (int) Math.ceil(a.circle() ? 2 * a.radius() : a.depth()) + 2;
        this.originX = a.center().x() - w / 2.0;
        this.originZ = a.center().z() - d / 2.0;
        List<String> rows = new ArrayList<>();
        for (int k = 0; k < d; k++) {
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < w; i++) {
                studio.combat.model.Vec3 c = new studio.combat.model.Vec3(originX + i + 0.5, a.center().y(), originZ + k + 0.5);
                sb.append(a.contains(c, 0.5) ? '.' : '#');
            }
            rows.add(sb.toString());
        }
        this.map = new GridMap(rows, a.center().y());
    }

    public GridMap map() { return map; }

    public List<DecisionTrace> traces() { return List.copyOf(traces); }

    public CoreBridge team(String team, TeamCoordinator c) {
        coordinators.put(team, c);
        return this;
    }

    /** 给 actorId 装上 combat-ai 策略并返回它（同时把本桥注册为监听器以记录逐 tick 公开帧）。 */
    public DecisionPolicy attach(Simulation sim, String actorId, AgentProfile profile) {
        if (sim.allActors().stream().noneMatch(x -> x.id().equals(actorId)))
            throw new IllegalArgumentException("遭遇中没有角色 " + actorId);
        if (agents.isEmpty()) sim.addListener(this);
        agents.put(actorId, new Agent(actorId, profile));
        DecisionPolicy p = ctx -> decide(ctx);
        sim.setPolicy(actorId, p);
        return p;
    }

    // -------------------------------------------------------------- frames

    @Override
    public void onTickEnd(int tick, WorldView world) {
        // tick 结束后的状态就是下一 tick 开始时大家能看到的样子
        history.put(tick + 1, frame(tick + 1, world));
        history.remove(tick + 1 - PerceptionConfig.MAX_REACTION_DELAY - 2);
    }

    private Vec3 toLocal(studio.combat.model.Vec3 p) { return new Vec3(p.x() - originX, p.y(), p.z() - originZ); }

    private studio.combat.model.Vec3 toWorld(Vec3 p) { return new studio.combat.model.Vec3(p.x() + originX, p.y(), p.z() + originZ); }

    private PerceivedActor publicView(ActorView a, int tick) {
        boolean casting = a.castAbility() != null;
        return new PerceivedActor(a.id(), a.team(), a.role() == null ? "" : a.role(), a.name(), toLocal(a.pos()), a.yaw(),
                a.hp(), a.maxHp(), casting ? "cast:" + a.castAbility() : a.action(), casting ? a.castTarget() : null,
                a.alive(), true, tick, "sight");
    }

    private WorldFrame frame(int tick, WorldView w) {
        List<PerceivedActor> as = new ArrayList<>();
        for (ActorView a : w.actors()) if (a.removedTick() < 0) as.add(publicView(a, tick));
        List<PerceivedHazard> hs = new ArrayList<>();
        for (TelegraphView t : w.telegraphs()) {
            if ("allies".equals(t.affects())) continue;
            String owner = "all".equals(t.affects()) ? "" : t.caster();
            hs.add(new PerceivedHazard("t" + t.id(), owner, t.ability(), t.shape(), toLocal(t.center()), t.radius(),
                    t.innerRadius(), t.startTick(), t.resolveTick(), t.startTick(), 0, t.yaw(), t.angleDeg(), t.width(),
                    t.length()));
        }
        return new WorldFrame(tick, as, hs);
    }

    /** 宿主没有逐 tick 记录到的帧（如第 0 tick）用当时世界补；只会取 ≤ 请求 tick 的最近一帧，绝不取更新的。 */
    private WorldFrame frameAt(int tick, WorldView w) {
        WorldFrame f = history.get(tick);
        if (f != null) return f;
        for (int t = tick - 1; t >= tick - PerceptionConfig.MAX_REACTION_DELAY - 2 && t >= 0; t--) {
            WorldFrame g = history.get(t);
            if (g != null) return new WorldFrame(tick, g.actors(), g.hazards());
        }
        WorldFrame now = frame(w.tick(), w);
        if (w.tick() <= tick) history.putIfAbsent(w.tick(), now);
        return new WorldFrame(tick, now.actors(), now.hazards());
    }

    // -------------------------------------------------------------- decide

    private SelfState self(ActorView a, WorldView w, int tick) {
        List<SkillView> sv = new ArrayList<>();
        for (String id : a.abilities()) {
            Encounter.AbilityDef ab = w.encounter().abilities().get(id);
            if (ab == null) continue;
            int cd = Math.max(a.cooldownReadyTick(id), ab.triggersGcd() ? a.gcdReadyTick() : 0) - tick;
            String tt = switch (ab.target()) {
                case "self", "none" -> "self";
                case "point" -> "ground";
                case "ally" -> "ally";
                default -> "enemy";
            };
            List<String> tags = new ArrayList<>(ab.tags() == null ? List.of() : ab.tags());
            String kind = kind(ab.effects(), tags);
            sv.add(new SkillView(id, ab.name() == null ? id : ab.name(), kind, tt, ab.range(), ab.windupTicks(),
                    ab.cooldownTicks(), Math.max(0, cd), 0, 0, false, List.copyOf(tags)));
        }
        Map<String, Double> extras = new TreeMap<>();
        w.threat(a.id()).forEach((k, v) -> extras.put("threat." + k, v));
        if (a.forcedFocus() != null) extras.put("tauntedBy." + a.forcedFocus(), 1.0);
        if (a.shield() > 0) extras.put("shield", a.shield());
        a.resources().forEach((k, v) -> extras.put("resource." + k, v));
        return new SelfState(a.id(), a.team(), a.role() == null ? "" : a.role(), a.name(), toLocal(a.pos()), a.yaw(),
                a.hp(), a.maxHp(), a.alive(), a.moveSpeed(), a.castAbility(), a.castAbility() == null ? 0
                : Math.max(0, a.castStageEndTick() - tick), sv, extras);
    }

    /** 技能类别取第一个「实质」效果（穿透 area/projectile/delay/repeat 包装），所有效果类型记为标签。 */
    private static String kind(List<Effect> effects, List<String> tags) {
        String first = null;
        for (Effect e : effects == null ? List.<Effect>of() : effects) {
            if (!tags.contains(e.type())) tags.add(e.type());
            List<Effect> inner = switch (e) {
                case Effect.Area a -> a.effects();
                case Effect.Projectile p -> p.effects();
                case Effect.Delay d -> d.effects();
                case Effect.Repeat r -> r.effects();
                default -> null;
            };
            String k = inner != null ? kind(inner, tags) : e.type();
            if (first == null && !"threat".equals(k) && !"cue".equals(k) && !"utility".equals(k)) first = k;
        }
        return first == null ? "utility" : first;
    }

    private void coordinate(int tick, WorldView w) {
        if (coordinatedTick == tick) return;
        coordinatedTick = tick;
        for (var e : coordinators.entrySet()) {
            Blackboard b = boards.computeIfAbsent(e.getKey(), k -> new Blackboard());
            b.forgetSightingsOlderThan(tick - 200);
            List<PerceivedActor> members = new ArrayList<>();
            for (ActorView a : w.actors()) if (a.team().equals(e.getKey()) && a.removedTick() < 0) members.add(publicView(a, tick));
            e.getValue().assign(members, b);
        }
    }

    private studio.combat.sim.Decision decide(studio.combat.sim.DecisionContext ctx) {
        int tick = ctx.tick();
        ActorView me = ctx.self();
        WorldView w = ctx.world();
        Agent ag = agents.get(me.id());
        if (me.castAbility() != null) return new studio.combat.sim.Decision.Hold(null, "channeling " + me.castAbility());
        coordinate(tick, w);
        Blackboard board = boards.computeIfAbsent(me.team(), k -> new Blackboard());
        Observation obs = ag.perceiver.observe(tick, 20, t -> frameAt(t, w), self(me, w, tick), board.view(tick), map, ag.last);
        if (ag.profile.perception().shareSightings()) ag.perceiver.lastVisibleEnemies().forEach(board::postSighting);
        SplittableRandom rnd = new SplittableRandom(ctx.rng().nextLong());
        Decision d = ag.brain.decide(obs, new DecisionContext(rnd, limits));
        board.applyClaims(me.id(), tick, d.claims());
        traces.add(d.trace());
        String label = d.trace().chosen() == null ? "idle" : d.trace().chosen().label();
        studio.combat.sim.Decision out = translate(me, d.intent(), label);
        WorldView.Rejection rej = w.check(me.id(), out);
        ag.last = new IntentResult(tick, d.trace().chosen() == null ? null : label, d.intent().describe(),
                rej == null ? "accepted" : "rejected", rej == null ? null : rej.code());
        return out;
    }

    private studio.combat.sim.Decision translate(ActorView me, Intent intent, String label) {
        String why = "ai:" + label;
        return switch (intent) {
            case Intent.Idle i -> new studio.combat.sim.Decision.Hold(i.face(), why + " (" + i.reason() + ")");
            case Intent.MoveTo m -> new studio.combat.sim.Decision.Move(toWorld(m.waypoints().get(0)), m.face(), why);
            case Intent.Cast c -> {
                Encounter.AbilityDef ab = enc.abilities().get(c.skillId());
                String target = c.targetId();
                if (ab != null && "self".equals(ab.target())) target = me.id();
                yield new studio.combat.sim.Decision.Cast(c.skillId(), target, c.point() == null ? null : toWorld(c.point()), why);
            }
        };
    }
}
