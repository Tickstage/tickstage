package studio.combat.ai.bridge.runtime;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.api.DecisionTrace;
import studio.combat.ai.json.J;

/**
 * 一次 AI 决策从「选中」到 core 实际结算的完整生命周期。三段严格分开：
 * <ol>
 *   <li>plan：策略在 perceivedTick 那一帧上选了什么（只代表意图）；</li>
 *   <li>verdict：core 对提交的意图是接受还是拒绝（拒绝码与原文来自 core 的 reject 事件）；</li>
 *   <li>execution / effects：读条、释放或被打断（原因、阶段），以及之后真正落地的命中/治疗/护盾，含迟到结果。</li>
 * </ol>
 * 只有 effects 里有数才算「命中」；被接受不等于成功。
 */
public final class DecisionRecord {
    public final long seq;
    public final String actor;
    public final int n;
    public final int tick, perceivedTick;
    public final String phase, policy, duty;
    public final String option, target, label, intent;
    public final double score;
    public final List<String> claims;
    public final Map<String, Object> perceivedTarget;
    public final Map<String, Object> constraint;
    public final String submitKind, submitAbility, submitTarget;
    public final long rngSeed;
    String obsHash;
    /** 决策时自身被嘲讽/强制的目标（core 的 forcedFocus，本人可知）；无论是否改写都记下，便于整局核对服从性。 */
    String forcedFocus;
    DecisionTrace trace;

    String verdict = "pending";
    String code, message;
    int verdictTick = -1;

    String stage;
    int castTick = -1, releaseTick = -1, interruptTick = -1;
    String interruptReason, interruptStage;

    int hits, heals, shields, statuses, spawned, areaWhiffs, late, afterDeath, exact, inferred;
    double damage, healing, shielding;
    int firstEffect = -1, lastEffect = -1;
    Map<String, Integer> cancelled;

    String claimRelease;
    int claimReleaseTick = -1;
    Map<String, Object> diagnosis;
    boolean closed;

    DecisionRecord(long seq, String actor, int n, int tick, int perceivedTick, String phase, String policy, String duty,
                   String option, String target, String label, String intent, double score, List<String> claims,
                   Map<String, Object> perceivedTarget, Map<String, Object> constraint, String submitKind,
                   String submitAbility, String submitTarget, long rngSeed) {
        this.seq = seq;
        this.actor = actor;
        this.n = n;
        this.tick = tick;
        this.perceivedTick = perceivedTick;
        this.phase = phase;
        this.policy = policy;
        this.duty = duty;
        this.option = option;
        this.target = target;
        this.label = label;
        this.intent = intent;
        this.score = score;
        this.claims = List.copyOf(claims);
        this.perceivedTarget = perceivedTarget;
        this.constraint = constraint;
        this.submitKind = submitKind;
        this.submitAbility = submitAbility;
        this.submitTarget = submitTarget;
        this.rngSeed = rngSeed;
    }

    public String id() { return actor + "@" + tick + "#" + n; }

    /** 用于比较两次运行的决策是否相同：谁、何时、选了什么、提交了什么、是否被约束改写。 */
    public String key() {
        return actor + "|" + tick + "|" + label + "|" + submitKind + "|" + submitAbility + "|" + submitTarget + "|"
                + (constraint == null ? "" : constraint.get("kind"));
    }

    public String verdict() { return verdict; }

    public String code() { return code; }

    int effects() { return hits + heals + shields + statuses + spawned; }

    /** 一个词的最终结论。 */
    public String outcome() {
        if ("rejected".equals(verdict)) return "rejected";
        if ("pending".equals(verdict)) return "pending";
        if (!"cast".equals(submitKind)) return "move".equals(submitKind) ? "moved" : "held";
        if (interruptTick >= 0 && releaseTick < 0) return "interrupted";
        if (releaseTick < 0) return castTick < 0 ? "accepted" : closed ? "unfinished" : "in_progress";
        if (effects() > 0) return "landed";
        if (cancelled != null && !cancelled.isEmpty()) return "released_cancelled";
        return "released_no_effect";
    }

