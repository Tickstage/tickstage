package studio.combat.ai.utility;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.json.J;
import studio.combat.ai.json.JsonException;
import studio.combat.ai.perception.PerceptionConfig;

/**
 * 智能体档案（纯数据，可由创作智能体编写）：熟练度、感知、导航、偏好、选项。
 * skillLevel 预设（novice/veteran/master）提供默认值，显式字段覆盖预设。
 */
public record AgentProfile(String id, String role, String skillLevel, double proficiency, double noiseScale,
                           double blunderRate, double inertia, int thinkIntervalTicks, PerceptionConfig perception,
                           Nav nav, Map<String, Double> castPreferences, Map<String, Double> targetPreferences,
                           double focusBonus, boolean castSafetyCheck, List<OptionSpec> options,
                           Map<String, Object> source) {

    /** 导航：危险格附加代价、预警前瞻 tick、安全边距、紧迫窗口。 */
    public record Nav(double hazardPenalty, int hazardLookaheadTicks, double dangerMargin, int urgencyWindowTicks) {
        public static Nav fromJson(Map<String, Object> m) {
            return new Nav(J.num(m, "hazardPenalty", 30), J.integer(m, "hazardLookaheadTicks", 80),
                    J.num(m, "dangerMargin", 0.6), Math.max(1, J.integer(m, "urgencyWindowTicks", 40)));
        }
    }

    private record Preset(double proficiency, int reactionDelay, int think, double noise, double blunder) {}

    private static Preset preset(String level) {
        return switch (level) {
            case "novice" -> new Preset(0.35, 14, 10, 0.45, 0.25);
            case "veteran" -> new Preset(0.75, 6, 5, 0.25, 0.08);
            case "master" -> new Preset(0.95, 3, 3, 0.10, 0.0);
            default -> throw new JsonException("unknown skillLevel '" + level + "' (novice|veteran|master)");
        };
    }

    public static AgentProfile fromJson(Map<String, Object> m, Registry reg) {
        String level = J.str(m, "skillLevel", "veteran");
        Preset p = preset(level);
        Map<String, Object> per = new TreeMap<>(J.objOr(m, "perception"));
        per.putIfAbsent("reactionDelayTicks", (double) p.reactionDelay);
        List<OptionSpec> opts = new ArrayList<>();
        for (Object o : J.arrOr(m, "options")) opts.add(OptionSpec.fromJson(J.obj(o, "option"), reg));
        if (opts.isEmpty()) throw new JsonException("profile '" + J.str(m, "id", "?") + "' has no options");
        java.util.Set<String> ids = new java.util.HashSet<>();
        for (OptionSpec o : opts) if (!ids.add(o.id())) throw new JsonException("duplicate option id '" + o.id() + "'");
        double prof = J.num(m, "proficiency", p.proficiency);
        if (prof < 0 || prof > 1) throw new JsonException("proficiency must be in [0,1]");
        return new AgentProfile(J.str(m, "id", "profile"), J.str(m, "role", ""), level, prof,
                J.num(m, "noiseScale", p.noise), J.num(m, "blunderRate", p.blunder), J.num(m, "inertia", 0.15),
                Math.max(1, Math.min(200, J.integer(m, "thinkIntervalTicks", p.think))),
                PerceptionConfig.fromJson(per), Nav.fromJson(J.objOr(m, "navigation")),
                doubles(J.objOr(m, "castPreferences")), doubles(J.objOr(m, "targetPreferences")),
                J.num(m, "focusBonus", 1.0), J.bool(m, "castSafetyCheck", true), List.copyOf(opts), m);
    }

    private static Map<String, Double> doubles(Map<String, Object> m) {
        Map<String, Double> out = new TreeMap<>();
        m.forEach((k, v) -> out.put(k, ((Number) v).doubleValue()));
        return out;
    }
}
