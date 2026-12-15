package studio.combat.sim;

import studio.combat.model.Encounter;
import studio.combat.model.Vec3;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.PriorityQueue;

/**
 * Static XZ obstacle geometry of one simulation: axis-aligned boxes on the arena's single layer, bodies are circles.
 * Movement uses an exact swept-circle test against each box inflated by the body radius (rounded rectangle), so a thin
 * wall or a large per-tick step can never be tunnelled. Sight uses segment-vs-box. Paths use a visibility graph over the
 * inflated box corners with A* (lazy edges, cached per radius, deterministic tie-breaks by node index, node budget).
 * Not thread-safe: one instance per {@link Simulation}.
 */
final class TerrainMap {
    /** Clearance left between a stopped body and the wall it touched. */
    static final double SKIN = 1e-4;
    /** Path corner nodes sit this far outside the inflated box. */
    static final double NODE_CLEAR = 0.05;
    /** Lateral sample of a target body for sight: rays to its center and to its sides at this fraction of the radius. */
    static final double SIGHT_SIDE = 0.75;
    private static final double INF = Double.POSITIVE_INFINITY;
    private static final double CONTACT = 1e-6;

    final Encounter.Arena arena;
    final double floor;
    final List<Encounter.Obstacle> obstacles;
    final int budget;
    private final int n;
    private final double[] x0, x1, z0, z1;
    private final boolean[] move, sight;
    private final Map<Double, Graph> graphs = new HashMap<>();
    /** Index of the obstacle hit by the last {@link #stop}/{@link #slide}, or -1. */
    int lastHit = -1;

    private TerrainMap(Encounter e, List<Encounter.Obstacle> active) {
        this.arena = e.arena();
        this.floor = arena.center().y();
        this.obstacles = List.copyOf(active);
        this.budget = e.terrain().pathBudget();
        n = active.size();
        x0 = new double[n]; x1 = new double[n]; z0 = new double[n]; z1 = new double[n];
        move = new boolean[n]; sight = new boolean[n];
        for (int i = 0; i < n; i++) {
            Encounter.Obstacle o = active.get(i);
            x0[i] = o.min().x(); x1[i] = o.max().x(); z0[i] = o.min().z(); z1[i] = o.max().z();
            move[i] = o.blocksMove(); sight[i] = o.blocksSight();
        }
    }

    /** Null when the encounter is flat or no obstacle touches the walkable layer: the simulation then runs the v1.0 code paths. */
    static TerrainMap of(Encounter e) {
        if (e.terrain() == null) return null;
        List<Encounter.Obstacle> active = e.terrain().active(e.arena().center().y());
        return active.isEmpty() ? null : new TerrainMap(e, active);
    }

    String id(int i) { return i < 0 ? null : obstacles.get(i).id(); }

    // ------------------------------------------------------------------ point queries

    private double boxDist(int i, double x, double z) {
        double dx = Math.max(Math.max(x0[i] - x, 0), x - x1[i]);
        double dz = Math.max(Math.max(z0[i] - z, 0), z - z1[i]);
        return StrictMath.sqrt(dx * dx + dz * dz);
    }

    /** First move-blocking box a body of radius r at p overlaps, or -1. */
    int blocking(Vec3 p, double r) {
        for (int i = 0; i < n; i++) if (move[i] && boxDist(i, p.x(), p.z()) < r - CONTACT) return i;
        return -1;
    }

    /** First move-blocking box whose interior contains the point, or -1. */
    int inside(Vec3 p) {
        for (int i = 0; i < n; i++) if (move[i] && p.x() > x0[i] && p.x() < x1[i] && p.z() > z0[i] && p.z() < z1[i]) return i;
        return -1;
    }

