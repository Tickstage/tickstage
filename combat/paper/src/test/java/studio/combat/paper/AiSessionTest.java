package studio.combat.paper;

import org.junit.jupiter.api.Assumptions;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.ValueSource;
import studio.combat.ai.bridge.runtime.StudioAi;
import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.model.Vec3;
import studio.combat.paper.engine.AiBundle;
import studio.combat.paper.engine.AiConfigs;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.Jobs;
import studio.combat.paper.engine.ScenarioSource;
import studio.combat.paper.engine.SessionAi;
import studio.combat.paper.engine.SessionExport;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;
import java.util.stream.Stream;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Paper 会话直接驱动 combat/ai bridge-core 的 AiRuntime：同一个 Simulation、同一次 step。
 * 对照 studio-ai run（进程内调用同一份已编进插件的运行时）、确定性、接管混合、导出与离线复演、拒绝悄悄换策略、
 * 异步作业与冲突保护、清理、配置快照与无配置兼容。
 */
class AiSessionTest {
    static final String NAME = "party-warden-first";
    static final java.util.UUID U = TakeoverTest.U;

    static Path examplesDir() { return Path.of(System.getProperty("paper.ai.examples")); }

    static AiBundle bundle() throws Exception { return new AiConfigs(examplesDir()).load(NAME); }

    record Rig(CombatSession s, Fakes.FakeStage stage, Fakes.FakePort port, List<CombatEvent> events) {
        RerunTest.Rig legacy() { return new RerunTest.Rig(s, stage, port, events); }
    }

    static Rig rig(String id, AiBundle b, Long seed, SessionAi.Ledger ledger) {
        Fakes.FakeStage stage = new Fakes.FakeStage();
        Fakes.FakePort port = new Fakes.FakePort();
        CombatSession s = CombatSession.open(id, b.scenario(), seed, "arena_world", 1000.5, 70, -200.5, stage, FxSink.absent("none"),
                FxMap.empty("none"), Fakes.realCaps(), Fakes.cfg(0, 0), port, new ArrayList<String>()::add, b, ledger);
        List<CombatEvent> events = new ArrayList<>();
        s.simulation().addListener(new CombatListener() { @Override public void onEvent(CombatEvent e) { events.add(e); } });
        return new Rig(s, stage, port, events);
    }

    @SuppressWarnings("unchecked")
    static Map<String, Object> studioAi(String... args) {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        int code = StudioAi.run(args, new PrintStream(b, true, StandardCharsets.UTF_8));
        Map<String, Object> m = (Map<String, Object>) Json.parse(b.toString(StandardCharsets.UTF_8));
        assertEquals(0, code, JsonWriter.pretty(m));
        return m;
    }

    static String canon(Object o) {
        return JsonWriter.write(Json.parse(JsonWriter.write(sorted(o))));
    }

    static Object sorted(Object o) {
        if (o instanceof Map<?, ?> m) {
            java.util.TreeMap<String, Object> t = new java.util.TreeMap<>();
            m.forEach((k, v) -> t.put(String.valueOf(k), sorted(v)));
            return t;
        }
        if (o instanceof List<?> l) return l.stream().map(AiSessionTest::sorted).toList();
        return o;
    }

    @SuppressWarnings("unchecked")
    static Map<String, Object> side(Path dir, SessionExport snap) throws Exception {
        return (Map<String, Object>) Json.parse(Files.readString(dir.resolve(snap.base() + ".outcome.json")));
    }

    // ================================================================== 与 studio-ai run 同条件对照

