package studio.combat.json;

import java.math.BigDecimal;
import java.util.Collection;
import java.util.Map;

/**
 * Deterministic JSON writer. Map iteration order is preserved, so callers must use ordered maps.
 * Doubles are written in shortest round-trip form without exponent; integral doubles drop ".0".
 */
public final class JsonWriter {
    private JsonWriter() {}

    public static String write(Object v) { StringBuilder b = new StringBuilder(); write(b, v, -1, 0); return b.toString(); }

    public static String pretty(Object v) { StringBuilder b = new StringBuilder(); write(b, v, 0, 0); b.append('\n'); return b.toString(); }

    /** Pretty at the top levels, compact below {@code compactDepth} (keeps large frame arrays readable and small). */
    public static String pretty(Object v, int compactDepth) {
        StringBuilder b = new StringBuilder(); write(b, v, 0, compactDepth); b.append('\n'); return b.toString();
    }

    private static void write(StringBuilder b, Object v, int indent, int compactDepth) {
        int next = indent < 0 ? -1 : indent + 1;
        if (compactDepth > 0 && indent >= compactDepth) next = -1;
        if (v == null) b.append("null");
        else if (v instanceof String s) str(b, s);
        else if (v instanceof Boolean x) b.append(x);
        else if (v instanceof Integer || v instanceof Long || v instanceof Short) b.append(v);
        else if (v instanceof Number n) b.append(num(n.doubleValue()));
        else if (v instanceof Map<?, ?> m) {
            if (m.isEmpty()) { b.append("{}"); return; }
            if (m.size() > 1 && !(m instanceof java.util.LinkedHashMap || m instanceof java.util.SortedMap))
                throw new IllegalArgumentException("unordered map would make output nondeterministic: " + m.getClass().getName());
            b.append('{');
            boolean first = true;
            for (Map.Entry<?, ?> e : m.entrySet()) {
                if (!first) b.append(',');
                first = false;
                nl(b, next);
                str(b, String.valueOf(e.getKey()));
                b.append(next >= 0 ? ": " : ":");
                write(b, e.getValue(), next, compactDepth);
            }
            nl(b, indent < 0 || next < 0 ? -1 : indent);
            b.append('}');
        } else if (v instanceof Collection<?> c) {
            if (c.isEmpty()) { b.append("[]"); return; }
            boolean scalars = c.stream().allMatch(x -> x == null || x instanceof Number || x instanceof Boolean);
            int n2 = scalars ? -1 : next;
            b.append('[');
            boolean first = true;
            for (Object x : c) {
                if (!first) b.append(n2 >= 0 ? "," : ",");
                first = false;
                nl(b, n2);
                write(b, x, n2, compactDepth);
            }
            nl(b, n2 < 0 ? -1 : indent);
            b.append(']');
        } else if (v instanceof double[] arr) {
            b.append('[');
            for (int k = 0; k < arr.length; k++) { if (k > 0) b.append(','); b.append(num(arr[k])); }
            b.append(']');
        } else throw new IllegalArgumentException("not JSON-serialisable: " + v.getClass());
    }

    private static void nl(StringBuilder b, int indent) {
        if (indent < 0) return;
        b.append('\n');
        for (int k = 0; k < indent; k++) b.append("  ");
    }

    public static String num(double d) {
        if (!Double.isFinite(d)) throw new IllegalArgumentException("non-finite number");
        if (d == 0) return "0";
        if (d == Math.rint(d) && Math.abs(d) < 1e15) return Long.toString((long) d);
        String s = Double.toString(d);
        if (s.indexOf('E') >= 0) s = new BigDecimal(s).stripTrailingZeros().toPlainString();
        return s;
    }

    private static void str(StringBuilder b, String s) {
        b.append('"');
        for (int k = 0; k < s.length(); k++) {
            char c = s.charAt(k);
            switch (c) {
                case '"' -> b.append("\\\"");
                case '\\' -> b.append("\\\\");
                case '\n' -> b.append("\\n");
                case '\r' -> b.append("\\r");
                case '\t' -> b.append("\\t");
                default -> {
                    if (c < 0x20) b.append(String.format("\\u%04x", (int) c));
                    else b.append(c);
                }
            }
        }
        b.append('"');
    }
}
