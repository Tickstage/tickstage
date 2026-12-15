package studio.combat.ai.bridge.runtime;

import java.lang.management.ManagementFactory;
import java.lang.management.MemoryPoolMXBean;
import java.lang.management.MemoryType;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import studio.combat.ai.api.CandidateTrace;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.DecisionContext;
import studio.combat.ai.api.DecisionTrace;
import studio.combat.ai.json.J;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;
import studio.combat.ai.utility.UtilityBrain;
import studio.combat.replay.ReplayRecorder;
import studio.combat.replay.Runs;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.Outcome;
import studio.combat.sim.Rng;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

/** 运行编排：单次运行、并行批测、两次运行逐 tick 对齐对比、单次观察重算。全部以 core Simulation 结算。 */
final class Runner {
    private Runner() {}

    record RunResult(Outcome outcome, AiRuntime rt, Map<String, Object> replay, double ms) {}

    static RunResult run(RuntimeConfig cfg, long seed, AiRuntime.Options o, boolean replay) {
        return run(cfg, seed, o, replay, null);
    }

    static RunResult run(RuntimeConfig cfg, long seed, AiRuntime.Options o, boolean replay, CombatListener extra) {
        Simulation sim = new Simulation(cfg.encounter, SimOptions.defaults().withSeed(seed).withExplain(replay));
        if (extra instanceof AbilityTracker t) t.bind(sim);
        if (extra != null) sim.addListener(extra);
        ReplayRecorder rec = replay ? new ReplayRecorder(sim, 100) : null;
        AiRuntime rt = new AiRuntime(cfg, sim, o);
        long t0 = System.nanoTime();
        Outcome out = sim.run();
        rt.finish();
        return new RunResult(out, rt, rec == null ? null : rec.toJson(), (System.nanoTime() - t0) / 1e6);
    }

    // ================================================================== sweep

    record SeedRow(long seed, Outcome ai, Map<String, Object> aiTotal, double ms, Outcome core, boolean failed,
                   List<AbilityTracker.Cast> tracked) {}

    static List<SeedRow> sweep(RuntimeConfig cfg, List<Long> seeds, int threads, boolean baseline, String expect) {
        return sweep(cfg, seeds, threads, baseline, expect, List.of());
    }

    static List<SeedRow> sweep(RuntimeConfig cfg, List<Long> seeds, int threads, boolean baseline, String expect, List<String> track) {
        ExecutorService ex = Executors.newFixedThreadPool(Math.max(1, threads));
        try {
            List<Future<SeedRow>> fs = new ArrayList<>();
            for (long s : seeds)
                fs.add(ex.submit(() -> {
                    AbilityTracker tr = track.isEmpty() ? null : new AbilityTracker(cfg.encounter, track);
                    RunResult r = run(cfg, s, AiRuntime.Options.of(AiRuntime.Level.NONE), false, tr);
                    @SuppressWarnings("unchecked")
                    Map<String, Object> total = (Map<String, Object>) r.rt().statsJson().get("total");
                    Outcome core = baseline ? Runs.light(cfg.encounter, s) : null;
                    boolean failed = r.outcome().reason().equals("timeout") || (expect != null && !expect.equals(r.outcome().winner()));
                    return new SeedRow(s, r.outcome(), total, r.ms(), core, failed, tr == null ? null : tr.casts());
                }));
            List<SeedRow> rows = new ArrayList<>();
            for (Future<SeedRow> f : fs) rows.add(f.get());
            return rows;
        } catch (java.util.concurrent.ExecutionException x) {
            throw x.getCause() instanceof RuntimeException re ? re : new IllegalStateException(x.getCause());
        } catch (InterruptedException x) {
            Thread.currentThread().interrupt();
            throw new IllegalStateException(x);
        } finally {
            ex.shutdownNow();
        }
    }

