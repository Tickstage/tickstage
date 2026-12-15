package studio.combat.paper.engine;

import studio.combat.ai.bridge.runtime.RuntimeConfig;
import studio.combat.ai.bridge.runtime.StudioAiHost;
import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.model.Diagnostic;
import studio.combat.model.EncounterLoader;
import studio.combat.replay.ReplayRecorder;
import studio.combat.replay.Reports;
import studio.combat.sim.CombatListener;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;
import studio.combat.sim.WorldView;

import java.io.IOException;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

/**
 * 无画面重演：同一份场景 + 录下的真实输入（{@code *.inputs.json}，核心 {@code InputRecorder} 格式）+ 同一种子，
 * 用核心 {@code Simulation} 恰好 step N 次（N = 录制的终止点），再与录制结果逐项比对。
 * 只依赖核心与 JDK，不引用 Bukkit，所以插件内的 {@code scb verify} 和 jar 外的离线入口 {@link #main} 用的是同一段代码。
 *
 * <p>结果永远来自重新模拟：录制的回放只作比对目标，绝不拿来当结果。不会超过终止点继续模拟（那样的尾部没有真实输入，是伪造的）。
 */
public final class Rerun {
    private Rerun() {}

    public static final String SIDECAR_FORMAT = "studio.combat.paper.session";

    /**
     * 一局录制的事实。
     *
     * @param naturalEnd  true：核心自然结束于第 N tick（victory/wipe/timeout）；false：被停止/强停/回收截断于 N
     * @param trail       每个已处理 tick 结束时的链式摘要（可为 null）
     * @param outcome     {@code Reports.outcome} 形状的结局（截断时为 null）
     * @param replay      录制的 studio.replay 文档（未录制时为 null）
     * @param replayText  回放文件原文，用于逐字节比对（可为 null）
     * @param ai          本局用的 AI 配置（null = 全部 core 策略）
     */
    public record Recorded(String encounterJson, String inputsJson, long seed, int ticks, boolean naturalEnd, String digest,
                           List<String> trail, Object outcome, Map<String, Object> replay, String replayText, AiSpec ai) {
        public Recorded(String encounterJson, String inputsJson, long seed, int ticks, boolean naturalEnd, String digest,
                        List<String> trail, Object outcome, Map<String, Object> replay, String replayText) {
            this(encounterJson, inputsJson, seed, ticks, naturalEnd, digest, trail, outcome, replay, replayText, null);
        }
    }

    /**
     * 录制时挂在同一 Simulation 上的 AI 运行时配置。
     *
     * @param entry       落在磁盘上的配置入口（快照字节，不是服务器上的活文件）
     * @param fingerprint 录制时的指纹；重新加载后必须逐项相同，否则拒绝（不允许悄悄换策略）
     * @param stats       录制时的 AI 统计（与账本级别无关），复演后逐项比对；null 跳过
     * @param finish      录制方已关账（结束局）；运行中的局比对时两边都不关账
     */
    public record AiSpec(Path entry, Map<String, Object> fingerprint, Object stats, boolean finish) {}

    /** {@code refused} 非空表示输入本身不可信或不自洽，没有执行比对。 */
    public record Result(Map<String, Object> report, Map<String, Object> freshReplay, boolean match, String refused) {}

    /** 逐 tick 记录链式摘要（tick 结束、摘要已更新之后）。 */
    public static final class Trail implements CombatListener {
        private final Simulation sim;
        private final List<String> digests = new ArrayList<>();

        public Trail(Simulation sim) {
            this.sim = sim;
            sim.addListener(this);
        }

        @Override public void onTickEnd(int tick, WorldView w) { digests.add(sim.digest()); }

        public List<String> digests() { return new ArrayList<>(digests); }
    }

