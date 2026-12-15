package studio.combat.model;

import java.util.ArrayList;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Pattern;

/**
 * Registry of object/union definitions plus the generic structural validator and JSON-Schema exporter.
 * Keys starting with {@code x-} are an extension namespace: accepted anywhere and ignored.
 */
public final class Schema {
    public record Field(String name, T type, boolean required, Object def, String doc) {}

    public record ObjDef(String name, String doc, List<Field> fields) {
        public Field field(String n) {
            for (Field f : fields) if (f.name.equals(n)) return f;
            return null;
        }
    }

    public record UnionDef(String name, String doc, String discriminator, Map<String, String> variants) {}

    private final Map<String, ObjDef> objects = new LinkedHashMap<>();
    private final Map<String, UnionDef> unions = new LinkedHashMap<>();
    private final String root;
    private final boolean closed;

    public Schema(String root, boolean closed) { this.root = root; this.closed = closed; }

    public static Field req(String name, T type, String doc) { return new Field(name, type, true, null, doc); }
    public static Field opt(String name, T type, Object def, String doc) { return new Field(name, type, false, def, doc); }

    public Schema obj(String name, String doc, Field... fields) { objects.put(name, new ObjDef(name, doc, List.of(fields))); return this; }

    public Schema union(String name, String doc, String disc, Map<String, String> variants) {
        unions.put(name, new UnionDef(name, doc, disc, variants)); return this;
    }

    public Map<String, ObjDef> objects() { return objects; }
    public Map<String, UnionDef> unions() { return unions; }
    public String root() { return root; }

    // ---------------------------------------------------------------- validation

    public List<Diagnostic> validate(Object doc) {
        List<Diagnostic> out = new ArrayList<>();
        check(doc, T.obj(root), "$", out);
        return out;
    }

    private static final Map<String, Pattern> PATTERNS = new java.util.concurrent.ConcurrentHashMap<>();

    @SuppressWarnings("unchecked")
    private void check(Object v, T t, String path, List<Diagnostic> out) {
        switch (t.kind) {
            case ANY -> {}
            case STRING -> {
                if (!(v instanceof String s)) { type(out, path, "string", v); return; }
                if (t.constant != null && !t.constant.equals(s))
                    out.add(Diagnostic.error("bad_value", path, "must be \"" + t.constant + "\", got \"" + s + "\"", "set it to \"" + t.constant + "\""));
                if (t.enums != null && !t.enums.contains(s))
                    out.add(Diagnostic.error("bad_enum", path, "\"" + s + "\" is not one of " + t.enums, suggest(s, t.enums)));
                if (t.pattern != null && !PATTERNS.computeIfAbsent(t.pattern, Pattern::compile).matcher(s).matches())
                    out.add(Diagnostic.error("bad_id", path, "\"" + s + "\" is not a valid id (lowercase letters, digits, '_', '.', '-')",
                            "use e.g. \"" + s.toLowerCase().replaceAll("[^a-z0-9_.-]", "_") + "\""));
            }
            case INT, NUMBER -> {
                if (!(v instanceof Number n)) { type(out, path, t.kind == T.Kind.INT ? "integer" : "number", v); return; }
                if (t.kind == T.Kind.INT && !(v instanceof Long || v instanceof Integer || v instanceof Short)) {
                    out.add(Diagnostic.error("bad_type", path, "expected an integer, got " + v, "ticks and counts are whole numbers; use " + Math.round(n.doubleValue())));
                    return;
                }
                double d = n.doubleValue();
                if (t.min != null && d < t.min)
                    out.add(Diagnostic.error("out_of_range", path, "value " + v + " is below minimum " + fmt(t.min), "use a value >= " + fmt(t.min)));
                if (t.max != null && d > t.max)
                    out.add(Diagnostic.error("out_of_range", path, "value " + v + " is above maximum " + fmt(t.max), "use a value <= " + fmt(t.max)));
            }
            case BOOL -> { if (!(v instanceof Boolean)) type(out, path, "boolean", v); }
            case VEC3 -> {
                if (!(v instanceof List<?> l) || l.size() != 3 || !l.stream().allMatch(x -> x instanceof Number))
                    out.add(Diagnostic.error("bad_type", path, "expected [x, y, z] (three numbers, blocks)", "e.g. [0, 64, 0]"));
            }
            case ARRAY -> {
                if (!(v instanceof List<?> l)) { type(out, path, "array", v); return; }
                if (t.minItems != null && l.size() < t.minItems)
                    out.add(Diagnostic.error("too_few", path, "needs at least " + t.minItems + " item(s)", null));
                for (int k = 0; k < l.size(); k++) check(l.get(k), t.item, path + "[" + k + "]", out);
            }
            case MAP -> {
                if (!(v instanceof Map<?, ?> m)) { type(out, path, "object", v); return; }
                for (Map.Entry<?, ?> e : m.entrySet()) check(e.getValue(), t.item, path + "." + e.getKey(), out);
            }
            case OBJECT -> {
                if (!(v instanceof Map<?, ?> m)) { type(out, path, "object", v); return; }
                checkObj((Map<String, Object>) m, objects.get(t.ref), path, out, null);
            }
            case UNION -> {
                if (!(v instanceof Map<?, ?> m)) { type(out, path, "object", v); return; }
                UnionDef u = unions.get(t.ref);
                Object d = m.get(u.discriminator);
                if (!(d instanceof String ds)) {
                    out.add(Diagnostic.error("missing_field", path + "." + u.discriminator, "missing \"" + u.discriminator + "\" for " + u.name,
                            "one of " + u.variants.keySet()));
                    return;
                }
                String target = u.variants.get(ds);
                if (target == null) {
                    out.add(Diagnostic.error("bad_enum", path + "." + u.discriminator, "unknown " + u.name + " " + u.discriminator + " \"" + ds + "\"",
                            suggest(ds, new ArrayList<>(u.variants.keySet()))));
                    return;
                }
                checkObj((Map<String, Object>) m, objects.get(target), path, out, u.discriminator);
            }
        }
    }

