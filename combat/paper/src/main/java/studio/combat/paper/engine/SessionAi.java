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

public final class SessionAi {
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

    static StudioAiHost.Session attach(RuntimeConfig cfg, Simulation sim, Ledger ledger) {
        return StudioAiHost.attach(cfg, sim, ledger == Ledger.NONE ? StudioAiHost.Settings.LIGHT : StudioAiHost.Settings.debug(MAX_KEPT));
    }

    public AiBundle bundle() { return bundle; }
    public Ledger ledger() { return ledger; }
    public boolean finished() { return finalStats != null; }

    void finish(Simulation sim) {
        if (finalStats != null) return;
        finalRows = rows(sim);
        rt.finish();
        finalStats = rt.stats();
    }

    public Map<String, Object> stats() { return finalStats != null ? finalStats : rt.stats(); }

    void writeLedger(Path file, long seed) throws IOException { rt.writeLedger(file, seed); }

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
