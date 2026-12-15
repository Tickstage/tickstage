package studio.combat.paper.engine;

import studio.combat.json.Json;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * 角色包骨架（{@code studio.actor.rig} v1，由 studio-actor-pack 从 bbmodel 编译）：每个部件一个原版
 * item model，动作片段已按 tick 烘焙成部件矩阵（3×4 行主序，角色本地坐标，脚底原点，+Z 为前）。
 * Paper 端只查表，不重新实现关键帧插值。
 */
public final class ActorRig {
    public enum Mode { LOOP, ONCE, HOLD, PROGRESS }

    /** {@code fullbright}：部件全部由自发光 cube 组成，整个实体亮度设为 15。 */
    public record Part(String name, String item, boolean emissive, boolean fullbright, List<String> bones) {
        public Part(String name, String item, boolean emissive, boolean fullbright) { this(name, item, emissive, fullbright, List.of()); }
    }

    /** 一个片段；{@code tracks[part]} 长度为 12（常量）或 12×frames。 */
    public record Clip(String key, Mode mode, int frames, float[][] tracks) {
        /** 本地 tick / 进度 → 帧号；-1 表示回到静止姿态（once 播完）。 */
        public int frameAt(int localTick, double progress) {
            int last = frames - 1;
            return switch (mode) {
                case LOOP -> Math.floorMod(localTick, frames);
                case HOLD -> Math.min(Math.max(localTick, 0), last);
                case ONCE -> localTick < frames ? Math.max(localTick, 0) : -1;
                case PROGRESS -> progress >= 0 ? (int) Math.round(Math.min(1, progress) * last) : Math.min(Math.max(localTick, 0), last);
            };
        }

        void copy(int part, int frame, float[] out) {
            float[] t = tracks[part];
            System.arraycopy(t, t.length == 12 ? 0 : frame * 12, out, 0, 12);
        }
    }

    public static final class RigException extends Exception {
        RigException(String msg) { super(msg); }
    }

    private final String id;
    private final List<Part> parts;
    private final float[][] rest;
    private final Map<String, Clip> clips;
    private final Map<String, String> actions;
    private final double height, restHeight, radius;

    private ActorRig(String id, List<Part> parts, float[][] rest, Map<String, Clip> clips, Map<String, String> actions, double height, double restHeight,
                     double radius) {
        this.id = id;
        this.parts = parts;
        this.rest = rest;
        this.clips = clips;
        this.actions = actions;
        this.height = height;
        this.restHeight = restHeight;
        this.radius = radius;
    }

    public String id() { return id; }
    public List<Part> parts() { return parts; }
    public int partIndex(String bone) {
        for (int i = 0; i < parts.size(); i++) if (parts.get(i).name().equals(bone)) return i;
        for (int i = 0; i < parts.size(); i++) if (parts.get(i).bones().contains(bone)) return i;
        return -1;
    }
    /** 全部片段的最高点（剔除盒用）。 */
    public double height() { return height; }
    /** 静止姿态高度（名牌用）。 */
    public double restHeight() { return restHeight; }
    public double radius() { return radius; }
    public Map<String, String> actions() { return actions; }
    public Clip clip(String key) { return key == null ? null : clips.get(key); }

    /** 动作对应的片段：没有映射时回落到 idle，再没有就是 null（静止姿态）。 */
    public Clip clipFor(String action) {
        String k = actions.get(action);
        if (k == null) k = actions.get("idle");
        return clip(k);
    }

    /** 写出全部部件在该帧的矩阵（{@code frame < 0} 或 clip 为 null 时为静止姿态）。 */
    public void sample(Clip c, int frame, float[][] out) {
        for (int p = 0; p < parts.size(); p++) {
            if (c == null || frame < 0) System.arraycopy(rest[p], 0, out[p], 0, 12);
            else c.copy(p, frame, out[p]);
        }
    }

    // ------------------------------------------------------------------ parsing

