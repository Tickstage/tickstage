package studio.combat.ai.geom;

import java.util.List;
import studio.combat.ai.json.JsonException;

/** 世界坐标：右手系，Y 向上，1.0 = 1 格。 */
public record Vec3(double x, double y, double z) {
    public static final Vec3 ZERO = new Vec3(0, 0, 0);

    public Vec3 add(Vec3 o) { return new Vec3(x + o.x, y + o.y, z + o.z); }
    public Vec3 sub(Vec3 o) { return new Vec3(x - o.x, y - o.y, z - o.z); }
    public Vec3 scale(double k) { return new Vec3(x * k, y * k, z * k); }
    public double length() { return StrictMath.sqrt(x * x + y * y + z * z); }
    public double dist(Vec3 o) { return sub(o).length(); }

    /** 水平面（XZ）距离，战斗判定用。 */
    public double flatDist(Vec3 o) {
        double dx = x - o.x, dz = z - o.z;
        return StrictMath.sqrt(dx * dx + dz * dz);
    }

    /** 朝向约定：yaw=0 面向 +Z，yaw=90 面向 -X（与 Minecraft 一致），单位度。 */
    public static double yawTowards(Vec3 from, Vec3 to) {
        double dx = to.x - from.x, dz = to.z - from.z;
        if (dx == 0 && dz == 0) return 0;
        return normYaw(StrictMath.toDegrees(StrictMath.atan2(-dx, dz)));
    }

    public static Vec3 forward(double yawDeg) {
        double r = StrictMath.toRadians(yawDeg);
        return new Vec3(-StrictMath.sin(r), 0, StrictMath.cos(r));
    }

    public static double normYaw(double yaw) {
        double y = yaw % 360.0;
        if (y > 180) y -= 360;
        if (y <= -180) y += 360;
        return y;
    }

    public static double yawDiff(double a, double b) {
        return Math.abs(normYaw(a - b));
    }

    public List<Double> toList() { return List.of(x, y, z); }

    public static Vec3 of(Object json) {
        if (json instanceof List<?> l && l.size() == 3) {
            return new Vec3(((Number) l.get(0)).doubleValue(), ((Number) l.get(1)).doubleValue(),
                    ((Number) l.get(2)).doubleValue());
        }
        throw new JsonException("expected [x,y,z]");
    }

    @Override
    public String toString() {
        return String.format("(%.2f,%.2f,%.2f)", x, y, z);
    }
}