    public static Result run(Recorded r) {
        Map<String, Object> rep = new LinkedHashMap<>();
        rep.put("source", "re-simulated");
        rep.put("seed", r.seed());
        rep.put("stopTick", r.ticks());
        rep.put("end", r.naturalEnd() ? "natural" : "truncated");

        String refused = preflight(r);
        EncounterLoader.Result lr = refused != null ? null : EncounterLoader.check(r.encounterJson(), List.of(), r.inputsJson());
        if (lr != null && lr.encounter() == null) {
            StringBuilder b = new StringBuilder("场景或输入未通过核心校验：");
            for (Diagnostic d : lr.errors().stream().limit(5).toList()) b.append(' ').append(d.code()).append(' ').append(d.path()).append(';');
            refused = b.toString();
        }
        if (refused != null) {
            rep.put("refused", refused);
            rep.put("match", false);
            return new Result(rep, null, false, refused);
        }
        RuntimeConfig aiCfg = null;
        if (r.ai() != null) {
            String why;
            try {
                aiCfg = RuntimeConfig.load(r.ai().entry());
                why = !canon(sorted(aiCfg.fingerprintJson())).equals(canon(sorted(r.ai().fingerprint())))
                        ? "AI 配置指纹与录制不一致（录制 " + combined(r.ai().fingerprint()) + "，现在 " + aiCfg.fingerprint + "）：拒绝用别的策略复演"
                        : !aiCfg.encounterHash.equals(RuntimeConfig.hash(r.encounterJson()))
                        ? "AI 配置引用的 encounter 与本局场景文本不一致：拒绝复演" : null;
            } catch (RuntimeConfig.Invalid e) {
                why = "AI 配置无效（" + e.errors.size() + " 条）：" + e.errors.get(0).code() + " " + e.errors.get(0).message();
            } catch (IOException e) {
                why = "读取 AI 配置失败：" + e;
            }
            if (why != null) {
                rep.put("refused", why);
                rep.put("match", false);
                return new Result(rep, null, false, why);
            }
            Map<String, Object> ai = new LinkedHashMap<>();
            ai.put("config", aiCfg.id);
            ai.put("fingerprint", aiCfg.fingerprint);
            rep.put("ai", ai);
        }
        rep.put("inputs", ((List<?>) Json.parse(r.inputsJson())).size());

        Simulation sim = new Simulation(lr.encounter(), SimOptions.defaults().withSeed(r.seed()));
        ReplayRecorder recorder = new ReplayRecorder(sim, 100);
        Trail trail = new Trail(sim);
        // 与录制时一样：AI 运行时挂在同一个 Simulation 上，在第一次 step 之前
        StudioAiHost.Session ai = aiCfg == null ? null : SessionAi.attach(aiCfg, sim, SessionAi.Ledger.NONE);
        for (int k = 0; k < r.ticks() && !sim.finished(); k++) {
            if ((k & 255) == 255 && Thread.currentThread().isInterrupted()) throw new IllegalStateException("复演被中断（插件停用）");
            sim.step();
        }
        if (ai != null && r.ai().finish()) ai.finish();
        Map<String, Object> fresh = recorder.toJson();

        Map<String, Object> checks = new LinkedHashMap<>();
        checks.put("ticks", check(sim.tick() == r.ticks(), "expected", r.ticks(), "actual", sim.tick()));
        checks.put("end", r.naturalEnd()
                ? check(sim.finished() && sim.tick() == r.ticks(), "expected", "核心在第 " + r.ticks() + " tick 自然结束", "actual", sim.finished() ? "结束于 " + sim.tick() : "未结束")
                : check(!sim.finished(), "expected", "到终止点仍未结束（截断）", "actual", sim.finished() ? "已在 " + sim.tick() + " 结束" : "未结束"));
        checks.put("digest", check(Objects.equals(r.digest(), sim.digest()), "expected", r.digest(), "actual", sim.digest()));
        checks.put("digestTrail", r.trail() == null ? skipped("录制没有逐 tick 摘要") : listCheck(r.trail(), trail.digests(), "tick"));
        Object freshOutcome = sim.outcome() == null ? null : Reports.outcome(sim.outcome());
        checks.put("outcome", check(Objects.equals(canon(r.outcome()), canon(freshOutcome)), "expected", r.outcome(), "actual", freshOutcome));
        if (r.replay() == null) {
            String why = "本局没有录制回放（session.record=false 或未提供 replay.json），逐帧/事件只能靠逐 tick 摘要比对";
            for (String k : List.of("frames", "events", "checkpoints", "summary", "replayBytes")) checks.put(k, skipped(why));
        } else {
            checks.put("frames", listCheck(list(r.replay(), "frames"), list(fresh, "frames"), "tick"));
            checks.put("events", listCheck(list(r.replay(), "events"), list(fresh, "events"), "index"));
            checks.put("checkpoints", listCheck(list(r.replay(), "checkpoints"), list(fresh, "checkpoints"), "index"));
            checks.put("summary", check(Objects.equals(canon(r.replay().get("summary")), canon(fresh.get("summary"))),
                    "expected", r.replay().containsKey("summary") ? "有 summary" : "无 summary（截断）",
                    "actual", fresh.containsKey("summary") ? "有 summary" : "无 summary（截断）"));
            String expectedText = r.replayText() != null ? r.replayText() : JsonWriter.pretty(r.replay(), 2);
            String freshText = JsonWriter.pretty(fresh, 2);
            checks.put("replayBytes", check(expectedText.equals(freshText), "expectedBytes", utf8(expectedText), "actualBytes", utf8(freshText)));
        }
        if (ai != null)
            checks.put("aiStats", r.ai().stats() == null ? skipped("录制没有 AI 统计")
                    : check(canon(sorted(r.ai().stats())).equals(canon(sorted(ai.stats()))), "expected", clip(r.ai().stats()), "actual", clip(ai.stats())));
        boolean match = true;
        for (Object c : checks.values()) if (Boolean.FALSE.equals(((Map<?, ?>) c).get("ok"))) match = false;
        rep.put("freshDigest", sim.digest());
        rep.put("checks", checks);
        rep.put("match", match);
        return new Result(rep, fresh, match, null);
    }

