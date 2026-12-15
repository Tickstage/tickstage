package studio.combat.ai.bridge.runtime;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;

/**
 * 决策记录的去处。每条记录在生命周期结束（被拒、移动/待机被接受、打断、或释放后效果窗口结束）时交到这里：
 * 永远折叠进按角色的计数；只有 level ≥ SUMMARY 且通过角色过滤的才保留原文。NONE 模式下内存与决策条数无关。
 */
final class Ledger {
    static final int NOTABLE_CAP = 20;

    final AiRuntime.Level level;
    final Set<String> actorFilter;
    final boolean traces;
    final int maxKept;
    int droppedRecords;
    final List<DecisionRecord> kept = new ArrayList<>();
    final List<DecisionRecord> notable = new ArrayList<>();
    final Map<String, Stats> stats = new TreeMap<>();
    int unattributedEffects;

    static final class Stats {
        int decisions, coreDecisions, staleTargetRejections, forcedTarget, claimsReleased, late, afterDeath;
        int effectHits, effectHeals;
        double damage, healing;
        final Map<String, Integer> outcomes = new TreeMap<>();
        final Map<String, Integer> rejected = new TreeMap<>();
        final Map<String, Integer> interrupted = new TreeMap<>();
        final Map<String, Integer> options = new TreeMap<>();

        Map<String, Object> toJson() {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("decisions", decisions);
            if (coreDecisions > 0) m.put("coreDecisions", coreDecisions);
            m.put("outcomes", outcomes);
            m.put("rejectedByCode", rejected);
            m.put("interruptedByReason", interrupted);
            m.put("staleTargetRejections", staleTargetRejections);
            m.put("forcedTargetConstraints", forcedTarget);
            m.put("claimsReleased", claimsReleased);
            m.put("effects", studio.combat.ai.json.J.map("hits", effectHits, "heals", effectHeals, "damage", Math.round(damage),
                    "healing", Math.round(healing)));
            m.put("lateEffects", late);
            m.put("effectsAfterCasterDeath", afterDeath);
            m.put("chosenOptions", options);
            return m;
        }
    }

    Ledger(AiRuntime.Level level, Set<String> actorFilter, boolean traces, int maxKept) {
        this.level = level;
        this.actorFilter = actorFilter;
        this.traces = traces;
        this.maxKept = maxKept;
    }

    /** 把一个角色的计数并入汇总行（长时间托管时清理已消失的召唤物用）。总计不变。 */
    void fold(String actor, String into) {
        Stats s = stats.remove(actor);
        if (s == null) return;
        Stats t = stats(into);
        t.decisions += s.decisions;
        t.coreDecisions += s.coreDecisions;
        t.staleTargetRejections += s.staleTargetRejections;
        t.forcedTarget += s.forcedTarget;
        t.claimsReleased += s.claimsReleased;
        t.late += s.late;
        t.afterDeath += s.afterDeath;
        t.effectHits += s.effectHits;
        t.effectHeals += s.effectHeals;
        t.damage += s.damage;
        t.healing += s.healing;
        s.outcomes.forEach((k, v) -> t.outcomes.merge(k, v, Integer::sum));
        s.rejected.forEach((k, v) -> t.rejected.merge(k, v, Integer::sum));
        s.interrupted.forEach((k, v) -> t.interrupted.merge(k, v, Integer::sum));
        s.options.forEach((k, v) -> t.options.merge(k, v, Integer::sum));
    }

    Stats stats(String actor) { return stats.computeIfAbsent(actor, k -> new Stats()); }

    void close(DecisionRecord r) {
        if (r.closed) return;
        r.closed = true;
        Stats s = stats(r.actor);
        s.decisions++;
        s.outcomes.merge(r.outcome(), 1, Integer::sum);
        s.options.merge(r.option == null ? "(none)" : r.option, 1, Integer::sum);
        if ("rejected".equals(r.verdict)) s.rejected.merge(r.code, 1, Integer::sum);
        if (r.interruptReason != null && r.releaseTick < 0) s.interrupted.merge(r.interruptReason, 1, Integer::sum);
        if (r.diagnosis != null && "stale_perception".equals(r.diagnosis.get("kind"))) s.staleTargetRejections++;
        if (r.constraint != null && !"released_target_dead".equals(r.constraint.get("applied"))) s.forcedTarget++;
        if (r.claimRelease != null) s.claimsReleased++;
        s.late += r.late;
        s.afterDeath += r.afterDeath;
        s.effectHits += r.hits;
        s.effectHeals += r.heals;
        s.damage += r.damage;
        s.healing += r.healing;
        boolean wanted = actorFilter == null || actorFilter.contains(r.actor);
        if (wanted && notable.size() < NOTABLE_CAP && ("rejected".equals(r.verdict) || r.interruptTick >= 0 && r.releaseTick < 0))
            notable.add(r);
        if (level != AiRuntime.Level.NONE && wanted) {
            kept.add(r);
            if (maxKept > 0 && kept.size() > maxKept) { kept.remove(0); droppedRecords++; }
        }
        if (!traces || !wanted) r.trace = null;
    }

    Map<String, Object> statsJson() {
        Map<String, Object> per = new LinkedHashMap<>();
        Stats total = new Stats();
        for (var e : stats.entrySet()) {
            per.put(e.getKey(), e.getValue().toJson());
            Stats s = e.getValue();
            total.decisions += s.decisions;
            total.coreDecisions += s.coreDecisions;
            total.staleTargetRejections += s.staleTargetRejections;
            total.forcedTarget += s.forcedTarget;
            total.claimsReleased += s.claimsReleased;
            total.late += s.late;
            total.afterDeath += s.afterDeath;
            total.effectHits += s.effectHits;
            total.effectHeals += s.effectHeals;
            total.damage += s.damage;
            total.healing += s.healing;
            s.outcomes.forEach((k, v) -> total.outcomes.merge(k, v, Integer::sum));
            s.rejected.forEach((k, v) -> total.rejected.merge(k, v, Integer::sum));
            s.interrupted.forEach((k, v) -> total.interrupted.merge(k, v, Integer::sum));
        }
        Map<String, Object> t = total.toJson();
        t.remove("chosenOptions");
        t.put("unattributedEffects", unattributedEffects);
        if (droppedRecords > 0) t.put("droppedRecords", droppedRecords);
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("total", t);
        m.put("perActor", per);
        return m;
    }
}
