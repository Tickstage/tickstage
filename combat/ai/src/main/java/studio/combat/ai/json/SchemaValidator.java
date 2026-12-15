package studio.combat.ai.json;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

/**
 * JSON Schema（2020-12）子集校验器：type / required / properties / additionalProperties / items /
 * enum / const / minimum / maximum / minItems / maxItems / minLength / anyOf / oneOf / $ref(#/$defs/..)。
 * 只为让仓库里的 schema 与实例保持一致，不追求完整实现。
 */
public final class SchemaValidator {
    public static final List<String> NAMES = List.of("profile", "scenario", "decisions", "replay", "summary", "experiment");
    private static final int MAX_ERRORS = 50;

    private SchemaValidator() {}

    public static String schemaText(String name) {
        try (InputStream in = SchemaValidator.class.getResourceAsStream("/schema/" + name + ".schema.json")) {
            if (in == null) throw new JsonException("no schema '" + name + "'");
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        } catch (IOException e) {
            throw new JsonException("cannot read schema " + name + ": " + e.getMessage());
        }
    }

    public static Map<String, Object> schema(String name) {
        return J.obj(Json.parse(schemaText(name)), "schema");
    }

    public static String nameForFormat(String format) {
        if (format == null) return null;
        return switch (format) {
            case "studio.combat.ai.profile" -> "profile";
            case "studio.combat.ai.scenario" -> "scenario";
            case "studio.combat.ai.decisions" -> "decisions";
            case "studio.combat.replay" -> "replay";
            case "studio.combat.ai.summary" -> "summary";
            case "studio.combat.ai.experiment" -> "experiment";
            default -> null;
        };
    }

    public static List<String> validate(Object instance, String schemaName) {
        Map<String, Object> root = schema(schemaName);
        List<String> errors = new ArrayList<>();
        check(instance, root, root, "$", errors);
        return errors;
    }

    @SuppressWarnings("unchecked")
    private static void check(Object v, Map<String, Object> s, Map<String, Object> root, String path, List<String> errs) {
        if (errs.size() >= MAX_ERRORS) return;
        if (s.containsKey("$ref")) {
            String ref = (String) s.get("$ref");
            if (!ref.startsWith("#/$defs/")) { errs.add(path + ": unsupported $ref " + ref); return; }
            Map<String, Object> defs = J.obj(root.get("$defs"), "$defs");
            Object target = defs.get(ref.substring(8));
            if (target == null) { errs.add(path + ": unknown $ref " + ref); return; }
            check(v, (Map<String, Object>) target, root, path, errs);
        }
        if (s.containsKey("type") && !typeOk(v, s.get("type"))) {
            errs.add(path + ": expected " + s.get("type") + " but got " + typeName(v));
            return;
        }
        if (s.containsKey("const") && !eq(s.get("const"), v)) errs.add(path + ": must equal " + s.get("const"));
        if (s.containsKey("enum")) {
            boolean ok = false;
            for (Object e : (List<Object>) s.get("enum")) if (eq(e, v)) { ok = true; break; }
            if (!ok) errs.add(path + ": " + v + " not in " + s.get("enum"));
        }
        if (v instanceof Number n) {
            if (s.get("minimum") instanceof Number mn && n.doubleValue() < mn.doubleValue()) errs.add(path + ": < minimum " + mn);
            if (s.get("maximum") instanceof Number mx && n.doubleValue() > mx.doubleValue()) errs.add(path + ": > maximum " + mx);
        }
        if (v instanceof String str && s.get("minLength") instanceof Number ml && str.length() < ml.intValue()) {
            errs.add(path + ": shorter than " + ml);
        }
        if (v instanceof List<?> l) {
            if (s.get("minItems") instanceof Number mi && l.size() < mi.intValue()) errs.add(path + ": fewer than " + mi + " items");
            if (s.get("maxItems") instanceof Number mx && l.size() > mx.intValue()) errs.add(path + ": more than " + mx + " items");
            if (s.get("items") instanceof Map<?, ?> is) {
                for (int i = 0; i < l.size(); i++) check(l.get(i), (Map<String, Object>) is, root, path + "[" + i + "]", errs);
            }
        }
        if (v instanceof Map<?, ?> m0) {
            Map<String, Object> m = (Map<String, Object>) m0;
            for (Object r : (List<Object>) s.getOrDefault("required", List.of())) {
                if (!m.containsKey((String) r)) errs.add(path + ": missing required '" + r + "'");
            }
            Map<String, Object> props = (Map<String, Object>) s.getOrDefault("properties", Map.of());
            Object addl = s.get("additionalProperties");
            for (var e : m.entrySet()) {
                Object ps = props.get(e.getKey());
                if (ps instanceof Map<?, ?> pm) {
                    check(e.getValue(), (Map<String, Object>) pm, root, path + "." + e.getKey(), errs);
                } else if (Boolean.FALSE.equals(addl)) {
                    errs.add(path + ": unknown property '" + e.getKey() + "'");
                } else if (addl instanceof Map<?, ?> am) {
                    check(e.getValue(), (Map<String, Object>) am, root, path + "." + e.getKey(), errs);
                }
            }
        }
        if (s.containsKey("anyOf") || s.containsKey("oneOf")) {
            List<Object> alts = (List<Object>) (s.containsKey("anyOf") ? s.get("anyOf") : s.get("oneOf"));
            int matched = 0;
            List<String> first = null;
            for (Object alt : alts) {
                List<String> sub = new ArrayList<>();
                check(v, (Map<String, Object>) alt, root, path, sub);
                if (sub.isEmpty()) matched++;
                else if (first == null || sub.size() < first.size()) first = sub;
            }
            if (matched == 0) {
                errs.add(path + ": matches none of the alternatives" + (first == null ? "" : " (closest: " + first.get(0) + ")"));
            } else if (s.containsKey("oneOf") && matched > 1) {
                errs.add(path + ": matches more than one alternative");
            }
        }
    }

    private static boolean typeOk(Object v, Object type) {
        if (type instanceof List<?> l) {
            for (Object t : l) if (typeOk(v, t)) return true;
            return false;
        }
        return switch ((String) type) {
            case "object" -> v instanceof Map;
            case "array" -> v instanceof List;
            case "string" -> v instanceof String;
            case "number" -> v instanceof Number;
            case "integer" -> v instanceof Number n && n.doubleValue() == Math.rint(n.doubleValue());
            case "boolean" -> v instanceof Boolean;
            case "null" -> v == null;
            default -> false;
        };
    }

    private static String typeName(Object v) {
        if (v == null) return "null";
        if (v instanceof Map) return "object";
        if (v instanceof List) return "array";
        if (v instanceof Number) return "number";
        if (v instanceof Boolean) return "boolean";
        return "string";
    }

    private static boolean eq(Object a, Object b) {
        if (a instanceof Number x && b instanceof Number y) return x.doubleValue() == y.doubleValue();
        return a == null ? b == null : a.equals(b);
    }
}
