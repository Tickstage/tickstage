package studio.combat.sim;

import studio.combat.model.Vec3;

/**
 * External input applied at the start of {@code tick}, before scheduled events and policies.
 * Actor inputs carry a {@link Decision}; director inputs carry a {@link Director} operation.
 */
public record Input(int tick, String actor, Decision decision, Director director, String note, ExternalDamage damage) {
    public Input(int tick, String actor, Decision decision, Director director, String note) {
        this(tick, actor, decision, director, note, null);
    }

    public record ExternalDamage(String target, double amount) {}

    public static Input externalDamage(int tick, String actor, String target, double amount, String note) {
        return new Input(tick, actor, null, null, note, new ExternalDamage(target, amount));
    }


    /** Director operations: switch phase, spawn a template, emit a presentation cue, or change an actor's control mode. */
    public record Director(String op, String actor, String phase, String template, Vec3 pos, String team, String control, String fx) {}

    public static Input actor(int tick, String actor, Decision d) { return new Input(tick, actor, d, null, null); }

    public static Input director(int tick, Director d) { return new Input(tick, d.actor(), null, d, null); }
}
