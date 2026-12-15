package studio.combat.ai.utility;

import java.util.List;
import java.util.Map;
import studio.combat.ai.json.J;

/**
 * 考量：从事实读取原始输入，按 range 归一化，再过曲线。缺失的事实（NaN）按 missing 值处理。
 */
public record Consideration(String name, String input, double min, double max, Curve curve, double missing) {

    public static Consideration fromJson(Map<String, Object> m) {
        List<Object> r = J.arrOr(m, "range");
        double lo = r.size() == 2 ? ((Number) r.get(0)).doubleValue() : 0;
        double hi = r.size() == 2 ? ((Number) r.get(1)).doubleValue() : 1;
        String input = J.str(m, "input");
        return new Consideration(J.str(m, "name", input), input, lo, hi, Curve.fromJson(m.get("curve")),
                J.num(m, "missing", 0));
    }

    public Map<String, Object> evaluate(EvalContext ctx) {
        double raw = ctx.fact(input);
        double norm;
        double score;
        if (Double.isNaN(raw)) {
            norm = Double.NaN;
            score = Curve.clamp01(missing);
        } else {
            norm = max == min ? (raw >= max ? 1 : 0) : Curve.clamp01((raw - min) / (max - min));
            score = curve.apply(norm);
        }
        return J.map("name", name, "input", input, "raw", Double.isNaN(raw) ? null : raw,
                "normalized", Double.isNaN(norm) ? null : norm, "score", score);
    }
}