    void effect(String type, double amount, int at, boolean isLate, boolean casterDead, boolean exactLink) {
        switch (type) {
            case "hit" -> { hits++; damage += amount; }
            case "heal" -> { heals++; healing += amount; }
            case "shield" -> { shields++; shielding += amount; }
            case "status" -> statuses++;
            case "spawn" -> spawned++;
            default -> {}
        }
        if (firstEffect < 0) firstEffect = at;
        lastEffect = at;
        if (isLate) late++;
        if (casterDead) afterDeath++;
        if (exactLink) exact++; else inferred++;
    }

    void cancel(String reason) {
        if (cancelled == null) cancelled = new TreeMap<>();
        cancelled.merge(reason == null ? "unknown" : reason, 1, Integer::sum);
    }

    private static double r2(double v) { return Math.round(v * 100) / 100.0; }

    public Map<String, Object> toJson(boolean withTrace) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("id", id());
        m.put("seq", seq);
        m.put("actor", actor);
        m.put("n", n);
        m.put("tick", tick);
        m.put("perceivedTick", perceivedTick);
        m.put("reactionDelay", tick - perceivedTick);
        if (phase != null) m.put("phase", phase);
        m.put("policy", policy);
        if (duty != null) m.put("duty", duty);
        m.put("plan", J.map("option", option, "target", target, "label", label, "intent", intent, "score", score,
                "claims", claims.isEmpty() ? null : claims, "perceivedTarget", perceivedTarget));
        if (forcedFocus != null) m.put("forcedFocus", forcedFocus);
        if (constraint != null) m.put("constraint", constraint);
        m.put("submitted", J.map("kind", submitKind, "ability", submitAbility, "target", submitTarget));
        m.put("verdict", J.map("status", verdict, "code", code, "message", message, "tick", verdictTick < 0 ? null : verdictTick));
        if ("cast".equals(submitKind) && !"rejected".equals(verdict)) {
            Map<String, Object> ex = new LinkedHashMap<>();
            ex.put("stage", stage);
            ex.put("castTick", castTick < 0 ? null : castTick);
            ex.put("releaseTick", releaseTick < 0 ? null : releaseTick);
            if (interruptTick >= 0) ex.put("interrupt", J.map("tick", interruptTick, "reason", interruptReason, "stage", interruptStage));
            m.put("execution", ex);
            Map<String, Object> ef = new LinkedHashMap<>();
            ef.put("hits", hits);
            ef.put("damage", r2(damage));
            ef.put("heals", heals);
            ef.put("healing", r2(healing));
            ef.put("shields", shields);
            ef.put("statuses", statuses);
            if (spawned > 0) ef.put("spawned", spawned);
            if (areaWhiffs > 0) ef.put("areaWhiffs", areaWhiffs);
            if (cancelled != null) ef.put("cancelled", cancelled);
            ef.put("firstTick", firstEffect < 0 ? null : firstEffect);
            ef.put("lastTick", lastEffect < 0 ? null : lastEffect);
            if (late > 0) ef.put("lateAfterNextDecision", late);
            if (afterDeath > 0) ef.put("afterCasterDeath", afterDeath);
            ef.put("links", J.map("exact", exact, "inferred", inferred));
            m.put("effects", ef);
        }
        if (claimRelease != null) m.put("claimsReleased", J.map("reason", claimRelease, "tick", claimReleaseTick));
        if (diagnosis != null) m.put("diagnosis", diagnosis);
        m.put("outcome", outcome());
        m.put("rngSeed", Long.toUnsignedString(rngSeed, 16));
        if (obsHash != null) m.put("obsHash", obsHash);
        if (withTrace && trace != null) m.put("trace", trace.toJson());
        return m;
    }
}
