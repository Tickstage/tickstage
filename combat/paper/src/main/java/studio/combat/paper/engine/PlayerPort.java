package studio.combat.paper.engine;

import java.util.UUID;

public interface PlayerPort {
    Pose pose(UUID player);

    String name(UUID player);

    void message(UUID player, String text);

    void actionBar(UUID player, String text);

    record Pose(String world, double x, double y, double z, float yaw, double eyeY, double lookX, double lookY, double lookZ, boolean dead) {}
}
