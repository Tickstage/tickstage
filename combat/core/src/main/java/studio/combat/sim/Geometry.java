package studio.combat.sim;

import studio.combat.model.Vec3;

public final class Geometry {
    private Geometry() {}

    public static boolean touches(String shape, Vec3 center, double yaw, double radius, double inner, double angleDeg,
                                  double width, double length, Vec3 p, double r) {
        double dx = p.x() - center.x(), dz = p.z() - center.z();
        double dist = StrictMath.sqrt(dx * dx + dz * dz);
        switch (shape) {
            case "circle":
                return dist <= radius + r;
            case "ring":
                return dist <= radius + r && dist >= inner - r;
            case "sector": {
                if (dist > radius + r || dist < inner - r) return false;
                if (dist < 1e-9 || angleDeg >= 360) return true;
                Vec3 f = Vec3.forward(yaw);
                double cos = (dx * f.x() + dz * f.z()) / dist;
                double ang = StrictMath.toDegrees(StrictMath.acos(Math.max(-1, Math.min(1, cos))));
                double slack = StrictMath.toDegrees(StrictMath.asin(Math.min(1, r / dist)));
                return ang <= angleDeg / 2 + slack;
            }
            case "rect": {
                Vec3 f = Vec3.forward(yaw);
                double fwd = dx * f.x() + dz * f.z();
                double side = dx * f.z() - dz * f.x();
                return fwd >= -r && fwd <= length + r && Math.abs(side) <= width / 2 + r;
            }
            default:
                return false;
        }
    }

    public static double wrapYaw(double y) {
        double w = y % 360.0;
        if (w <= -180) w += 360;
        if (w > 180) w -= 360;
        return w;
    }
}
