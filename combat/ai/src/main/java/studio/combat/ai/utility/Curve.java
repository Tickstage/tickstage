package studio.combat.ai.utility;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import studio.combat.ai.json.J;
import studio.combat.ai.json.JsonException;

/**
 * 响应曲线：输入已归一化到 [0,1]，输出夹到 [0,1]。
 * linear(slope, intercept) | power(exponent) | logistic(steepness, midpoint) | inverse |
 * step(threshold, below, above) | bell(mean, width) | points([[x,y],...]，分段线性)。
 */
public interface Curve {
    double apply(double x);

    static double clamp01(double v) {
        if (Double.isNaN(v)) return 0;
        return Math.max(0, Math.min(1, v));
    }

    static Curve fromJson(Object o) {
        if (o == null) return x -> clamp01(x);
        Map<String, Object> m = J.obj(o, "curve");
        String type = J.str(m, "type", "linear");
        return switch (type) {
            case "linear" -> {
                double s = J.num(m, "slope", 1), b = J.num(m, "intercept", 0);
                yield x -> clamp01(s * x + b);
            }
            case "power" -> {
                double e = J.num(m, "exponent", 2);
                yield x -> clamp01(StrictMath.pow(clamp01(x), e));
            }
            case "logistic" -> {
                double k = J.num(m, "steepness", 10), mid = J.num(m, "midpoint", 0.5);
                yield x -> clamp01(1.0 / (1.0 + StrictMath.exp(-k * (x - mid))));
            }
            case "inverse" -> x -> clamp01(1 - x);
            case "step" -> {
                double t = J.num(m, "threshold", 0.5), lo = J.num(m, "below", 0), hi = J.num(m, "above", 1);
                yield x -> clamp01(x < t ? lo : hi);
            }
            case "bell" -> {
                double mu = J.num(m, "mean", 0.5), w = Math.max(1e-6, J.num(m, "width", 0.2));
                yield x -> clamp01(StrictMath.exp(-((x - mu) * (x - mu)) / (2 * w * w)));
            }
            case "points" -> {
                List<double[]> pts = new ArrayList<>();
                for (Object p : J.arr(m.get("points"), "points")) {
                    List<Object> xy = J.arr(p, "point");
                    pts.add(new double[]{((Number) xy.get(0)).doubleValue(), ((Number) xy.get(1)).doubleValue()});
                }
                if (pts.isEmpty()) throw new JsonException("points curve needs points");
                pts.sort((a, b) -> Double.compare(a[0], b[0]));
                yield x -> {
                    if (x <= pts.get(0)[0]) return clamp01(pts.get(0)[1]);
                    for (int i = 1; i < pts.size(); i++) {
                        double[] a = pts.get(i - 1), b = pts.get(i);
                        if (x <= b[0]) {
                            double u = b[0] == a[0] ? 1 : (x - a[0]) / (b[0] - a[0]);
                            return clamp01(a[1] + (b[1] - a[1]) * u);
                        }
                    }
                    return clamp01(pts.get(pts.size() - 1)[1]);
                };
            }
            default -> throw new JsonException("unknown curve type '" + type + "'");
        };
    }
}
