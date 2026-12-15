package studio.combat.ai.utility;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import studio.combat.ai.json.J;
import studio.combat.ai.json.JsonException;

/**
 * 一个可选行为：action（行为类型 + 参数）、目标枚举、条件、考量、权重、黑板认领模板。
 * 选项之间没有顺序，谁执行完全由当次打分决定。
 */
public record OptionSpec(String id, double weight, String actionType, Map<String, Object> action, String skillId,
                         String targets, List<Condition> conditions, List<Consideration> considerations,
                         String claim, int claimTtlTicks, Behavior behavior, List<String> tags) {

    public static final String[] TARGET_KINDS = {"none", "self", "enemies", "visibleEnemies", "allies",
            "alliesAndSelf", "boss", "adds"};

    public static OptionSpec fromJson(Map<String, Object> m, Registry reg) {
        String id = J.str(m, "id");
        Map<String, Object> action = J.obj(m.get("action"), id + ".action");
        String type = J.str(action, "type");
        var factory = reg.behaviorFactory(type);
        if (factory == null) throw new JsonException("option '" + id + "': unknown action type '" + type + "'");
        List<Condition> conds = new ArrayList<>();
        for (Object o : J.arrOr(m, "conditions")) conds.add(Condition.fromJson(o, reg));
        List<Consideration> cons = new ArrayList<>();
        for (Object o : J.arrOr(m, "considerations")) cons.add(Consideration.fromJson(J.obj(o, id + ".consideration")));
        String targets = J.str(m, "targets", "none");
        if (!List.of(TARGET_KINDS).contains(targets)) throw new JsonException("option '" + id + "': bad targets '" + targets + "'");
        Behavior b;
        try {
            b = factory.apply(action);
        } catch (RuntimeException e) {
            throw new JsonException("option '" + id + "': " + e.getMessage());
        }
        return new OptionSpec(id, J.num(m, "weight", 1.0), type, action, J.str(action, "skill", null), targets,
                List.copyOf(conds), List.copyOf(cons), J.str(m, "claim", null), J.integer(m, "claimTtlTicks", 20), b,
                J.strings(m, "tags"));
    }
}
