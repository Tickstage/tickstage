package studio.combat.paper.engine;

import studio.combat.model.Vec3;

/**
 * 场景坐标 ↔ 服务器世界坐标：只做平移，场地中心 {@code center} 对齐到控制台指定的原点 {@code (ox, oy, oz)}。
 * 两边的 yaw 约定相同（Minecraft yaw），因此朝向原样传递。
 */
public record SceneTransform(String world, double ox, double oy, double oz, Vec3 center) {

    public double[] toWorld(Vec3 p) {
        return new double[]{ox + (p.x() - center.x()), oy + (p.y() - center.y()), oz + (p.z() - center.z())};
    }

    public double[] toWorld(double sx, double sy, double sz) {
        return new double[]{ox + (sx - center.x()), oy + (sy - center.y()), oz + (sz - center.z())};
    }

    public Vec3 toScene(double wx, double wy, double wz) {
        return new Vec3(center.x() + (wx - ox), center.y() + (wy - oy), center.z() + (wz - oz));
    }
}