    /** 录制自身不自洽时拒绝：输入越过终止点、回放帧数不符、截断局带 summary 等。 */
    private static String preflight(Recorded r) {
        if (r.ticks() < 0) return "终止点为负";
        Object in;
        try {
            in = Json.parse(r.inputsJson());
        } catch (Json.ParseException e) {
            return "inputs 不是合法 JSON：" + e.getMessage();
        }
        if (!(in instanceof List<?> l)) return "inputs 必须是 JSON 数组（核心 --inputs 格式）";
        int prev = Integer.MIN_VALUE;
        for (int i = 0; i < l.size(); i++) {
            if (!(l.get(i) instanceof Map<?, ?> m) || !(m.get("tick") instanceof Number n)) return "inputs[" + i + "] 缺少 tick";
            int t = n.intValue();
            if (t >= r.ticks()) return "inputs[" + i + "] 的 tick " + t + " ≥ 终止点 " + r.ticks() + "：录制在此之前已停止，这条输入不可能被处理过";
            if (t < prev) return "inputs[" + i + "] 的 tick " + t + " 早于前一条 " + prev + "：录制顺序被打乱";
            prev = t;
        }
        if (r.replay() != null) {
            int frames = list(r.replay(), "frames").size();
            if (frames != r.ticks()) return "回放有 " + frames + " 帧，终止点是 " + r.ticks() + "：两者必须相同";
            if (!r.naturalEnd() && r.replay().containsKey("summary")) return "截断局的回放带有 summary：真实截断回放没有结局，疑似拼接或补造";
            if (r.naturalEnd() && !r.replay().containsKey("summary")) return "自然结束局的回放缺少 summary";
        }
        return null;
    }

