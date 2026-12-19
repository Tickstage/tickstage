package studio.fx.player.runtime;

public record AnchorPose(String world, double x, double y, double z, float yaw) {
    public double[] toWorld(double lx, double ly, double lz, boolean followYaw) {
        if (!followYaw) {
            return new double[] {x + lx, y + ly, z + lz};
        }
        double r = Math.toRadians(yaw);
        double c = Math.cos(r), s = Math.sin(r);
        return new double[] {x + lx * c - lz * s, y + ly, z + lx * s + lz * c};
    }

    public boolean samePlace(AnchorPose o, boolean withYaw) {
        return o != null && world.equals(o.world) && x == o.x && y == o.y && z == o.z && (!withYaw || yaw == o.yaw);
    }
}
