package studio.combat.model;

import studio.combat.json.Json;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

/**
 * Tuning overrides applied to the raw document before validation: {@code path=value}.
 * Path segments: {@code key}, {@code [n]}, {@code [id=x]} (first array element whose id is x).
 * Value is parsed as JSON, falling back to a plain string. Example:
 * {@code abilities[id=prism_rain].effects[0].warnTicks=30}.
 */
public final class Overrides {
    private Overrides() {}

    @SuppressWarnings("unchecked")
    public static void apply(Object tree, String spec) {
        // the first '=' outside brackets separates path from value
        int depth = 0, eq = -1;
        for (int k = 0; k < spec.length(); k++) {
            char c = spec.charAt(k);
            if (c == '[') depth++;
            else if (c == ']') depth--;
            else if (c == '=' && depth == 0) { eq = k; break; }
        }
        if (eq <= 0) throw new IllegalArgumentException("expected path=value");
        String path = spec.substring(0, eq).trim(), raw = spec.substring(eq + 1).trim();
        if (path.startsWith("$.")) path = path.substring(2);
        Object value;
        try { value = Json.parse(raw); } catch (Json.ParseException e) { value = raw; }
        List<String> segs = split(path);
        Object cur = tree;
        for (int k = 0; k < segs.size() - 1; k++) cur = step(cur, segs.get(k), path);
        String last = segs.get(segs.size() - 1);
        if (last.startsWith("[")) {
            if (!(cur instanceof List<?> l)) throw new IllegalArgumentException("not an array at " + last + " in " + path);
            int idx = index((List<Object>) l, last, path);
            ((List<Object>) l).set(idx, value);
        } else {
            if (!(cur instanceof Map<?, ?> m)) throw new IllegalArgumentException("not an object before ." + last + " in " + path);
            ((Map<String, Object>) m).put(last, value);
        }
    }

    private static List<String> split(String path) {
        List<String> out = new ArrayList<>();
        StringBuilder b = new StringBuilder();
        for (int k = 0; k < path.length(); k++) {
            char c = path.charAt(k);
            if (c == '.') { if (b.length() > 0) out.add(b.toString()); b.setLength(0); }
            else if (c == '[') {
                if (b.length() > 0) out.add(b.toString());
                b.setLength(0);
                int end = path.indexOf(']', k);
                if (end < 0) throw new IllegalArgumentException("unclosed [ in " + path);
                out.add(path.substring(k, end + 1));
                k = end;
            } else b.append(c);
        }
        if (b.length() > 0) out.add(b.toString());
        if (out.isEmpty()) throw new IllegalArgumentException("empty path");
        return out;
    }

    @SuppressWarnings("unchecked")
    private static Object step(Object cur, String seg, String path) {
        if (seg.startsWith("[")) {
            if (!(cur instanceof List<?> l)) throw new IllegalArgumentException("not an array at " + seg + " in " + path);
            return l.get(index((List<Object>) l, seg, path));
        }
        if (!(cur instanceof Map<?, ?> m) || !m.containsKey(seg)) throw new IllegalArgumentException("no field \"" + seg + "\" in " + path);
        return m.get(seg);
    }

    private static int index(List<Object> l, String seg, String path) {
        String in = seg.substring(1, seg.length() - 1);
        if (in.startsWith("id=")) {
            String id = in.substring(3);
            for (int k = 0; k < l.size(); k++) if (l.get(k) instanceof Map<?, ?> m && id.equals(m.get("id"))) return k;
            throw new IllegalArgumentException("no element with id \"" + id + "\" in " + path);
        }
        try {
            int k = Integer.parseInt(in);
            if (k < 0 || k >= l.size()) throw new IllegalArgumentException("index " + k + " out of range in " + path);
            return k;
        } catch (NumberFormatException e) {
            throw new IllegalArgumentException("bad index " + seg + " in " + path);
        }
    }
}
