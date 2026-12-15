package studio.combat.paper.engine;

import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;

/** 每局性能统计：step 与渲染耗时（纳秒）、实体创建和粒子预算。 */
public final class SessionStats {
    private static final int RING = 1200;
    private final long[] stepRing = new long[RING];
    private final long[] renderRing = new long[RING];
    private int n;
    private long ticks, stepTotal, stepMax, renderTotal, renderMax, particlesTotal;
    private int maxCreatedPerTick, maxParticlesPerTick, overBudgetTicks;

    public void record(long stepNs, long renderNs, int created, int particles) {
        stepRing[n % RING] = stepNs;
        renderRing[n % RING] = renderNs;
        n++;
        ticks++;
        stepTotal += stepNs;
        renderTotal += renderNs;
        stepMax = Math.max(stepMax, stepNs);
        renderMax = Math.max(renderMax, renderNs);
        maxCreatedPerTick = Math.max(maxCreatedPerTick, created);
        maxParticlesPerTick = Math.max(maxParticlesPerTick, particles);
        particlesTotal += particles;
        if (stepNs + renderNs > 5_000_000) overBudgetTicks++;
    }

    public int maxCreatedPerTick() { return maxCreatedPerTick; }
    public int maxParticlesPerTick() { return maxParticlesPerTick; }
    public long ticks() { return ticks; }

    private static double ms(double ns) { return Math.round(ns / 1e3) / 1e3; }

    private double p95(long[] ring) {
        int len = (int) Math.min(n, RING);
        if (len == 0) return 0;
        long[] c = Arrays.copyOf(ring, len);
        Arrays.sort(c);
        return c[Math.min(len - 1, (int) Math.ceil(len * 0.95) - 1)];
    }

    public Map<String, Object> toJson() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ticks", ticks);
        m.put("stepMsAvg", ticks == 0 ? 0 : ms((double) stepTotal / ticks));
        m.put("stepMsP95", ms(p95(stepRing)));
        m.put("stepMsMax", ms(stepMax));
        m.put("renderMsAvg", ticks == 0 ? 0 : ms((double) renderTotal / ticks));
        m.put("renderMsP95", ms(p95(renderRing)));
        m.put("renderMsMax", ms(renderMax));
        m.put("ticksOver5ms", overBudgetTicks);
        m.put("maxEntitiesCreatedPerTick", maxCreatedPerTick);
        m.put("maxParticlesPerTick", maxParticlesPerTick);
        m.put("particlesTotal", particlesTotal);
        return m;
    }
}
