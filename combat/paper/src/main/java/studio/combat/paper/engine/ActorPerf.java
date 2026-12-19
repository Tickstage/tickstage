package studio.combat.paper.engine;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicInteger;

public final class ActorPerf {
    public enum Phase {
        MODEL_SPAWN("modelSpawn"), MODEL_UPDATE("modelUpdate"), BLOCK_SPAWN("blockSpawn"), BLOCK_UPDATE("blockUpdate"),
        REMOVE("remove"), PARTICLES("particles"), SOUND("sound"),
        BIND("bind"), DECIDE("decide"), ENTITY_INIT("entityInit"), PLATE_INIT("plateInit"), PARTS_INIT("partsInit"),
        FIRST_APPLY("firstApply"), APPLY("apply"), RESPAWN("respawn"),
        BLOCK_RESOLVE("blockResolve"), BLOCK_STATE("blockState"), BLOCK_ENTITY("blockEntity"), BLOCK_PLATE("blockPlate"),
        BLOCK_FIRST_APPLY("blockFirstApply");

        final String key;

        Phase(String key) { this.key = key; }

        boolean top() { return ordinal() <= SOUND.ordinal(); }
    }

    static final int TOP = 5, EARLY = 40, SPAWN_LOG = 16;
    private static final Phase[] PHASES = Phase.values();
    private static final AtomicInteger SEQ = new AtomicInteger();

    private final int ordinal = SEQ.incrementAndGet();
    private final long[] total = new long[PHASES.length], max = new long[PHASES.length], tickNs = new long[PHASES.length];
    private final int[] count = new int[PHASES.length], maxAt = new int[PHASES.length];
    private final long[][] topPhases = new long[TOP][];
    private final long[] topSpan = new long[TOP], topStage = new long[TOP];
    private final int[] topRender = new int[TOP], topCreated = new int[TOP], topParticles = new int[TOP];
    private int tops;
    private final List<Object> spawns = new ArrayList<>();
    private int render;
    private boolean open;
    private long tickStart, tickEnd, earlyStage, earlySpan, earlyMaxSpan, stageTotal, stageMax;
    private int stageMaxAt;
    private long constructNs, packLoadNs;
    private boolean packFresh;

    public int ordinal() { return ordinal; }

    public int renders() { return render; }

    public void outsideRender(long constructNs, long packLoadNs, boolean packFresh) {
        this.constructNs = constructNs;
        this.packLoadNs = packLoadNs;
        this.packFresh = packFresh;
    }

    public void beginTick(int prevCreated, int prevParticles) {
        closeTick(prevCreated, prevParticles);
        render++;
        open = true;
        tickStart = System.nanoTime();
        tickEnd = tickStart;
    }

    public long add(Phase p, long startNs) {
        long end = System.nanoTime();
        long d = end - startNs;
        int i = p.ordinal();
        total[i] += d;
        count[i]++;
        tickNs[i] += d;
        if (d > max[i]) {
            max[i] = d;
            maxAt[i] = render;
        }
        if (p.top()) tickEnd = end;
        return end;
    }

    public void spawned(String id, long ns, int entities, boolean model) {
        if (spawns.size() >= SPAWN_LOG) return;
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("id", id);
        m.put("render", render);
        m.put("ms", ms(ns));
        m.put("entities", entities);
        m.put("look", model ? "rig" : "block");
        spawns.add(m);
    }

    private void closeTick(int created, int particles) {
        if (!open) return;
        open = false;
        long stage = 0;
        for (Phase p : PHASES) if (p.top()) stage += tickNs[p.ordinal()];
        long span = Math.max(stage, tickEnd - tickStart);
        stageTotal += stage;
        if (stage > stageMax) {
            stageMax = stage;
            stageMaxAt = render;
        }
        if (render <= EARLY) {
            earlyStage += stage;
            earlySpan += span;
            earlyMaxSpan = Math.max(earlyMaxSpan, span);
        }
        int slot = -1;
        if (tops < TOP) slot = tops++;
        else {
            int min = 0;
            for (int k = 1; k < TOP; k++) if (topSpan[k] < topSpan[min]) min = k;
            if (span > topSpan[min]) slot = min;
        }
        if (slot >= 0) {
            if (topPhases[slot] == null) topPhases[slot] = new long[PHASES.length];
            System.arraycopy(tickNs, 0, topPhases[slot], 0, PHASES.length);
            topSpan[slot] = span;
            topStage[slot] = stage;
            topRender[slot] = render;
            topCreated[slot] = created;
            topParticles[slot] = particles;
        }
        java.util.Arrays.fill(tickNs, 0);
    }

    public Map<String, Object> report(int lastCreated, int lastParticles, Map<String, Object> extra) {
        closeTick(lastCreated, lastParticles);
        Map<String, Object> r = new LinkedHashMap<>();
        r.put("jvmSession", ordinal);
        r.put("renders", render);
        Map<String, Object> out = new LinkedHashMap<>();
        out.put("constructMs", ms(constructNs));
        out.put("packLoadMs", ms(packLoadNs));
        out.put("packParsed", packFresh);
        r.put("outsideRender", out);
        r.put("stageMsTotal", ms(stageTotal));
        r.put("stageMsMax", ms(stageMax));
        r.put("stageMaxAtRender", stageMaxAt);
        Map<String, Object> early = new LinkedHashMap<>();
        early.put("renders", Math.min(render, EARLY));
        early.put("stageMs", ms(earlyStage));
        early.put("spanMs", ms(earlySpan));
        early.put("spanMsMax", ms(earlyMaxSpan));
        r.put("early", early);
        Map<String, Object> phases = new LinkedHashMap<>();
        for (Phase p : PHASES) {
            int i = p.ordinal();
            if (count[i] == 0) continue;
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("n", count[i]);
            m.put("totalMs", ms(total[i]));
            m.put("maxMs", ms(max[i]));
            m.put("maxAtRender", maxAt[i]);
            phases.put(p.key, m);
        }
        r.put("phases", phases);
        Integer[] order = new Integer[tops];
        for (int k = 0; k < tops; k++) order[k] = k;
        java.util.Arrays.sort(order, (a, b) -> Long.compare(topSpan[b], topSpan[a]));
        List<Object> slow = new ArrayList<>();
        for (int k : order) {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("render", topRender[k]);
            m.put("spanMs", ms(topSpan[k]));
            m.put("stageMs", ms(topStage[k]));
            m.put("created", topCreated[k]);
            m.put("particles", topParticles[k]);
            Map<String, Object> ph = new LinkedHashMap<>();
            for (Phase p : PHASES) if (topPhases[k][p.ordinal()] > 0) ph.put(p.key, ms(topPhases[k][p.ordinal()]));
            m.put("phases", ph);
            slow.add(m);
        }
        r.put("slowest", slow);
        r.put("spawns", List.copyOf(spawns));
        if (extra != null) r.putAll(extra);
        return r;
    }

    static double ms(long ns) { return Math.round(ns / 1e3) / 1e3; }
}
