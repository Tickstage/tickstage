package studio.combat.ai.api;

import java.util.List;
import java.util.Map;
import studio.combat.ai.json.J;

/**
 * 自己的技能（自己当然知道自己的冷却）。kind 由规则层定义，库只把它当标签：
 * damage / heal / shield / taunt / summon / ground_hazard / self_hazard / aoe_heal / dash 等。
 * targetType: enemy / ally / self / ground。
 */
public record SkillView(String id, String name, String kind, String targetType, double range, int castTicks,
                        int cooldownTicks, int cooldownRemaining, double power, double radius,
                        boolean requiresLos, List<String> tags) {

    public boolean ready() { return cooldownRemaining <= 0; }

    public boolean hasTag(String t) { return tags.contains(t) || kind.equals(t); }

    public Map<String, Object> toJson() {
        return J.map("id", id, "name", name, "kind", kind, "targetType", targetType, "range", range,
                "castTicks", castTicks, "cooldownTicks", cooldownTicks, "cooldownRemaining", cooldownRemaining,
                "power", power, "radius", radius, "requiresLos", requiresLos, "tags", tags);
    }

    public static SkillView fromJson(Map<String, Object> m) {
        return new SkillView(J.str(m, "id"), J.str(m, "name", ""), J.str(m, "kind"), J.str(m, "targetType", "enemy"),
                J.num(m, "range", 0), J.integer(m, "castTicks", 0), J.integer(m, "cooldownTicks", 0),
                J.integer(m, "cooldownRemaining", 0), J.num(m, "power", 0), J.num(m, "radius", 0),
                J.bool(m, "requiresLos", false), J.strings(m, "tags"));
    }
}