    private static Map<String, Object> check(boolean ok, String k1, Object v1, String k2, Object v2) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", ok);
        m.put(k1, v1);
        m.put(k2, v2);
        return m;
    }

    private static Map<String, Object> skipped(String why) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", null);
        m.put("skipped", why);
        return m;
    }

    /** 逐项比对，报告数量与第一处差异（frames 按 tick 定位，events 按下标并附 tick）。 */
    private static Map<String, Object> listCheck(List<?> expected, List<?> actual, String locator) {
        Map<String, Object> m = new LinkedHashMap<>();
        int n = Math.min(expected.size(), actual.size()), first = -1;
        for (int i = 0; i < n && first < 0; i++) if (!JsonWriter.write(expected.get(i)).equals(JsonWriter.write(actual.get(i)))) first = i;
        if (first < 0 && expected.size() != actual.size()) first = n;
        m.put("ok", first < 0);
        m.put("expectedCount", expected.size());
        m.put("actualCount", actual.size());
        if (first >= 0) {
            Object e = first < expected.size() ? expected.get(first) : null, a = first < actual.size() ? actual.get(first) : null;
            m.put("firstDiff" + (locator.equals("tick") ? "Tick" : "Index"), first);
            Object tick = e instanceof Map<?, ?> em ? em.get("tick") : a instanceof Map<?, ?> am ? am.get("tick") : null;
            if (tick != null && !locator.equals("tick")) m.put("atTick", tick);
            m.put("expected", clip(e));
            m.put("actual", clip(a));
        }
        return m;
    }

    private static String clip(Object o) {
        if (o == null) return null;
        String s = o instanceof String str ? str : JsonWriter.write(o);
        return s.length() > 600 ? s.substring(0, 600) + "…" : s;
    }

    private static String canon(Object o) { return o == null ? null : JsonWriter.write(o); }

    /** 键排序后的深拷贝：两边 Map 实现与数字类型不同也能按内容比对。 */
    static Object sorted(Object o) {
        if (o instanceof Map<?, ?> m) {
            Map<String, Object> t = new java.util.TreeMap<>();
            m.forEach((k, v) -> t.put(String.valueOf(k), sorted(v)));
            return t;
        }
        if (o instanceof List<?> l) {
            List<Object> c = new ArrayList<>();
            for (Object x : l) c.add(sorted(x));
            return c;
        }
        return o;
    }

    private static Object combined(Map<String, Object> fp) { return fp == null ? null : fp.get("combined"); }

    private static int utf8(String s) { return s.getBytes(StandardCharsets.UTF_8).length; }

    private static List<?> list(Map<String, Object> m, String k) { return m.get(k) instanceof List<?> l ? l : List.of(); }

    public static String sha256(String text) {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(text.getBytes(StandardCharsets.UTF_8)));
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    // ================================================================== 离线入口（jar 外，无 Bukkit）

    static final String USAGE = "用法：java -cp studio-combat-paper-0.1.0.jar " + Rerun.class.getName()
            + " <局>.<场景>.s<种子>.outcome.json [--out 重演.replay.json] [--ticks N]";

    /** 退出码：0 一致；1 不一致；2 用法错误或拒绝（录制不自洽、要求越过终止点）；3 读写失败；4 本局按设计不可重现。 */
    public static void main(String[] args) { System.exit(cli(args, System.out)); }

    @SuppressWarnings("unchecked")
    public static int cli(String[] args, PrintStream out) {
        String sidecarArg = null, outArg = null, ticksArg = null;
        for (int i = 0; i < args.length; i++) {
            switch (args[i]) {
                case "--out" -> { if (++i >= args.length) return usage(out, "--out 需要文件名"); outArg = args[i]; }
                case "--ticks" -> { if (++i >= args.length) return usage(out, "--ticks 需要整数"); ticksArg = args[i]; }
                case "-h", "--help" -> { return usage(out, null); }
                default -> {
                    if (args[i].startsWith("--") || sidecarArg != null) return usage(out, "无法识别的参数 " + args[i]);
                    sidecarArg = args[i];
                }
            }
        }
        if (sidecarArg == null) return usage(out, "缺少 outcome.json");
        Path sidecarPath = Path.of(sidecarArg);
        Path dir = sidecarPath.toAbsolutePath().getParent();
        try {
            Map<String, Object> side;
            try {
                side = (Map<String, Object>) Json.parse(Files.readString(sidecarPath, StandardCharsets.UTF_8));
            } catch (Json.ParseException | ClassCastException e) {
                return refuse(out, 2, "不是合法的 outcome.json：" + e.getMessage());
            }
            if (!SIDECAR_FORMAT.equals(side.get("format"))) return refuse(out, 2, "format 不是 " + SIDECAR_FORMAT);
            long seed = ((Number) side.get("seed")).longValue();
            int stop = ((Number) side.get("ticksProcessed")).intValue();
            Map<String, Object> rr = side.get("rerun") instanceof Map<?, ?> m ? (Map<String, Object>) m : null;
            String mode, base = sidecarPath.getFileName().toString().replaceFirst("\\.outcome\\.json$", "");
            boolean natural;
            String encFile, inputsFile, replayFile;
            if (rr == null) {
                // 旧版导出：没有录输入。纯自动局可以按空输入重演；有外部输入的局按设计不可重现
                if (!Boolean.TRUE.equals(side.get("pureAuto")))
                    return refuse(out, 4, "这份导出没有 inputs.json（旧版插件只记了 controlHistory），玩家实际输入与位姿没有录下，无法重演；"
                            + "controlHistory 只有接管/交还时刻，不能当作输入补造");
                mode = "auto";
                natural = "finished".equals(side.get("result"));
                encFile = base + ".encounter.json";
                inputsFile = null;
                replayFile = base + ".replay.json";
            } else {
                mode = String.valueOf(rr.get("mode"));
                if (mode.equals("irreproducible")) return refuse(out, 4, "本局标记为不可重现：" + rr.get("reason"));
                natural = "natural".equals(rr.get("end"));
                Map<String, Object> files = (Map<String, Object>) rr.get("files");
                encFile = (String) files.get("encounter");
                inputsFile = (String) files.get("inputs");
                replayFile = (String) files.get("replay");
                if (rr.get("stopTick") instanceof Number n && n.intValue() != stop) return refuse(out, 2, "rerun.stopTick 与 ticksProcessed 不一致");
            }
            if (ticksArg != null) {
                int want;
                try { want = Integer.parseInt(ticksArg); } catch (NumberFormatException e) { return usage(out, "--ticks 必须是整数"); }
                if (want > stop) return refuse(out, 2, "拒绝：录制只到 tick " + stop + "（" + side.get("result") + "），之后没有真实输入，继续模拟出的尾部是伪造的");
                if (want != stop) return refuse(out, 2, "只支持重演到录制终止点 " + stop + "，不做部分比对");
            }
            String encText = Files.readString(safe(dir, encFile), StandardCharsets.UTF_8);
            Object sc = side.get("scenario");
            String wantSha = sc instanceof Map<?, ?> scm ? (String) scm.get("sha256") : null;
            if (wantSha != null && !wantSha.equals(sha256(encText)))
                return refuse(out, 2, encFile + " 的 sha256 与 outcome.json 记录的场景不一致，拒绝用别的场景重演");
            AiSpec ai = null;
            Path aiDir = null;
            if (side.get("ai") instanceof Map<?, ?> am) {
                Map<String, Object> a = (Map<String, Object>) am;
                String bundle = (String) a.get("bundle");
                Path bdir = safe(dir, bundle);
                aiDir = bdir.toAbsolutePath().normalize();
                Map<String, Object> files = (Map<String, Object>) a.get("files");
                if (files == null || files.isEmpty()) return refuse(out, 2, "ai.files 为空：无法确认本局用的策略文件");
                for (Map.Entry<String, Object> f : files.entrySet()) {
                    Path p = AiBundle.inside(bdir.toAbsolutePath().normalize(), f.getKey());
                    if (!Files.isRegularFile(p)) return refuse(out, 2, "缺少 AI 策略文件 " + bundle + "/" + f.getKey() + "：拒绝在缺文件时复演（不会退回内置策略）");
                    if (!String.valueOf(f.getValue()).equals(sha256(Files.readString(p, StandardCharsets.UTF_8))))
                        return refuse(out, 2, bundle + "/" + f.getKey() + " 的 sha256 与 outcome.json 记录不一致：拒绝用改过的策略复演");
                }
                String entry = (String) a.get("entry");
                if (!files.containsKey(entry)) return refuse(out, 2, "ai.entry " + entry + " 不在 ai.files 清单里");
                String encRel = (String) a.get("encounterFile");
                if (encRel == null || !files.containsKey(encRel) || !String.valueOf(files.get(encRel)).equals(sha256(encText)))
                    return refuse(out, 2, "AI 配置引用的 encounter 与 " + encFile + " 不是同一份文本");
                ai = new AiSpec(AiBundle.inside(bdir.toAbsolutePath().normalize(), entry), (Map<String, Object>) a.get("fingerprint"), a.get("stats"), true);
            } else if ("ai".equals(side.get("policy"))) {
                return refuse(out, 2, "outcome.json 标明本局使用 AI 策略，但缺少 ai 块：拒绝按内置策略复演");
            }
            String inputsText = inputsFile == null ? "[]" : Files.readString(safe(dir, inputsFile), StandardCharsets.UTF_8);
            Path replayPath = replayFile == null ? null : safe(dir, replayFile);
            String replayText = replayPath != null && Files.isRegularFile(replayPath) ? Files.readString(replayPath, StandardCharsets.UTF_8) : null;
            Map<String, Object> replay = replayText == null ? null : (Map<String, Object>) Json.parse(replayText);
            List<String> trail = null;
            if (rr != null && rr.get("digestTrail") instanceof List<?> l) {
                trail = new ArrayList<>();
                for (Object o : l) trail.add(String.valueOf(o));
            }
            Result res = run(new Recorded(encText, inputsText, seed, stop, natural, (String) side.get("digest"), trail, side.get("outcome"), replay, replayText, ai));
            Map<String, Object> rep = new LinkedHashMap<>();
            rep.put("ok", res.match());
            rep.put("mode", mode);
            rep.put("sidecar", sidecarPath.getFileName().toString());
            rep.put("encounter", encFile);
            rep.put("inputs", inputsFile);
            rep.put("replay", replayText == null ? null : replayFile);
            if (ai != null) rep.put("aiConfig", side.get("ai") instanceof Map<?, ?> am ? am.get("bundle") + "/" + am.get("entry") : null);
            rep.putAll(res.report());
            if (res.refused() != null) { out.print(JsonWriter.pretty(rep)); out.flush(); return 2; }
            if (outArg != null) {
                Path o = Path.of(outArg).toAbsolutePath().normalize();
                for (String f : new String[]{sidecarPath.getFileName().toString(), encFile, inputsFile, replayFile})
                    if (f != null && dir.resolve(f).toAbsolutePath().normalize().equals(o)) return refuse(out, 2, "--out 不能覆盖录制文件 " + f);
                if (aiDir != null && o.startsWith(aiDir)) return refuse(out, 2, "--out 不能写进 AI 策略目录");
                if (o.getParent() != null) Files.createDirectories(o.getParent());
                Files.writeString(o, JsonWriter.pretty(res.freshReplay(), 2), StandardCharsets.UTF_8);
                rep.put("wrote", outArg);
            }
            out.print(JsonWriter.pretty(rep));
            out.flush();
            return res.match() ? 0 : 1;
        } catch (IOException e) {
            return refuse(out, 3, "读写失败：" + e);
        } catch (RuntimeException e) {
            return refuse(out, 2, "outcome.json 字段不完整或类型不对：" + e);
        }
    }

    /** 录制文件名只能是 outcome.json 同目录下的普通文件名。 */
    private static Path safe(Path dir, String name) throws IOException {
        if (name == null || name.isEmpty() || name.contains("/") || name.contains("\\") || name.equals("..") || name.equals("."))
            throw new IOException("非法文件名 " + name);
        return dir.resolve(name);
    }

    private static int usage(PrintStream out, String why) {
        return refuse(out, 2, (why == null ? "" : why + "。") + USAGE);
    }

    private static int refuse(PrintStream out, int code, String why) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", false);
        m.put("exit", code);
        m.put("refused", why);
        out.print(JsonWriter.pretty(m));
        out.flush();
        return code;
    }
}
