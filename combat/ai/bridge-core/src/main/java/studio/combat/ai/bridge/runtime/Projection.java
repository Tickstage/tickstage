package studio.combat.ai.bridge.runtime;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import studio.combat.model.Diagnostic;

/**
 * 宿主把 core 世界投影给 combat-ai 时，额外提供哪些公开信息。默认 {@link #LEGACY}：与旧版运行时、旧桥逐位一致。
 * <ul>
 *   <li>{@code bodyRadius}：单位体型半径。射程按 core 的 edge 语义判定（对单位施放量到目标体表，对地点施放量到中心）。</li>
 *   <li>{@code summonOwner}：召唤物的主人（公开可见）。{@code self.ownSummons} 按主人计数，不再依赖 ArenaSim 的命名约定。</li>
 *   <li>{@code statuses}：本人全部状态；他人身上带可见特效（fx）的状态。都在记帧时快照，按反应延迟回看。</li>
 *   <li>{@code skillShape}：技能的实际作用半径（真正结算效果的那层 area 的半径），供 clusterSize 等事实使用。</li>
 * </ul>
 * 时间事实（{@code time.tick}、{@code self.phaseTicks} 与 afterTick 条件）不受开关影响，总是可用：它们只读真实战斗 tick。
 */
public record Projection(boolean bodyRadius, boolean summonOwner, boolean statuses, boolean skillShape) {
    public static final Projection LEGACY = new Projection(false, false, false, false);
    public static final Projection CORE_V2 = new Projection(true, true, true, true);
    static final List<String> FLAGS = List.of("bodyRadius", "summonOwner", "statuses", "skillShape");

    public String preset() {
        return equals(LEGACY) ? "legacy" : equals(CORE_V2) ? "core-v2" : "custom";
    }

    public Map<String, Object> toJson() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("preset", preset());
        m.put("bodyRadius", bodyRadius);
        m.put("summonOwner", summonOwner);
        m.put("statuses", statuses);
        m.put("skillShape", skillShape);
        return m;
    }

    /** "legacy" | "core-v2" | {"preset": ..., 各开关: bool}。缺省为 legacy。 */
    static Projection parse(Object spec, List<Diagnostic> errs) {
        if (spec == null) return LEGACY;
        if (spec instanceof String s) {
            Projection p = preset(s);
            if (p == null) errs.add(Diagnostic.error("bad_projection", "$.projection", "unknown projection preset \"" + s + "\"",
                    "use \"legacy\" or \"core-v2\""));
            return p == null ? LEGACY : p;
        }
        if (!(spec instanceof Map<?, ?> raw)) {
            errs.add(Diagnostic.error("bad_projection", "$.projection", "projection must be a preset name or an object", null));
            return LEGACY;
        }
        Projection base = LEGACY;
        Object pre = raw.get("preset");
        if (pre != null) {
            base = pre instanceof String s ? preset(s) : null;
            if (base == null) {
                errs.add(Diagnostic.error("bad_projection", "$.projection.preset", "unknown projection preset " + pre, "use \"legacy\" or \"core-v2\""));
                base = LEGACY;
            }
        }
        boolean[] f = {base.bodyRadius, base.summonOwner, base.statuses, base.skillShape};
        for (var e : raw.entrySet()) {
            String k = String.valueOf(e.getKey());
            if (k.equals("preset")) continue;
            int i = FLAGS.indexOf(k);
            if (i < 0) {
                errs.add(Diagnostic.error("bad_projection", "$.projection." + k, "unknown projection flag \"" + k + "\"",
                        studio.combat.model.Schema.suggest(k, FLAGS)));
            } else if (!(e.getValue() instanceof Boolean b)) {
                errs.add(Diagnostic.error("bad_projection", "$.projection." + k, "projection flag must be true or false", null));
            } else {
                f[i] = b;
            }
        }
        return new Projection(f[0], f[1], f[2], f[3]);
    }

    private static Projection preset(String s) {
        return switch (s) {
            case "legacy" -> LEGACY;
            case "core-v2" -> CORE_V2;
            default -> null;
        };
    }
}
