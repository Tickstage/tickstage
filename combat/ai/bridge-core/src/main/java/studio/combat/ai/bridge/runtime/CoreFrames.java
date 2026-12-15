package studio.combat.ai.bridge.runtime;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.api.SelfState;
import studio.combat.ai.api.SkillView;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.perception.PerceptionConfig;
import studio.combat.ai.perception.WorldFrame;
import studio.combat.model.Effect;
import studio.combat.model.Encounter;
import studio.combat.sim.ActorView;
import studio.combat.sim.TelegraphView;
import studio.combat.sim.WorldView;

/**
 * core 世界 → combat-ai 公开帧。只投影任何旁观者都能看到的东西（位置、朝向、血量、正在读的技能与目标、已发布的地面预警），
 * 按 tick 存档供感知层按反应延迟回看；永远只交出 ≤ 请求 tick 的帧。
 * 自身状态（冷却、资源、仇恨表、被嘲讽、阶段、自己的召唤物数）只给本人。
 */
final class CoreFrames {
    private final GridMap map;
    private final Projection proj;
    private final Encounter enc;
    private final double originX, originZ;
    private final Map<Integer, WorldFrame> history = new HashMap<>();
    private int fallbacks;

    CoreFrames(Encounter enc, Projection proj) {
        this.enc = enc;
        this.proj = proj;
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

    GridMap map() { return map; }

    /** tick 结束后的状态就是下一 tick 开始时大家能看到的样子。 */
    void record(int tick, WorldView world) {
        history.put(tick + 1, frame(tick + 1, world));
        history.remove(tick + 1 - PerceptionConfig.MAX_REACTION_DELAY - 2);
    }

    Vec3 toLocal(studio.combat.model.Vec3 p) { return new Vec3(p.x() - originX, p.y(), p.z() - originZ); }

    studio.combat.model.Vec3 toWorld(Vec3 p) { return new studio.combat.model.Vec3(p.x() + originX, p.y(), p.z() + originZ); }

    PerceivedActor publicView(ActorView a, int tick) {
        boolean casting = a.castAbility() != null;
        return new PerceivedActor(a.id(), a.team(), a.role() == null ? "" : a.role(), a.name(), toLocal(a.pos()), a.yaw(),
                a.hp(), a.maxHp(), casting ? "cast:" + a.castAbility() : a.action(), casting ? a.castTarget() : null,
                a.alive(), true, tick, "sight", proj.bodyRadius() ? a.radius() : 0, proj.summonOwner() ? a.owner() : null,
                proj.statuses() ? visibleStatuses(a) : null);
    }

    /** 旁观者看得到的状态：遭遇里配了可见特效（fx）的那些。没有特效的状态只有本人知道。 */
    private List<String> visibleStatuses(ActorView a) {
        List<String> out = new ArrayList<>();
        for (String id : a.statuses()) {
            Encounter.StatusDef d = enc.statuses().get(id);
            if (d != null && d.fx() != null && !d.fx().isEmpty() && !out.contains(id)) out.add(id);
        }
        out.sort(null);
        return out;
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

    /** 历史里没有的帧用 ≤ 请求 tick 的最近一帧补，绝不取更新的。 */
    WorldFrame frameAt(int tick, WorldView w) {
        WorldFrame f = history.get(tick);
        if (f != null) return f;
        for (int t = tick - 1; t >= tick - PerceptionConfig.MAX_REACTION_DELAY - 2 && t >= 0; t--) {
            WorldFrame g = history.get(t);
            if (g != null) return new WorldFrame(tick, g.actors(), g.hazards());
        }
        // 不应发生（第 0 帧在构造时就存了，延迟上限也在加载时校验）；万一发生也只给最旧的存档帧，绝不拿当前真值顶替
        fallbacks++;
        int oldest = Integer.MAX_VALUE;
        for (int t : history.keySet()) oldest = Math.min(oldest, t);
        WorldFrame g = history.get(oldest);
        return new WorldFrame(tick, g.actors(), g.hazards());
    }

    int fallbacks() { return fallbacks; }

    SelfState self(ActorView a, WorldView w, int tick, int ownSummons, int phaseEnteredTick) {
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
                    ab.cooldownTicks(), Math.max(0, cd), 0, proj.skillShape() ? effectRadius(ab.effects()) : 0, false, List.copyOf(tags)));
        }
        Map<String, Double> extras = new TreeMap<>();
        w.threat(a.id()).forEach((k, v) -> extras.put("threat." + k, v));
        if (a.forcedFocus() != null) extras.put("tauntedBy." + a.forcedFocus(), 1.0);
        if (a.shield() > 0) extras.put("shield", a.shield());
        a.resources().forEach((k, v) -> extras.put("resource." + k, v));
        extras.put("ownSummons", (double) ownSummons);
        // 自身受控状态（本人当然知道自己被定身/沉默/眩晕）；恒给 0/1，档案可以直接做条件
        for (String flag : List.of("root", "silence", "stun")) extras.put("flag." + flag, a.hasFlag(flag) ? 1.0 : 0.0);
        if (a.phase() != null) extras.put("phase." + a.phase(), 1.0);
        // 本人进入当前阶段的真实 tick（core phase 事件当 tick，含 transition），self.phaseTicks 由它算
        if (a.phase() != null && phaseEnteredTick >= 0) extras.put("phase.enteredTick", (double) phaseEnteredTick);
        if (proj.statuses()) {
            List<String> st = a.statuses();
            for (String s : st) extras.put("status." + s, 1.0);
            extras.put("statuses", (double) new java.util.TreeSet<>(st).size());
        }
        return new SelfState(a.id(), a.team(), a.role() == null ? "" : a.role(), a.name(), toLocal(a.pos()), a.yaw(),
                a.hp(), a.maxHp(), a.alive(), a.moveSpeed(), a.castAbility(), a.castAbility() == null ? 0
                : Math.max(0, a.castStageEndTick() - tick), sv, extras);
    }

    /**
     * 技能真正结算效果的那层 area 的半径（area 里套 area 时取内层，如「选 3 个目标各落一个小圈」取小圈）。
     * 多个时取最大；没有 area 为 0。
     */
    static double effectRadius(List<Effect> effects) {
        double best = 0;
        for (Effect e : effects == null ? List.<Effect>of() : effects) {
            double r = switch (e) {
                case Effect.Area a -> {
                    double inner = effectRadius(a.effects());
                    boolean applies = a.effects().stream().anyMatch(x -> !(x instanceof Effect.Area));
                    yield Math.max(inner, applies ? a.radius() : 0);
                }
                case Effect.Projectile p -> effectRadius(p.effects());
                case Effect.Delay d -> effectRadius(d.effects());
                case Effect.Repeat r2 -> effectRadius(r2.effects());
                default -> 0;
            };
            best = Math.max(best, r);
        }
        return best;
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
}