    private void checkObj(Map<String, Object> m, ObjDef def, String path, List<Diagnostic> out, String disc) {
        for (Field f : def.fields) {
            if (f.required && !m.containsKey(f.name))
                out.add(Diagnostic.error("missing_field", path + "." + f.name, def.name + " requires \"" + f.name + "\" (" + f.type.describe() + ")", f.doc));
        }
        for (Map.Entry<String, Object> e : m.entrySet()) {
            String k = e.getKey();
            if (k.startsWith("x-") || k.equals(disc)) continue;
            Field f = def.field(k);
            if (f == null) {
                if (!closed) continue;
                List<String> names = new ArrayList<>();
                for (Field ff : def.fields) names.add(ff.name);
                out.add(Diagnostic.error("unknown_field", path + "." + k, def.name + " has no field \"" + k + "\"", suggest(k, names)));
                continue;
            }
            if (e.getValue() == null && !f.required) continue;
            check(e.getValue(), f.type, path + "." + k, out);
        }
    }

    private static void type(List<Diagnostic> out, String path, String want, Object got) {
        String g = got == null ? "null" : got instanceof String ? "string" : got instanceof Number ? "number" : got instanceof Boolean ? "boolean"
                : got instanceof List ? "array" : "object";
        out.add(Diagnostic.error("bad_type", path, "expected " + want + ", got " + g, null));
    }

    private static String fmt(double d) { return d == Math.rint(d) ? Long.toString((long) d) : Double.toString(d); }

    /** "did you mean" hint by edit distance; falls back to listing the options. */
    public static String suggest(String got, List<String> options) {
        String best = options.stream().min(Comparator.comparingInt((String o) -> lev(got.toLowerCase(), o.toLowerCase())).thenComparing(o -> o)).orElse(null);
        if (best != null && lev(got.toLowerCase(), best.toLowerCase()) <= Math.max(2, got.length() / 3)) return "did you mean \"" + best + "\"?";
        return options.size() <= 24 ? "expected one of " + options : null;
    }

