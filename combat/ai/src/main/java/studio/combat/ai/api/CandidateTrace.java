package studio.combat.ai.api;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.json.J;

/**
 * 一个候选（行为 × 目标）的完整评分记录。rejectReason 非空表示被条件或可行性检查拒绝。
 * score = weight × 补偿后的考量乘积 × 偏好乘数 ×（1+噪声）。
 */
public record CandidateTrace(String optionId, String target, String intent, double weight, double base,
                             Map<String, Double> multipliers, double noise, double score,
                             List<Map<String, Object>> considerations, List<Map<String, Object>> conditions,
                             String rejectReason, String rejectDetail) {

    public boolean rejected() { return rejectReason != null; }

    public String label() { return target == null ? optionId : optionId + "@" + target; }

    public Map<String, Object> toJson() {
        return J.map("option", optionId, "target", target, "intent", intent, "weight", weight, "base", base,
                "multipliers", multipliers.isEmpty() ? null : new TreeMap<>(multipliers), "noise", noise,
                "score", score, "considerations", considerations.isEmpty() ? null : considerations,
                "conditions", conditions.isEmpty() ? null : conditions, "rejectReason", rejectReason,
                "rejectDetail", rejectDetail);
    }

    @SuppressWarnings("unchecked")
    public static CandidateTrace fromJson(Map<String, Object> m) {
        Map<String, Double> mult = new TreeMap<>();
        J.objOr(m, "multipliers").forEach((k, v) -> mult.put(k, ((Number) v).doubleValue()));
        List<Map<String, Object>> cons = new ArrayList<>();
        for (Object o : J.arrOr(m, "considerations")) cons.add((Map<String, Object>) o);
        List<Map<String, Object>> conds = new ArrayList<>();
        for (Object o : J.arrOr(m, "conditions")) conds.add((Map<String, Object>) o);
        return new CandidateTrace(J.str(m, "option"), J.str(m, "target", null), J.str(m, "intent", ""),
                J.num(m, "weight", 0), J.num(m, "base", 0), mult, J.num(m, "noise", 0), J.num(m, "score", 0),
                cons, conds, J.str(m, "rejectReason", null), J.str(m, "rejectDetail", null));
    }
}
