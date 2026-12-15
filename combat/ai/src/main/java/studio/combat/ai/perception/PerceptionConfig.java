package studio.combat.ai.perception;

import java.util.Map;
import studio.combat.ai.json.J;

/**
 * 感知参数。
 * viewRange/fovDeg/requireLineOfSight：视觉；hearingRange：近身 360° 感知（不需视线）；
 * reactionDelayTicks：观察的是 tick − 延迟 时刻的世界；memoryTicks：看不见后记住最后位置多久；
 * hazardRange：能注意到多远的地面预警；shareSightings：把看到的敌人写到本队黑板；
 * alliesAlwaysKnown：队友位置/血量经由队伍界面总是已知。
 */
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