    static int lev(String a, String b) {
        int[] p = new int[b.length() + 1], c = new int[b.length() + 1];
        for (int j = 0; j <= b.length(); j++) p[j] = j;
        for (int i = 1; i <= a.length(); i++) {
            c[0] = i;
            for (int j = 1; j <= b.length(); j++)
                c[j] = Math.min(Math.min(c[j - 1] + 1, p[j] + 1), p[j - 1] + (a.charAt(i - 1) == b.charAt(j - 1) ? 0 : 1));
            int[] s = p; p = c; c = s;
        }
        return p[b.length()];
    }

    // ---------------------------------------------------------------- JSON Schema export

    public Map<String, Object> toJsonSchema(String id, String title) {
        Map<String, Object> s = new LinkedHashMap<>();
        s.put("$schema", "https://json-schema.org/draft/2020-12/schema");
        s.put("$id", id);
        s.put("title", title);
        s.put("$ref", "#/$defs/" + root);
        Map<String, Object> defs = new LinkedHashMap<>();
        for (ObjDef o : objects.values()) defs.put(o.name, objSchema(o, null));
        for (UnionDef u : unions.values()) {
            Map<String, Object> d = new LinkedHashMap<>();
            d.put("description", u.doc);
            List<Object> one = new ArrayList<>();
            for (Map.Entry<String, String> e : u.variants.entrySet()) {
                Map<String, Object> v = objSchema(objects.get(e.getValue()), u.discriminator);
                @SuppressWarnings("unchecked") Map<String, Object> props = (Map<String, Object>) v.get("properties");
                Map<String, Object> disc = new LinkedHashMap<>();
                disc.put("const", e.getKey());
                Map<String, Object> np = new LinkedHashMap<>();
                np.put(u.discriminator, disc);
                np.putAll(props);
                v.put("properties", np);
                @SuppressWarnings("unchecked") List<Object> req = (List<Object>) v.get("required");
                req.add(0, u.discriminator);
                one.add(v);
            }
            d.put("oneOf", one);
            defs.put(u.name, d);
        }
        s.put("$defs", defs);
        return s;
    }

    private Map<String, Object> objSchema(ObjDef o, String disc) {
        Map<String, Object> d = new LinkedHashMap<>();
        d.put("type", "object");
        if (o.doc != null) d.put("description", o.doc);
        Map<String, Object> props = new LinkedHashMap<>();
        List<Object> req = new ArrayList<>();
        for (Field f : o.fields) {
            Map<String, Object> p = typeSchema(f.type);
            if (f.doc != null) p.put("description", f.doc);
            if (f.def != null) p.put("default", f.def);
            props.put(f.name, p);
            if (f.required) req.add(f.name);
        }
        d.put("properties", props);
        d.put("required", req);
        Map<String, Object> pp = new LinkedHashMap<>();
        pp.put("^x-", Map.of());
        d.put("patternProperties", pp);
        if (closed) d.put("additionalProperties", false);
        return d;
    }

    private Map<String, Object> typeSchema(T t) {
        Map<String, Object> p = new LinkedHashMap<>();
        switch (t.kind) {
            case STRING -> {
                p.put("type", "string");
                if (t.enums != null) p.put("enum", t.enums);
                if (t.constant != null) p.put("const", t.constant);
                if (t.pattern != null) p.put("pattern", t.pattern);
            }
            case INT, NUMBER -> {
                p.put("type", t.kind == T.Kind.INT ? "integer" : "number");
                if (t.constant != null) p.put("const", t.constant);
                else {
                    if (t.min != null && t.min != -Double.MAX_VALUE) p.put("minimum", t.min);
                    if (t.max != null && t.max != Double.MAX_VALUE) p.put("maximum", t.max);
                }
            }
            case BOOL -> p.put("type", "boolean");
            case VEC3 -> {
                p.put("type", "array");
                p.put("items", Map.of("type", "number"));
                p.put("minItems", 3);
                p.put("maxItems", 3);
            }
            case OBJECT, UNION -> p.put("$ref", "#/$defs/" + t.ref);
            case ARRAY -> {
                p.put("type", "array");
                p.put("items", typeSchema(t.item));
                if (t.minItems != null) p.put("minItems", t.minItems);
            }
            case MAP -> {
                p.put("type", "object");
                p.put("additionalProperties", typeSchema(t.item));
            }
            case ANY -> {}
        }
        return p;
    }
}