    /** Outward unit normal of box i at (x, z): from the closest point, or along the shallowest face when inside. */
    private double[] normal(int i, double x, double z) {
        double cx = Math.max(x0[i], Math.min(x, x1[i])), cz = Math.max(z0[i], Math.min(z, z1[i]));
        double vx = x - cx, vz = z - cz, l = StrictMath.sqrt(vx * vx + vz * vz);
        if (l > 1e-12) return new double[]{vx / l, vz / l, 0};
        double[] d = {x - x0[i], x1[i] - x, z - z0[i], z1[i] - z};
        int k = 0;
        for (int j = 1; j < 4; j++) if (d[j] < d[k]) k = j;
        return switch (k) {
            case 0 -> new double[]{-1, 0, d[0]};
            case 1 -> new double[]{1, 0, d[1]};
            case 2 -> new double[]{0, -1, d[2]};
            default -> new double[]{0, 1, d[3]};
        };
    }

    // ------------------------------------------------------------------ swept circle

    private record Hit(double t, int box, double nx, double nz) {}

    /** Entry time in [0,1] of a circle moving p -> p+d into the rounded box i, or INF. Contact while moving away is free. */
    private double entry(int i, double px, double pz, double dx, double dz, double r) {
        double dist = boxDist(i, px, pz);
        if (dist < r + CONTACT) {
            double[] nn = normal(i, px, pz);
            return dx * nn[0] + dz * nn[1] < -1e-12 ? 0 : INF;
        }
        double t = slab(px, pz, dx, dz, x0[i] - r, x1[i] + r, z0[i], z1[i]);
        t = Math.min(t, slab(px, pz, dx, dz, x0[i], x1[i], z0[i] - r, z1[i] + r));
        t = Math.min(t, circle(px, pz, dx, dz, x0[i], z0[i], r));
        t = Math.min(t, circle(px, pz, dx, dz, x1[i], z0[i], r));
        t = Math.min(t, circle(px, pz, dx, dz, x1[i], z1[i], r));
        t = Math.min(t, circle(px, pz, dx, dz, x0[i], z1[i], r));
        return t;
    }

    private static double slab(double px, double pz, double dx, double dz, double ax0, double ax1, double az0, double az1) {
        double tmin = -INF, tmax = INF;
        if (Math.abs(dx) < 1e-15) { if (px < ax0 || px > ax1) return INF; }
        else {
            double t1 = (ax0 - px) / dx, t2 = (ax1 - px) / dx;
            tmin = Math.max(tmin, Math.min(t1, t2)); tmax = Math.min(tmax, Math.max(t1, t2));
        }
        if (Math.abs(dz) < 1e-15) { if (pz < az0 || pz > az1) return INF; }
        else {
            double t1 = (az0 - pz) / dz, t2 = (az1 - pz) / dz;
            tmin = Math.max(tmin, Math.min(t1, t2)); tmax = Math.min(tmax, Math.max(t1, t2));
        }
        if (tmin > tmax || tmax < 0 || tmin > 1) return INF;
        return Math.max(0, tmin);
    }

    private static double circle(double px, double pz, double dx, double dz, double cx, double cz, double r) {
        double fx = px - cx, fz = pz - cz, a = dx * dx + dz * dz;
        if (a < 1e-30) return INF;
        double b = fx * dx + fz * dz, c = fx * fx + fz * fz - r * r;
        if (c <= 0) return 0;
        if (b > 0) return INF;
        double disc = b * b - a * c;
        if (disc < 0) return INF;
        double t = (-b - StrictMath.sqrt(disc)) / a;
        return t > 1 ? INF : Math.max(0, t);
    }

    private Hit sweep(double px, double pz, double dx, double dz, double r) {
        double best = INF;
        int bi = -1;
        for (int i = 0; i < n; i++) {
            if (!move[i]) continue;
            double t = entry(i, px, pz, dx, dz, r);
            if (t < best) { best = t; bi = i; }
        }
        if (bi < 0) return null;
        double[] nn = normal(bi, px + dx * best, pz + dz * best);
        return new Hit(best, bi, nn[0], nn[1]);
    }

    private boolean segClear(double ax, double az, double bx, double bz, double r) { return sweep(ax, az, bx - ax, bz - az, r) == null; }

