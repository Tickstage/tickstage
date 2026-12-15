package studio.combat.replay;

import studio.combat.json.JsonWriter;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.TreeSet;

/**
 * Locates the first tick at which two replays diverge and reports which actors/fields and which events differ there.
 * Works on replay JSON trees, so it compares saved files and fresh runs the same way.
 */
public final class ReplayDiff {
    private ReplayDiff() {}

    @SuppressWarnings("unchecked")
    public static Map<String, Object> diff(Map<String, Object> a, Map<String, Object> b, int maxItems) {
        Map<String, Object> out = new LinkedHashMap<>();
        Map<Integer, Map<String, Object>> fa = frames(a), fb = frames(b);
        Map<Integer, List<String>> ea = events(a), eb = events(b);
        TreeSet<Integer> ticks = new TreeSet<>();
        ticks.addAll(fa.keySet()); ticks.addAll(fb.keySet()); ticks.addAll(ea.keySet()); ticks.addAll(eb.keySet());
        Map<String, Object> sa = (Map<String, Object>) a.getOrDefault("summary", Map.of()), sb = (Map<String, Object>) b.getOrDefault("summary", Map.of());
        Map<String, Object> head = new LinkedHashMap<>();
        for (String k : new String[]{"seed", "durationTicks"}) cmp(head, k, a.get(k), b.get(k));
        for (String k : new String[]{"winner", "reason", "digest"}) cmp(head, k, sa.get(k), sb.get(k));
        out.put("identical", false);
        out.put("headline", head);
        for (int t : ticks) {
            List<Map<String, Object>> fd = frameDiff(fa.get(t), fb.get(t), maxItems);
            List<String> la = ea.getOrDefault(t, List.of()), lb = eb.getOrDefault(t, List.of());
            if (fd.isEmpty() && la.equals(lb)) continue;
            Map<String, Object> first = new LinkedHashMap<>();
            first.put("tick", t);
            first.put("seconds", t / 20.0);
            List<Object> onlyA = new ArrayList<>(), onlyB = new ArrayList<>();
            List<String> rb = new ArrayList<>(lb);
            for (String e : la) if (!rb.remove(e)) onlyA.add(studio.combat.json.Json.parse(e));
            for (String e : rb) onlyB.add(studio.combat.json.Json.parse(e));
            first.put("eventsOnlyInA", onlyA.subList(0, Math.min(maxItems, onlyA.size())));
            first.put("eventsOnlyInB", onlyB.subList(0, Math.min(maxItems, onlyB.size())));
            first.put("fieldDiffs", fd);
            Set subjects = new Set();
            for (Map<String, Object> d : fd) subjects.add((String) d.get("actor"));
            for (Object e : onlyA) subjects.add((String) ((Map<String, Object>) e).get("actor"));
            for (Object e : onlyB) subjects.add((String) ((Map<String, Object>) e).get("actor"));
            first.put("subjects", subjects.list);
            first.put("explanation", explain(onlyA, onlyB, fd));
            out.put("firstDivergence", first);
            out.put("lastCommonCheckpoint", lastCommon(a, b, t));
            return out;
        }
        out.put("identical", head.isEmpty());
        out.put("firstDivergence", null);
        return out;
    }

    private static final class Set {
        final List<String> list = new ArrayList<>();
        void add(String s) { if (s != null && !list.contains(s)) list.add(s); }
    }

    private static void cmp(Map<String, Object> out, String k, Object x, Object y) {
        if (!Objects.equals(norm(x), norm(y))) out.put(k, List.of(String.valueOf(x), String.valueOf(y)));
    }

    private static Object norm(Object o) { return o instanceof Number n ? n.doubleValue() : o; }

    @SuppressWarnings("unchecked")
    private static Map<Integer, Map<String, Object>> frames(Map<String, Object> r) {
        Map<Integer, Map<String, Object>> m = new LinkedHashMap<>();
        for (Object o : (List<Object>) r.getOrDefault("frames", List.of())) {
            Map<String, Object> f = (Map<String, Object>) o;
            m.put(((Number) f.get("tick")).intValue(), f);
        }
        return m;
    }

