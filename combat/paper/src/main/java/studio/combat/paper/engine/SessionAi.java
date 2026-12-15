package studio.combat.paper.engine;

import studio.combat.ai.bridge.runtime.RuntimeConfig;
import studio.combat.ai.bridge.runtime.StudioAiHost;
import studio.combat.sim.ActorView;
import studio.combat.sim.Simulation;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Predicate;

/**
 * 一局里的 AI：经 bridge-core 的宿主入口 {@link StudioAiHost} 把 AiRuntime 挂到本局那一个 {@link Simulation} 上
 * （同一次 step 里决策，不起别的 JVM，不另跑模拟）。
 * 外部玩家接管仍走核心的 control 输入：scripted 时核心不问策略，mixed 时 AI 继续而玩家输入优先，交还 auto 后 AI 接着决策。
 * 只在主线程使用；结束时 {@link #finish} 冻结统计与逐角色的策略表，之后只读快照。
 */
public final class SessionAi {
    /**
     * summary：保留最近 {@link #MAX_KEPT} 条决策原文（可导出 decisions.json，超出丢最早的）；
     * none：轻量模式，只累计计数。两者都清理已消失召唤物的运行时状态，内存有界；账本级别不影响任何决策。
     */
    public enum Ledger { SUMMARY, NONE }

    public static final int MAX_KEPT = 20_000;

    private final AiBundle bundle;
    private final StudioAiHost.Session rt;
    private final Ledger ledger;
    private final Predicate<String> controlled;
    private Map<String, Object> finalStats;
    private List<Object> finalRows;

    SessionAi(AiBundle bundle, Simulation sim, Ledger ledger, Predicate<String> controlled) {
        this.bundle = bundle;
        this.ledger = ledger;
        this.controlled = controlled;
        this.rt = attach(bundle.cfg(), sim, ledger);
    }

    /** 本局与复演共用的挂载点（同一宿主入口、同一 compact 设置）。必须在第一次 step 之前调用。 */
    static StudioAiHost.Session attach(RuntimeConfig cfg, Simulation sim, Ledger ledger) {
        return StudioAiHost.attach(cfg, sim, ledger == Ledger.NONE ? StudioAiHost.Settings.LIGHT : StudioAiHost.Settings.debug(MAX_KEPT));
    }

    public AiBundle bundle() { return bundle; }
    public Ledger ledger() { return ledger; }
    public boolean finished() { return finalStats != null; }

    /** 结束：把未落定的决策关账，冻结统计和策略表（必须在 Simulation.close 之前）。幂等。 */
    void finish(Simulation sim) {
        if (finalStats != null) return;
        finalRows = rows(sim);
        rt.finish();
        finalStats = rt.stats();
    }

    public Map<String, Object> stats() { return finalStats != null ? finalStats : rt.stats(); }

    /** 写出决策账本（studio.combat.ai.ledger v1）。只在结束后调用（之后账本不再变化，可在后台线程写）。 */
    void writeLedger(Path file, long seed) throws IOException { rt.writeLedger(file, seed); }

    /** 公开状态：配置名、指纹、每个角色此刻实际使用的策略（考虑阶段与玩家接管）及档案版本哈希。 */
    public Map<String, Object> status(Simulation sim) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("config", bundle.name());
        m.put("id", bundle.cfg().id);
        m.put("fingerprint", bundle.combined());
        m.put("encounterHash", bundle.cfg().encounterHash);
        m.put("ledger", ledger.name().toLowerCase() + (ledger == Ledger.SUMMARY ? "（最多保留 " + MAX_KEPT + " 条）" : ""));
        m.put("trackedAgents", rt.trackedAgents());
        m.put("actors", finalRows != null ? finalRows : rows(sim));
        @SuppressWarnings("unchecked") Map<String, Object> total = (Map<String, Object>) stats().get("total");
        Map<String, Object> t = new LinkedHashMap<>();
        for (String k : List.of("decisions", "coreDecisions", "outcomes", "rejectedByCode", "staleTargetRejections", "frameFallbacks"))
            if (total.containsKey(k)) t.put(k, total.get(k));
        m.put("totals", t);
        if (!bundle.warnings().isEmpty()) m.put("warnings", bundle.warnings().stream().map(d -> d.code() + " " + d.path()).toList());
        return m;
    }

    private List<Object> rows(Simulation sim) {
        RuntimeConfig cfg = bundle.cfg();
        List<Object> out = new ArrayList<>();
        for (ActorView v : sim.actors()) {
            RuntimeConfig.Binding b = cfg.actors.get(v.id());
            if (b == null && v.template() != null) b = cfg.templates.get(v.template());
            RuntimeConfig.ProfileRef r = b == null ? null : b.profileFor(v.phase());
            String policy = r == null ? "core" : "ai";
            String control = v.control();
            Map<String, Object> a = new LinkedHashMap<>();
            a.put("id", v.id());
            if (v.phase() != null) a.put("phase", v.phase());
            a.put("control", control);
            boolean player = controlled.test(v.id());
            // scripted 且无人接管 = 场景脚本驱动；有接管者时才是玩家
            a.put("policy", "scripted".equals(control) ? (player ? "player" : "scripted") : "mixed".equals(control) && player ? policy + "+player" : policy);
            if (r != null) {
                a.put("profile", r.path());
                a.put("profileId", r.profileId());
                a.put("hash", r.hash());
            }
            out.add(a);
        }
        return out;
    }

    /** 导出 sidecar 里的 ai 块（files 由导出方补充）。 */
    Map<String, Object> sidecar() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("config", bundle.name());
        m.put("id", bundle.cfg().id);
        m.put("entry", bundle.entry());
        m.put("encounterFile", bundle.encounterPath());
        m.put("fingerprint", bundle.fingerprint());
        m.put("bindings", bundle.bindings());
        m.put("ledger", ledger.name().toLowerCase());
        m.put("stats", stats());
        return m;
    }
}
