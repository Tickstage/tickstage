package studio.combat.sim;

import studio.combat.model.Vec3;

public record Pose(int tick, String actor, Vec3 pos, double yaw) {}