    /** 与线程数、调度无关的批测摘要（耗时与内存单列，不进 aggregateDigest）。 */
    @SuppressWarnings("unchecked")
    static Map<String, Object> summarize(List<SeedRow> rows, boolean baseline) {
        Map<String, Object> m = new LinkedHashMap<>();
        int n = rows.size();
        Map<String, Integer> aiWin = new TreeMap<>(), coreWin = new TreeMap<>(), aiReason = new TreeMap<>();
        Map<String, Integer> paired = new TreeMap<>();
        Map<String, Integer> rejected = new TreeMap<>(), interrupted = new TreeMap<>(), outcomes = new TreeMap<>();
        long decisions = 0, stale = 0, late = 0, claims = 0, forced = 0, fallbacks = 0;
        long aiTicks = 0, coreTicks = 0;
        long agg = 0xcbf29ce484222325L, aggCore = 0xcbf29ce484222325L;
        List<Integer> dur = new ArrayList<>();
        for (SeedRow r : rows) {
            Outcome o = r.ai();
            String w = o.winner() == null ? "(none)" : o.winner();
            aiWin.merge(w, 1, Integer::sum);
            aiReason.merge(o.reason(), 1, Integer::sum);
            aiTicks += o.durationTicks();
            dur.add(o.durationTicks());
            agg = (agg ^ Rng.fnv(r.seed() + ":" + o.digest())) * 0x100000001b3L;
            Map<String, Object> t = r.aiTotal();
            decisions += ((Number) t.get("decisions")).longValue();
            stale += ((Number) t.get("staleTargetRejections")).longValue();
            late += ((Number) t.get("lateEffects")).longValue();
            claims += ((Number) t.get("claimsReleased")).longValue();
            forced += ((Number) t.get("forcedTargetConstraints")).longValue();
            fallbacks += ((Number) t.get("frameFallbacks")).longValue();
            ((Map<String, Integer>) t.get("rejectedByCode")).forEach((k, v) -> rejected.merge(k, v, Integer::sum));
            ((Map<String, Integer>) t.get("interruptedByReason")).forEach((k, v) -> interrupted.merge(k, v, Integer::sum));
            ((Map<String, Integer>) t.get("outcomes")).forEach((k, v) -> outcomes.merge(k, v, Integer::sum));
            if (baseline) {
                Outcome c = r.core();
                String cw = c.winner() == null ? "(none)" : c.winner();
                coreWin.merge(cw, 1, Integer::sum);
                coreTicks += c.durationTicks();
                aggCore = (aggCore ^ Rng.fnv(r.seed() + ":" + c.digest())) * 0x100000001b3L;
                paired.merge(w.equals(cw) ? "sameWinner" : "differentWinner", 1, Integer::sum);
                paired.merge("ai:" + w + "|core:" + cw, 1, Integer::sum);
            }
        }
        dur.sort(Integer::compare);
        Map<String, Object> ai = new LinkedHashMap<>();
        ai.put("winners", aiWin);
        ai.put("winRate", rates(aiWin, n));
        ai.put("reasons", aiReason);
        ai.put("durationTicks", J.map("min", dur.get(0), "p50", dur.get(n / 2), "max", dur.get(n - 1),
                "mean", Math.round(10.0 * aiTicks / n) / 10.0));
        ai.put("decisions", decisions);
        ai.put("decisionOutcomes", outcomes);
        ai.put("rejectedByCode", rejected);
        ai.put("interruptedByReason", interrupted);
        ai.put("staleTargetRejections", stale);
        ai.put("claimsReleased", claims);
        ai.put("forcedTargetConstraints", forced);
        ai.put("frameFallbacks", fallbacks);
        ai.put("lateEffects", late);
        ai.put("aggregateDigest", String.format("%016x", agg));
        m.put("runs", n);
        m.put("ai", ai);
        if (baseline) {
            m.put("core", J.map("policy", "core built-in (brain.policy of each actor)", "winners", coreWin, "winRate", rates(coreWin, n),
                    "meanDurationTicks", Math.round(10.0 * coreTicks / n) / 10.0, "aggregateDigest", String.format("%016x", aggCore)));
            m.put("paired", paired);
        }
        return m;
    }

    private static Map<String, Object> rates(Map<String, Integer> w, int n) {
        Map<String, Object> r = new TreeMap<>();
        w.forEach((k, v) -> r.put(k, Math.round(1000.0 * v / n) / 1000.0));
        return r;
    }

    static List<Object> perSeed(List<SeedRow> rows) {
        List<Object> l = new ArrayList<>();
        for (SeedRow r : rows) {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("seed", r.seed());
            m.put("winner", r.ai().winner());
            m.put("reason", r.ai().reason());
            m.put("durationTicks", r.ai().durationTicks());
            m.put("digest", r.ai().digest());
            m.put("decisions", r.aiTotal().get("decisions"));
            m.put("rejected", r.aiTotal().get("rejectedByCode"));
            m.put("staleTargetRejections", r.aiTotal().get("staleTargetRejections"));
            if (r.core() != null) m.put("core", J.map("winner", r.core().winner(), "durationTicks", r.core().durationTicks(), "digest", r.core().digest()));
            if (r.tracked() != null) {
                Map<String, Object> first = new TreeMap<>();
                for (AbilityTracker.Cast c : r.tracked()) first.putIfAbsent(c.ability(), c.tick());
                m.put("trackedFirstCast", first);
            }
            m.put("failed", r.failed());
            l.add(m);
        }
        return l;
    }

