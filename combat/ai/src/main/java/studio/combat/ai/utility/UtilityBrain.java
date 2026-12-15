package studio.combat.ai.utility;

import java.util.ArrayList;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.api.CandidateTrace;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.DecisionContext;
import studio.combat.ai.api.DecisionPolicy;
import studio.combat.ai.api.DecisionTrace;
import studio.combat.ai.api.Intent;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.json.J;

/**
 * Utility AI 决策器：枚举 (选项 × 目标) 候选 → 条件门控 → 考量打分（补偿乘积）→ 偏好/惯性/熟练度噪声
 * → 按分数从高到低尝试落成意图（寻路、射程等可行性失败就记录原因并试下一个）。
 * 不读任何世界真值；同一观察 + 同一随机源得到同一结果。
 */
public final class UtilityBrain implements DecisionPolicy {
    private final AgentProfile profile;
    private final Registry registry;

    /** 「若放开会怎样」只对这些外部约束有意义；fact_failed 之类是选项自身的门槛，不算反事实。 */
    private static final java.util.Set<String> INFORMATIVE_BLOCKS = java.util.Set.of("claimed_by_teammate", "cooldown",
            "out_of_range", "no_line_of_sight", "target_not_visible", "not_my_duty", "unreachable",
            "would_be_hit_while_casting", "busy", "no_safe_position", "path_search_cap", "path_budget_exceeded", "unknown_enemy_skill");

    public UtilityBrain(AgentProfile profile, Registry registry) {
        this.profile = profile;
        this.registry = registry;
    }

    public AgentProfile profile() { return profile; }

    private record Cand(OptionSpec option, PerceivedActor target, EvalContext ctx, CandidateTrace trace, double score) {}

