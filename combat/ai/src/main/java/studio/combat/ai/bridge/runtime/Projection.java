package studio.combat.ai.bridge.runtime;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import studio.combat.model.Diagnostic;

public record Projection(boolean bodyRadius, boolean summonOwner, boolean statuses, boolean skillShape) {
    public static final Projection CORE_V2 = new Projection(true, true, true, true);
    static final List<String> FLAGS = List.of("bodyRadius", "summonOwner", "statuses", "skillShape");

    public String preset() {
        return equals(CORE_V2) ? "core-v2" : "custom";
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

    static Projection parse(Object spec, List<Diagnostic> errs) {
        if (spec == null || "core-v2".equals(spec)) return CORE_V2;
        if (!(spec instanceof Map<?, ?> raw)) {
            errs.add(Diagnostic.error("bad_projection", "$.projection", "projection must be core-v2 or an object", null));
            return CORE_V2;
        }
        if (raw.containsKey("preset") && !"core-v2".equals(raw.get("preset"))) {
            errs.add(Diagnostic.error("bad_projection", "$.projection.preset", "unknown projection preset " + raw.get("preset"), "use core-v2"));
        }
        boolean[] f = {true, true, true, true};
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
}
