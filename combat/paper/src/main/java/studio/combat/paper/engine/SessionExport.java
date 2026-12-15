package studio.combat.paper.engine;

import studio.combat.json.JsonWriter;
import studio.combat.model.Vec3;
import studio.combat.replay.Reports;
import studio.combat.sim.Outcome;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.FileVisitResult;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.SimpleFileVisitor;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicReference;

/**
 * 一局在某一刻的只读快照。由 {@link CombatSession#snapshot()} 在主线程拍下（只复制引用与小表，不序列化、不复演），
 * 之后的整局复演、JSON 序列化和写文件全部只读它，可以放到后台线程，不再碰 Simulation、Stage 或任何 Bukkit 对象。
 */
public final class SessionExport {
    final String id;
    final ScenarioSource source;
    final String encounterId;
    final long seed;
    final SceneTransform tf;
    final String result, closeReason;
    final int ticks;
    final String digest;
    final Outcome outcome;
    final boolean done;
    final int externalInputs, poseSubmits, inputsSkipped;
    final List<Object> controlHistory, inputs;
    final List<String> trail, players;
    final boolean replayRecorded;
    final Map<String, Object> replay;
    final String coreDescribe;
    final boolean coreClosed;
    final Map<String, Object> perf;
    final long createdAtMillis;
    final String irreproducible;
    final SessionAi ai;
    final Map<String, Object> aiStats;
    final boolean aiFinished;
    private final AtomicReference<Map<String, Object>> verifyMemo;

    SessionExport(String id, ScenarioSource source, String encounterId, long seed, SceneTransform tf, String result, String closeReason, int ticks,
                  String digest, Outcome outcome, boolean done, int externalInputs, int poseSubmits, int inputsSkipped, List<Object> controlHistory,
                  List<Object> inputs, List<String> trail, List<String> players, boolean replayRecorded, Map<String, Object> replay, String coreDescribe,
                  boolean coreClosed, Map<String, Object> perf, long createdAtMillis, String irreproducible, SessionAi ai,
                  AtomicReference<Map<String, Object>> verifyMemo) {
        this.id = id;
        this.source = source;
        this.encounterId = encounterId;
        this.seed = seed;
        this.tf = tf;
        this.result = result;
        this.closeReason = closeReason;
        this.ticks = ticks;
        this.digest = digest;
        this.outcome = outcome;
        this.done = done;
        this.externalInputs = externalInputs;
        this.poseSubmits = poseSubmits;
        this.inputsSkipped = inputsSkipped;
        this.controlHistory = List.copyOf(controlHistory);
        this.inputs = inputs;
        this.trail = trail;
        this.players = List.copyOf(players);
        this.replayRecorded = replayRecorded;
        this.replay = replay;
        this.coreDescribe = coreDescribe;
        this.coreClosed = coreClosed;
        this.perf = perf;
        this.createdAtMillis = createdAtMillis;
        this.irreproducible = irreproducible;
        this.ai = ai;
        // 统计表里有活的计数 Map：主线程上深拷贝一份
        @SuppressWarnings("unchecked") Map<String, Object> st = ai == null ? null : (Map<String, Object>) Rerun.sorted(ai.stats());
        this.aiStats = st;
        this.aiFinished = ai != null && ai.finished();
        this.verifyMemo = verifyMemo;
    }

    // ================================================================== facts

    public String sessionId() { return id; }
    public int ticks() { return ticks; }
    public boolean done() { return done; }
    public boolean ai() { return ai != null; }
    public String base() { return id + "." + encounterId + ".s" + seed; }
    public String aiBundleDir() { return ai == null ? null : base() + ".ai"; }
    public boolean pureAuto() { return externalInputs == 0; }

    private boolean naturalEnd() { return "finished".equals(result); }

    public String rerunMode() { return irreproducible != null ? "irreproducible" : pureAuto() ? "auto" : "external"; }

    private String termination() { return naturalEnd() && outcome != null ? outcome.reason() : result; }

    public String offlineCommand() {
        return "java -cp studio-combat-paper-0.1.0.jar " + Rerun.class.getName() + " " + base() + ".outcome.json";
    }

    /** 只有自然结束、且没有 AI 运行时的局才能交给核心 CLI：CLI simulate 没有截断模式，也不挂 AI。 */
    public String cliCommand() {
        if (!naturalEnd() || outcome == null || ai != null) return null;
        return "java -jar studio-combat-core-1.0.0.jar simulate " + base() + ".encounter.json --seed " + seed
                + (pureAuto() ? "" : " --inputs " + base() + ".inputs.json") + " --out cli.replay.json";
    }