    @ParameterizedTest
    @ValueSource(longs = {11, 7, 101})
    @SuppressWarnings("unchecked")
    void pureAutoMatchesStudioAiRunSameConfigSameSeed(long seed) throws Exception {
        AiBundle b = bundle();
        Rig r = rig("cmp", b, seed, SessionAi.Ledger.SUMMARY);
        Fakes.runToEnd(r.s);
        assertEquals("finished", r.s.result());

        Path entry = examplesDir().resolve(NAME).resolve(NAME + ".runtime.json");
        for (String record : List.of("none", "summary")) {
            Map<String, Object> cli = studioAi("run", entry.toString(), "--seed", String.valueOf(seed), "--record", record);
            Map<String, Object> o = (Map<String, Object>) cli.get("outcome");
            assertEquals(o.get("digest"), r.s.outcome().digest(), "studio-ai run --record " + record + " 与 Paper 会话同 digest");
            assertEquals(((Number) o.get("durationTicks")).intValue(), r.s.outcome().durationTicks());
            assertEquals(o.get("winner"), r.s.outcome().winner());
            // 宿主入口开启 compact：已消失的召唤物计数并入 owner.template.*；总计与常驻角色逐项相同
            Map<String, Object> mine = r.s.ai().stats(), theirs = (Map<String, Object>) cli.get("ai");
            assertEquals(canon(((Map<String, Object>) theirs.get("total")).get("decisions")), canon(((Map<String, Object>) mine.get("total")).get("decisions")));
            for (String k : List.of("outcomes", "rejectedByCode", "effects", "chosenOptions"))
                assertEquals(canon(((Map<String, Object>) theirs.get("total")).get(k)), canon(((Map<String, Object>) mine.get("total")).get(k)), "total." + k);
            for (String actor : List.of("warden", "mender", "starcaller", "binder"))
                assertEquals(canon(((Map<String, Object>) theirs.get("perActor")).get(actor)), canon(((Map<String, Object>) mine.get("perActor")).get(actor)),
                        actor + " 的决策统计逐项相同（同一份运行时、同一批决策）");
            assertEquals(((Map<String, Object>) cli.get("fingerprint")).get("combined"), b.combined());
        }

        // 对照组：同场景同种子全部 core 策略，结果不同（AI 确实在驱动角色）
        CombatSession core = Fakes.open("core", b.scenario(), seed, new Fakes.FakeStage(), FxSink.absent("none"), FxMap.empty("none"),
                Fakes.realCaps(), Fakes.cfg(0, 0), new Fakes.FakePort(), new ArrayList<>());
        Fakes.runToEnd(core);
        assertNotEquals(core.outcome().digest(), r.s.outcome().digest());
        assertNull(core.ai());
        assertFalse(core.status().containsKey("ai"), "无配置的局状态里没有 ai 块");
    }

    @Test
    void defaultSeedIsConfigSeedAndStatusShowsActualPolicies() throws Exception {
        AiBundle b = bundle();
        Rig r = rig("st", b, null, SessionAi.Ledger.SUMMARY);
        assertEquals(b.cfg().seed, r.s.seed(), "种子默认取配置（与 studio-ai run 默认一致）");
        for (int k = 0; k < 40; k++) r.s.tick();
        @SuppressWarnings("unchecked") Map<String, Object> ai = (Map<String, Object>) r.s.status().get("ai");
        assertEquals(NAME, ai.get("config"));
        assertEquals(b.combined(), ai.get("fingerprint"));
        Map<String, Map<?, ?>> rows = rows(ai);
        assertEquals("ai", rows.get("warden").get("policy"));
        assertEquals("warden-first/warden.json", rows.get("warden").get("profile"));
        assertEquals(b.cfg().actors.get("warden").profileFor(null).hash(), rows.get("warden").get("hash"), "状态标明档案版本哈希");
        assertEquals("core", rows.get("colossus").get("policy"));
        assertNull(rows.get("colossus").get("profile"));
    }

    @SuppressWarnings("unchecked")
    static Map<String, Map<?, ?>> rows(Map<String, Object> ai) {
        Map<String, Map<?, ?>> m = new java.util.LinkedHashMap<>();
        for (Object o : (List<Object>) ai.get("actors")) m.put((String) ((Map<?, ?>) o).get("id"), (Map<?, ?>) o);
        return m;
    }

    // ================================================================== 确定性、重复开局、轻量账本、清理

    @Test
    void deterministicAcrossRepeatedStartsAndLedgerModes() throws Exception {
        AiBundle b = bundle();
        List<String> digests = new ArrayList<>();
        List<String> stats = new ArrayList<>();
        for (int k = 0; k < 3; k++) {
            SessionAi.Ledger l = k == 2 ? SessionAi.Ledger.NONE : SessionAi.Ledger.SUMMARY;
            Rig r = rig("rep", b, 11L, l);
            Fakes.runToEnd(r.s);
            digests.add(r.s.outcome().digest());
            stats.add(canon(r.s.ai().stats()));
            r.s.cleanup("test");
            assertEquals(CombatSession.State.CLOSED, r.s.state());
            assertEquals(0, r.s.residualEntities());
            assertTrue(r.s.simulation().closed(), "Simulation 已 close（策略与监听器一并释放）");
            assertTrue(r.s.ai().finished());
            Map<String, String> docs = r.s.exportDocuments();
            boolean ledger = docs.keySet().stream().anyMatch(n -> n.endsWith(".decisions.json"));
            assertEquals(l == SessionAi.Ledger.SUMMARY, ledger, "summary 才导出决策账本；none 为轻量模式");
        }
        assertEquals(1, digests.stream().distinct().count(), "同配置同种子重复开局结果相同：" + digests);
        assertEquals(1, stats.stream().distinct().count(), "账本级别不影响决策");
    }

