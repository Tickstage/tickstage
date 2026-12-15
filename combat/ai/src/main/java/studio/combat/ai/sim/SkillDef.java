package studio.combat.ai.sim;

import java.util.List;
import java.util.Map;
import studio.combat.ai.api.SkillView;
import studio.combat.ai.json.J;
import studio.combat.ai.json.JsonException;

/**
 * 参考模拟器的技能定义（规则数据，不是 AI 数据）。
 * kind: damage | heal | aoe_heal | shield | taunt | summon | ground_hazard | self_hazard
 * 预警类技能在施放开始时发布地面预警，于 开始 + castTicks + hazardDelayTicks 爆发。
 */
public record SkillDef(String id, String name, String kind, String targetType, double range, int castTicks,
                       int cooldownTicks, double power, double radius, double innerRadius, String shape,
                       int hazardDelayTicks, int durationTicks, boolean requiresLos, String summonTemplate,
                       int summonCount, int summonMaxAlive, List<String> tags) {

    public static final List<String> KINDS = List.of("damage", "heal", "aoe_heal", "shield", "taunt", "summon",
            "ground_hazard", "self_hazard");

    public static SkillDef fromJson(String id, Map<String, Object> m) {
        String kind = J.str(m, "kind");
        if (!KINDS.contains(kind)) throw new JsonException("skill '" + id + "': unknown kind '" + kind + "'");
        String defTarget = switch (kind) {
            case "heal", "shield" -> "ally";
            case "aoe_heal", "summon", "self_hazard" -> "self";
            case "ground_hazard" -> "ground";
            default -> "enemy";
        };
        Map<String, Object> summon = J.objOr(m, "summon");
        return new SkillDef(id, J.str(m, "name", id), kind, J.str(m, "targetType", defTarget), J.num(m, "range", 0),
                Math.max(0, J.integer(m, "castTicks", 0)), Math.max(0, J.integer(m, "cooldownTicks", 0)),
                J.num(m, "power", 0), J.num(m, "radius", 0), J.num(m, "innerRadius", 0), J.str(m, "shape", "circle"),
                Math.max(0, J.integer(m, "hazardDelayTicks", 0)), J.integer(m, "durationTicks", 0),
                J.bool(m, "requiresLos", false), J.str(summon, "template", null), J.integer(summon, "count", 1),
                J.integer(summon, "maxAlive", 1), J.strings(m, "tags"));
    }

    public SkillView view(int cooldownRemaining) {
        return new SkillView(id, name, kind, targetType, range, castTicks, cooldownTicks, Math.max(0, cooldownRemaining),
                power, radius, requiresLos, tags);
    }
}