    @SuppressWarnings("unchecked")
    private static Map<Integer, List<String>> events(Map<String, Object> r) {
        Map<Integer, List<String>> m = new LinkedHashMap<>();
        for (Object o : (List<Object>) r.getOrDefault("events", List.of())) {
            Map<String, Object> e = (Map<String, Object>) o;
            m.computeIfAbsent(((Number) e.get("tick")).intValue(), k -> new ArrayList<>()).add(JsonWriter.write(e));
        }
        return m;
    }

    @SuppressWarnings("unchecked")
    private static List<Map<String, Object>> frameDiff(Map<String, Object> x, Map<String, Object> y, int max) {
        List<Map<String, Object>> out = new ArrayList<>();
        Map<String, Map<String, Object>> ax = byId(x), ay = byId(y);
        TreeSet<String> ids = new TreeSet<>();
        ids.addAll(ax.keySet()); ids.addAll(ay.keySet());
        for (String id : ids) {
            Map<String, Object> p = ax.get(id), q = ay.get(id);
            if (p == null || q == null) {
                add(out, id, "exists", p != null, q != null);
                continue;
            }
            TreeSet<String> keys = new TreeSet<>(p.keySet());
            keys.addAll(q.keySet());
            for (String k : keys)
                if (!JsonWriter.write(p.get(k) == null ? "" : p.get(k)).equals(JsonWriter.write(q.get(k) == null ? "" : q.get(k)))) add(out, id, k, p.get(k), q.get(k));
            if (out.size() >= max) break;
        }
        return out.size() > max ? out.subList(0, max) : out;
    }

    private static void add(List<Map<String, Object>> out, String id, String field, Object a, Object b) {
        Map<String, Object> d = new LinkedHashMap<>();
        d.put("actor", id);
        d.put("field", field);
        d.put("a", a);
        d.put("b", b);
        out.add(d);
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Map<String, Object>> byId(Map<String, Object> f) {
        Map<String, Map<String, Object>> m = new LinkedHashMap<>();
        if (f == null) return m;
        for (Object o : (List<Object>) f.get("actors")) m.put((String) ((Map<String, Object>) o).get("id"), (Map<String, Object>) o);
        return m;
    }

    @SuppressWarnings("unchecked")
    private static String explain(List<Object> onlyA, List<Object> onlyB, List<Map<String, Object>> fd) {
        Map<String, Object> e = !onlyA.isEmpty() ? (Map<String, Object>) onlyA.get(0) : !onlyB.isEmpty() ? (Map<String, Object>) onlyB.get(0) : null;
        if (e != null) {
            Map<String, Object> other = null;
            List<Object> otherList = !onlyA.isEmpty() ? onlyB : List.of();
            for (Object o : otherList) {
                Map<String, Object> m = (Map<String, Object>) o;
                if (Objects.equals(m.get("type"), e.get("type")) && Objects.equals(m.get("actor"), e.get("actor"))) { other = m; break; }
            }
            String who = e.get("actor") + " " + e.get("type") + (e.get("ability") != null ? " " + e.get("ability") : "");
            if (other != null) {
                List<String> keys = new ArrayList<>();
                for (String k : e.keySet()) if (!Objects.equals(JsonWriter.write(String.valueOf(e.get(k))), JsonWriter.write(String.valueOf(other.get(k))))) keys.add(k);
                for (String k : other.keySet()) if (!e.containsKey(k)) keys.add(k);
                return "same event " + who + " differs in " + keys;
            }
            return "event " + who + " happens in only one run" + (!onlyA.isEmpty() ? " (A)" : " (B)");
        }
        Map<String, Object> d = fd.get(0);
        return "state of " + d.get("actor") + "." + d.get("field") + " differs without a differing event (movement/decision timing)";
    }

    @SuppressWarnings("unchecked")
    private static Object lastCommon(Map<String, Object> a, Map<String, Object> b, int before) {
        List<Object> ca = (List<Object>) a.getOrDefault("checkpoints", List.of()), cb = (List<Object>) b.getOrDefault("checkpoints", List.of());
        Object last = null;
        for (int k = 0; k < Math.min(ca.size(), cb.size()); k++) {
            Map<String, Object> x = (Map<String, Object>) ca.get(k), y = (Map<String, Object>) cb.get(k);
            if (((Number) x.get("tick")).intValue() >= before) break;
            if (!Objects.equals(x.get("digest"), y.get("digest")) || !Objects.equals(norm(x.get("tick")), norm(y.get("tick")))) break;
            last = x;
        }
        return last;
    }
}
