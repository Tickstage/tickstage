package studio.combat.ai.api;

import java.util.Map;
import studio.combat.ai.json.J;

/**
 * 规则层对上一个意图的裁决。status: accepted / rejected / completed / interrupted。
 * option 为产生该意图的候选标签（option@target），用于惯性加成。
 * reason 为原因码，例如 cooldown、out_of_range、no_line_of_sight、target_dead、blocked、busy。
 */
public record IntentResult(int tick, String option, String intent, String status, String reason) {
    public static final IntentResult NONE = new IntentResult(-1, null, "none", "none", null);

    public boolean rejected() { return "rejected".equals(status); }

    public Map<String, Object> toJson() {
        return J.map("tick", tick, "option", option, "intent", intent, "status", status, "reason", reason);
    }

    public static IntentResult fromJson(Map<String, Object> m) {
        return new IntentResult(J.integer(m, "tick", -1), J.str(m, "option", null), J.str(m, "intent", "none"), J.str(m, "status", "none"),
                J.str(m, "reason", null));
    }
}