    // ================================================================== 导出与离线复演

    @Test
    @SuppressWarnings("unchecked")
    void pureAutoExportReplaysOfflineAndRefusesSilentPolicyChange() throws Exception {
        AiBundle b = bundle();
        Rig r = rig("pa", b, null, SessionAi.Ledger.SUMMARY);
        Fakes.runToEnd(r.s);
        SessionExport snap = r.s.snapshot();
        Path dir = Fakes.tmp("ai-export-");
        SessionExport.Written w = snap.writeTo(dir);
        assertEquals(Boolean.TRUE, w.verify().get("match"), JsonWriter.pretty(w.verify()));
        Map<String, Object> side = side(dir, snap);
        assertEquals("ai", side.get("policy"));
        Map<String, Object> ai = (Map<String, Object>) side.get("ai");
        assertEquals(snap.base() + ".ai", ai.get("bundle"));
        assertEquals(b.combined(), ((Map<String, Object>) ai.get("fingerprint")).get("combined"));
        assertEquals(b.sha256(), ai.get("files"));
        assertEquals("java -cp studio-combat-paper-0.1.0.jar studio.combat.ai.bridge.runtime.StudioAi run " + snap.base() + ".ai/" + NAME
                + ".runtime.json --seed 11 --record none", ai.get("compare"), "对照命令用插件 jar 里同一份运行时");
        Map<String, Object> check = (Map<String, Object>) ((Map<String, Object>) side.get("rerun")).get("check");
        assertEquals(Boolean.TRUE, check.get("aiStats"));
        assertEquals(Boolean.TRUE, check.get("replayBytes"));
        assertTrue(Files.isRegularFile(dir.resolve(snap.base() + ".decisions.json")));
        assertTrue(String.valueOf(((Map<String, Object>) ((Map<String, Object>) side.get("rerun")).get("commands")).get("cli")).startsWith("不适用"),
                "AI 局不交给核心 CLI（它不挂 AI）");

        RerunTest.Cli ok = RerunTest.offline(dir.resolve(snap.base() + ".outcome.json").toString());
        assertEquals(0, ok.code(), JsonWriter.pretty(ok.out()));
        assertEquals("auto", ok.out().get("mode"));

        // 导出包里的配置也能直接交给 studio-ai run，得到同一 digest
        Map<String, Object> cli = studioAi("run", dir.resolve(snap.base() + ".ai").resolve(NAME + ".runtime.json").toString(), "--seed", "11", "--record", "none");
        assertEquals(r.s.outcome().digest(), ((Map<String, Object>) cli.get("outcome")).get("digest"));

        String outcome = dir.resolve(snap.base() + ".outcome.json").toString();
        // 1) 改档案 → sha256 不符，拒绝
        Path prof = dir.resolve(snap.base() + ".ai/warden-first/warden.json");
        String orig = Files.readString(prof);
        Files.writeString(prof, orig + " ");
        RerunTest.Cli tampered = RerunTest.offline(outcome);
        assertEquals(2, tampered.code());
        assertTrue(String.valueOf(tampered.out().get("refused")).contains("sha256"), JsonWriter.pretty(tampered.out()));
        Files.writeString(prof, orig);
        // 2) 缺文件 → 拒绝，不回退内置策略
        Path team = dir.resolve(snap.base() + ".ai/teams/party.team.json");
        String teamText = Files.readString(team);
        Files.move(team, dir.resolve("moved.team.json"));
        RerunTest.Cli missing = RerunTest.offline(outcome);
        assertEquals(2, missing.code());
        assertTrue(String.valueOf(missing.out().get("refused")).contains("缺少 AI 策略文件"));
        Files.writeString(team, teamText);
        // 3) 指纹被改 → 重新加载后不符，拒绝
        String sideText = Files.readString(Path.of(outcome));
        Map<String, Object> forged = (Map<String, Object>) Json.parse(sideText);
        ((Map<String, Object>) ((Map<String, Object>) forged.get("ai")).get("fingerprint")).put("combined", "0000000000000000");
        Files.writeString(Path.of(outcome), JsonWriter.pretty(forged, 2));
        RerunTest.Cli fp = RerunTest.offline(outcome);
        assertEquals(2, fp.code());
        assertTrue(String.valueOf(fp.out().get("refused")).contains("指纹"), JsonWriter.pretty(fp.out()));
        // 4) 删掉 ai 块但保留 policy → 拒绝按内置策略复演
        Map<String, Object> stripped = (Map<String, Object>) Json.parse(sideText);
        stripped.remove("ai");
        Files.writeString(Path.of(outcome), JsonWriter.pretty(stripped, 2));
        assertEquals(2, RerunTest.offline(outcome).code());
        // 5) 连 policy 一起删 → 按内置策略复演，结果不一致（退出码 1），不会悄悄通过
        stripped.remove("policy");
        Files.writeString(Path.of(outcome), JsonWriter.pretty(stripped, 2));
        assertEquals(1, RerunTest.offline(outcome).code());
        Files.writeString(Path.of(outcome), sideText);
        assertEquals(0, RerunTest.offline(outcome).code(), "恢复原样后再次一致");
    }

