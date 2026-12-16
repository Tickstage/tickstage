package studio.combat.paper.engine;

import studio.combat.json.Json;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * 战斗 fx id → 交付特效的映射（JSON，格式 {@code studio.combat.fxmap} v1）：
 * <pre>{@code
 * { "format": "studio.combat.fxmap", "version": 1,
 *   "defaults": { "cooldownTicks": 10 },
 *   "map": { "fx.crystal_requiem": { "effect": "rune_crystal", "at": "actor", "on": ["release"], "cooldownTicks": 40 } } }
 * }</pre>
 * 字段：{@code effect}（必填，交付特效 id）、{@code at}（actor/target/pos，默认 pos，事件没有坐标时退回 actor）、
 * {@code on}（只在这些事件类型触发，默认全部）、{@code cooldownTicks}、{@code timeoutTicks}、{@code yOffset}。
 * 解析问题逐条记录在 {@link #problems()}，坏条目被跳过，其余照常生效。
 */
public final class FxMap {
    public record Entry(String fx, String effect, String at, List<String> on, int cooldownTicks, Integer timeoutTicks, double yOffset,
                        String bone, Boolean followYaw, String channel) {
        public Entry(String fx, String effect, String at, List<String> on, int cooldownTicks, Integer timeoutTicks, double yOffset) {
            this(fx, effect, at, on, cooldownTicks, timeoutTicks, yOffset, null, null, null);
        }
        public boolean followsActor() { return at.equals("actor") && Boolean.TRUE.equals(followYaw); }

        public boolean triggersOn(String eventType) { return on.isEmpty() || on.contains(eventType); }
    }

    private static final Set<String> ENTRY_KEYS = Set.of("effect", "at", "on", "cooldownTicks", "timeoutTicks", "yOffset", "note");
    private static final Set<String> AT = Set.of("actor", "target", "pos");

    private final Map<String, Entry> entries = new LinkedHashMap<>();
    private final List<String> problems = new ArrayList<>();
    private final String source;

    private FxMap(String source) { this.source = source; }

    public static FxMap empty(String source) { return new FxMap(source); }

    @SuppressWarnings("unchecked")
    public static FxMap parse(String json, String source) {
        FxMap m = new FxMap(source);
        Object tree;
        try {
            tree = Json.parse(json);
        } catch (Json.ParseException e) {
            m.problems.add("json_syntax: " + e.getMessage() + " (line " + e.line + ", column " + e.column + ")");
            return m;
        }
        if (!(tree instanceof Map<?, ?> root)) { m.problems.add("bad_type: root must be an object"); return m; }
        if (!"studio.combat.fxmap".equals(root.get("format"))) m.problems.add("bad_format: expected \"format\": \"studio.combat.fxmap\"");
        if (!(root.get("version") instanceof Number v) || v.intValue() != 1) m.problems.add("unsupported_version: expected \"version\": 1");
        int defCooldown = 10;
        if (root.get("defaults") instanceof Map<?, ?> d && d.get("cooldownTicks") instanceof Number n) defCooldown = Math.max(0, n.intValue());
        Object map = root.get("map");
        if (!(map instanceof Map<?, ?> mm)) { m.problems.add("missing_field: map"); return m; }
        for (Map.Entry<?, ?> e : ((Map<Object, Object>) mm).entrySet()) {
            String fx = String.valueOf(e.getKey());
            if (!(e.getValue() instanceof Map<?, ?> v)) { m.problems.add("bad_type: map." + fx + " must be an object"); continue; }
            boolean bad = false;
            for (Object k : v.keySet())
                if (!ENTRY_KEYS.contains(String.valueOf(k)) && !String.valueOf(k).startsWith("x-")) {
                    m.problems.add("unknown_field: map." + fx + "." + k);
                    bad = true;
                }
            if (!(v.get("effect") instanceof String effect) || effect.isBlank()) { m.problems.add("missing_field: map." + fx + ".effect"); continue; }
            String at = v.get("at") instanceof String s ? s : "pos";
            if (!AT.contains(at)) { m.problems.add("bad_enum: map." + fx + ".at must be actor|target|pos"); bad = true; }
            List<String> on = new ArrayList<>();
            if (v.get("on") instanceof List<?> l) for (Object o : l) on.add(String.valueOf(o));
            else if (v.get("on") != null) { m.problems.add("bad_type: map." + fx + ".on must be an array of event types"); bad = true; }
            int cd = v.get("cooldownTicks") instanceof Number n ? Math.max(0, n.intValue()) : defCooldown;
            Integer timeout = v.get("timeoutTicks") instanceof Number n ? Math.max(1, Math.min(72000, n.intValue())) : null;
            double yOff = v.get("yOffset") instanceof Number n ? n.doubleValue() : 0;
            if (bad) continue;
            m.entries.put(fx, new Entry(fx, (String) v.get("effect"), at, List.copyOf(on), cd, timeout, yOff, null, null, null));
        }
        return m;
    }

    static FxMap bindings(BundleJson root) {
        root.header("tickstage.fx-bindings");
        FxMap map = new FxMap(root.path());
        BundleJson entries = root.child("bindings");
        for (String key : entries.fields().keySet()) {
            BundleJson b = entries.child(key);
            List<String> events = b.strings("on");
            String fallback = events.contains("area") || events.contains("cue") ? "point" : "actor";
            String at = b.choice("at", fallback, "actor", "target", "point", "pos", "bone");
            String bone = at.equals("bone") ? b.text("bone") : b.string("bone", null);
            if (bone != null && !at.equals("bone")) throw b.bad("bone");
            map.entries.put(key, new Entry(key, b.text("effectId"), at, events,
                    b.integer("cooldownTicks", 0, 0, Integer.MAX_VALUE),
                    b.get("timeoutTicks") == null ? null : b.integer("timeoutTicks", -1, 1, 72000),
                    b.number("yOffset", 0, -Double.MAX_VALUE, Double.MAX_VALUE),
                    bone, b.flag("followYaw", false), b.string("channel", null)));
        }
        return map;
    }

    public Entry get(String fx) { return fx == null ? null : entries.get(fx); }
    public Map<String, Entry> entries() { return java.util.Collections.unmodifiableMap(entries); }
    public List<String> problems() { return List.copyOf(problems); }
    public String source() { return source; }
}
