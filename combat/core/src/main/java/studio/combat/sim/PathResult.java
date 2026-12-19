package studio.combat.sim;

import studio.combat.model.Vec3;

import java.util.List;

public record PathResult(boolean ok, String code, String reason, List<Vec3> points, double length, int expanded) {
    public static PathResult straight(Vec3 from, Vec3 to) { return new PathResult(true, null, null, List.of(to), from.distXZ(to), 0); }

    public Vec3 end() { return points.isEmpty() ? null : points.get(points.size() - 1); }
}