    @Override
    public Decision decide(Observation obs, DecisionContext dctx) {
        var limits = dctx.limits();
        Navigator nav = new Navigator(obs, profile.nav(), limits);
        List<String> failures = new ArrayList<>();
        List<Cand> passing = new ArrayList<>();
        List<CandidateTrace> rejected = new ArrayList<>();
        int total = 0;
        boolean capped = false;
        double sigma = (1 - profile.proficiency()) * profile.noiseScale();

        outer:
        for (OptionSpec opt : profile.options()) {
            List<PerceivedActor> targets;
            try {
                EvalContext base = new EvalContext(obs, profile, opt, null, nav, registry, dctx.random());
                targets = opt.behavior().targets(base);
                if (targets == null) targets = enumerate(opt.targets(), obs);
            } catch (RuntimeException e) {
                rejected.add(rejectedTrace(opt, null, "behavior_error", String.valueOf(e.getMessage()), List.of(), List.of(), 0));
                total++;
                continue;
            }
            for (PerceivedActor t : targets) {
                if (total >= limits.maxCandidates()) {
                    capped = true;
                    break outer;
                }
                total++;
                EvalContext ctx = new EvalContext(obs, profile, opt, t, nav, registry, dctx.random());
                try {
                    List<Map<String, Object>> condTrace = new ArrayList<>();
                    Condition.Check fail = null;
                    for (Condition c : opt.conditions()) {
                        Condition.Check r = c.test(ctx);
                        condTrace.add(J.map("check", c.describe(), "pass", r.pass(), "reason", r.reason(), "detail", r.detail()));
                        if (!r.pass()) { fail = r; break; }
                    }
                    List<Map<String, Object>> consTrace = new ArrayList<>();
                    double base = opt.weight() * score(opt, ctx, consTrace);
                    Map<String, Double> mult = multipliers(opt, t, obs);
                    double s = base;
                    for (double m : mult.values()) s *= m;
                    if (fail != null) {
                        // 被拒候选只保留失败的那条条件，考量明细省略（分数仍保留，用于反事实）
                        rejected.add(new CandidateTrace(opt.id(), t == null ? null : t.id(), null, opt.weight(), base,
                                mult, 0, s, List.of(), List.of(condTrace.get(condTrace.size() - 1)), fail.reason(),
                                fail.detail()));
                        continue;
                    }
                    double noise = sigma > 0 ? dctx.random().nextGaussian() * sigma : 0;
                    s = Math.max(0, s * (1 + noise));
                    CandidateTrace tr = new CandidateTrace(opt.id(), t == null ? null : t.id(), null, opt.weight(),
                            base, mult, noise, s, consTrace, condTrace, null, null);
                    passing.add(new Cand(opt, t, ctx, tr, s));
                } catch (RuntimeException e) {
                    rejected.add(rejectedTrace(opt, t, "behavior_error", e.getClass().getSimpleName() + ": " + e.getMessage(),
                            List.of(), List.of(), 0));
                }
            }
        }
        if (capped) failures.add("candidate_cap: stopped at " + limits.maxCandidates() + " candidates");

        passing.sort(Comparator.comparingDouble((Cand c) -> -c.score()).thenComparing(c -> c.trace().label()));

        Cand chosen = null;
        Intent intent = null;
        List<CandidateTrace> ranked = new ArrayList<>();
        int idx = 0;
        for (; idx < passing.size(); idx++) {
            Cand c = passing.get(idx);
            if (c.score() <= 0) break;
            Behavior.Plan plan;
            try {
                plan = c.option().behavior().plan(c.ctx());
            } catch (RuntimeException e) {
                plan = Behavior.Plan.fail("behavior_error", e.getClass().getSimpleName() + ": " + e.getMessage());
            }
            if (plan == null || !plan.ok()) {
                String reason = plan == null ? "behavior_error" : plan.failReason();
                CandidateTrace ct = c.trace();
                rejected.add(new CandidateTrace(ct.optionId(), ct.target(), null, ct.weight(), ct.base(), ct.multipliers(),
                        ct.noise(), ct.score(), List.of(), List.of(), reason, plan == null ? "null plan" : plan.failDetail()));
                continue;
            }
            chosen = c;
            intent = plan.intent();
            ranked.add(withPlan(c.trace(), intent.describe(), null, null));
            idx++;
            break;
        }
        // 熟练度失误：以 (1-熟练度)×失误率 的概率改选次优的可行候选
        String blunder = null;
        if (chosen != null && profile.blunderRate() > 0 && idx < passing.size()
                && dctx.random().nextDouble() < (1 - profile.proficiency()) * profile.blunderRate()) {
            for (int j = idx; j < passing.size() && j < idx + 3; j++) {
                Cand c = passing.get(j);
                if (c.score() <= 0) break;
                Behavior.Plan plan;
                try { plan = c.option().behavior().plan(c.ctx()); } catch (RuntimeException e) { plan = null; }
                if (plan != null && plan.ok()) {
                    blunder = "blunder: proficiency " + profile.proficiency() + " picked " + c.trace().label()
                            + " over " + chosen.trace().label();
                    chosen = c;
                    intent = plan.intent();
                    ranked.add(0, withPlan(c.trace(), intent.describe(), null, null));
                    break;
                }
            }
        }
        for (int j = idx; j < passing.size(); j++) {
            CandidateTrace t = passing.get(j).trace();
            // 前三名备选保留考量明细，其余只留分数
            ranked.add(ranked.size() < 3 ? t : new CandidateTrace(t.optionId(), t.target(), null, t.weight(), t.base(),
                    t.multipliers(), t.noise(), t.score(), List.of(), List.of(), null, null));
        }
        if (blunder != null) failures.add(blunder);

        if (intent == null) {
            intent = new Intent.Idle("no_viable_candidate");
            failures.add("no_viable_candidate: " + passing.size() + " passed conditions, "
                    + rejected.size() + " rejected");
        }
        intent = withAttention(intent, chosen == null ? null : chosen.target(), obs);

        if (nav.capHits() > 0) failures.add("path_search_cap: " + nav.capHits() + " searches refused");

        CandidateTrace chosenTrace = chosen == null ? null : ranked.get(0);
        List<Map<String, Object>> cf = counterfactuals(chosenTrace, ranked, rejected);

        List<Decision.ClaimRequest> claims = new ArrayList<>();
        List<String> claimKeys = new ArrayList<>();
        if (chosen != null && chosen.option().claim() != null) {
            String key = chosen.ctx().expand(chosen.option().claim());
            claims.add(new Decision.ClaimRequest(key, chosen.option().claimTtlTicks()));
            claimKeys.add(key);
        }

        rejected.sort(Comparator.comparingDouble((CandidateTrace c) -> -c.score()).thenComparing(CandidateTrace::label));
        int cap = limits.maxTraceCandidates();
        List<String> duties = obs.board().dutiesOf(obs.self().id());
        DecisionTrace trace = new DecisionTrace(obs.self().id(), obs.self().role(), "utility:" + profile.id(),
                obs.tick(), obs.perceivedTick(), duties.isEmpty() ? null : String.join(",", duties),
                perceptionSummary(obs), chosenTrace, head(ranked, cap), head(rejected, cap), total, rejected.size(), cf,
                claimKeys, failures, null);
        return new Decision(intent, trace, claims);
    }

