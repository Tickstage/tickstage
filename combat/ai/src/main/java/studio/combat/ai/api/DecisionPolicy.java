package studio.combat.ai.api;

@FunctionalInterface
public interface DecisionPolicy {
    Decision decide(Observation obs, DecisionContext ctx);
}
