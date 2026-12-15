package studio.combat.ai.utility;

import java.util.List;
import studio.combat.ai.api.Intent;
import studio.combat.ai.api.PerceivedActor;

/**
 * 行为（自定义扩展点）。Utility 推理负责条件、打分、排序；行为只负责：
 * 1) 可选地枚举自己的候选目标；2) 把胜出的候选落成一个意图，或说明为什么做不到。
 * 行为只能读 EvalContext（即观察），只能返回意图，不能改世界。
 */
public interface Behavior {

    record Plan(Intent intent, String failReason, String failDetail) {
        public static Plan ok(Intent intent) { return new Plan(intent, null, null); }
        public static Plan fail(String reason, String detail) { return new Plan(null, reason, detail); }
        public boolean ok() { return intent != null; }
    }

    /** 返回 null 表示使用选项上声明的 targets 枚举。 */
    default List<PerceivedActor> targets(EvalContext base) { return null; }

    Plan plan(EvalContext ctx);

    /** 用于追踪的简短描述。 */
    default String describe(EvalContext ctx) { return getClass().getSimpleName(); }
}