    /**
     * 注视：移动/待机时把视线留在威胁上，避免走开后把 Boss 甩出视野角。
     * 优先候选目标（若是敌人），其次集火目标，再次最近的已知敌人。只用观察里的信息。
     */
    static Intent withAttention(Intent intent, PerceivedActor target, Observation obs) {
        String face = null;
        if (target != null && !target.team().equals(obs.self().team())) face = target.id();
        if (face == null && obs.board().focusTarget() != null && obs.actor(obs.board().focusTarget()) != null) {
            face = obs.board().focusTarget();
        }
        if (face == null) {
            double best = Double.MAX_VALUE;
            for (PerceivedActor e : obs.enemies()) {
                double d = e.pos().flatDist(obs.self().pos()) - ("boss".equals(e.role()) ? 1000 : 0);
                if (d < best) { best = d; face = e.id(); }
            }
        }
        return switch (intent) {
            case Intent.MoveTo m -> m.face() == null ? m.withFace(face) : m;
            case Intent.Idle i -> i.face() == null ? i.withFace(face) : i;
            default -> intent;
        };
    }

    private static <T> List<T> head(List<T> l, int n) {
        return l.size() <= n ? List.copyOf(l) : List.copyOf(l.subList(0, n));
    }

    private static CandidateTrace withPlan(CandidateTrace t, String intent, String reason, String detail) {
        return new CandidateTrace(t.optionId(), t.target(), intent, t.weight(), t.base(), t.multipliers(), t.noise(),
                t.score(), t.considerations(), t.conditions(), reason, detail);
    }

    private static CandidateTrace rejectedTrace(OptionSpec o, PerceivedActor t, String reason, String detail,
                                                List<Map<String, Object>> cons, List<Map<String, Object>> conds, double s) {
        return new CandidateTrace(o.id(), t == null ? null : t.id(), null, o.weight(), 0, Map.of(), 0, s, cons, conds,
                reason, detail);
    }

    /** 补偿乘积（避免考量越多分数越低）：s' = s + (1−s)·(1−1/n)·s。 */
    private static double score(OptionSpec opt, EvalContext ctx, List<Map<String, Object>> trace) {
        int n = opt.considerations().size();
        if (n == 0) return 1;
        double mod = 1.0 - 1.0 / n;
        double prod = 1;
        for (Consideration c : opt.considerations()) {
            Map<String, Object> r = c.evaluate(ctx);
            double s = ((Number) r.get("score")).doubleValue();
            double adj = s + (1 - s) * mod * s;
            r.put("adjusted", adj);
            trace.add(r);
            prod *= adj;
            if (prod == 0) break;
        }
        return prod;
    }

