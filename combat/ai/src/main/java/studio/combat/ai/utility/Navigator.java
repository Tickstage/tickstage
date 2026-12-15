package studio.combat.ai.utility;

import java.util.HashMap;
import java.util.Map;
import studio.combat.ai.api.Limits;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Pathfinder;
import studio.combat.ai.geom.Vec3;

/**
 * 单次决策内的导航服务：只基于观察到的地形与已知预警。结果按请求缓存；
 * 搜索次数与展开数受 Limits 约束，超限返回 BUDGET_EXCEEDED（追踪里记为 path_search_cap / path_budget_exceeded）。
 */
public final class Navigator {
    private final Observation obs;
    private final AgentProfile.Nav cfg;
    private final Limits limits;
    private final GridMap map;
    private final Map<String, Pathfinder.Result> cache = new HashMap<>();
    private int searches;
    private int capHits;

    public Navigator(Observation obs, AgentProfile.Nav cfg, Limits limits) {
        this.obs = obs;
        this.cfg = cfg;
        this.limits = limits;
        this.map = obs.map();
    }

    public int searches() { return searches; }
    public int capHits() { return capHits; }

    /** 位置 p 是否处于 withinTicks 内会爆发的已知危险区。 */
    public PerceivedHazard dangerAt(Vec3 p, int withinTicks) {
        PerceivedHazard worst = null;
        for (PerceivedHazard h : obs.hazards()) {
            if (friendly(h)) continue;
            int left = h.ticksLeft(obs.tick());
            if (left < 0 || left > withinTicks) continue;
            if (!h.contains(p, cfg.dangerMargin())) continue;
            if (worst == null || left < worst.ticksLeft(obs.tick())) worst = h;
        }
        return worst;
    }

    /** 自己或队友放的预警不算危险（宿主若有「伤及全体」的区域，应把 ownerId 置空）。 */
    private boolean friendly(PerceivedHazard h) {
        String owner = h.ownerId();
        if (owner == null || owner.isEmpty()) return false;
        if (owner.equals(obs.self().id())) return true;
        var a = obs.actor(owner);
        return a != null && a.team().equals(obs.self().team());
    }

    private boolean dangerCell(int i, int k) {
        return dangerAt(map.center(i, k), cfg.hazardLookaheadTicks()) != null;
    }

    /** 危险格附加代价：已知预警范围内的格更贵（不禁止，必要时可以穿过去逃生）。 */
    public Pathfinder.CellCost hazardCost() {
        return (i, k) -> dangerCell(i, k) ? cfg.hazardPenalty() : 0;
    }

    private Pathfinder.Result run(String key, java.util.function.Supplier<Pathfinder.Result> s) {
        Pathfinder.Result r = cache.get(key);
        if (r != null) return r;
        if (searches >= limits.maxPathSearchesPerDecision()) {
            capHits++;
            return new Pathfinder.Result(Pathfinder.Status.BUDGET_EXCEEDED, java.util.List.of(), 0, 0);
        }
        searches++;
        r = s.get();
        cache.put(key, r);
        return r;
    }

    /** 走到距 target ≤ radius 的安全格（needLos 时还要求能看到 target）。 */
    public Pathfinder.Result approach(Vec3 target, double radius, boolean needLos) {
        Vec3 from = obs.self().pos();
        String key = "ap" + target + radius + needLos;
        return run(key, () -> Pathfinder.search(map, from,
                (i, k, c) -> c.flatDist(target) <= radius && !dangerCell(i, k) && (!needLos || map.lineOfSight(c, target)),
                target, radius, hazardCost(), limits.maxPathExpansions()));
    }

    /** 走到与 target 距离位于 [min,max] 且安全（可要求视线）的最近格。 */
    public Pathfinder.Result keepRange(Vec3 target, double min, double max, boolean needLos) {
        Vec3 from = obs.self().pos();
        String key = "kr" + target + min + max + needLos;
        return run(key, () -> Pathfinder.search(map, from, (i, k, c) -> {
            double d = c.flatDist(target);
            return d >= min && d <= max && !dangerCell(i, k) && (!needLos || map.lineOfSight(c, target));
        }, null, 0, hazardCost(), limits.maxPathExpansions()));
    }

    /**
     * 逃离：最近的「整格安全」的格（格心外扩半格对角线仍不在危险区内），保证站在格内任意位置都安全。
     * 若当前格就满足但自身精确位置仍在危险边缘，则走到本格中心。
     */
    public Pathfinder.Result escape() {
        Vec3 from = obs.self().pos();
        return run("esc", () -> {
            Pathfinder.Result r = Pathfinder.search(map, from, (i, k, c) -> safeWholeCell(c), null, 0,
                    (i, k) -> dangerCell(i, k) ? 2.0 : 0, limits.maxPathExpansions());
            if (r.status() == Pathfinder.Status.ALREADY_THERE) {
                Vec3 c = map.center(map.cellX(from.x()), map.cellZ(from.z()));
                if (c.flatDist(from) > 0.05) return new Pathfinder.Result(Pathfinder.Status.FOUND, java.util.List.of(c), c.flatDist(from), 0);
            }
            return r;
        });
    }

    private boolean safeWholeCell(Vec3 center) {
        int look = cfg.hazardLookaheadTicks();
        for (PerceivedHazard h : obs.hazards()) {
            int left = h.ticksLeft(obs.tick());
            if (left < 0 || left > look || friendly(h)) continue;
            if (h.contains(center, cfg.dangerMargin() + 0.71)) return false;
        }
        return true;
    }

    /** 远离 threat 到至少 minDist。 */
    public Pathfinder.Result away(Vec3 threat, double minDist) {
        Vec3 from = obs.self().pos();
        return run("aw" + threat + minDist, () -> Pathfinder.search(map, from,
                (i, k, c) -> c.flatDist(threat) >= minDist && !dangerCell(i, k), null, 0, hazardCost(),
                limits.maxPathExpansions()));
    }

    public static String failReason(Pathfinder.Result r) {
        return switch (r.status()) {
            case UNREACHABLE -> "unreachable";
            case BUDGET_EXCEEDED -> r.expansions() == 0 ? "path_search_cap" : "path_budget_exceeded";
            case START_BLOCKED -> "start_blocked";
            case ALREADY_THERE -> "already_in_position";
            case FOUND -> null;
        };
    }
}