    // ================================================================== 外部玩家接管 + AI 混合

    @Test
    @SuppressWarnings("unchecked")
    void takeoverMixesWithAiAndReplaysOffline() throws Exception {
        AiBundle b = bundle();
        Rig r = rig("hand", b, null, SessionAi.Ledger.SUMMARY);
        RerunTest.Rig lr = r.legacy();
        RerunTest.tickTo(lr, 14, null);
        Vec3 sp = r.s.simulation().actor("starcaller").pos();
        r.port.poses.put(U, RerunTest.poseAt(r.s, sp.x(), sp.z(), 0));
        assertTrue(r.s.join(U).startsWith("§a"));
        assertTrue(r.s.take(U, "starcaller", false).startsWith("§a已接管"));
        RerunTest.tickTo(lr, 20, "starcaller");
        assertEquals("player", rows((Map<String, Object>) r.s.status().get("ai")).get("starcaller").get("policy"), "接管期间实际策略是玩家");
        RerunTest.tickTo(lr, 120, "starcaller");
        assertEquals(0, policyDecisions(r, "starcaller", 15, 200), "scripted 接管期间核心不问 AI");
        int bolt = RerunTest.until(lr, "starcaller", () -> r.s.cast(U, "star_bolt", "colossus"));
        assertTrue(bolt >= 120);
        RerunTest.tickTo(lr, 200, "starcaller");
        assertTrue(r.s.untake(U, "主动交还").contains("已交还 AI"));
        RerunTest.tickTo(lr, 260, null);
        assertEquals("ai", rows((Map<String, Object>) r.s.status().get("ai")).get("starcaller").get("policy"));
        assertEquals(0, policyDecisions(r, "starcaller", 15, 200), "scripted 接管期间核心不问 AI");
        assertTrue(policyDecisions(r, "starcaller", 200, 260) > 0, "交还后 AI 接着为 starcaller 决策");
        assertTrue(r.events.stream().anyMatch(e -> e.type().equals("decision") && "starcaller".equals(e.actor()) && e.tick() > 200
                && String.valueOf(e.data()).contains("ai:")), "交还后的决策来自 AI 档案（ai:<选项>）");
        // 仅技能接管：控制模式 mixed，AI 继续走位，玩家输入优先；玩家真的提交一次技能，与 AI 在同一角色上交错
        assertTrue(r.s.take(U, "mender", true).startsWith("§a已接管"));
        RerunTest.tickTo(lr, 262, null);
        assertEquals("ai+player", rows((Map<String, Object>) r.s.status().get("ai")).get("mender").get("policy"));
        int mixedCast = RerunTest.until(lr, null, () -> {
            for (CombatSession.SkillRow row : r.s.skills(U))
                if (row.blocker() == null || "busy".equals(row.blocker())) {
                    String m = r.s.cast(U, row.id(), row.target().equals("enemy") ? "colossus" : "@self");
                    if (m.startsWith("§a")) return m;
                }
            return "§c";
        });
        assertTrue(mixedCast >= 262);
        RerunTest.tickTo(lr, mixedCast + 60, null);
        assertTrue(policyDecisions(r, "mender", 262, mixedCast + 60) > 0, "mixed 期间 AI 仍为 mender 决策");
        r.s.stop(true);
        assertTrue(r.s.recordedInputs().stream().anyMatch(o -> "mender".equals(((Map<?, ?>) o).get("actor")) && "cast".equals(((Map<?, ?>) o).get("kind"))),
                "玩家在 mixed 角色上的技能输入被录下");

        Map<String, Object> v = r.s.verify();
        RerunTest.assertAllChecksOk(v);
        assertEquals(Boolean.TRUE, ((Map<String, Object>) ((Map<String, Object>) v.get("checks")).get("aiStats")).get("ok"));

        SessionExport snap = r.s.snapshot();
        Path dir = Fakes.tmp("ai-hand-");
        snap.writeTo(dir);
        Map<String, Object> side = side(dir, snap);
        assertEquals("external", ((Map<String, Object>) side.get("rerun")).get("mode"));
        assertTrue(String.valueOf(((Map<String, Object>) side.get("ai")).get("compare")).startsWith("不适用"), "有外部输入的局不能交给 studio-ai run");
        RerunTest.Cli ok = RerunTest.offline(dir.resolve(snap.base() + ".outcome.json").toString());
        assertEquals(0, ok.code(), JsonWriter.pretty(ok.out()));
        assertEquals("external", ok.out().get("mode"));

        // 导出里没有真实玩家标识
        String name = r.port.name(U);
        try (Stream<Path> files = Files.walk(dir)) {
            for (Path p : files.filter(Files::isRegularFile).toList()) {
                String text = Files.readString(p);
                assertFalse(text.contains(name), p + " 含账号名");
                assertFalse(text.contains(U.toString()), p + " 含 UUID");
                assertFalse(text.contains(dir.toString()), p + " 含本机路径");
            }
        }
        assertEquals(List.of("player#1"), ((Map<String, Object>) side.get("rerun")).get("players"));
    }