    /**
     * 典型种子（不假设哪一方是「AI 方」，双方都可能由 AI 驱动）：时长中位的一局、结算胜者与 core 对照不同的第一局、
     * 陈旧感知拒绝最多的一局、第一个超时局。
     */
    static Map<Long, String> typical(List<SeedRow> rows) {
        Map<Long, String> out = new LinkedHashMap<>();
        if (rows.isEmpty()) return out;
        List<SeedRow> byDur = new ArrayList<>(rows);
        byDur.sort((a, b) -> a.ai().durationTicks() != b.ai().durationTicks() ? Integer.compare(a.ai().durationTicks(), b.ai().durationTicks())
                : Long.compare(a.seed(), b.seed()));
        out.put(byDur.get(byDur.size() / 2).seed(), "median_duration");
        for (SeedRow r : rows)
            if (r.core() != null && !java.util.Objects.equals(r.core().winner(), r.ai().winner())) {
                out.putIfAbsent(r.seed(), "winner_differs_from_core");
                break;
            }
        SeedRow most = null;
        for (SeedRow r : rows) {
            long s = ((Number) r.aiTotal().get("staleTargetRejections")).longValue();
            if (s > 0 && (most == null || s > ((Number) most.aiTotal().get("staleTargetRejections")).longValue())) most = r;
        }
        if (most != null) out.putIfAbsent(most.seed(), "most_stale_target_rejections");
        for (SeedRow r : rows) if ("timeout".equals(r.ai().reason())) { out.putIfAbsent(r.seed(), "timeout"); break; }
        return out;
    }

    // ================================================================== memory

    static void resetPeaks() {
        for (MemoryPoolMXBean p : ManagementFactory.getMemoryPoolMXBeans()) if (p.getType() == MemoryType.HEAP) p.resetPeakUsage();
    }

    static Map<String, Object> memory() {
        long peak = 0;
        for (MemoryPoolMXBean p : ManagementFactory.getMemoryPoolMXBeans()) if (p.getType() == MemoryType.HEAP) peak += p.getPeakUsage().getUsed();
        Runtime rt = Runtime.getRuntime();
        System.gc();
        long used = rt.totalMemory() - rt.freeMemory();
        return J.map("peakHeapMb", Math.round(peak / 1048576.0 * 10) / 10.0, "heapAfterGcMb", Math.round(used / 1048576.0 * 10) / 10.0,
                "maxHeapMb", Math.round(rt.maxMemory() / 1048576.0), "note",
                "peak = sum of heap pool peaks (upper bound, includes garbage not yet collected); excluded from aggregateDigest");
    }

    // ================================================================== full rerun comparison (lockstep)

    private static final class TickEvents implements CombatListener {
        final List<String> current = new ArrayList<>();
        final Map<String, String> actorOf = new HashMap<>();

        @Override
        public void onEvent(CombatEvent e) {
            if ("decision".equals(e.type())) return;
            StringBuilder sb = new StringBuilder();
            sb.append(e.type()).append(' ').append(e.actor()).append(" -> ").append(e.target()).append(' ').append(e.ability());
            if (e.pos() != null) sb.append(" @").append(e.pos());
            for (var d : e.data().entrySet()) {
                Object v = d.getValue();
                sb.append(' ').append(d.getKey()).append('=').append(v instanceof double[] arr ? java.util.Arrays.toString(arr) : v);
            }
            current.add(sb.toString());
            if (e.actor() != null) actorOf.putIfAbsent(sb.toString(), e.actor());
        }
    }

    private record Seen(DecisionRecord rec, DecisionTrace trace) {}