    /**
     * 纯自动、自然结束的 AI 局：studio-ai run 同配置同种子应得到同一 digest（studio-ai 没有外部输入与截断模式）。
     * 用插件 jar 里同一份运行时跑，不触发 bridge-core 的 studio-ai 脚本去重建共享 target。
     */
    public String studioAiCommand() {
        if (ai == null || !naturalEnd() || outcome == null || !pureAuto()) return null;
        return "java -cp studio-combat-paper-0.1.0.jar studio.combat.ai.bridge.runtime.StudioAi run " + aiBundleDir() + "/" + ai.bundle().entry()
                + " --seed " + seed + " --record none";
    }

    // ================================================================== verify

    /**
     * 按真实输入复演并逐项比对。AI 局把开局时的配置快照字节落到 scratch 下的新目录，重新加载并要求指纹一致后再挂到复演的 Simulation 上，
     * 用完删除该目录。纯 CPU（AI 局另有少量临时文件 IO）：插件里在后台线程调用。
     */
    public Map<String, Object> verify(Path scratch) throws IOException {
        if (done && verifyMemo.get() != null) return verifyMemo.get();
        if (ai == null) return memo(verifyWith(null));
        Files.createDirectories(scratch);
        Path tmp = Files.createTempDirectory(scratch, "ai-verify-");
        try {
            return memo(verifyWith(ai.bundle().materialize(tmp)));
        } finally {
            deleteTree(tmp);
        }
    }

    private Map<String, Object> memo(Map<String, Object> v) {
        if (done) verifyMemo.compareAndSet(null, v);
        return done ? verifyMemo.get() : v;
    }