    static long policyDecisions(Rig r, String actor, int from, int to) {
        return r.events.stream().filter(e -> e.type().equals("decision") && actor.equals(e.actor()) && e.tick() > from && e.tick() < to
                && "policy".equals(e.data().get("source"))).count();
    }

    // ================================================================== 选定策略有误：拒绝，不回退

    @Test
    void invalidConfigsAreRefusedWithDiagnostics() throws Exception {
        Path root = Fakes.tmp("ai-bad-");
        Path src = examplesDir().resolve(NAME);
        AiConfigs cfgs = new AiConfigs(root);

        assertEquals("bad_ai_name", refused(cfgs, "../" + NAME));
        assertEquals("bad_ai_name", refused(cfgs, "/etc/passwd"));
        assertEquals("unknown_ai_config", refused(cfgs, "nope"));

        copy(src, root.resolve("missing"), "missing");
        Files.delete(root.resolve("missing/warden-first/binder.json"));
        assertEquals("missing_file", refused(cfgs, "missing"));

        copy(src, root.resolve("role"), "role");
        edit(root.resolve("role/role.runtime.json"), "warden-first/warden.json", "warden-first/mender.json");
        assertEquals("profile_role_mismatch", refused(cfgs, "role"));

        copy(src, root.resolve("escape"), "escape");
        Files.copy(src.resolve("warden-first/warden.json"), root.resolve("outside.json"));
        edit(root.resolve("escape/escape.runtime.json"), "warden-first/warden.json", "../outside.json");
        assertEquals("ai_path_escape", refused(cfgs, "escape"));

        copy(src, root.resolve("absolute"), "absolute");
        edit(root.resolve("absolute/absolute.runtime.json"), "warden-first/warden.json", root.resolve("outside.json").toString());
        assertEquals("absolute_path", refused(cfgs, "absolute"));

        assertEquals(List.of("absolute", "escape", "missing", "role"), cfgs.names());

        // 配置有效、但开局时给了别的场景：拒绝开局
        AiBundle ok = bundle();
        IllegalArgumentException e = assertThrows(IllegalArgumentException.class, () -> CombatSession.open("x", Fakes.builtin("bramble-gate"), null,
                "w", 0, 70, 0, new Fakes.FakeStage(), FxSink.absent("none"), FxMap.empty("none"), Fakes.realCaps(), Fakes.cfg(0, 0),
                new Fakes.FakePort(), s -> {}, ok, SessionAi.Ledger.NONE));
        assertTrue(e.getMessage().contains("不是同一份文本"));
        // 内置 prism-choir 与示例里的 encounter 逐字节相同：可以显式写场景名
        assertEquals(Fakes.builtin("prism-choir").json(), ok.encounterText());
    }

