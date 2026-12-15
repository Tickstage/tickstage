package studio.fx.player.format;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParseException;
import com.google.gson.JsonParser;
import com.google.gson.JsonPrimitive;
import java.math.BigDecimal;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;

/**
 * studio-fx-playback v1 的严格解析与校验。规则与打包器 {@code studio-fx validate-playback} 一致，
 * 两端用 {@code delivery/fixtures/playback/} 共享夹具保证报出相同的 {code, pointer} 集合。
 * 未知字段一律报错（以 {@code x-} 开头的键除外），不静默忽略任何内容。
 */
public final class PlaybackParser {
    public static final String FORMAT = "studio-fx-playback";
    public static final int VERSION = 1;
    public static final String MINECRAFT = "1.21.11";
    public static final int RESOURCE_PACK_FORMAT = 75;
    public static final int MAX_TICK = 24_000;
    public static final int MAX_OPS_PER_TICK = 1024;
    public static final int MAX_OPS = 200_000;
    public static final int MAX_ENTITIES = 64;
    public static final int MAX_INTERPOLATION = 1200;
    public static final double MAX_LOCAL = 64.0;
    public static final Set<String> SOUND_CATEGORIES =
        Set.of("master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient", "voice", "ui");
    private static final Set<String> BILLBOARDS = Set.of("fixed", "vertical", "horizontal", "center");
    public static final long MAX_INPUT_BYTES = 16L * 1024 * 1024;

    private final List<Issue> errors = new ArrayList<>();
    private final List<Issue> warnings = new ArrayList<>();

    public record Result(Playback playback, List<Issue> errors, List<Issue> warnings) {
        public boolean ok() {
            return errors.isEmpty();
        }
    }

    private PlaybackParser() {}

    /** 解析 JSON 文本；不抛异常，所有问题收集在结果中（成功时 playback 非 null）。 */
    public static Result parse(String json) {
        PlaybackParser p = new PlaybackParser();
        if (json.length() > MAX_INPUT_BYTES) {
            p.err("input_too_large", "", "播放文件超过 16 MiB");
            return new Result(null, p.errors, p.warnings);
        }
        JsonElement root;
        try {
            root = JsonParser.parseString(json);
        } catch (JsonParseException e) {
            p.err("invalid_json", "", String.valueOf(e.getMessage()));
            return new Result(null, p.errors, p.warnings);
        }
        Playback pb = p.root(root);
        return new Result(p.errors.isEmpty() ? pb : null, List.copyOf(p.errors), List.copyOf(p.warnings));
    }

    /** 解析并在有错误时抛出。 */
    public static Playback parseOrThrow(String json) throws PlaybackException {
        Result r = parse(json);
        if (!r.ok()) {
            throw new PlaybackException(r.errors());
        }
        return r.playback();
    }

    // ---------------------------------------------------------------- 基础读取

    private void err(String code, String pointer, String msg) {
        errors.add(new Issue(code, pointer, msg));
    }

    static String ptr(String base, String key) {
        return base + "/" + key.replace("~", "~0").replace("/", "~1");
    }

    private final class Obj {
        final JsonObject o;
        final String ptr;
        final Set<String> used = new HashSet<>();

        Obj(JsonObject o, String ptr) {
            this.o = o;
            this.ptr = ptr;
        }

        String p(String key) {
            return ptr(ptr, key);
        }

        boolean has(String key) {
            return o.has(key);
        }

        JsonElement get(String key) {
            if (!o.has(key)) {
                return null;
            }
            used.add(key);
            return o.get(key);
        }

        JsonElement req(String key) {
            JsonElement v = get(key);
            if (v == null) {
                err("missing_field", p(key), "缺少必填字段 `" + key + "`");
            }
            return v;
        }

        void finish() {
            for (String k : o.keySet()) {
                if (!k.startsWith("x-") && !used.contains(k)) {
                    err("unknown_field", ptr(ptr, k), "未知字段 `" + k + "`（扩展请用 x- 前缀）");
                }
            }
        }