    /** Contact point of a hit, kept {@link #SKIN} off the wall; falls back to backing off along the motion. */
    private Vec3 rest(Vec3 p, double dx, double dz, Hit h, double r) {
        double ex = p.x() + dx * h.t, ez = p.z() + dz * h.t;
        Vec3 q = new Vec3(ex + h.nx * SKIN, floor, ez + h.nz * SKIN);
        if (blocking(q, r) < 0 && arena.contains(q, r)) return q;
        double len = StrictMath.sqrt(dx * dx + dz * dz), t = len > 0 ? Math.max(0, h.t - SKIN / len) : 0;
        return new Vec3(p.x() + dx * t, floor, p.z() + dz * t);
    }

    /** Straight motion p -> q (arena-clamped) that stops at the first wall contact. Used for forced motion, separation and spawns. */
    Vec3 stop(Vec3 p, Vec3 q, double r) {
        q = arena.clamp(q, r);
        lastHit = -1;
        double dx = q.x() - p.x(), dz = q.z() - p.z();
        if (dx * dx + dz * dz < 1e-24) return q;
        Hit h = sweep(p.x(), p.z(), dx, dz, r);
        if (h == null) return q;
        lastHit = h.box;
        return rest(p, dx, dz, h, r);
    }

    /** Walking motion p -> q: stops at a wall and slides the rest of the step along it (up to 4 contacts). */
    Vec3 slide(Vec3 p, Vec3 q, double r) {
        Vec3 cur = p, target = arena.clamp(q, r);
        lastHit = -1;
        for (int it = 0; it < 4; it++) {
            double dx = target.x() - cur.x(), dz = target.z() - cur.z();
            if (dx * dx + dz * dz < 1e-24) return target;
            Hit h = sweep(cur.x(), cur.z(), dx, dz, r);
            if (h == null) return target;
            lastHit = h.box;
            cur = rest(cur, dx, dz, h, r);
            double rx = target.x() - cur.x(), rz = target.z() - cur.z(), dot = rx * h.nx + rz * h.nz;
            if (dot < 0) { rx -= dot * h.nx; rz -= dot * h.nz; }
            target = arena.clamp(new Vec3(cur.x() + rx, floor, cur.z() + rz), r);
        }
        return cur;
    }

    /** Nearest point to p where a body of radius r is inside the arena and touches no wall (push-out, then a ring search), or null. */
    Vec3 free(Vec3 p, double r) {
        Vec3 q = arena.clamp(p, r);
        for (int it = 0; it < 8; it++) {
            int deepest = -1;
            double pen = 0;
            for (int i = 0; i < n; i++) {
                if (!move[i]) continue;
                double d = r - boxDist(i, q.x(), q.z());
                if (d > CONTACT && d > pen + 1e-12) { pen = d; deepest = i; }
            }
            if (deepest < 0) return q;
            double[] nn = normal(deepest, q.x(), q.z());
            double push = r - boxDist(deepest, q.x(), q.z()) + nn[2] + SKIN;
            q = arena.clamp(new Vec3(q.x() + nn[0] * push, floor, q.z() + nn[1] * push), r);
        }
        if (blocking(q, r) < 0) return q;
        for (int s = 1; s <= 32; s++) {
            double d = 0.25 * s;
            for (int k = 0; k < 16; k++) {
                Vec3 c = arena.clamp(p.add(Vec3.forward(k * 22.5).mul(d)).withY(floor), r);
                if (blocking(c, r) < 0) return c;
            }
        }
        return null;
    }

    // ------------------------------------------------------------------ sight

    /** First sight-blocking box crossed by segment a -> b (nearest to a), or -1. Boxes are shrunk by 1e-6 so grazing rays pass. */
    int sightBlocker(Vec3 a, Vec3 b) {
        double dx = b.x() - a.x(), dz = b.z() - a.z(), best = INF;
        int bi = -1;
        for (int i = 0; i < n; i++) {
            if (!sight[i]) continue;
            double t = slab(a.x(), a.z(), dx, dz, x0[i] + 1e-6, x1[i] - 1e-6, z0[i] + 1e-6, z1[i] - 1e-6);
            if (t < best) { best = t; bi = i; }
        }
        return bi;
    }

