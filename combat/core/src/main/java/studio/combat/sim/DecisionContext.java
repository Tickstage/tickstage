package studio.combat.sim;

public record DecisionContext(int tick, ActorView self, WorldView world, Rng rng) {}