    /**
     * 两份配置同一种子并排逐 tick 推进（同一线程，完全确定）。报告第一条不同的 AI 决策（谁、何时、两边各选了什么、
     * 打分差异、是否因为观察已经不同）、第一处 core 事件分歧与第一处状态摘要分歧，以及最终结算差异。内存与对局长度无关。
     */
    static Map<String, Object> lockstep(RuntimeConfig a, RuntimeConfig b, long seed, int maxItems) {
        Simulation sa = new Simulation(a.encounter, SimOptions.defaults().withSeed(seed).withExplain(false));
        Simulation sb = new Simulation(b.encounter, SimOptions.defaults().withSeed(seed).withExplain(false));
        TickEvents ea = new TickEvents(), eb = new TickEvents();
        sa.addListener(ea);
        sb.addListener(eb);
        AiRuntime.Options o = new AiRuntime.Options(AiRuntime.Level.NONE, null, true, true, null);
        List<Seen> da = new ArrayList<>(), db = new ArrayList<>();
        AiRuntime ra = new AiRuntime(a, sa, o).onDecision(r -> da.add(new Seen(r, r.trace)));
        AiRuntime rb = new AiRuntime(b, sb, o).onDecision(r -> db.add(new Seen(r, r.trace)));
        Map<String, Object> decisionDiv = null, eventDiv = null;
        Integer stateDiv = null;
        int matched = 0;
        while (!(sa.finished() && sb.finished())) {
            int tick = Math.max(sa.tick(), sb.tick());
            sa.step();
            sb.step();
            if (decisionDiv == null) {
                int k = 0;
                while (k < da.size() && k < db.size() && da.get(k).rec().key().equals(db.get(k).rec().key())) k++;
                matched += k;
                if (k < da.size() || k < db.size()) decisionDiv = decisionDivergence(k < da.size() ? da.get(k) : null,
                        k < db.size() ? db.get(k) : null, stateDiv, matched);
            }
            if (eventDiv == null && !ea.current.equals(eb.current)) {
                List<String> onlyA = new ArrayList<>(ea.current), onlyB = new ArrayList<>(eb.current);
                List<String> common = new ArrayList<>(onlyA);
                common.retainAll(onlyB);
                onlyA.removeAll(common);
                onlyB.removeAll(common);
                eventDiv = J.map("tick", tick, "eventsOnlyInA", head(onlyA, maxItems), "eventsOnlyInB", head(onlyB, maxItems));
                eventDiv.put("causes", eventCauses(onlyA, onlyB, ea, eb, ra, rb, stateDiv, tick, maxItems));
            }
            if (stateDiv == null && !sa.digest().equals(sb.digest())) stateDiv = tick;
            ea.current.clear();
            eb.current.clear();
            ea.actorOf.clear();
            eb.actorOf.clear();
            da.clear();
            db.clear();
        }
        ra.finish();
        rb.finish();
        Outcome oa = sa.outcome(), ob = sb.outcome();
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("mode", "full_rerun");
        m.put("identical", oa.digest().equals(ob.digest()) && decisionDiv == null);
        m.put("outcomeA", outcome(oa));
        m.put("outcomeB", outcome(ob));
        m.put("firstDecisionDivergence", decisionDiv);
        m.put("firstEventDivergence", eventDiv);
        m.put("firstStateDivergenceTick", stateDiv);
        m.put("aiStatsA", ra.statsJson().get("total"));
        m.put("aiStatsB", rb.statsJson().get("total"));
        return m;
    }

