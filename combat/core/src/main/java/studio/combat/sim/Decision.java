package studio.combat.sim;

import studio.combat.model.Vec3;

/**
 * An intent from a {@link DecisionPolicy} or an external {@link Input}. Intents are requests: the simulation
 * checks every one with the same legality rules and emits a {@code reject} event instead of applying an illegal one.
 * {@code reason} is free text kept for explainable replays.
 */
public sealed interface Decision {
    String reason();
    String kind();

    record Cast(String ability, String target, Vec3 point, String reason) implements Decision { public String kind() { return "cast"; } }
    /** Walk toward {@code point}; {@code face} (optional actor id) keeps the actor turned toward someone. */
    record Move(Vec3 point, String face, String reason) implements Decision { public String kind() { return "move"; } }
    record Hold(String face, String reason) implements Decision { public String kind() { return "hold"; } }
    /** End the charge stage of the current cast early (must have held at least charge.minTicks). */
    record Release(String reason) implements Decision { public String kind() { return "release"; } }
    /** Abort own windup/charge (emits interrupt with reason "stopped"). */
    record Stop(String reason) implements Decision { public String kind() { return "stop"; } }

    static Decision cast(String ability, String target, String reason) { return new Cast(ability, target, null, reason); }
    static Decision castAt(String ability, Vec3 point, String reason) { return new Cast(ability, null, point, reason); }
    static Decision move(Vec3 point, String face, String reason) { return new Move(point, face, reason); }
    static Decision hold(String face, String reason) { return new Hold(face, reason); }
    static Decision release(String reason) { return new Release(reason); }
    static Decision stop(String reason) { return new Stop(reason); }
}
