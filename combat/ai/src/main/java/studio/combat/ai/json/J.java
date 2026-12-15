package studio.combat.ai.json;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** JSON 树的读取与构造小工具。读取失败抛出带路径的 JsonException。 */
public final class J {
    private J() {}

    @SuppressWarnings("unchecked")
    public static Map<String, Object> obj(Object o, String where) {
        if (o instanceof Map<?, ?> m) return (Map<String, Object>) m;
        throw new JsonException(where + ": expected object");
    }

    @SuppressWarnings("unchecked")
    public static List<Object> arr(Object o, String where) {
        if (o instanceof List<?> l) return (List<Object>) l;
        throw new JsonException(where + ": expected array");
    }

    public static Map<String, Object> objOr(Map<String, Object> m, String k) {
        Object v = m.get(k);
        return v == null ? new LinkedHashMap<>() : obj(v, k);
    }

    public static List<Object> arrOr(Map<String, Object> m, String k) {
        Object v = m.get(k);
        return v == null ? new ArrayList<>() : arr(v, k);
    }

    public static String str(Map<String, Object> m, String k) {
        Object v = m.get(k);
        if (v instanceof String s) return s;
        throw new JsonException("missing string '" + k + "'");
    }

    public static String str(Map<String, Object> m, String k, String def) {
        Object v = m.get(k);
        if (v == null) return def;
        if (v instanceof String s) return s;
        throw new JsonException("'" + k + "' must be a string");
    }

    public static double num(Map<String, Object> m, String k) {
        Object v = m.get(k);
        if (v instanceof Number n) return n.doubleValue();
        throw new JsonException("missing number '" + k + "'");
    }

    public static double num(Map<String, Object> m, String k, double def) {
        Object v = m.get(k);
        if (v == null) return def;
        if (v instanceof Number n) return n.doubleValue();
        throw new JsonException("'" + k + "' must be a number");
    }

    public static int integer(Map<String, Object> m, String k, int def) {
        return (int) Math.round(num(m, k, def));
    }

    public static boolean bool(Map<String, Object> m, String k, boolean def) {
        Object v = m.get(k);
        if (v == null) return def;
        if (v instanceof Boolean b) return b;
        throw new JsonException("'" + k + "' must be a boolean");
    }

    public static List<String> strings(Map<String, Object> m, String k) {
        List<String> out = new ArrayList<>();
        for (Object o : arrOr(m, k)) out.add(String.valueOf(o));
        return out;
    }

    public static Map<String, Object> map(Object... kv) {
        Map<String, Object> m = new LinkedHashMap<>();
        for (int i = 0; i + 1 < kv.length; i += 2) {
            if (kv[i + 1] != null) m.put((String) kv[i], kv[i + 1]);
        }
        return m;
    }

    @SuppressWarnings("unchecked")
    public static Object deepCopy(Object o) {
        if (o instanceof Map<?, ?> m) {
            Map<String, Object> c = new LinkedHashMap<>();
            m.forEach((k, v) -> c.put((String) k, deepCopy(v)));
            return c;
        }
        if (o instanceof List<?> l) {
            List<Object> c = new ArrayList<>();
            for (Object v : (List<Object>) l) c.add(deepCopy(v));
            return c;
        }
        return o;
    }
}
