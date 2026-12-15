package studio.combat.paper.engine;

import studio.combat.model.Vec3;

import java.util.ArrayList;
import java.util.List;

/**
 * 预警/结算形状的粒子采样点（场景坐标，XZ 平面）。几何约定与核心 {@code Geometry.touches} 相同：
 * sector 以 yaw 前向为中线，rect 从中心沿前向延伸 length、总宽 width。只用于表现，不参与命中判定。
 */
public final class Shapes {
    private Shapes() {}

    public static final int MAX_POINTS = 220;

    public record Spec(String shape, Vec3 center, double yaw, double radius, double inner, double angleDeg, double width, double length) {}

    /** 轮廓线。 */
    public static List<Vec3> outline(Spec s, double step) {
        List<Vec3> out = new ArrayList<>();
        double y = s.center().y() + 0.08;
        switch (s.shape()) {
            case "circle" -> arc(out, s.center(), y, s.radius(), -180, 180, step);
            case "ring" -> {
                arc(out, s.center(), y, s.radius(), -180, 180, step);
                if (s.inner() > 0) arc(out, s.center(), y, s.inner(), -180, 180, step);
            }
            case "sector" -> {
                double half = Math.min(180, s.angleDeg() / 2);
                arc(out, s.center(), y, s.radius(), s.yaw() - half, s.yaw() + half, step);
                if (s.inner() > 0) arc(out, s.center(), y, s.inner(), s.yaw() - half, s.yaw() + half, step);
                if (half < 180) {
                    line(out, at(s.center(), y, s.inner(), s.yaw() - half), at(s.center(), y, s.radius(), s.yaw() - half), step);
                    line(out, at(s.center(), y, s.inner(), s.yaw() + half), at(s.center(), y, s.radius(), s.yaw() + half), step);
                }
            }
            case "rect" -> {
                Vec3[] c = rectCorners(s, y, s.length());
                line(out, c[0], c[1], step);
                line(out, c[1], c[2], step);
                line(out, c[2], c[3], step);
                line(out, c[3], c[0], step);
            }
            default -> {}
        }
        return thin(out);
    }

    /** 进度线：从内向外推进到结算边界，progress 0..1。 */
    public static List<Vec3> progress(Spec s, double p, double step) {
        p = Math.max(0, Math.min(1, p));
        List<Vec3> out = new ArrayList<>();
        double y = s.center().y() + 0.12;
        switch (s.shape()) {
            case "circle" -> arc(out, s.center(), y, Math.max(0.2, s.radius() * p), -180, 180, step);
            case "ring" -> arc(out, s.center(), y, s.inner() + (s.radius() - s.inner()) * p, -180, 180, step);
            case "sector" -> {
                double half = Math.min(180, s.angleDeg() / 2);
                arc(out, s.center(), y, s.inner() + Math.max(0.2, (s.radius() - s.inner()) * p), s.yaw() - half, s.yaw() + half, step);
            }
            case "rect" -> {
                Vec3[] c = rectCorners(s, y, s.length() * p);
                line(out, c[1], c[2], step);
            }
            default -> {}
        }
        return thin(out);
    }

    /** 结算闪光：形状内部的稀疏网格。 */
    public static List<Vec3> fill(Spec s, double step) {
        List<Vec3> out = new ArrayList<>();
        double ext = s.shape().equals("rect") ? Math.max(s.length(), s.width()) + 1 : s.radius() + 0.5;
        double y = s.center().y() + 0.25;
        for (double dx = -ext; dx <= ext; dx += step)
            for (double dz = -ext; dz <= ext; dz += step) {
                Vec3 p = new Vec3(s.center().x() + dx, y, s.center().z() + dz);
                if (inside(s, p)) out.add(p);
            }
        return thin(out);
    }

    static boolean inside(Spec s, Vec3 p) {
        double dx = p.x() - s.center().x(), dz = p.z() - s.center().z();
        double d = Math.sqrt(dx * dx + dz * dz);
        return switch (s.shape()) {
            case "circle" -> d <= s.radius();
            case "ring" -> d <= s.radius() && d >= s.inner();
            case "sector" -> {
                if (d > s.radius() || d < s.inner()) yield false;
                if (d < 1e-9 || s.angleDeg() >= 360) yield true;
                Vec3 f = Vec3.forward(s.yaw());
                double cos = (dx * f.x() + dz * f.z()) / d;
                yield Math.toDegrees(Math.acos(Math.max(-1, Math.min(1, cos)))) <= s.angleDeg() / 2;
            }
            case "rect" -> {
                Vec3 f = Vec3.forward(s.yaw());
                double fwd = dx * f.x() + dz * f.z(), side = dx * f.z() - dz * f.x();
                yield fwd >= 0 && fwd <= s.length() && Math.abs(side) <= s.width() / 2;
            }
            default -> false;
        };
    }

    private static Vec3[] rectCorners(Spec s, double y, double len) {
        Vec3 f = Vec3.forward(s.yaw());
        Vec3 side = new Vec3(f.z(), 0, -f.x()).mul(s.width() / 2);
        Vec3 c0 = s.center().withY(y);
        Vec3 c1 = c0.add(f.mul(len));
        return new Vec3[]{c0.add(side), c1.add(side), c1.sub(side), c0.sub(side)};
    }

    private static Vec3 at(Vec3 c, double y, double r, double yaw) {
        return c.withY(y).add(Vec3.forward(yaw).mul(r));
    }

    private static void arc(List<Vec3> out, Vec3 c, double y, double r, double fromYaw, double toYaw, double step) {
        if (r <= 0) { out.add(c.withY(y)); return; }
        double span = toYaw - fromYaw;
        int n = Math.max(6, (int) Math.ceil(Math.toRadians(Math.abs(span)) * r / step));
        boolean full = Math.abs(span) >= 360;
        for (int k = 0; k <= (full ? n - 1 : n); k++) out.add(at(c, y, r, fromYaw + span * k / n));
    }

    private static void line(List<Vec3> out, Vec3 a, Vec3 b, double step) {
        double len = a.distXZ(b);
        int n = Math.max(1, (int) Math.ceil(len / step));
        for (int k = 0; k <= n; k++) out.add(a.add(b.sub(a).mul((double) k / n)));
    }

    /** 均匀抽稀到 MAX_POINTS 以内，保证粒子预算有上限。 */
    private static List<Vec3> thin(List<Vec3> in) {
        if (in.size() <= MAX_POINTS) return in;
        List<Vec3> out = new ArrayList<>(MAX_POINTS);
        double stride = (double) in.size() / MAX_POINTS;
        for (int k = 0; k < MAX_POINTS; k++) out.add(in.get((int) (k * stride)));
        return out;
    }
}
