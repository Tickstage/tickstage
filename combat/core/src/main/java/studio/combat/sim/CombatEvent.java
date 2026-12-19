package studio.combat.sim;

import studio.combat.model.Vec3;

import java.util.Map;

public record CombatEvent(int tick, long seq, String type, String actor, String target, String ability, Vec3 pos, Map<String, Object> data) {}
