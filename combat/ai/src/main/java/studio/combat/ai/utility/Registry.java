package studio.combat.ai.utility;

import java.util.Map;
import java.util.TreeMap;
import java.util.function.Function;
import java.util.function.ToDoubleFunction;

/**
 * 扩展注册表：自定义行为工厂、条件、事实。实例级（非静态），并行实验之间互不干扰。
 */
public final class Registry {
    private final Map<String, Function<Map<String, Object>, Behavior>> behaviors = new TreeMap<>();
    private final Map<String, Condition> conditions = new TreeMap<>();
    private final Map<String, ToDoubleFunction<EvalContext>> facts = new TreeMap<>();

    public static Registry withBuiltins() {
        Registry r = new Registry();
        Behaviors.registerBuiltins(r);
        return r;
    }

    public Registry behavior(String name, Function<Map<String, Object>, Behavior> factory) {
        behaviors.put(name, factory);
        return this;
    }

    public Registry condition(String name, Condition c) {
        conditions.put(name, c);
        return this;
    }

    public Registry fact(String name, ToDoubleFunction<EvalContext> f) {
        facts.put(name, f);
        return this;
    }

    public Function<Map<String, Object>, Behavior> behaviorFactory(String name) { return behaviors.get(name); }

    public Condition condition(String name) { return conditions.get(name); }

    public ToDoubleFunction<EvalContext> fact(String name) { return facts.get(name); }
}
