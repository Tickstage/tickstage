package studio.combat.ai.api;

import java.util.Map;
import studio.combat.ai.json.J;

/**
 * 上限保护。超限时给出明确原因码（如 candidate_cap、path_budget_exceeded、max_ticks），不抛异常、不卡死。
 */
public record Limits(int maxTicks, int maxActors, int maxCandidates, int maxPathExpansions,
                     int maxTraceCandidates, int maxHazards, int maxSummons, int maxPathSearchesPerDecision) {

    public static final int HARD_MAX_TICKS = 72000;
    public static final Limits DEFAULT = new Limits(6000, 64, 256, 6000, 24, 128, 16, 24);

    public Limits {
        maxTicks = clamp(maxTicks, 1, HARD_MAX_TICKS);
        maxActors = clamp(maxActors, 1, 256);
        maxCandidates = clamp(maxCandidates, 1, 4096);
        maxPathExpansions = clamp(maxPathExpansions, 16, 262144);
        maxTraceCandidates = clamp(maxTraceCandidates, 0, 512);
        maxHazards = clamp(maxHazards, 1, 4096);
        maxSummons = clamp(maxSummons, 0, 256);
        maxPathSearchesPerDecision = clamp(maxPathSearchesPerDecision, 1, 1024);
    }

    private static int clamp(int v, int lo, int hi) { return Math.max(lo, Math.min(hi, v)); }

    public Limits withMaxTicks(int t) {
        return new Limits(t, maxActors, maxCandidates, maxPathExpansions, maxTraceCandidates, maxHazards, maxSummons,
                maxPathSearchesPerDecision);
    }

    public static Limits fromJson(Map<String, Object> m) {
        Limits d = DEFAULT;
        return new Limits(J.integer(m, "maxTicks", d.maxTicks), J.integer(m, "maxActors", d.maxActors),
                J.integer(m, "maxCandidates", d.maxCandidates), J.integer(m, "maxPathExpansions", d.maxPathExpansions),
                J.integer(m, "maxTraceCandidates", d.maxTraceCandidates), J.integer(m, "maxHazards", d.maxHazards),
                J.integer(m, "maxSummons", d.maxSummons),
                J.integer(m, "maxPathSearchesPerDecision", d.maxPathSearchesPerDecision));
    }

    public Map<String, Object> toJson() {
        return J.map("maxTicks", maxTicks, "maxActors", maxActors, "maxCandidates", maxCandidates,
                "maxPathExpansions", maxPathExpansions, "maxTraceCandidates", maxTraceCandidates,
                "maxHazards", maxHazards, "maxSummons", maxSummons,
                "maxPathSearchesPerDecision", maxPathSearchesPerDecision);
    }
}
