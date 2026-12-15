package studio.combat.sim;

/**
 * Pluggable brain. Called for an actor at most once per decision interval while it is alive and not stunned or
 * transitioning (also during windup/charge, where only Hold/Release/Stop are legal). Must be a pure function of
 * the context: read the world only through {@link WorldView}, draw randomness only from {@link DecisionContext#rng()}.
 */
@FunctionalInterface
public interface DecisionPolicy {
    Decision decide(DecisionContext ctx);
}