        String reqStr(String key) {
            JsonElement v = req(key);
            return v == null ? null : asStr(v, p(key));
        }

        String optStr(String key) {
            JsonElement v = get(key);
            return v == null ? null : asStr(v, p(key));
        }

        Long reqInt(String key, long min, long max) {
            JsonElement v = req(key);
            return v == null ? null : asInt(v, p(key), min, max);
        }

        Long optInt(String key, long min, long max) {
            JsonElement v = get(key);
            return v == null ? null : asInt(v, p(key), min, max);
        }

        Double reqNum(String key, double min, double max) {
            JsonElement v = req(key);
            return v == null ? null : asNum(v, p(key), min, max);
        }

        Double optNum(String key, double min, double max) {
            JsonElement v = get(key);
            return v == null ? null : asNum(v, p(key), min, max);
        }

        double[] reqVec(String key, int n, double min, double max) {
            JsonElement v = req(key);
            return v == null ? null : asVec(v, p(key), n, min, max);
        }

        double[] optVec(String key, int n, double min, double max) {
            JsonElement v = get(key);
            return v == null ? null : asVec(v, p(key), n, min, max);
        }

        JsonArray reqArr(String key, int max) {
            JsonElement v = req(key);
            return v == null ? null : asArr(v, p(key), max);
        }

        Boolean reqBool(String key) {
            JsonElement v = req(key);
            if (v == null) {
                return null;
            }
            if (v.isJsonPrimitive() && v.getAsJsonPrimitive().isBoolean()) {
                return v.getAsBoolean();
            }
            err("wrong_type", p(key), "应为布尔值");
            return null;
        }
    }

    private Obj obj(JsonElement v, String p) {
        if (v != null && v.isJsonObject()) {
            return new Obj(v.getAsJsonObject(), p);
        }
        err("wrong_type", p, "应为对象");
        return null;
    }

    private String asStr(JsonElement v, String p) {
        if (v.isJsonPrimitive() && v.getAsJsonPrimitive().isString()) {
            return v.getAsString();
        }
        err("wrong_type", p, "应为字符串");
        return null;
    }

    private static boolean isNumber(JsonElement v) {
        return v.isJsonPrimitive() && v.getAsJsonPrimitive().isNumber();
    }

    private Double asNum(JsonElement v, String p, double min, double max) {
        if (!isNumber(v)) {
            err("wrong_type", p, "应为数字");
            return null;
        }
        double x = v.getAsDouble();
        if (!Double.isFinite(x) || x < min || x > max) {
            err("out_of_range", p, x + " 超出范围 [" + min + ", " + max + "]");
            return null;
        }
        return x;
    }

    private Long asInt(JsonElement v, String p, long min, long max) {
        if (!isNumber(v)) {
            err("wrong_type", p, "应为整数");
            return null;
        }
        BigDecimal d;
        try {
            d = ((JsonPrimitive) v).getAsBigDecimal();
        } catch (NumberFormatException e) {
            err("wrong_type", p, "应为整数");
            return null;
        }
        if (d.stripTrailingZeros().scale() > 0) {
            err("not_integer", p, d + " 不是整数");
            return null;
        }
        if (d.abs().compareTo(BigDecimal.valueOf(9_000_000_000_000_000L)) > 0) {
            err("out_of_range", p, d + " 超出范围 [" + min + ", " + max + "]");
            return null;
        }
        long x = d.longValueExact();
        if (x < min || x > max) {
            err("out_of_range", p, x + " 超出范围 [" + min + ", " + max + "]");
            return null;
        }
        return x;
    }

    private JsonArray asArr(JsonElement v, String p, int max) {
        if (!v.isJsonArray()) {
            err("wrong_type", p, "应为数组");
            return null;
        }
        JsonArray a = v.getAsJsonArray();
        if (a.size() > max) {
            err("limit_exceeded", p, "数组长度 " + a.size() + " 超过上限 " + max);
            return null;
        }
        return a;
    }

