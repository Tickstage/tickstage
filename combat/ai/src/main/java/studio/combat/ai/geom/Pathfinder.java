package studio.combat.ai.geom;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.PriorityQueue;

/**
 * 8 邻接 A*（不切墙角），支持格附加代价（危险区惩罚，+∞ 表示禁止）、目标谓词和展开上限。
 * 平分按 (f, h, 格序号) 决胜，结果确定。
 */
public final class Pathfinder {
    public enum Status { FOUND, ALREADY_THERE, UNREACHABLE, BUDGET_EXCEEDED, START_BLOCKED }

    @FunctionalInterface
    public interface CellCost {
        /** 进入格 (i,k) 的附加代价，0 表示无，+∞ 表示禁止。 */
        double extra(int i, int k);
        CellCost NONE = (i, k) -> 0;
    }

    @FunctionalInterface
    public interface Goal {
        boolean test(int i, int k, Vec3 center);
    }

    public record Result(Status status, List<Vec3> waypoints, double length, int expansions) {
        public boolean ok() { return status == Status.FOUND || status == Status.ALREADY_THERE; }
        public Vec3 end() { return waypoints.isEmpty() ? null : waypoints.get(waypoints.size() - 1); }
    }

    private static final double SQRT2 = StrictMath.sqrt(2);
    private static final int[][] DIRS = {{1, 0}, {-1, 0}, {0, 1}, {0, -1}, {1, 1}, {1, -1}, {-1, 1}, {-1, -1}};

    private Pathfinder() {}

    /** 走到距离 target 不超过 radius 的任一可走格。 */
    public static Result toPoint(GridMap map, Vec3 from, Vec3 target, double radius, CellCost cost, int budget) {
        return search(map, from, (i, k, c) -> c.flatDist(target) <= radius + 1e-9, target, radius, cost, budget);
    }

    /**
     * 通用搜索：heuristicTarget 为 null 时退化为 Dijkstra（用于找最近安全格、最近射击位等）。
     */
    public static Result search(GridMap map, Vec3 from, Goal goal, Vec3 heuristicTarget, double goalRadius,
                                CellCost cost, int budget) {
        int si = map.cellX(from.x()), sk = map.cellZ(from.z());
        if (!map.walkable(si, sk)) {
            int[] alt = nearestWalkable(map, si, sk);
            if (alt == null) return new Result(Status.START_BLOCKED, List.of(), 0, 0);
            si = alt[0];
            sk = alt[1];
        }
        if (goal.test(si, sk, map.center(si, sk))) {
            return new Result(Status.ALREADY_THERE, List.of(), 0, 0);
        }
        int n = map.width() * map.depth();
        double[] g = new double[n];
        Arrays.fill(g, Double.POSITIVE_INFINITY);
        int[] parent = new int[n];
        Arrays.fill(parent, -1);
        boolean[] closed = new boolean[n];
        PriorityQueue<double[]> open = new PriorityQueue<>((a, b) -> {
            int c = Double.compare(a[0], b[0]);
            if (c != 0) return c;
            c = Double.compare(a[1], b[1]);
            if (c != 0) return c;
            return Double.compare(a[2], b[2]);
        });
        int start = map.index(si, sk);
        g[start] = 0;
        double h0 = h(map, si, sk, heuristicTarget, goalRadius);
        open.add(new double[]{h0, h0, start});
        int expansions = 0;
        while (!open.isEmpty()) {
            double[] cur = open.poll();
            int idx = (int) cur[2];
            if (closed[idx]) continue;
            closed[idx] = true;
            int ci = idx % map.width(), ck = idx / map.width();
            if (goal.test(ci, ck, map.center(ci, ck))) {
                return new Result(Status.FOUND, smooth(map, from, rebuild(map, parent, idx), cost), g[idx], expansions);
            }
            if (++expansions > budget) {
                return new Result(Status.BUDGET_EXCEEDED, List.of(), 0, expansions);
            }
            for (int[] d : DIRS) {
                int ni = ci + d[0], nk = ck + d[1];
                if (!map.walkable(ni, nk)) continue;
                boolean diag = d[0] != 0 && d[1] != 0;
                if (diag && (!map.walkable(ci + d[0], ck) || !map.walkable(ci, ck + d[1]))) continue;
                double extra = cost.extra(ni, nk);
                if (Double.isInfinite(extra)) continue;
                int nidx = map.index(ni, nk);
                if (closed[nidx]) continue;
                double ng = g[idx] + (diag ? SQRT2 : 1.0) + extra;
                if (ng < g[nidx]) {
                    g[nidx] = ng;
                    parent[nidx] = idx;
                    double hh = h(map, ni, nk, heuristicTarget, goalRadius);
                    open.add(new double[]{ng + hh, hh, nidx});
                }
            }
        }
        return new Result(Status.UNREACHABLE, List.of(), 0, expansions);
    }

    private static double h(GridMap map, int i, int k, Vec3 target, double radius) {
        if (target == null) return 0;
        return Math.max(0, map.center(i, k).flatDist(target) - radius - 0.75);
    }

    private static int[] nearestWalkable(GridMap map, int si, int sk) {
        for (int r = 1; r <= 2; r++) {
            for (int dk = -r; dk <= r; dk++) {
                for (int di = -r; di <= r; di++) {
                    if (map.walkable(si + di, sk + dk)) return new int[]{si + di, sk + dk};
                }
            }
        }
        return null;
    }

    private static List<Vec3> rebuild(GridMap map, int[] parent, int idx) {
        List<Vec3> cells = new ArrayList<>();
        for (int c = idx; c != -1; c = parent[c]) {
            cells.add(map.center(c % map.width(), c / map.width()));
        }
        Collections.reverse(cells);
        return cells;
    }

    /** 拉直：只在直线可走且不经过附加代价更高的格时合并航点。 */
    private static List<Vec3> smooth(GridMap map, Vec3 from, List<Vec3> cells, CellCost cost) {
        List<Vec3> out = new ArrayList<>();
        Vec3 anchor = from;
        int i = 1;
        while (i < cells.size()) {
            int best = i;
            for (int j = cells.size() - 1; j > i; j--) {
                if (clear(map, anchor, cells.get(j), cost)) { best = j; break; }
            }
            out.add(cells.get(best));
            anchor = cells.get(best);
            i = best + 1;
        }
        if (out.isEmpty() && !cells.isEmpty()) out.add(cells.get(cells.size() - 1));
        return out;
    }

    private static boolean clear(GridMap map, Vec3 a, Vec3 b, CellCost cost) {
        if (!map.straightWalkable(a, b)) return false;
        double len = a.flatDist(b);
        int steps = Math.max(1, (int) Math.ceil(len / 0.25));
        for (int s = 0; s <= steps; s++) {
            Vec3 p = a.add(b.sub(a).scale((double) s / steps));
            if (cost.extra(map.cellX(p.x()), map.cellZ(p.z())) > 0) return false;
        }
        return true;
    }

    public static double pathLength(Vec3 from, List<Vec3> waypoints) {
        double len = 0;
        Vec3 p = from;
        for (Vec3 w : waypoints) { len += p.flatDist(w); p = w; }
        return len;
    }
}