    static String refused(AiConfigs c, String name) {
        AiConfigs.Invalid e = assertThrows(AiConfigs.Invalid.class, () -> c.load(name));
        assertFalse(e.errors.isEmpty());
        return e.errors.get(0).code();
    }

    static void copy(Path from, Path to, String name) throws Exception {
        try (Stream<Path> files = Files.walk(from)) {
            for (Path p : files.filter(Files::isRegularFile).toList()) {
                String rel = from.relativize(p).toString();
                if (rel.equals(NAME + ".runtime.json")) rel = name + ".runtime.json";
                Path t = to.resolve(rel);
                Files.createDirectories(t.getParent());
                Files.copy(p, t);
            }
        }
    }

    static void edit(Path f, String from, String to) throws Exception {
        String s = Files.readString(f);
        assertTrue(s.contains(from));
        Files.writeString(f, s.replace(from, to));
    }

    // ================================================================== 阶段与召唤物绑定、配置快照（重载）

    @Test
    void phaseBindingsAndSnapshotSurviveFileChanges() throws Exception {
        Path root = Fakes.tmp("ai-phase-");
        Path dir = root.resolve("boss-facet");
        Files.createDirectories(dir.resolve("profiles"));
        Path examples = Fakes.examples().getParent().resolve("ai/runtime");
        Files.copy(examplesDir().resolve(NAME + "/prism-choir.encounter.json"), dir.resolve("prism-choir.encounter.json"));
        Files.copy(examples.resolve("profiles/colossus-facet.json"), dir.resolve("profiles/colossus-facet.json"));
        Files.writeString(dir.resolve("boss-facet.runtime.json"), """
                {"format":"studio.combat.ai.runtime","version":1,"id":"boss-facet",
                 "encounter":{"path":"prism-choir.encounter.json","id":"prism-choir"},
                 "defaultPolicy":"core",
                 "actors":{"colossus":{"phases":{"facet":"profiles/colossus-facet.json","shatter":"core"}}}}
                """);
        AiBundle b = new AiConfigs(root).load("boss-facet");
        String hash = b.fingerprint().get("combined").toString();
        // 开局之后改盘上的档案：本局与导出只用开局快照
        Rig r = rig("ph", b, 11L, SessionAi.Ledger.SUMMARY);
        String facet = Files.readString(dir.resolve("profiles/colossus-facet.json"));
        Files.writeString(dir.resolve("profiles/colossus-facet.json"), facet + "\n");
        java.util.Set<String> seen = new java.util.TreeSet<>();
        while (r.s.state() == CombatSession.State.RUNNING) {
            r.s.tick();
            @SuppressWarnings("unchecked") Map<String, Object> ai = (Map<String, Object>) r.s.status().get("ai");
            Map<?, ?> boss = rows(ai).get("colossus");
            if (boss != null) seen.add(boss.get("phase") + "=" + boss.get("policy"));
        }
        assertTrue(seen.contains("facet=ai"), "一阶段由 AI 档案驱动：" + seen);
        assertTrue(seen.stream().filter(x -> x.startsWith("shatter=")).allMatch(x -> x.equals("shatter=core")), "二阶段明确交给 core：" + seen);
        Path out = Fakes.tmp("ai-phase-out-");
        SessionExport snap = r.s.snapshot();
        SessionExport.Written w = snap.writeTo(out);
        assertEquals(Boolean.TRUE, w.verify().get("match"), JsonWriter.pretty(w.verify()));
        assertEquals(facet, Files.readString(out.resolve(snap.base() + ".ai/profiles/colossus-facet.json")), "导出的是开局快照");
        assertEquals(0, RerunTest.offline(out.resolve(snap.base() + ".outcome.json").toString()).code());
        // 重新加载（等同 /scb reload 后再开局）拿到新内容、新指纹
        assertNotEquals(hash, new AiConfigs(root).load("boss-facet").combined());
    }

