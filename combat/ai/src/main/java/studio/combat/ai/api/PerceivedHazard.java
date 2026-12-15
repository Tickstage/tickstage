package studio.combat.ai.api;

import java.util.Map;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;

/**
 * 已发布（地面预警已出现）的危险区。只有 publishTick 已过且被感知到的预警才会出现在观察里。
 * shape：circle（半径内）、ring（innerRadius..radius）、sector（以 yaw 为中线、angleDeg 张角、可有内半径）、
 * rect（从 center 沿 yaw 前向延伸 length，宽 width）。yaw 约定与 Vec3.forward 相同。
 */
public record PerceivedHazard(String id, String ownerId, String skillId, String shape, Vec3 center,
                              double radius, double innerRadius, int publishTick, int detonateTick,
                              int firstSeenTick, double severity, double yaw, double angleDeg, double width,
                              double length) {

    public PerceivedHazard(String id, String ownerId, String skillId, String shape, Vec3 center, double radius,
                           double innerRadius, int publishTick, int detonateTick, int firstSeenTick, double severity) {
        this(id, ownerId, skillId, shape, center, radius, innerRadius, publishTick, detonateTick, firstSeenTick,
                severity, 0, 360, 0, 0);
    }

    public PerceivedHazard seenAt(int tick) {
        return new PerceivedHazard(id, ownerId, skillId, shape, center, radius, innerRadius, publishTick, detonateTick,
                tick, severity, yaw, angleDeg, width, length);
    }

    public boolean contains(Vec3 p, double margin) {
        double dx = p.x() - center.x(), dz = p.z() - center.z();
        double d = StrictMath.sqrt(dx * dx + dz * dz);
        switch (shape) {
            case "ring":
                return d <= radius + margin && d >= innerRadius - margin;
            case "sector": {
                if (d > radius + margin || d < innerRadius - margin) return false;
                if (d < 1e-9 || angleDeg >= 360) return true;
                Vec3 f = Vec3.forward(yaw);
                double cos = (dx * f.x() + dz * f.z()) / d;
                double ang = StrictMath.toDegrees(StrictMath.acos(Math.max(-1, Math.min(1, cos))));
                double slack = StrictMath.toDegrees(StrictMath.asin(Math.min(1, margin / d)));
                return ang <= angleDeg / 2 + slack;
            }
            case "rect": {
                Vec3 f = Vec3.forward(yaw);
                double fwd = dx * f.x() + dz * f.z();
                double side = dx * f.z() - dz * f.x();
                return fwd >= -margin && fwd <= length + margin && Math.abs(side) <= width / 2 + margin;
            }
            default:
                return d <= radius + margin;
        }
    }

    public int ticksLeft(int now) { return detonateTick - now; }

    public Map<String, Object> toJson() {
        boolean dir = shape.equals("sector") || shape.equals("rect");
        return J.map("id", id, "ownerId", ownerId, "skillId", skillId, "shape", shape, "center", center.toList(),
                "radius", radius, "innerRadius", innerRadius, "publishTick", publishTick,
                "detonateTick", detonateTick, "firstSeenTick", firstSeenTick, "severity", severity,
                "yaw", dir ? yaw : null, "angleDeg", shape.equals("sector") ? angleDeg : null,
                "width", shape.equals("rect") ? width : null, "length", shape.equals("rect") ? length : null);
    }

    public static PerceivedHazard fromJson(Map<String, Object> m) {
        return new PerceivedHazard(J.str(m, "id"), J.str(m, "ownerId", ""), J.str(m, "skillId", ""),
                J.str(m, "shape", "circle"), Vec3.of(m.get("center")), J.num(m, "radius", 0),
                J.num(m, "innerRadius", 0), J.integer(m, "publishTick", 0), J.integer(m, "detonateTick", 0),
                J.integer(m, "firstSeenTick", 0), J.num(m, "severity", 0), J.num(m, "yaw", 0),
                J.num(m, "angleDeg", 360), J.num(m, "width", 0), J.num(m, "length", 0));
    }
}
