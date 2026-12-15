package studio.combat.ai.api;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import studio.combat.ai.json.J;

/**
 * 一次决策的解释：感知时间（决策 tick 与感知 tick 分开）、职责、胜出候选、排名、被拒候选及原因码、
 * 反事实（备选需要多大的权重倍数才会胜出）、认领、失败原因。可选附带当时的完整观察，用于 whatif 重算。
 */
public record DecisionTrace(String actorId, String role, String policy, int tick, int perceivedTick, String duty,
                            Map<String, Object> perception, CandidateTrace chosen, List<CandidateTrace> ranked,
                            List<CandidateTrace> rejected, int candidatesTotal, int rejectedTotal,
                            List<Map<String, Object>> counterfactuals, List<String> claims, List<String> failures,
                            Map<String, Object> observation) {

    public DecisionTrace withObservation(Map<String, Object> obs) {
        return new DecisionTrace(actorId, role, policy, tick, perceivedTick, duty, perception, chosen, ranked,
                rejected, candidatesTotal, rejectedTotal, counterfactuals, claims, failures, obs);
    }

    public Map<String, Object> toJson() {
        List<Object> rk = new ArrayList<>();
        ranked.forEach(c -> rk.add(c.toJson()));
        List<Object> rj = new ArrayList<>();
        rejected.forEach(c -> rj.add(c.toJson()));
        return J.map("actor", actorId, "role", role, "policy", policy, "tick", tick, "perceivedTick", perceivedTick,
                "reactionDelay", tick - perceivedTick, "duty", duty, "perception", perception,
                "chosen", chosen == null ? null : chosen.toJson(), "ranked", rk, "rejected", rj,
                "candidatesTotal", candidatesTotal, "rejectedTotal", rejectedTotal,
                "counterfactuals", counterfactuals, "claims", claims, "failures", failures,
                "observation", observation);
    }

    @SuppressWarnings("unchecked")
    public static DecisionTrace fromJson(Map<String, Object> m) {
        List<CandidateTrace> rk = new ArrayList<>();
        for (Object o : J.arrOr(m, "ranked")) rk.add(CandidateTrace.fromJson(J.obj(o, "ranked")));
        List<CandidateTrace> rj = new ArrayList<>();
        for (Object o : J.arrOr(m, "rejected")) rj.add(CandidateTrace.fromJson(J.obj(o, "rejected")));
        List<Map<String, Object>> cf = new ArrayList<>();
        for (Object o : J.arrOr(m, "counterfactuals")) cf.add((Map<String, Object>) o);
        Object ch = m.get("chosen");
        return new DecisionTrace(J.str(m, "actor"), J.str(m, "role", ""), J.str(m, "policy", ""),
                J.integer(m, "tick", 0), J.integer(m, "perceivedTick", 0), J.str(m, "duty", null),
                J.objOr(m, "perception"), ch == null ? null : CandidateTrace.fromJson(J.obj(ch, "chosen")), rk, rj,
                J.integer(m, "candidatesTotal", 0), J.integer(m, "rejectedTotal", 0), cf, J.strings(m, "claims"),
                J.strings(m, "failures"), m.get("observation") == null ? null : J.obj(m.get("observation"), "observation"));
    }
}