    private Map<String, Object> verifyWith(Path aiEntry) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ticks", ticks);
        m.put("pureAuto", pureAuto());
        String mode = rerunMode();
        m.put("mode", mode);
        m.put("end", done ? (naturalEnd() ? "natural" : "truncated") : "running（按当前 tick 截断比对）");
        m.put("inputs", inputCounts());
        Rerun.AiSpec spec = aiEntry == null ? null : new Rerun.AiSpec(aiEntry, ai.bundle().fingerprint(), aiStats, aiFinished);
        Rerun.Result res = Rerun.run(new Rerun.Recorded(source.json(), JsonWriter.write(inputs), seed, ticks, done && naturalEnd(), digest,
                trail, outcome == null ? null : Reports.outcome(outcome), replay, null, spec));
        m.put("sessionDigest", digest);
        m.put("headlessDigest", res.report().get("freshDigest"));
        m.put("match", res.match());
        if (res.refused() != null) m.put("refused", res.refused());
        if (ai != null) m.put("ai", ai.bundle().name() + " #" + ai.bundle().combined());
        m.put("checks", res.report().get("checks"));
        switch (mode) {
            case "auto" -> m.put("note", "纯自动局：无外部输入，" + (ai != null ? "AI 局用离线入口或 studio-ai run 复现"
                    : naturalEnd() ? "可用 CLI 逐字节复现" : "截断局用离线入口复现"));
            case "external" -> m.put("note", "按录下的 " + inputs.size() + " 条真实输入/位姿复演");
            default -> m.put("note", "不可重现：" + irreproducible + "；比对结果仅供参考");
        }
        m.put("reproduce", mode.equals("irreproducible") ? null : done && cliCommand() != null ? cliCommand() : offlineCommand());
        return m;
    }

    private Map<String, Object> inputCounts() {
        int poses = 0, director = 0;
        for (Object o : inputs) {
            Object kind = ((Map<?, ?>) o).get("kind");
            if ("pose".equals(kind)) poses++;
            else if ("director".equals(kind)) director++;
        }
        Map<String, Object> c = new LinkedHashMap<>();
        c.put("total", inputs.size());
        c.put("poses", poses);
        c.put("director", director);
        c.put("actor", inputs.size() - poses - director);
        c.put("skipped", inputsSkipped);
        // 已提交但本局在处理它之前就结束了：核心从未处理，重演里也不该有
        c.put("unprocessedAtStop", Math.max(0, externalInputs + poseSubmits - inputs.size() - inputsSkipped));
        return c;
    }

    // ================================================================== documents

    private void requireDone() {
        if (!done) throw new IllegalStateException("本局仍在运行，先 stop 再导出");
    }

    private boolean hasReplay() { return replay != null && ticks > 0; }

    /** 文件名 → 内容（内存里，测试与小局用）。AI 局另含 {@code <base>.ai/} 下的配置快照与（summary 账本时）决策账本。 */
    public Map<String, String> documents(Path scratch) throws IOException {
        requireDone();
        Map<String, String> docs = new LinkedHashMap<>();
        String base = base();
        if (hasReplay()) docs.put(base + ".replay.json", JsonWriter.pretty(replay, 2));
        docs.put(base + ".inputs.json", JsonWriter.pretty(inputs, 2));
        if (ai != null) {
            for (Map.Entry<String, String> f : ai.bundle().files().entrySet()) docs.put(aiBundleDir() + "/" + f.getKey(), f.getValue());
            if (decisionsFile() != null) {
                Files.createDirectories(scratch);
                Path tmp = Files.createTempFile(scratch, "ledger-", ".json");
                try {
                    ai.writeLedger(tmp, seed);
                    docs.put(decisionsFile(), Files.readString(tmp, StandardCharsets.UTF_8));
                } finally {
                    Files.deleteIfExists(tmp);
                }
            }
        }
        docs.put(base + ".outcome.json", JsonWriter.pretty(sidecar(verify(scratch)), 2));
        docs.put(base + ".encounter.json", source.json());
        return docs;
    }

    private String decisionsFile() {
        return ai != null && aiFinished && ai.ledger() == SessionAi.Ledger.SUMMARY ? base() + ".decisions.json" : null;
    }

    public record Written(List<String> files, long bytes, Map<String, Object> verify, double ms) {}

    /**
     * 写出到 dir（后台线程）：先写场景、输入、回放、AI 配置快照和账本，再从<b>刚写出的</b>配置快照复演校验，最后写 outcome.json。
     * 每个文件先写临时文件再改名，中途失败不会留下半个文件。
     */
    public Written writeTo(Path dir) throws IOException {
        requireDone();
        long t0 = System.nanoTime();
        Files.createDirectories(dir);
        String base = base();
        List<String> files = new ArrayList<>();
        long[] bytes = {0};
        write(dir, base + ".encounter.json", source.json(), files, bytes);
        write(dir, base + ".inputs.json", JsonWriter.pretty(inputs, 2), files, bytes);
        if (hasReplay()) write(dir, base + ".replay.json", JsonWriter.pretty(replay, 2), files, bytes);
        Map<String, Object> v;
        if (ai != null) {
            Path bdir = dir.resolve(aiBundleDir());
            for (Map.Entry<String, String> f : ai.bundle().files().entrySet())
                write(bdir, f.getKey(), f.getValue(), files, bytes, aiBundleDir() + "/");
            if (decisionsFile() != null) {
                Path tmp = Files.createTempFile(dir, ".", ".part");
                ai.writeLedger(tmp, seed);
                bytes[0] += Files.size(tmp);
                move(tmp, dir.resolve(decisionsFile()));
                files.add(decisionsFile());
            }
            v = verifyMemo.get() != null ? verifyMemo.get() : memo(verifyWith(AiBundle.inside(bdir.toAbsolutePath().normalize(), ai.bundle().entry())));
        } else {
            v = verify(dir);
        }
        write(dir, base + ".outcome.json", JsonWriter.pretty(sidecar(v), 2), files, bytes);
        return new Written(files, bytes[0], v, (System.nanoTime() - t0) / 1e6);
    }

    private static void write(Path dir, String name, String text, List<String> files, long[] bytes) throws IOException {
        write(dir, name, text, files, bytes, "");
    }

    private static void write(Path dir, String rel, String text, List<String> files, long[] bytes, String prefix) throws IOException {
        Path target = AiBundle.inside(dir.toAbsolutePath().normalize(), rel);
        Files.createDirectories(target.getParent());
        Path tmp = Files.createTempFile(target.getParent(), ".", ".part");
        try {
            byte[] b = text.getBytes(StandardCharsets.UTF_8);
            Files.write(tmp, b);
            bytes[0] += b.length;
            move(tmp, target);
        } finally {
            Files.deleteIfExists(tmp);
        }
        files.add(prefix + rel);
    }

    private static void move(Path tmp, Path target) throws IOException {
        try {
            Files.move(tmp, target, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        } catch (AtomicMoveNotSupportedException e) {
            Files.move(tmp, target, StandardCopyOption.REPLACE_EXISTING);
        }
    }

    static void deleteTree(Path root) {
        try {
            Files.walkFileTree(root, new SimpleFileVisitor<>() {
                @Override public FileVisitResult visitFile(Path f, BasicFileAttributes a) throws IOException { Files.deleteIfExists(f); return FileVisitResult.CONTINUE; }
                @Override public FileVisitResult postVisitDirectory(Path d, IOException e) throws IOException { Files.deleteIfExists(d); return FileVisitResult.CONTINUE; }
            });
        } catch (IOException ignored) {
            // 临时目录删不掉只是占点磁盘，不影响结果
        }
    }

    // ================================================================== sidecar

    private Map<String, Object> sidecar(Map<String, Object> v) {
        String base = base();
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("format", Rerun.SIDECAR_FORMAT);
        m.put("version", 1);
        m.put("session", id);
        Map<String, Object> sc = new LinkedHashMap<>();
        sc.put("name", source.name());
        // 用户场景的来源是服务器上的文件路径，不导出路径，只留文件名
        sc.put("origin", source.origin().startsWith("builtin:") || source.origin().startsWith("ai:") ? source.origin()
                : "file:" + Path.of(source.origin()).getFileName());
        sc.put("sha256", source.sha256());
        m.put("scenario", sc);
        m.put("encounter", encounterId);
        m.put("seed", seed);
        m.put("world", tf.world());
        m.put("origin", List.of(tf.ox(), tf.oy(), tf.oz()));
        Vec3 c = tf.center();
        m.put("sceneCenter", List.of(c.x(), c.y(), c.z()));
        m.put("result", result);
        m.put("closeReason", closeReason);
        m.put("ticksProcessed", ticks);
        m.put("digest", digest);
        m.put("outcome", outcome == null ? null : Reports.outcome(outcome));
        m.put("pureAuto", pureAuto());
        m.put("externalInputs", externalInputs);
        m.put("controlHistory", controlHistory);
        m.put("replayRecorded", replayRecorded);
        String mode = rerunMode();
        m.put("reproduce", mode.equals("irreproducible") ? "not reproducible: " + irreproducible
                : cliCommand() != null ? cliCommand() : offlineCommand());
        if (ai != null) m.put("policy", "ai");
        m.put("rerun", rerunManifest(base, v));
        if (ai != null) m.put("ai", aiBlock());
        m.put("core", coreDescribe);
        m.put("coreClosed", coreClosed);
        m.putAll(perf);
        m.put("createdAtMillis", createdAtMillis);
        return m;
    }

    private Map<String, Object> aiBlock() {
        Map<String, Object> a = ai.sidecar();
        a.put("stats", aiStats);
        a.put("bundle", aiBundleDir());
        a.put("files", ai.bundle().sha256());
        a.put("decisions", decisionsFile());
        if (decisionsFile() != null) a.put("decisionsNote", "账本最多保留最近 " + SessionAi.MAX_KEPT + " 条决策原文，超出时最早的被丢弃；计数（stats）始终完整");
        a.put("compare", studioAiCommand() != null ? studioAiCommand()
                : "不适用：studio-ai run 只跑纯自动到结局；本局" + (pureAuto() ? "" : "有外部输入") + (naturalEnd() ? "" : "截断于 tick " + ticks)
                + "，用离线入口复演");
        return a;
    }

    private Map<String, Object> rerunManifest(String base, Map<String, Object> v) {
        Map<String, Object> r = new LinkedHashMap<>();
        r.put("mode", rerunMode());
        if (irreproducible != null) r.put("reason", irreproducible);
        r.put("stopTick", ticks);
        r.put("end", naturalEnd() ? "natural" : "truncated");
        r.put("termination", termination());
        Map<String, Object> files = new LinkedHashMap<>();
        files.put("encounter", base + ".encounter.json");
        files.put("inputs", base + ".inputs.json");
        files.put("replay", hasReplay() ? base + ".replay.json" : null);
        r.put("files", files);
        r.put("inputs", inputCounts());
        r.put("players", players);
        Map<String, Object> cmds = new LinkedHashMap<>();
        cmds.put("cli", cliCommand() != null ? cliCommand() + " && cmp cli.replay.json " + base + ".replay.json"
                : ai != null ? "不适用：本局由 AI 运行时驱动，核心 CLI simulate 不挂 AI；用 offline 入口复演"
                : "不适用：" + (naturalEnd() ? "无结局" : "本局截断于 tick " + ticks + "，CLI simulate 没有截断模式，只会跑到结局"));
        cmds.put("offline", offlineCommand());
        if (studioAiCommand() != null) cmds.put("studioAi", studioAiCommand());
        r.put("commands", cmds);
        Map<String, Object> check = new LinkedHashMap<>();
        check.put("match", v.get("match"));
        if (v.get("checks") instanceof Map<?, ?> cs)
            for (Map.Entry<?, ?> e : cs.entrySet()) check.put(String.valueOf(e.getKey()), ((Map<?, ?>) e.getValue()).get("ok"));
        r.put("check", check);
        r.put("digestTrail", trail);
        return r;
    }
}
