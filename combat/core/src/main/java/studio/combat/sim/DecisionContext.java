package studio.combat.sim;

/** What a policy may see: itself, a read-only world, the tick, and its private seeded random stream. */
public record DecisionContext(int tick, ActorView self, WorldView world, Rng rng) {}
