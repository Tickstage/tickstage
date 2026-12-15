package studio.combat.sim;

import studio.combat.model.Vec3;

import java.util.Map;

/**
 * Presentation event. {@code type} is one of the replay event types (cast, charge, release, interrupt, recover,
 * telegraph, area, cancel, projectile, hit, heal, shield, status, phase, death, spawn, despawn, displace, cue,
 * reject, decision). {@code data} holds type-specific fields in a stable order.
 */
public record CombatEvent(int tick, long seq, String type, String actor, String target, String ability, Vec3 pos, Map<String, Object> data) {}