    @SuppressWarnings("unchecked")
    public static ActorRig parse(String text, String source) throws RigException {
        Object root;
        try {
            root = Json.parse(text);
        } catch (Json.ParseException e) {
            throw new RigException(source + ": json_syntax " + e.getMessage());
        }
        if (!(root instanceof Map<?, ?> m)) throw new RigException(source + ": 根必须是对象");
        Map<String, Object> o = (Map<String, Object>) m;
        if (!"studio.actor.rig".equals(o.get("format"))) throw new RigException(source + ": format 必须是 studio.actor.rig");
        if (!(o.get("version") instanceof Long v) || v != 1) throw new RigException(source + ": 只支持 version 1");
        String id = str(o, "id", source);
        List<Part> parts = new ArrayList<>();
        for (Object po : list(o, "parts", source)) {
            if (!(po instanceof Map<?, ?> pm)) throw new RigException(source + ": parts 只能含对象");
            Map<String, Object> p = (Map<String, Object>) pm;
            String item = str(p, "item", source);
            if (!item.matches("[a-z0-9_.-]+:[a-z0-9_./-]+")) throw new RigException(source + ": 非法 item `" + item + "`");
            List<String> bones = new ArrayList<>();
            if (p.containsKey("bones")) for (Object bone : list(p, "bones", source)) {
                if (!(bone instanceof String name)) throw new RigException(source + ": bones 应为字符串数组");
                bones.add(name);
            }
            parts.add(new Part(str(p, "name", source), item, Boolean.TRUE.equals(p.get("emissive")), Boolean.TRUE.equals(p.get("fullbright")),
                    List.copyOf(bones)));
        }
        if (parts.isEmpty()) throw new RigException(source + ": 没有部件");
        List<Object> restL = list(o, "rest", source);
        if (restL.size() != parts.size()) throw new RigException(source + ": rest 数量与 parts 不一致");
        float[][] rest = new float[parts.size()][];
        for (int i = 0; i < rest.length; i++) {
            rest[i] = floats(restL.get(i), source + " rest[" + i + "]");
            if (rest[i].length != 12) throw new RigException(source + ": rest[" + i + "] 必须是 12 个数");
        }
        Map<String, Clip> clips = new LinkedHashMap<>();
        if (!(o.get("clips") instanceof Map<?, ?> cm)) throw new RigException(source + ": 缺少 clips");
        for (Map.Entry<?, ?> e : cm.entrySet()) {
            String key = String.valueOf(e.getKey());
            if (!(e.getValue() instanceof Map<?, ?> c0)) throw new RigException(source + ": clips." + key + " 必须是对象");
            Map<String, Object> c = (Map<String, Object>) c0;
            Mode mode;
            try {
                mode = Mode.valueOf(str(c, "mode", source).toUpperCase(java.util.Locale.ROOT));
            } catch (IllegalArgumentException ex) {
                throw new RigException(source + ": clips." + key + ".mode 非法");
            }
            if (!(c.get("frames") instanceof Long fr) || fr < 1 || fr > 20 * 600) throw new RigException(source + ": clips." + key + ".frames 非法");
            int frames = (int) (long) fr;
            List<Object> tl = list(c, "tracks", source);
            if (tl.size() != parts.size()) throw new RigException(source + ": clips." + key + ".tracks 数量与 parts 不一致");
            float[][] tracks = new float[parts.size()][];
            for (int i = 0; i < tracks.length; i++) {
                tracks[i] = floats(tl.get(i), source + " clips." + key + ".tracks[" + i + "]");
                if (tracks[i].length != 12 && tracks[i].length != 12 * frames)
                    throw new RigException(source + ": clips." + key + ".tracks[" + i + "] 长度应为 12 或 12×" + frames);
            }
            clips.put(key, new Clip(key, mode, frames, tracks));
        }
        Map<String, String> actions = new LinkedHashMap<>();
        if (o.get("actions") instanceof Map<?, ?> am) {
            for (Map.Entry<?, ?> e : am.entrySet()) {
                String k = String.valueOf(e.getValue());
                if (!clips.containsKey(k)) throw new RigException(source + ": actions." + e.getKey() + " 指向不存在的片段 " + k);
                actions.put(String.valueOf(e.getKey()), k);
            }
        }
        double height = dimension(o, "height", 2.0, source);
        return new ActorRig(id, List.copyOf(parts), rest, clips, Map.copyOf(actions), height,
                dimension(o, "restHeight", height, source), dimension(o, "radius", 0.6, source));
    }

    private static double dimension(Map<String, Object> o, String key, double def, String source) throws RigException {
        if (!o.containsKey(key)) return def;
        if (o.get(key) instanceof Number n && Float.isFinite(n.floatValue()) && n.floatValue() > 0) return n.doubleValue();
        throw new RigException(source + ": " + key + " 应为有限正数");
    }

    private static String str(Map<String, Object> o, String k, String source) throws RigException {
        if (o.get(k) instanceof String s && !s.isEmpty()) return s;
        throw new RigException(source + ": 缺少字符串字段 " + k);
    }

    @SuppressWarnings("unchecked")
    private static List<Object> list(Map<String, Object> o, String k, String source) throws RigException {
        if (o.get(k) instanceof List<?> l) return (List<Object>) l;
        throw new RigException(source + ": 缺少数组 " + k);
    }

    private static float[] floats(Object v, String where) throws RigException {
        if (!(v instanceof List<?> l)) throw new RigException(where + " 必须是数组");
        float[] out = new float[l.size()];
        for (int i = 0; i < out.length; i++) {
            if (!(l.get(i) instanceof Number n) || !Float.isFinite(n.floatValue())) throw new RigException(where + " 含非数字");
            out[i] = n.floatValue();
        }
        return out;
    }
}
