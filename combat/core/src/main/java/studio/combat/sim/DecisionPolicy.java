package studio.combat.sim;

@FunctionalInterface
public interface DecisionPolicy {
    Decision decide(DecisionContext ctx);
}
