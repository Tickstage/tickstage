package studio.combat.paper.engine;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * 一局角色表现层的分项计时：只在主线程用 {@link System#nanoTime()} 累加，每 tick 不分配对象、不输出日志，
 * 局结束时由 Stage 调 {@link #report()} 输出一行。说明见 {@code docs/actor-performance.md}。
 *
 * <p>顶层项（Stage 入口）互不重叠，之和为本 tick 的表现层耗时（{@code stageMs}）；子项是顶层
 * {@code modelSpawn}/{@code modelUpdate} 与 {@code blockSpawn}/{@code blockUpdate} 的拆分，彼此可能嵌套
 * （{@code plateInit}、{@code partsInit} ⊂ {@code entityInit}）。
 * {@code spanMs} 为本 tick {@code beginTick} 到最后一次 Stage 调用结束的跨度，减去 {@code stageMs} 即同一 render 内
 * Presenter/FxRouter 的耗时下界；模拟 step 不在其中。
 */
public final class ActorPerf {
    public enum Phase {
        MODEL_SPAWN("modelSpawn"), MODEL_UPDATE("modelUpdate"), BLOCK_SPAWN("blockSpawn"), BLOCK_UPDATE("blockUpdate"),
        REMOVE("remove"), PARTICLES("particles"), SOUND("sound"),
        BIND("bind"), DECIDE("decide"), ENTITY_INIT("entityInit"), PLATE_INIT("plateInit"), PARTS_INIT("partsInit"),
        FIRST_APPLY("firstApply"), APPLY("apply"), RESPAWN("respawn"),
        // 方块外观子项，拆分 blockSpawn（补建时属于 blockUpdate）。只能追加在末尾：top() 按序号判断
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

    /** 本类加载以来的第几局（1 = 插件启用后的首局，冷 JVM 路径）。 */
    public int ordinal() { return ordinal; }

    public int renders() { return render; }

    /** Stage 构造期（render 计时之外）：构造总耗时与其中读取/校验角色包的耗时。 */
    public void outsideRender(long constructNs, long packLoadNs, boolean packFresh) {
        this.constructNs = constructNs;
        this.packLoadNs = packLoadNs;
        this.packFresh = packFresh;
    }

    /** 每次 render 开始时调用；参数为上一 tick 的新建实体数与粒子数（Stage 自己的计数）。 */
    public void beginTick(int prevCreated, int prevParticles) {
        closeTick(prevCreated, prevParticles);
        render++;
        open = true;
        tickStart = System.nanoTime();
        tickEnd = tickStart;
    }

    /** 记录从 {@code startNs} 到现在的一段；返回结束时刻。 */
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

    /** 记录一个角色的整次生成（前 {@value #SPAWN_LOG} 个）。 */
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
        // 跨度至少覆盖本 tick 的顶层耗时之和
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

    /** 结束统计并生成报告（之后不应再调用 {@link #beginTick}）。{@code extra} 中的项原样并入。 */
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