    // ================================================================== 后台作业：主线程只拍快照

    @Test
    void jobsRunOffMainThreadWithReceiptsAndConflictProtection() throws Exception {
        ExecutorService main = Executors.newSingleThreadExecutor(r -> new Thread(r, "fake-main"));
        ExecutorService worker = Executors.newSingleThreadExecutor(r -> new Thread(r, "fake-worker"));
        Jobs jobs = new Jobs(worker, main, 2);
        try {
            AiBundle b = bundle();
            Rig r = main.submit(() -> rig("job", b, null, SessionAi.Ledger.SUMMARY)).get();
            main.submit(() -> Fakes.runToEnd(r.s)).get();
            Path dir = Fakes.tmp("ai-job-");
            CountDownLatch release = new CountDownLatch(1);
            CountDownLatch done = new CountDownLatch(1);
            AtomicReference<String> workThread = new AtomicReference<>(), doneThread = new AtomicReference<>();
            AtomicReference<Jobs.Done<SessionExport.Written>> result = new AtomicReference<>();
            double[] snapMs = new double[1];
            String key = "session:" + r.s.id() + "#" + r.s.serial();
            long id = main.submit(() -> {
                long t0 = System.nanoTime();
                SessionExport snap = r.s.snapshot();
                snapMs[0] = (System.nanoTime() - t0) / 1e6;
                return jobs.submit("export", List.of(key, "export:" + snap.base()), () -> {
                    workThread.set(Thread.currentThread().getName());
                    release.await(10, TimeUnit.SECONDS);
                    return snap.writeTo(dir);
                }, d -> {
                    doneThread.set(Thread.currentThread().getName());
                    result.set(d);
                    done.countDown();
                });
            }).get();
            assertTrue(id > 0);
            // 在途时同一局再提交：拒绝并说明占用者
            Future<String> conflict = main.submit(() -> {
                try {
                    jobs.submit("verify", List.of(key), () -> "x", d -> {});
                    return "accepted";
                } catch (Jobs.Busy e) {
                    return e.getMessage();
                }
            });
            assertTrue(conflict.get().contains("#" + id), conflict.get());
            // 排队上限
            main.submit(() -> jobs.submit("other", List.of("k2"), () -> { release.await(10, TimeUnit.SECONDS); return 1; }, d -> {})).get();
            assertThrows(java.util.concurrent.ExecutionException.class,
                    () -> main.submit(() -> jobs.submit("third", List.of("k3"), () -> 1, d -> {})).get(), "排队已满");
            release.countDown();
            assertTrue(done.await(60, TimeUnit.SECONDS));
            assertEquals("fake-worker", workThread.get(), "复演与写文件在后台线程");
            assertEquals("fake-main", doneThread.get(), "回执回到主线程");
            assertNull(result.get().error());
            assertEquals(Boolean.TRUE, result.get().value().verify().get("match"));
            assertTrue(snapMs[0] < result.get().ms(), "主线程快照 " + snapMs[0] + " ms 远小于后台 " + result.get().ms() + " ms");
            System.out.printf("[perf] export: 主线程快照 %.2f ms，后台 %.1f ms，%d 字节%n", snapMs[0], result.get().ms(), result.get().value().bytes());
            // 释放后可再次提交
            CountDownLatch again = new CountDownLatch(1);
            main.submit(() -> jobs.submit("verify", List.of(key), () -> "ok", d -> again.countDown())).get();
            assertTrue(again.await(10, TimeUnit.SECONDS));
        } finally {
            jobs.shutdown(1000);
            main.shutdownNow();
        }
    }

    // ================================================================== 性能

