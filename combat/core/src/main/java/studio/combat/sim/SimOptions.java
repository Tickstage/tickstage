package studio.combat.sim;

/**
 * @param seed            overrides the encounter seed when non-null
 * @param explain         emit {@code decision} events whenever an actor's choice changes
 * @param maxActors       hard cap on simultaneously existing actors (spawns beyond are rejected)
 * @param maxRejections   rejections kept in the outcome (all are still counted and emitted as events)
 */
public record SimOptions(Long seed, boolean explain, int maxActors, int maxRejections) {
    public static SimOptions defaults() { return new SimOptions(null, true, 256, 200); }
    public SimOptions withSeed(long s) { return new SimOptions(s, explain, maxActors, maxRejections); }
    public SimOptions withExplain(boolean e) { return new SimOptions(seed, e, maxActors, maxRejections); }
}