    private double[] asVec(JsonElement v, String p, int n, double min, double max) {
        if (!v.isJsonArray() || v.getAsJsonArray().size() != n) {
            err("wrong_type", p, "应为 " + n + " 个数字的数组");
            return null;
        }
        double[] out = new double[n];
        boolean ok = true;
        JsonArray a = v.getAsJsonArray();
        for (int i = 0; i < n; i++) {
            Double x = asNum(a.get(i), p + "/" + i, min, max);
            if (x == null) {
                ok = false;
            } else {
                out[i] = x;
            }
        }
        return ok ? out : null;
    }

    static boolean charsetOk(String s, String extra) {
        if (s == null || s.isEmpty()) {
            return false;
        }
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (!((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || extra.indexOf(c) >= 0)) {
                return false;
            }
        }
        return true;
    }

    public static boolean isResourceLocation(String s) {
        int i = s.indexOf(':');
        if (i < 0) {
            return false;
        }
        String ns = s.substring(0, i);
        String path = s.substring(i + 1);
        if (!charsetOk(ns, "_.-") || !charsetOk(path, "_./-") || path.startsWith("/") || path.endsWith("/")) {
            return false;
        }
        for (String seg : path.split("/", -1)) {
            if (seg.isEmpty() || seg.equals(".") || seg.equals("..")) {
                return false;
            }
        }
        return true;
    }