    @Test
    void perTickCostAndRunningVerifySnapshot() throws Exception {
        AiBundle b = bundle();
        Rig r = rig("perf", b, null, SessionAi.Ledger.NONE);
        Fakes.runToEnd(r.s);
        @SuppressWarnings("unchecked") Map<String, Object> perf = (Map<String, Object>) r.s.perf().get("perf");
        System.out.println("[perf] AI 局逐 tick：" + JsonWriter.write(perf));
        Rig c = rig("perf2", b, null, SessionAi.Ledger.SUMMARY);
        for (int k = 0; k < 600 && c.s.state() == CombatSession.State.RUNNING; k++) c.s.tick();
        long t0 = System.nanoTime();
        SessionExport snap = c.s.snapshot();
        double ms = (System.nanoTime() - t0) / 1e6;
        long t1 = System.nanoTime();
        Map<String, Object> v = snap.verify(Fakes.tmp("ai-perf-"));
        double vms = (System.nanoTime() - t1) / 1e6;
        System.out.printf("[perf] 运行中 verify：主线程快照 %.2f ms，复演 %.1f ms（tick %d）%n", ms, vms, snap.ticks());
        assertEquals(Boolean.TRUE, v.get("match"), JsonWriter.pretty(v));
        // 快照之后本局继续推进，快照与复演结果不受影响
        for (int k = 0; k < 20; k++) c.s.tick();
        assertEquals(Boolean.TRUE, snap.verify(Fakes.tmp("ai-perf-")).get("match"));
        assertTrue(ms < 50, "主线程快照应是毫秒级：" + ms);
    }

    // ================================================================== 示例与旧验收

    @Test
    void exampleCopiesStayByteIdenticalToSources() throws Exception {
        Path studio = Fakes.examples().getParent();
        Path ex = examplesDir().resolve(NAME);
        assertEquals(Files.readString(studio.resolve("combat/prism-choir.encounter.json")), Files.readString(ex.resolve("prism-choir.encounter.json")));
        for (String a : List.of("warden", "mender", "starcaller", "binder"))
            assertEquals(Files.readString(studio.resolve("ai/party-profiles/warden-first/" + a + ".json")), Files.readString(ex.resolve("warden-first/" + a + ".json")));
        assertEquals(Files.readString(studio.resolve("ai/runtime/profiles/lumen-sprite.json")), Files.readString(ex.resolve("profiles/lumen-sprite.json")));
        assertEquals(Files.readString(studio.resolve("ai/runtime/teams/party.team.json")), Files.readString(ex.resolve("teams/party.team.json")));
        // 插件 jar 里打包的示例与 examples 目录同一份
        for (String rel : bundle().files().keySet())
            try (var in = getClass().getClassLoader().getResourceAsStream("ai-examples/" + NAME + "/" + rel)) {
                assertNotNull(in, "jar 内缺 " + rel);
                assertEquals(Files.readString(ex.resolve(rel)), new String(in.readAllBytes(), StandardCharsets.UTF_8));
            }
    }

    @Test
    void oldAcceptanceRecordingsStillReplay() {
        Path rec = Fakes.examples().resolve("../../out/acceptance/ripple-01.DnI3N2/lotus/recorded").normalize();
        Assumptions.assumeTrue(Files.isDirectory(rec), "旧验收目录不在");
        for (String h : List.of("hand2", "hand3", "hand4")) {
            Path side = rec.resolve(h + ".prism-choir.s7.outcome.json");
            Assumptions.assumeTrue(Files.isRegularFile(side));
            RerunTest.Cli c = RerunTest.offline(side.toString());
            assertEquals(0, c.code(), h + "：" + JsonWriter.pretty(c.out()));
        }
    }

    @Test
    @SuppressWarnings("unchecked")
    void noConfigSessionExportIsUnchanged() throws Exception {
        ScenarioSource src = Fakes.builtin("prism-choir");
        CombatSession s = Fakes.open("plain", src, null, new Fakes.FakeStage(), FxSink.absent("none"), FxMap.empty("none"), Fakes.realCaps(),
                Fakes.cfg(0, 0), new Fakes.FakePort(), new ArrayList<>());
        Fakes.runToEnd(s);
        Map<String, String> docs = s.exportDocuments();
        assertEquals(4, docs.size(), docs.keySet().toString());
        Map<String, Object> side = (Map<String, Object>) Json.parse(docs.get("plain.prism-choir.s7.outcome.json"));
        assertFalse(side.containsKey("ai"));
        assertFalse(side.containsKey("policy"));
        assertNotNull(s.cliCommand(), "无 AI 的自然结束局仍可交给核心 CLI");
        assertFalse(((Map<String, Object>) ((Map<String, Object>) side.get("rerun")).get("check")).containsKey("aiStats"));
    }
}