    static Map<String, Object> outcome(Outcome o) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("winner", o.winner());
        m.put("reason", o.reason());
        m.put("durationTicks", o.durationTicks());
        m.put("digest", o.digest());
        m.put("phases", o.phases());
        m.put("rejectionCount", o.rejectionCount());
        return m;
    }

    /**
     * 第一处结算分歧的原因：对分歧事件涉及的每个角色，给出两边截至该 tick 的最近一条 AI 决策。
     * 决策本身不同 → 分歧来自决策；决策相同 → 同一提交在已经不同的世界里结算出不同结果；没有 AI 决策 → core 策略角色对不同世界的反应。
     */
    private static List<Object> eventCauses(List<String> onlyA, List<String> onlyB, TickEvents ea, TickEvents eb, AiRuntime ra,
                                            AiRuntime rb, Integer stateDiv, int tick, int maxItems) {
        java.util.Set<String> actors = new java.util.LinkedHashSet<>();
        for (String e : onlyA) if (ea.actorOf.get(e) != null) actors.add(ea.actorOf.get(e));
        for (String e : onlyB) if (eb.actorOf.get(e) != null) actors.add(eb.actorOf.get(e));
        List<Object> out = new ArrayList<>();
        for (String actor : actors) {
            if (out.size() >= maxItems) break;
            DecisionRecord a = ra.latest(actor), b = rb.latest(actor);
            String cause, why;
            if (a == null && b == null) {
                cause = "core_policy_actor";
                why = actor + " 不由 AI 决策（core 策略或脚本）；它对" + (stateDiv != null && stateDiv < tick
                        ? "已在 tick " + stateDiv + " 分歧的世界" : "不同的输入") + "做出了不同反应";
            } else if (a == null || b == null || !a.key().equals(b.key())) {
                cause = "decision_differs";
                why = actor + " 在两边最近一次的 AI 决策不同（见 decisionA/decisionB 的 plan 与 submitted），事件差异由此产生";
            } else {
                cause = "same_decision_different_settlement";
                why = actor + " 两边提交的是同一个决策，但 core 在" + (stateDiv != null ? "自 tick " + stateDiv + " 起已经不同的" : "不同的")
                        + "世界状态（位置/血量/状态）里结算出不同结果";
            }
            out.add(J.map("actor", actor, "cause", cause, "explanation", why,
                    "decisionA", a == null ? null : decisionBrief(a), "decisionB", b == null ? null : decisionBrief(b)));
        }
        return out;
    }

    private static Map<String, Object> decisionBrief(DecisionRecord r) {
        Map<String, Object> j = r.toJson(false);
        Map<String, Object> m = new LinkedHashMap<>();
        for (String k : List.of("id", "tick", "perceivedTick", "phase", "plan", "forcedFocus", "constraint", "submitted", "verdict", "execution", "outcome"))
            if (j.get(k) != null) m.put(k, j.get(k));
        return m;
    }

    private static Map<String, Object> decisionDivergence(Seen a, Seen b, Integer stateDiv, int matched) {
        Map<String, Object> m = new LinkedHashMap<>();
        DecisionRecord ra = a == null ? null : a.rec(), rb = b == null ? null : b.rec();
        DecisionRecord any = ra != null ? ra : rb;
        m.put("matchedDecisionsBefore", matched);
        m.put("tick", any.tick);
        m.put("actorA", ra == null ? null : ra.actor);
        m.put("actorB", rb == null ? null : rb.actor);
        m.put("a", ra == null ? null : brief(a));
        m.put("b", rb == null ? null : brief(b));
        String cause;
        if (ra == null || rb == null || !ra.actor.equals(rb.actor) || ra.tick != rb.tick)
            cause = "decision_schedule_differs";
        else if (ra.obsHash != null && ra.obsHash.equals(rb.obsHash))
            cause = "same_observation_different_choice";
        else cause = "observation_differs";
        m.put("cause", cause);
        m.put("explanation", switch (cause) {
            case "same_observation_different_choice" -> "两边在完全相同的观察上做出不同选择：差异直接来自被修改的参数（打分/条件/认领），而不是世界已经不同";
            case "observation_differs" -> stateDiv != null && stateDiv < any.perceivedTick
                    ? "世界状态在 tick " + stateDiv + " 已分歧，早于本次决策的感知帧 " + any.perceivedTick + "，所以观察不同"
                    : "观察不同但世界状态尚未分歧：感知参数（视野/反应延迟/记忆）或队伍分工被修改";
            default -> "决策时刻或出手角色不同（例如阶段/召唤/死亡时间已不同，或某方在读条）";
        });
        if (a != null && b != null && a.trace() != null && b.trace() != null) {
            m.put("scoreOfBChoiceInA", scoreOf(a.trace(), rb.label));
            m.put("scoreOfAChoiceInB", scoreOf(b.trace(), ra.label));
        }
        return m;
    }

    private static Map<String, Object> brief(Seen s) {
        DecisionRecord r = s.rec();
        Map<String, Object> m = r.toJson(false);
        if (s.trace() != null) {
            List<Object> top = new ArrayList<>();
            for (CandidateTrace c : s.trace().ranked()) {
                if (top.size() >= 4) break;
                top.add(J.map("candidate", c.label(), "score", c.score(), "multipliers", c.multipliers().isEmpty() ? null : c.multipliers()));
            }
            m.put("topCandidates", top);
            List<Object> blocked = new ArrayList<>();
            for (CandidateTrace c : s.trace().rejected()) {
                if (blocked.size() >= 4) break;
                blocked.add(J.map("candidate", c.label(), "reason", c.rejectReason(), "detail", c.rejectDetail()));
            }
            m.put("topBlocked", blocked);
        }
        return m;
    }

    private static Map<String, Object> scoreOf(DecisionTrace t, String label) {
        for (CandidateTrace c : t.ranked()) if (c.label().equals(label)) return J.map("label", label, "score", c.score(), "status", "ranked");
        for (CandidateTrace c : t.rejected())
            if (c.label().equals(label)) return J.map("label", label, "score", c.score(), "status", "blocked", "reason", c.rejectReason());
        return J.map("label", label, "status", "not_a_candidate");
    }

    private static List<Object> head(List<String> l, int n) {
        List<Object> out = new ArrayList<>();
        for (int i = 0; i < l.size() && i < n; i++) out.add(l.get(i));
        return out;
    }

    // ================================================================== single-observation recompute

    /**
     * 只在一份已记录的观察上重新打分：世界冻结在那一刻，同一随机种子。用于回答「这一下如果参数不同会不会选别的」，
     * 不模拟后果；感知类参数（视野、反应延迟、记忆）与队伍分工在观察里已经定型，不会被重新应用。
     */
    static Map<String, Object> recompute(RuntimeConfig base, RuntimeConfig variant, long seed, String actor, int tick,
                                         List<RuntimeConfig.Patch> patches) {
        Simulation sim = new Simulation(base.encounter, SimOptions.defaults().withSeed(seed).withExplain(false));
        AiRuntime rt = new AiRuntime(base, sim, new AiRuntime.Options(AiRuntime.Level.NONE, null, false, false, new AiRuntime.Capture(actor, tick)));
        while (!sim.finished() && rt.captured() == null) sim.step();
        AiRuntime.Captured c = rt.captured();
        if (c == null) return null;
        ActorView v = sim.actor(actor);
        RuntimeConfig.Binding vb = variant.actors.get(actor);
        if (vb == null && v != null && v.template() != null) vb = variant.templates.get(v.template());
        RuntimeConfig.ProfileRef vref = vb == null ? null : vb.profileFor(c.phase());
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("mode", "observation_recompute");
        m.put("decision", c.record().id());
        m.put("tick", c.record().tick);
        m.put("perceivedTick", c.record().perceivedTick);
        m.put("phase", c.phase());
        Decision again = decide(c.profile(), c, base);
        m.put("baseline", J.map("profile", c.profile().path(), "chosen", label(again.trace()), "score", score(again.trace()),
                "reproducesRecorded", label(again.trace()).equals(c.record().label)));
        if (vref == null) {
            m.put("variant", J.map("profile", "core", "note", "variant binds this actor/phase to the core policy; nothing to rescore"));
        } else {
            Decision d = decide(vref, c, variant);
            List<Object> top = new ArrayList<>();
            for (CandidateTrace ct : d.trace().ranked()) {
                if (top.size() >= 4) break;
                top.add(J.map("candidate", ct.label(), "score", ct.score()));
            }
            m.put("variant", J.map("profile", vref.path(), "chosen", label(d.trace()), "score", score(d.trace()), "topCandidates", top,
                    "scoreOfBaselineChoice", scoreOf(d.trace(), c.record().label)));
            m.put("changed", !label(d.trace()).equals(label(again.trace())));
        }
        List<String> notes = new ArrayList<>();
        notes.add("世界冻结在这一次观察：不推进模拟、不产生后果；要看后果用 whatif 默认的 full_rerun");
        for (RuntimeConfig.Patch p : patches)
            if (p.touchesPerception() || p.subject().startsWith("team:"))
                notes.add("--set " + p.text() + " 改的是感知/队伍分工，观察已定型，本模式不会体现；请用 full_rerun");
        m.put("notes", notes);
        return m;
    }

    private static Decision decide(RuntimeConfig.ProfileRef ref, AiRuntime.Captured c, RuntimeConfig cfg) {
        Registry reg = Registry.withBuiltins();
        UtilityBrain brain = new UtilityBrain(AgentProfile.fromJson(ref.json(), reg), reg);
        return brain.decide(c.obs(), new DecisionContext(new SplittableRandom(c.rngSeed()), cfg.limits));
    }

    private static String label(DecisionTrace t) { return t.chosen() == null ? "idle" : t.chosen().label(); }

    private static double score(DecisionTrace t) { return t.chosen() == null ? 0 : t.chosen().score(); }
}