    private Map<String, Double> multipliers(OptionSpec opt, PerceivedActor t, Observation obs) {
        Map<String, Double> m = new TreeMap<>();
        if (opt.skillId() != null && profile.castPreferences().containsKey(opt.skillId())) {
            m.put("pref.skill", profile.castPreferences().get(opt.skillId()));
        }
        if (t != null && profile.targetPreferences().containsKey(t.role())) {
            m.put("pref.target." + t.role(), profile.targetPreferences().get(t.role()));
        }
        if (t != null && profile.focusBonus() != 1.0 && t.id().equals(obs.board().focusTarget())) {
            m.put("focus", profile.focusBonus());
        }
        String label = t == null ? opt.id() : opt.id() + "@" + t.id();
        if (profile.inertia() > 0 && label.equals(obs.lastResult().option()) && !obs.lastResult().rejected()) {
            m.put("inertia", 1 + profile.inertia());
        }
        // 规则层刚拒绝过同一候选：大幅降权，避免在过期感知上反复撞墙（原因写在 lastResult.reason）
        if (label.equals(obs.lastResult().option()) && obs.lastResult().rejected()) {
            m.put("lastRejected", 0.1);
        }
        return m;
    }

    private static List<PerceivedActor> enumerate(String kind, Observation obs) {
        return switch (kind) {
            case "none" -> java.util.Collections.singletonList(null);
            case "self" -> List.of(Facts.alliesAndSelf(obs).get(Facts.alliesAndSelf(obs).size() - 1));
            case "enemies" -> obs.enemies();
            case "visibleEnemies" -> obs.enemies().stream().filter(PerceivedActor::visible).toList();
            case "allies" -> obs.allies();
            case "alliesAndSelf" -> Facts.alliesAndSelf(obs);
            case "boss" -> obs.enemies().stream().filter(e -> "boss".equals(e.role())).toList();
            case "adds" -> obs.enemies().stream().filter(e -> "add".equals(e.role())).toList();
            default -> throw new IllegalArgumentException(kind);
        };
    }

    /** 反事实：备选需要多大的权重倍数才能胜出；被条件挡住但分数更高的候选说明「若放开会怎样」。 */
    private static List<Map<String, Object>> counterfactuals(CandidateTrace chosen, List<CandidateTrace> ranked,
                                                             List<CandidateTrace> rejected) {
        List<Map<String, Object>> out = new ArrayList<>();
        double cs = chosen == null ? 0 : chosen.score();
        int n = 0;
        for (int i = 1; i < ranked.size() && n < 3; i++) {
            CandidateTrace a = ranked.get(i);
            if (a.score() <= 0) break;
            n++;
            out.add(J.map("kind", "runner_up", "candidate", a.label(), "score", a.score(), "gap", cs - a.score(),
                    "flipWeightMultiplier", a.score() > 0 ? cs / a.score() : null));
        }
        List<CandidateTrace> blocked = new ArrayList<>(rejected);
        blocked.sort(Comparator.comparingDouble((CandidateTrace c) -> -c.score()).thenComparing(CandidateTrace::label));
        n = 0;
        for (CandidateTrace r : blocked) {
            if (n >= 3 || r.score() <= cs) break;
            if (!INFORMATIVE_BLOCKS.contains(r.rejectReason())) continue;
            out.add(J.map("kind", "blocked_better", "candidate", r.label(), "score", r.score(),
                    "blockedBy", r.rejectReason(), "detail", r.rejectDetail()));
            n++;
        }
        return out;
    }

    private static Map<String, Object> perceptionSummary(Observation obs) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("decisionTick", obs.tick());
        m.put("perceivedTick", obs.perceivedTick());
        List<Object> seen = new ArrayList<>();
        List<Object> remembered = new ArrayList<>();
        for (PerceivedActor a : obs.actors()) {
            if (a.team().equals(obs.self().team())) continue;
            if (a.visible()) seen.add(a.id() + "(" + a.source() + ")");
            else remembered.add(J.map("id", a.id(), "source", a.source(), "ageTicks", obs.tick() - a.lastSeenTick()));
        }
        m.put("enemiesVisible", seen);
        m.put("enemiesRemembered", remembered);
        List<Object> hz = new ArrayList<>();
        for (PerceivedHazard h : obs.hazards()) {
            hz.add(J.map("id", h.id(), "skill", h.skillId(), "publishTick", h.publishTick(),
                    "firstSeenTick", h.firstSeenTick(), "ticksLeft", h.ticksLeft(obs.tick())));
        }
        m.put("hazards", hz);
        m.put("knownEnemySkills", new ArrayList<>(new java.util.TreeSet<>(obs.knownEnemySkills())));
        return m;
    }
}
