package studio.combat.ai.utility;

import java.util.HashMap;
import java.util.Map;
import studio.combat.ai.api.Limits;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Pathfinder;
import studio.combat.ai.geom.Vec3;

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

    public Pathfinder.Result approach(Vec3 target, double radius, boolean needLos) {
        Vec3 from = obs.self().pos();
        String key = "ap" + target + radius + needLos;
        return run(key, () -> Pathfinder.search(map, from,
                (i, k, c) -> c.flatDist(target) <= radius && !dangerCell(i, k) && (!needLos || map.lineOfSight(c, target)),
                target, radius, hazardCost(), limits.maxPathExpansions()));
    }

    public Pathfinder.Result keepRange(Vec3 target, double min, double max, boolean needLos) {
        Vec3 from = obs.self().pos();
        String key = "kr" + target + min + max + needLos;
        return run(key, () -> Pathfinder.search(map, from, (i, k, c) -> {
            double d = c.flatDist(target);
            return d >= min && d <= max && !dangerCell(i, k) && (!needLos || map.lineOfSight(c, target));
        }, null, 0, hazardCost(), limits.maxPathExpansions()));
    }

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