    private static boolean isHex(String s, int n) {
        return s.length() == n && s.chars().allMatch(c -> (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'));
    }

    // ---------------------------------------------------------------- 文档

    private enum St { PENDING, LIVE, GONE }

    private Playback root(JsonElement v) {
        Obj o = obj(v, "");
        if (o == null) {
            return null;
        }
        String format = o.reqStr("format");
        if (format != null && !format.equals(FORMAT)) {
            err("unsupported_format", "/format", "期望 `" + FORMAT + "`，实际 `" + format + "`");
        }
        JsonElement ver = o.req("formatVersion");
        if (ver != null) {
            boolean one = isNumber(ver) && ver.getAsJsonPrimitive().getAsBigDecimal().compareTo(BigDecimal.ONE) == 0
                && ver.getAsJsonPrimitive().getAsBigDecimal().scale() <= 0;
            if (!one) {
                err("unsupported_version", "/formatVersion", "只支持 formatVersion " + VERSION);
                return null;
            }
        }
        String id = null, version = null, namespace = null;
        Obj eo = o.req("effect") == null ? null : obj(o.o.get("effect"), "/effect");
        if (eo != null) {
            id = eo.reqStr("id");
            if (id != null && !id.isEmpty() && !charsetOk(id, "_")) {
                err("invalid_value", "/effect/id", "id 须为 [a-z0-9_]");
            }
            version = eo.reqStr("version");
            namespace = eo.reqStr("namespace");
            if (namespace != null && !namespace.isEmpty() && !charsetOk(namespace, "_.-")) {
                err("invalid_value", "/effect/namespace", "命名空间须为 [a-z0-9_.-]");
            }
            eo.finish();
        }
        String minecraft = null;
        int packFormat = 0;
        Obj to = o.req("target") == null ? null : obj(o.o.get("target"), "/target");
        if (to != null) {
            minecraft = to.reqStr("minecraft");
            if (minecraft != null && !minecraft.equals(MINECRAFT)) {
                err("version_mismatch", "/target/minecraft", "播放文件目标 " + minecraft + "，本插件只支持 " + MINECRAFT);
            }
            Long f = to.reqInt("resourcePackFormat", 0, 10_000);
            if (f != null) {
                packFormat = f.intValue();
                if (f != RESOURCE_PACK_FORMAT) {
                    err("version_mismatch", "/target/resourcePackFormat", "资源包格式 " + f + " 与 1.21.11 的 75 不符");
                }
            }
            to.finish();
        }
        String sha1 = null, sha256 = null;
        Obj ro = o.req("resourcePack") == null ? null : obj(o.o.get("resourcePack"), "/resourcePack");
        if (ro != null) {
            sha1 = ro.reqStr("sha1");
            if (sha1 != null && !isHex(sha1, 40)) {
                err("invalid_value", "/resourcePack/sha1", "须为 40 位小写十六进制");
            }
            sha256 = ro.reqStr("sha256");
            if (sha256 != null && !isHex(sha256, 64)) {
                err("invalid_value", "/resourcePack/sha256", "须为 64 位小写十六进制");
            }
            ro.finish();
        }
        JsonElement gen = o.get("generator");
        if (gen != null) {
            Obj go = obj(gen, "/generator");
            if (go != null) {
                go.reqStr("name");
                go.reqStr("version");
                go.finish();
            }
        }
        Long durationOpt = o.reqInt("durationTicks", 1, MAX_TICK);
        long duration = durationOpt == null ? MAX_TICK : durationOpt;
        Long timeout = o.reqInt("timeoutTicks", 1, MAX_TICK * 2L);
        if (timeout != null && durationOpt != null && timeout < durationOpt) {
            err("out_of_range", "/timeoutTicks", "timeoutTicks 不能小于 durationTicks");
        }
        boolean fixed = false, followYaw = false;
        Obj ao = o.req("anchor") == null ? null : obj(o.o.get("anchor"), "/anchor");
        if (ao != null) {
            String mode = ao.reqStr("mode");
            if (mode != null && !mode.equals("caster") && !mode.equals("fixed")) {
                err("invalid_value", "/anchor/mode", "mode 只能是 caster|fixed");
            }
            fixed = "fixed".equals(mode);
            Boolean fy = ao.reqBool("followYaw");
            followYaw = fy != null && fy;
            ao.finish();
        }
        Set<String> models = new LinkedHashSet<>();
        JsonArray ma = o.reqArr("models", 1024);
        if (ma != null) {
            for (int i = 0; i < ma.size(); i++) {
                String p = "/models/" + i;
                String s = asStr(ma.get(i), p);
                if (s == null) {
                    continue;
                }
                if (!isResourceLocation(s)) {
                    err("invalid_value", p, "`" + s + "` 不是合法的 item_model 命名空间键");
                } else if (!models.add(s)) {
                    err("duplicate_id", p, "模型 `" + s + "` 重复");
                }
            }
        }
        List<Playback.EntitySpec> entities = new ArrayList<>();
        List<String> entIds = new ArrayList<>();
        JsonArray ea = o.reqArr("entities", MAX_ENTITIES);
        if (ea != null) {
            for (int i = 0; i < ea.size(); i++) {
                Obj e = obj(ea.get(i), "/entities/" + i);
                if (e == null) {
                    continue;
                }
                String eid = e.reqStr("id");
                if (eid == null) {
                    eid = "";
                }
                if (!eid.isEmpty() && !charsetOk(eid, "_")) {
                    err("invalid_value", e.p("id"), "实体 id 须为 [a-z0-9_]");
                }
                if (entIds.contains(eid)) {
                    err("duplicate_id", e.p("id"), "实体 `" + eid + "` 重复");
                }
                String bb = e.reqStr("billboard");
                if (bb != null && !BILLBOARDS.contains(bb)) {
                    err("invalid_value", e.p("billboard"), "billboard 只能是 fixed|vertical|horizontal|center");
                }
                Long br = e.optInt("brightness", 0, 15);
                Double vr = e.reqNum("viewRange", 0.0625, 16.0);
                e.finish();
                entIds.add(eid);
                entities.add(new Playback.EntitySpec(eid, bb == null ? "fixed" : bb, br == null ? null : br.intValue(), vr == null ? 1.0 : vr));
            }
        }
        List<String> omitted = new ArrayList<>(), approximated = new ArrayList<>();
        Obj no = o.req("notes") == null ? null : obj(o.o.get("notes"), "/notes");
        if (no != null) {
            for (String k : new String[] {"omitted", "approximated"}) {
                JsonArray a = no.reqArr(k, 256);
                if (a == null) {
                    continue;
                }
                for (int i = 0; i < a.size(); i++) {
                    String s = asStr(a.get(i), no.p(k) + "/" + i);
                    if (s != null) {
                        (k.equals("omitted") ? omitted : approximated).add(s);
                    }
                }
            }
            no.finish();
        }

        Map<String, St> state = new HashMap<>();
        Map<String, Long> spawnedAt = new HashMap<>();
        for (String e : entIds) {
            state.put(e, St.PENDING);
        }
        Map<Integer, List<Op>> timeline = new TreeMap<>();
        long lastTick = -1;
        int total = 0;
        JsonArray ta = o.reqArr("timeline", MAX_TICK + 1);
        if (ta != null) {
            for (int i = 0; i < ta.size(); i++) {
                String tp = "/timeline/" + i;
                Obj t = obj(ta.get(i), tp);
                if (t == null) {
                    continue;
                }
                Long tickOpt = t.reqInt("tick", 0, duration);
                long tick = tickOpt == null ? lastTick + 1 : tickOpt;
                if (tick <= lastTick) {
                    err("invalid_order", t.p("tick"), "timeline tick 必须严格递增");
                }
                lastTick = tick;
                JsonArray ops = t.reqArr("ops", MAX_OPS_PER_TICK);
                List<Op> out = new ArrayList<>();
                int lastRank = 0;
                Set<String> seenOps = new HashSet<>();
                if (ops != null) {
                    for (int j = 0; j < ops.size(); j++) {
                        total++;
                        Op op = op(ops.get(j), t.p("ops") + "/" + j, tick, lastRank, seenOps, entIds, models, state, spawnedAt);
                        if (op != null) {
                            out.add(op);
                        }
                        lastRank = lastRankHolder;
                    }
                }
                t.finish();
                if (!out.isEmpty()) {
                    timeline.merge((int) tick, out, (a, b) -> {
                        List<Op> m = new ArrayList<>(a);
                        m.addAll(b);
                        return m;
                    });
                }
            }
        }
        if (total > MAX_OPS) {
            err("limit_exceeded", "/timeline", "指令总数 " + total + " 超过上限 " + MAX_OPS);
        }
        for (String e : entIds) {
            if (state.get(e) == St.PENDING) {
                warnings.add(new Issue("entity_never_spawned", "/entities", "实体 `" + e + "` 从未生成"));
            }
        }
        o.finish();
        if (!errors.isEmpty()) {
            return null;
        }
        Map<Integer, List<Op>> frozen = new LinkedHashMap<>();
        timeline.forEach((k, list) -> frozen.put(k, List.copyOf(list)));
        return new Playback(id, version, namespace, minecraft, packFormat, sha1, sha256, (int) duration,
            timeout.intValue(), fixed, followYaw, Collections.unmodifiableSet(models), List.copyOf(entities),
            List.copyOf(omitted), List.copyOf(approximated), Collections.unmodifiableMap(frozen), total);
    }

    /** op() 解析出的最新 rank（op 解析失败时保持不变）。 */
    private int lastRankHolder;

    private static int rank(String kind) {
        for (int i = 0; i < Op.ORDER.length; i++) {
            if (Op.ORDER[i].equals(kind)) {
                return i;
            }
        }
        return -1;
    }

    private Op op(JsonElement v, String p, long tick, int lastRank, Set<String> seenOps, List<String> entIds,
                  Set<String> models, Map<String, St> state, Map<String, Long> spawnedAt) {
        lastRankHolder = lastRank;
        Obj oo = obj(v, p);
        if (oo == null) {
            return null;
        }
        String kind = oo.reqStr("op");
        if (kind == null) {
            return null;
        }
        int rank = rank(kind);
        if (rank < 0) {
            err("invalid_value", oo.p("op"), "未知指令 `" + kind + "`");
            return null;
        }
        if (rank < lastRank) {
            err("op_order", oo.p("op"), "同一 tick 内指令须按 spawn, model, transform, particle, sound, despawn 顺序排列");
        }
        lastRankHolder = rank;
        if (rank == 0 || rank == 1 || rank == 2 || rank == 5) {
            JsonElement e = oo.o.get("entity");
            if (e != null && e.isJsonPrimitive() && e.getAsJsonPrimitive().isString()) {
                if (!seenOps.add(kind + "\u0000" + e.getAsString())) {
                    err("duplicate_op", oo.p("op"), "同一 tick 内实体 `" + e.getAsString() + "` 只能有一条 " + kind + " 指令");
                }
            }
        }
        Op result = null;
        switch (kind) {
            case "spawn" -> {
                String e = entityRef(oo, true, entIds);
                if (e != null) {
                    if (state.get(e) != St.PENDING) {
                        err("entity_already_spawned", oo.p("entity"), "实体 `" + e + "` 只能生成一次");
                    } else {
                        state.put(e, St.LIVE);
                        spawnedAt.put(e, tick);
                    }
                }
                String m = checkModel(oo, models);
                Transform tr = transform(oo);
                result = (e != null && m != null && tr != null) ? new Op.Spawn(e, m, tr) : null;
            }
            case "model", "transform", "despawn" -> {
                Long duration = kind.equals("transform") ? oo.reqInt("duration", 0, MAX_INTERPOLATION) : null;
                String e = entityRef(oo, true, entIds);
                if (e != null) {
                    if (state.get(e) == St.LIVE) {
                        if (kind.equals("transform") && duration != null && duration > 0 && spawnedAt.get(e) == tick) {
                            err("interpolation_on_spawn_tick", oo.p("duration"), "生成当 tick 不能开始插值；请推迟到下一 tick");
                        }
                        if (kind.equals("despawn")) {
                            state.put(e, St.GONE);
                        }
                    } else {
                        err("entity_not_live", oo.p("entity"), "tick " + tick + " 时实体 `" + e + "` 未生成或已移除");
                    }
                }
                switch (kind) {
                    case "model" -> {
                        String m = checkModel(oo, models);
                        result = (e != null && m != null) ? new Op.Model(e, m) : null;
                    }
                    case "transform" -> {
                        Transform tr = transform(oo);
                        result = (e != null && tr != null && duration != null) ? new Op.TransformTo(e, tr, duration.intValue()) : null;
                    }
                    default -> result = e != null ? new Op.Despawn(e) : null;
                }
            }
            case "particle" -> {
                String e = entityRef(oo, false, entIds);
                if (e != null && state.get(e) != St.LIVE) {
                    err("entity_not_live", oo.p("entity"), "tick " + tick + " 时实体 `" + e + "` 未生成或已移除");
                }
                String key = oo.reqStr("particle");
                double[] color = oo.optVec("color", 3, 0, 1);
                double[] toColor = oo.optVec("toColor", 3, 0, 1);
                Double size = oo.optNum("size", 0.01, 4.0);
                ParticleKind pk = null;
                if (key != null && !key.isEmpty()) {
                    pk = checkParticle(key, color != null, toColor != null, size != null, oo.p("particle"));
                }
                double[] offset = oo.reqVec("offset", 3, -MAX_LOCAL, MAX_LOCAL);
                Long count = oo.reqInt("count", 0, 256);
                double[] spread = oo.reqVec("spread", 3, 0, 16);
                Double speed = oo.reqNum("speed", 0, 4);
                Boolean force = oo.reqBool("force");
                if (pk != null && offset != null && count != null && spread != null && speed != null && force != null) {
                    result = new Op.Particle(key, pk, e, offset, count.intValue(), spread, speed, force, color, toColor,
                        size == null ? 1.0 : size);
                }
            }
            case "sound" -> {
                String e = entityRef(oo, false, entIds);
                if (e != null && state.get(e) != St.LIVE) {
                    err("entity_not_live", oo.p("entity"), "tick " + tick + " 时实体 `" + e + "` 未生成或已移除");
                }
                String s = oo.reqStr("sound");
                if (s != null && !isResourceLocation(s)) {
                    err("invalid_value", oo.p("sound"), "声音须为命名空间键");
                }
                String cat = oo.reqStr("category");
                if (cat != null && !SOUND_CATEGORIES.contains(cat)) {
                    err("invalid_value", oo.p("category"), "未知声音类别 `" + cat + "`");
                }
                Double volume = oo.reqNum("volume", 0, 16);
                Double pitch = oo.reqNum("pitch", 0.5, 2.0);
                double[] offset = oo.reqVec("offset", 3, -MAX_LOCAL, MAX_LOCAL);
                if (s != null && cat != null && volume != null && pitch != null && offset != null) {
                    result = new Op.Sound(s, e, cat, volume, pitch, offset);
                }
            }
            default -> throw new IllegalStateException(kind);
        }
        oo.finish();
        return result;
    }

    private String entityRef(Obj oo, boolean required, List<String> entIds) {
        String e = required ? oo.reqStr("entity") : oo.optStr("entity");
        if (e == null) {
            return null;
        }
        if (!entIds.contains(e)) {
            err("unknown_reference", oo.p("entity"), "实体 `" + e + "` 未在 entities 中声明");
            return null;
        }
        return e;
    }

    private String checkModel(Obj oo, Set<String> models) {
        String m = oo.reqStr("model");
        if (m != null && !models.contains(m)) {
            err("unknown_reference", oo.p("model"), "模型 `" + m + "` 未在 models 中声明");
            return null;
        }
        return m;
    }

    private Transform transform(Obj oo) {
        JsonElement t = oo.req("transform");
        if (t == null) {
            return null;
        }
        Obj to = obj(t, oo.p("transform"));
        if (to == null) {
            return null;
        }
        double[] tr = to.reqVec("translation", 3, -MAX_LOCAL, MAX_LOCAL);
        double[] q = null;
        JsonElement r = to.req("rotation");
        if (r != null) {
            q = asVec(r, to.p("rotation"), 4, -1, 1);
            if (q != null) {
                double n = Math.sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
                if (Math.abs(n - 1.0) > 1e-3) {
                    err("invalid_value", to.p("rotation"), String.format("旋转四元数须归一化（|q| = %.4f）", n));
                    q = null;
                }
            }
        }
        double[] sc = to.reqVec("scale", 3, -64, 64);
        to.finish();
        return (tr != null && q != null && sc != null) ? new Transform(tr, q, sc) : null;
    }

    private ParticleKind checkParticle(String key, boolean color, boolean toColor, boolean size, String p) {
        ParticleKind k = ParticleKind.WHITELIST.get(key);
        if (k == null) {
            err("unsupported_particle", p, "`" + key + "` 不在第一阶段支持的原版粒子白名单中");
            return null;
        }
        boolean ok = true;
        boolean[][] pairs = {{color, k.needsColor()}, {toColor, k.needsToColor()}, {size, k.needsSize()}};
        String[] names = {"color", "toColor", "size"};
        for (int i = 0; i < 3; i++) {
            boolean has = pairs[i][0], need = pairs[i][1];
            if (need && !has) {
                err("missing_field", p, "`" + key + "` 需要字段 `" + names[i] + "`");
                ok = false;
            } else if (has && !need) {
                err("invalid_value", p, "`" + key + "` 不接受字段 `" + names[i] + "`");
                ok = false;
            }
        }
        return ok ? k : null;
    }
}
