package studio.combat.ai.sim;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.json.JsonException;

/**
 * 参数覆盖（实验/反事实用）。语法：selector.path=value
 * selector：actor id | role:<role> | * | scenario。
 * path：点分键；遇到数组时下一段按元素 "id" 匹配（如 options.heal_ally.weight）。value 先按 JSON 解析，失败按字符串。
 */
public record Overrides(List<Entry> entries) {

    public record Entry(String selector, List<String> path, Object value, String text) {}

    public static final Overrides NONE = new Overrides(List.of());

    public static Overrides parse(List<String> specs) {
        List<Entry> out = new ArrayList<>();
        for (String s : specs) {
            int eq = s.indexOf('=');
            if (eq <= 0) throw new JsonException("override must be selector.path=value: " + s);
            String lhs = s.substring(0, eq).trim();
            String rhs = s.substring(eq + 1).trim();
            Object v;
            try { v = Json.parse(rhs); } catch (JsonException e) { v = rhs; }
            String selector;
            String rest;
            if (lhs.startsWith("role:")) {
                int dot = lhs.indexOf('.');
                if (dot < 0) throw new JsonException("override missing path: " + s);
                selector = lhs.substring(0, dot);
                rest = lhs.substring(dot + 1);
            } else {
                int dot = lhs.indexOf('.');
                if (dot < 0) throw new JsonException("override missing path: " + s);
                selector = lhs.substring(0, dot);
                rest = lhs.substring(dot + 1);
            }
            out.add(new Entry(selector, List.of(rest.split("\\.")), v, s));
        }
        return new Overrides(List.copyOf(out));
    }

    public boolean isEmpty() { return entries.isEmpty(); }

    public boolean matches(Entry e, String actorId, String role) {
        return e.selector.equals("*") || e.selector.equals(actorId) || e.selector.equals("role:" + role);
    }

    public void applyToScenario(Map<String, Object> scenario) {
        for (Entry e : entries) if (e.selector.equals("scenario")) set(scenario, e.path, e.value, e.text);
    }

    /** @return 实际命中的条数 */
    public int applyToProfile(Map<String, Object> profile, String actorId, String role) {
        int n = 0;
        for (Entry e : entries) {
            if (e.selector.equals("scenario") || !matches(e, actorId, role)) continue;
            set(profile, e.path, e.value, e.text);
            n++;
        }
        return n;
    }

    @SuppressWarnings("unchecked")
    static void set(Map<String, Object> root, List<String> path, Object value, String text) {
        Object cur = root;
        for (int i = 0; i < path.size(); i++) {
            String key = path.get(i);
            boolean last = i == path.size() - 1;
            if (cur instanceof Map<?, ?> m0) {
                Map<String, Object> m = (Map<String, Object>) m0;
                if (last) { m.put(key, J.deepCopy(value)); return; }
                Object next = m.get(key);
                if (next == null) { next = new java.util.LinkedHashMap<String, Object>(); m.put(key, next); }
                cur = next;
            } else if (cur instanceof List<?> l0) {
                List<Object> l = (List<Object>) l0;
                Object found = null;
                for (Object el : l) if (el instanceof Map<?, ?> em && key.equals(em.get("id"))) { found = el; break; }
                if (found == null) throw new JsonException("override '" + text + "': no array element with id '" + key + "'");
                if (last) throw new JsonException("override '" + text + "': cannot replace array element");
                cur = found;
            } else {
                throw new JsonException("override '" + text + "': path hits a scalar at '" + key + "'");
            }
        }
    }
}
