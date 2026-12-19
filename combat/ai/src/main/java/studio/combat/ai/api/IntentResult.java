package studio.combat.ai.api;

import java.util.Map;
import studio.combat.ai.json.J;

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
