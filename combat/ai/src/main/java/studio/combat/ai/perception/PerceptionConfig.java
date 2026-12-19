package studio.combat.ai.perception;

import java.util.Map;
import studio.combat.ai.json.J;

public record PerceptionConfig(double viewRange, double fovDeg, double hearingRange, boolean requireLineOfSight,
                               int reactionDelayTicks, int memoryTicks, double hazardRange, boolean shareSightings,
                               boolean alliesAlwaysKnown) {

    public static final int MAX_REACTION_DELAY = 200;
    public static final PerceptionConfig DEFAULT = new PerceptionConfig(24, 160, 3, true, 6, 100, 20, true, true);

    public PerceptionConfig {
        viewRange = Math.max(0, Math.min(512, viewRange));
        fovDeg = Math.max(0, Math.min(360, fovDeg));
        hearingRange = Math.max(0, Math.min(viewRange, hearingRange));
        reactionDelayTicks = Math.max(0, Math.min(MAX_REACTION_DELAY, reactionDelayTicks));
        memoryTicks = Math.max(0, Math.min(72000, memoryTicks));
        hazardRange = Math.max(0, Math.min(512, hazardRange));
    }

    public static PerceptionConfig fromJson(Map<String, Object> m) {
        PerceptionConfig d = DEFAULT;
        return new PerceptionConfig(J.num(m, "viewRange", d.viewRange), J.num(m, "fovDeg", d.fovDeg),
                J.num(m, "hearingRange", d.hearingRange), J.bool(m, "requireLineOfSight", d.requireLineOfSight),
                J.integer(m, "reactionDelayTicks", d.reactionDelayTicks), J.integer(m, "memoryTicks", d.memoryTicks),
                J.num(m, "hazardRange", d.hazardRange), J.bool(m, "shareSightings", d.shareSightings),
                J.bool(m, "alliesAlwaysKnown", d.alliesAlwaysKnown));
    }

    public Map<String, Object> toJson() {
        return J.map("viewRange", viewRange, "fovDeg", fovDeg, "hearingRange", hearingRange,
                "requireLineOfSight", requireLineOfSight, "reactionDelayTicks", reactionDelayTicks,
                "memoryTicks", memoryTicks, "hazardRange", hazardRange, "shareSightings", shareSightings,
                "alliesAlwaysKnown", alliesAlwaysKnown);
    }
}
