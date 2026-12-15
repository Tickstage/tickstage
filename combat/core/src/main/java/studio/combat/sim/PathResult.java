package studio.combat.sim;

import studio.combat.model.Vec3;

import java.util.List;

/**
 * Answer of {@link WorldView#path}: the waypoints a body of the given radius walks through, start excluded, ending at the
 * (possibly snapped) destination. On failure {@code code} says why ({@code unreachable}, {@code path_budget}) and
 * {@code points} is the best partial route found toward the goal (possibly empty); the simulation rejects such a move with
 * the same code and puts {@code points} into the {@code reject} event as {@code path}.
 *
 * @param expanded A* node expansions spent (0 for a straight, unobstructed line)
 */
public record PathResult(boolean ok, String code, String reason, List<Vec3> points, double length, int expanded) {
    public static PathResult straight(Vec3 from, Vec3 to) { return new PathResult(true, null, null, List.of(to), from.distXZ(to), 0); }

    /** The destination actually reached (last waypoint), or null when there is none. */
    public Vec3 end() { return points.isEmpty() ? null : points.get(points.size() - 1); }
}