    /** Where segment a -> b first meets a sight-blocking box (a point on its face), or b when clear. */
    Vec3 sightImpact(Vec3 a, Vec3 b) {
        int i = sightBlocker(a, b);
        if (i < 0) return b;
        double dx = b.x() - a.x(), dz = b.z() - a.z();
        double t = slab(a.x(), a.z(), dx, dz, x0[i], x1[i], z0[i], z1[i]);
        return new Vec3(a.x() + dx * t, floor, a.z() + dz * t);
    }

    boolean clear(Vec3 a, Vec3 b) { return sightBlocker(a, b) < 0; }

    /** A body of radius r at {@code to} is visible from {@code from} when the ray to its center or to either side is clear. */
    boolean visible(Vec3 from, Vec3 to, double r) {
        if (clear(from, to)) return true;
        double dx = to.x() - from.x(), dz = to.z() - from.z(), len = StrictMath.sqrt(dx * dx + dz * dz);
        if (r <= 0 || len < 1e-9) return false;
        double ox = -dz / len * r * SIGHT_SIDE, oz = dx / len * r * SIGHT_SIDE;
        return clear(from, new Vec3(to.x() + ox, floor, to.z() + oz)) || clear(from, new Vec3(to.x() - ox, floor, to.z() - oz));
    }

    // ------------------------------------------------------------------ paths

    private final class Graph {
        final double r;
        final double[] nx, nz;
        final int size;
        final int[][] adj;

        Graph(double r) {
            this.r = r;
            double c = r + NODE_CLEAR;
            List<double[]> pts = new ArrayList<>();
            for (int i = 0; i < n; i++) {
                if (!move[i]) continue;
                double[][] cs = {{x0[i] - c, z0[i] - c}, {x1[i] + c, z0[i] - c}, {x1[i] + c, z1[i] + c}, {x0[i] - c, z1[i] + c}};
                for (double[] p : cs) {
                    Vec3 v = new Vec3(p[0], floor, p[1]);
                    if (arena.contains(v, r) && blocking(v, r) < 0) pts.add(p);
                }
            }
            size = pts.size();
            nx = new double[size]; nz = new double[size];
            for (int k = 0; k < size; k++) { nx[k] = pts.get(k)[0]; nz[k] = pts.get(k)[1]; }
            adj = new int[size][];
        }

        int[] neighbours(int u) {
            if (adj[u] == null) {
                List<Integer> l = new ArrayList<>();
                for (int v = 0; v < size; v++) if (v != u && segClear(nx[u], nz[u], nx[v], nz[v], r)) l.add(v);
                int[] a = new int[l.size()];
                for (int k = 0; k < a.length; k++) a[k] = l.get(k);
                adj[u] = a;
            }
            return adj[u];
        }
    }

    private Graph graph(double r) { return graphs.computeIfAbsent(r, Graph::new); }

    private static double dist(double ax, double az, double bx, double bz) { double dx = bx - ax, dz = bz - az; return StrictMath.sqrt(dx * dx + dz * dz); }

