package studio.combat.ai.api;

/**
 * 决策策略：观察快照 -> 意图。实现必须是纯函数式的：只读 obs 与 ctx，不得持有世界引用。
 * 同一 obs + 同一随机源必须得到同一结果（库内置实现满足这一点）。
 */
@FunctionalInterface
public interface DecisionPolicy {
    Decision decide(Observation obs, DecisionContext ctx);
}
