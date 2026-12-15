package studio.combat.sim;

import studio.combat.model.Vec3;

/**
 * Externally authoritative position and facing of one actor at the start of {@code tick} (player or director takeover).
 * Applied before that tick's inputs; see {@link Simulation#submitPose}. {@code pos.y} is projected onto the arena floor.
 */
public record Pose(int tick, String actor, Vec3 pos, double yaw) {}