    /**
     * Shortest walk for a body of radius r from {@code from} to {@code to} (arena-clamped; snapped to the nearest free point
     * when it lies in a wall). Deterministic: ties go to the lower node index.
     */
    PathResult path(Vec3 from, Vec3 to, double r) {
        Vec3 goal = arena.clamp(to, r);
        if (blocking(goal, r) >= 0) {
            Vec3 g = free(goal, r);
            if (g == null) return new PathResult(false, "unreachable", "destination is inside obstacle \"" + id(blocking(goal, r)) + "\" with no free point nearby", List.of(), 0, 0);
            goal = g;
        }
        Vec3 start = from.withY(floor);
        List<Vec3> pre = new ArrayList<>();
        if (blocking(start, r) >= 0) {
            Vec3 s = free(start, r);
            if (s == null) return new PathResult(false, "unreachable", "the mover is wedged in obstacle \"" + id(blocking(start, r)) + "\"", List.of(), 0, 0);
            pre.add(s);
            start = s;
        }
        if (segClear(start.x(), start.z(), goal.x(), goal.z(), r)) {
            pre.add(goal);
            return new PathResult(true, null, null, List.copyOf(pre), length(from, pre), 0);
        }
        Graph g = graph(r);
        int S = g.size, G = g.size + 1, total = g.size + 2;
        double[] px = new double[total], pz = new double[total];
        System.arraycopy(g.nx, 0, px, 0, g.size);
        System.arraycopy(g.nz, 0, pz, 0, g.size);
        px[S] = start.x(); pz[S] = start.z(); px[G] = goal.x(); pz[G] = goal.z();
        boolean[] toGoal = new boolean[total];
        boolean[] toGoalKnown = new boolean[total];
        double[] cost = new double[total];
        int[] parent = new int[total];
        boolean[] closed = new boolean[total];
        java.util.Arrays.fill(cost, INF);
        java.util.Arrays.fill(parent, -1);
        PriorityQueue<double[]> open = new PriorityQueue<>((a, b) -> a[0] != b[0] ? Double.compare(a[0], b[0]) : Double.compare(a[1], b[1]));
        cost[S] = 0;
        open.add(new double[]{dist(px[S], pz[S], px[G], pz[G]), S});
        int expanded = 0, best = S;
        double bestH = dist(px[S], pz[S], px[G], pz[G]);
        while (!open.isEmpty()) {
            double[] top = open.poll();
            int u = (int) top[1];
            if (closed[u]) continue;
            closed[u] = true;
            if (u == G) return done(from, pre, px, pz, parent, G, true, null, null, expanded);
            double h = dist(px[u], pz[u], px[G], pz[G]);
            if (h < bestH - 1e-12) { bestH = h; best = u; }
            if (++expanded > budget)
                return done(from, pre, px, pz, parent, best, false, "path_budget", "path search stopped after " + budget + " node expansions (terrain.pathBudget)", expanded);
            int[] nb;
            if (u == S) {
                List<Integer> l = new ArrayList<>();
                for (int v = 0; v < g.size; v++) if (segClear(px[S], pz[S], px[v], pz[v], r)) l.add(v);
                nb = new int[l.size()];
                for (int k = 0; k < nb.length; k++) nb[k] = l.get(k);
            } else nb = g.neighbours(u);
            for (int v : nb) relax(u, v, px, pz, cost, parent, closed, open, G);
            if (!toGoalKnown[u]) { toGoalKnown[u] = true; toGoal[u] = segClear(px[u], pz[u], px[G], pz[G], r); }
            if (toGoal[u]) relax(u, G, px, pz, cost, parent, closed, open, G);
        }
        return done(from, pre, px, pz, parent, best, false, "unreachable",
                "no walkable route for a body of radius " + r + " (sealed off by obstacles or the arena edge)", expanded);
    }

    private static void relax(int u, int v, double[] px, double[] pz, double[] cost, int[] parent, boolean[] closed, PriorityQueue<double[]> open, int G) {
        if (closed[v]) return;
        double c = cost[u] + dist(px[u], pz[u], px[v], pz[v]);
        if (c < cost[v] - 1e-12 || (Math.abs(c - cost[v]) <= 1e-12 && parent[v] > u)) {
            cost[v] = c;
            parent[v] = u;
            open.add(new double[]{c + dist(px[v], pz[v], px[G], pz[G]), v});
        }
    }

    private PathResult done(Vec3 from, List<Vec3> pre, double[] px, double[] pz, int[] parent, int end, boolean ok, String code, String reason, int expanded) {
        List<Vec3> chain = new ArrayList<>();
        for (int v = end; v >= 0 && parent[v] >= 0; v = parent[v]) chain.add(new Vec3(px[v], floor, pz[v]));
        Collections.reverse(chain);
        List<Vec3> pts = new ArrayList<>(pre);
        pts.addAll(chain);
        return new PathResult(ok, code, reason, List.copyOf(pts), length(from, pts), expanded);
    }

    private static double length(Vec3 from, List<Vec3> pts) {
        double len = 0;
        Vec3 prev = from;
        for (Vec3 p : pts) { len += prev.distXZ(p); prev = p; }
        return len;
    }
}
