package studio.combat.model;

import java.util.List;

/** Immutable 3D vector in blocks. Y is up. All math is IEEE-754 binary64 with StrictMath. */
public record Vec3(double x, double y, double z) {
    public static final Vec3 ZERO = new Vec3(0, 0, 0);

    public static Vec3 of(List<?> l) {
        return new Vec3(((Number) l.get(0)).doubleValue(), ((Number) l.get(1)).doubleValue(), ((Number) l.get(2)).doubleValue());
    }

    public Vec3 add(Vec3 o) { return new Vec3(x + o.x, y + o.y, z + o.z); }
    public Vec3 sub(Vec3 o) { return new Vec3(x - o.x, y - o.y, z - o.z); }
    public Vec3 mul(double k) { return new Vec3(x * k, y * k, z * k); }
    public Vec3 withY(double ny) { return new Vec3(x, ny, z); }

    /** Horizontal (XZ) distance; combat ranges ignore height. */
    public double distXZ(Vec3 o) { double dx = x - o.x, dz = z - o.z; return StrictMath.sqrt(dx * dx + dz * dz); }
    public double lenXZ() { return StrictMath.sqrt(x * x + z * z); }

    /** Minecraft yaw (degrees) of the horizontal direction from this to o: 0 = +Z, 90 = -X. */
    public double yawTo(Vec3 o) {
        double dx = o.x - x, dz = o.z - z;
        if (dx == 0 && dz == 0) return Double.NaN;
        return StrictMath.toDegrees(StrictMath.atan2(-dx, dz));
    }

    /** Unit horizontal forward vector for a Minecraft yaw: (-sin yaw, 0, cos yaw). */
    public static Vec3 forward(double yawDeg) {
        double r = StrictMath.toRadians(yawDeg);
        return new Vec3(-StrictMath.sin(r), 0, StrictMath.cos(r));
    }

    public double[] toArray() { return new double[]{x, y, z}; }
}
