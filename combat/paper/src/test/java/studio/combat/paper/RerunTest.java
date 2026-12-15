package studio.combat.paper;

import org.junit.jupiter.api.Test;
import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.model.Vec3;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.PlayerPort;
import studio.combat.paper.engine.Rerun;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.Decision;
import studio.combat.sim.Input;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Predicate;

import static org.junit.jupiter.api.Assertions.*;

/**
 * 有玩家输入的局：录下真实控制、位姿与技能输入，导出 inputs.json，按真实输入无画面重演到同一 tick，
 * 与录制逐项（摘要、逐 tick 摘要、逐帧、逐事件、检查点、回放字节）比对。
 */
class RerunTest {
    static final UUID U = TakeoverTest.U;

    record Rig(CombatSession s, Fakes.FakeStage stage, Fakes.FakePort port, List<CombatEvent> events) {}

    static Rig rig(String scenario, int linger, int stopLinger) throws Exception {
        Fakes.FakeStage stage = new Fakes.FakeStage();
        Fakes.FakePort port = new Fakes.FakePort();
        CombatSession s = Fakes.open("hand", Fakes.builtin(scenario), null, stage, FxSink.absent("none"), FxMap.empty("none"), Fakes.realCaps(),
                Fakes.cfg(linger, stopLinger), port, new ArrayList<>());
        List<CombatEvent> events = new ArrayList<>();
        s.simulation().addListener(new CombatListener() { @Override public void onEvent(CombatEvent e) { events.add(e); } });
        return new Rig(s, stage, port, events);
    }

    /** 场景坐标处的玩家位姿（世界坐标经本局变换得到）。 */
    static PlayerPort.Pose poseAt(CombatSession s, double sx, double sz, float yaw) {
        double[] w = s.transform().toWorld(new Vec3(sx, s.encounter().arena().center().y(), sz));
        return new PlayerPort.Pose(s.transform().world(), w[0], w[1], w[2], yaw, w[1] + 1.62, 0, -0.5, 0.866, false);
    }

    /** 玩家站在角色当前位置附近，每 tick 绕场地中心缓慢走动 0.12 格，朝向也在变。 */
    static void walk(Rig r, String actor, int k) {
        Vec3 c = r.s.encounter().arena().center(), p = r.s.simulation().actor(actor).pos();
        double ang = k / 40.0, tx = c.x() + 6 * Math.cos(ang), tz = c.z() + 6 * Math.sin(ang);
        double dx = tx - p.x(), dz = tz - p.z(), len = Math.hypot(dx, dz), st = Math.min(0.12, len);
        double nx = len < 1e-9 ? p.x() : p.x() + dx / len * st, nz = len < 1e-9 ? p.z() : p.z() + dz / len * st;
        r.port.poses.put(U, poseAt(r.s, nx, nz, (float) ((k * 7) % 360 - 180)));
    }

    static void tickTo(Rig r, int tick, String walking) {
        while (r.s.simulation().tick() < tick && r.s.state() == CombatSession.State.RUNNING) {
            if (walking != null && walking.equals(r.s.controlledBy(U))) walk(r, walking, r.s.simulation().tick());
            r.s.tick();
        }
    }

    /** 每 tick 尝试一次，直到核心试判通过并提交；返回提交时的 tick。 */
    static int until(Rig r, String walking, java.util.function.Supplier<String> action) {
        for (int k = 0; k < 400; k++) {
            String msg = action.get();
            if (msg.startsWith("§a")) return r.s.simulation().tick();
            tickTo(r, r.s.simulation().tick() + 1, walking);
        }
        fail("400 tick 内一直不能提交");
        return -1;
    }

    record Exported(Path dir, Map<String, String> docs, Map<String, Object> side, List<Object> inputs, String base) {}

    @SuppressWarnings("unchecked")
    static Exported export(CombatSession s, String prefix) throws Exception {
        Map<String, String> docs = s.exportDocuments();
        Path dir = Fakes.tmp(prefix);
        for (Map.Entry<String, String> d : docs.entrySet()) Files.writeString(dir.resolve(d.getKey()), d.getValue(), StandardCharsets.UTF_8);
        String base = s.id() + "." + s.encounter().id() + ".s" + s.seed();
        Map<String, Object> side = (Map<String, Object>) Json.parse(docs.get(base + ".outcome.json"));
        List<Object> inputs = (List<Object>) Json.parse(docs.get(base + ".inputs.json"));
        return new Exported(dir, docs, side, inputs, base);
    }

    record Cli(int code, Map<String, Object> out) {}

    @SuppressWarnings("unchecked")
    static Cli offline(String... args) {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        int code = Rerun.cli(args, new PrintStream(b, true, StandardCharsets.UTF_8));
        return new Cli(code, (Map<String, Object>) Json.parse(b.toString(StandardCharsets.UTF_8)));
    }

    @SuppressWarnings("unchecked")
    static Map<String, Object> rerun(Map<String, Object> side) { return (Map<String, Object>) side.get("rerun"); }

    @SuppressWarnings("unchecked")
    static void assertAllChecksOk(Map<String, Object> verify) {
        assertEquals(Boolean.TRUE, verify.get("match"), JsonWriter.pretty(verify));
        Map<String, Object> checks = (Map<String, Object>) verify.get("checks");
        for (String k : List.of("ticks", "end", "digest", "digestTrail", "outcome", "frames", "events", "checkpoints", "summary", "replayBytes"))
            assertEquals(Boolean.TRUE, ((Map<String, Object>) checks.get(k)).get("ok"), k + "：" + JsonWriter.pretty(checks.get(k)));
    }

    /** 导出里没有账号名、UUID 和本机路径。 */
    static void assertAnonymous(Exported e, Fakes.FakePort port) {
        String name = port.name(U);
        for (Map.Entry<String, String> d : e.docs.entrySet()) {
            if (d.getKey().endsWith(".encounter.json")) continue;
            assertFalse(d.getValue().contains(name), d.getKey() + " 含账号名");
            assertFalse(d.getValue().contains(U.toString()), d.getKey() + " 含 UUID");
            assertFalse(d.getValue().contains(e.dir.toString()), d.getKey() + " 含本机路径");
            assertFalse(d.getValue().contains(System.getProperty("user.home")), d.getKey() + " 含用户目录");
        }
        assertFalse(e.docs.get(e.base + ".inputs.json").contains("/"), "inputs.json 不含任何路径");
    }

    static Map<String, Object> find(List<Object> inputs, Predicate<Map<?, ?>> p) {
        for (Object o : inputs) if (p.test((Map<?, ?>) o)) {
            @SuppressWarnings("unchecked") Map<String, Object> m = (Map<String, Object>) o;
            return m;
        }
        return null;
    }

    /**
     * 实机 hand 局的时间线：tick 14 接管星术师（此时 AI 已在拉 nova_lance）→ 156 star_bolt → 358 nova_lance → 391 松手
     * → 416 交还并由 AI 继续行动 → 452 强停。录下的输入按处理顺序导出，离线重演到 452 与录制逐字节一致。
     * 注：实机那份 hand 导出没有录位姿，不能重演；这里用替身玩家走同样形状的时间线。
     */
    @Test
    @SuppressWarnings("unchecked")
    void handTimelineTakeCastReleaseUntakeForcedStopReplaysToSameTick() throws Exception {
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 14, null);
        Vec3 sp = r.s.simulation().actor("starcaller").pos();
        r.port.poses.put(U, poseAt(r.s, sp.x(), sp.z(), 0));
        r.s.join(U);
        String take = r.s.take(U, "starcaller", false);
        assertTrue(take.startsWith("§a已接管"), take);
        assertTrue(take.contains("nova_lance") && take.contains("tick 24 起可 /scb release") && take.contains("tick 64 自动释放")
                && take.contains("/scb cancel") && take.contains("不重置冷却"), "接管时告知 AI 已发起的蓄力及可释放/取消时间：" + take);

        tickTo(r, 156, "starcaller");
        int bolt = until(r, "starcaller", () -> r.s.cast(U, "star_bolt", "colossus"));
        tickTo(r, 358, "starcaller");
        int nova = until(r, "starcaller", () -> r.s.cast(U, "nova_lance", "colossus"));
        tickTo(r, 391, "starcaller");
        int release = until(r, "starcaller", () -> r.s.release(U));
        tickTo(r, 416, "starcaller");
        String untake = r.s.untake(U, "主动交还");
        assertTrue(untake.contains("已交还 AI"));
        tickTo(r, 452, null);
        r.s.stop(true);
        assertEquals(452, r.s.ticksProcessed());
        assertTrue(r.events.stream().anyMatch(e -> e.type().equals("decision") && "starcaller".equals(e.actor()) && e.tick() > 416
                && "policy".equals(e.data().get("source"))), "交还后由 AI 继续行动");

        Exported e = export(r.s, "hand-");
        assertAnonymous(e, r.port);
        // 输入按处理顺序：控制切换、逐 tick 位姿、技能、松手、交还
        List<Object> in = e.inputs;
        Map<String, Object> takeCtl = find(in, m -> "director".equals(m.get("kind")) && "scripted".equals(m.get("control")));
        Map<String, Object> backCtl = find(in, m -> "director".equals(m.get("kind")) && "auto".equals(m.get("control")));
        assertEquals(14L, takeCtl.get("tick"));
        assertEquals("player#1 take", takeCtl.get("note"));
        assertEquals(416L, backCtl.get("tick"));
        assertEquals((long) bolt, find(in, m -> "star_bolt".equals(m.get("ability"))).get("tick"));
        assertEquals((long) nova, find(in, m -> "nova_lance".equals(m.get("ability"))).get("tick"));
        assertEquals((long) release, find(in, m -> "release".equals(m.get("kind"))).get("tick"));
        long poses = in.stream().filter(o -> "pose".equals(((Map<?, ?>) o).get("kind"))).count();
        assertTrue(poses > 350, "位姿逐 tick 录下：" + poses);
        long prev = -1;
        for (Object o : in) {
            long t = (Long) ((Map<?, ?>) o).get("tick");
            assertTrue(t >= prev && t < 452, "按 tick 排序且都在终止点之前");
            prev = t;
        }

        Map<String, Object> rr = rerun(e.side);
        assertEquals("external", rr.get("mode"));
        assertEquals("truncated", rr.get("end"));
        assertEquals("forced", rr.get("termination"));
        assertEquals(452L, rr.get("stopTick"));
        assertEquals(List.of("player#1"), rr.get("players"));
        assertEquals(Boolean.TRUE, ((Map<String, Object>) rr.get("check")).get("match"));
        assertTrue(String.valueOf(((Map<String, Object>) rr.get("commands")).get("cli")).startsWith("不适用"), "截断局不能交给 CLI");
        assertEquals(r.s.offlineCommand(), e.side.get("reproduce"));
        assertNull(r.s.cliCommand());
        assertEquals(452, ((List<?>) rr.get("digestTrail")).size());
        assertTrue(((List<Map<String, Object>>) e.side.get("controlHistory")).stream().allMatch(h -> "player#1".equals(h.get("player"))));

        Map<String, Object> v = r.s.verify();
        assertEquals("external", v.get("mode"));
        assertAllChecksOk(v);
        assertNotEquals(Rerun.run(new Rerun.Recorded(r.s.source().json(), "[]", 7, 452, false, null, null, null, null, null)).report().get("freshDigest"),
                r.s.digest(), "接管确实改变了战斗，不是拿纯自动结果充数");

        // 离线入口：重新模拟到 452，与导出逐字节一致，--out 写出的是新模拟的回放
        Path fresh = e.dir.resolve("fresh.replay.json");
        Cli ok = offline(e.dir.resolve(e.base + ".outcome.json").toString(), "--out", fresh.toString());
        assertEquals(0, ok.code, JsonWriter.pretty(ok.out));
        assertEquals("re-simulated", ok.out.get("source"));
        assertAllChecksOk(ok.out);
        assertEquals(e.docs.get(e.base + ".replay.json"), Files.readString(fresh));
        assertFalse(Files.readString(fresh).contains("\"summary\""), "截断重演没有补造结局");
    }

    /** 离线入口拒绝伪造尾部和被篡改的录制，旧版没有录输入的导出明确报告不可重现。 */
    @Test
    @SuppressWarnings("unchecked")
    void offlineEntryRefusesFabricatedTailsAndTampering() throws Exception {
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 20, null);
        Vec3 sp = r.s.simulation().actor("mender").pos();
        r.port.poses.put(U, poseAt(r.s, sp.x(), sp.z(), 0));
        r.s.join(U);
        assertTrue(r.s.take(U, "mender", false).startsWith("§a"));
        tickTo(r, 90, "mender");
        r.s.untake(U, "test");
        tickTo(r, 120, null);
        r.s.stop(true);
        Exported e = export(r.s, "refuse-");
        String outcome = e.dir.resolve(e.base + ".outcome.json").toString();
        assertEquals(0, offline(outcome).code);
        assertEquals(0, offline(outcome, "--ticks", "120").code);

        Cli tail = offline(outcome, "--ticks", "1599");
        assertEquals(2, tail.code);
        assertTrue(String.valueOf(tail.out.get("refused")).contains("伪造"), String.valueOf(tail.out));
        assertEquals(2, offline(outcome, "--out", e.dir.resolve(e.base + ".replay.json").toString()).code, "不能覆盖录制的回放");
        assertEquals(2, offline().code);

        // 截断回放被补上 summary（拼接/补造的结局）
        Path t1 = copy(e, "t1-");
        Map<String, Object> replay = (Map<String, Object>) Json.parse(e.docs.get(e.base + ".replay.json"));
        replay.put("summary", Map.of("winner", "party"));
        Files.writeString(t1.resolve(e.base + ".replay.json"), JsonWriter.pretty(replay, 2));
        Cli c1 = offline(t1.resolve(e.base + ".outcome.json").toString());
        assertEquals(2, c1.code);
        assertTrue(String.valueOf(c1.out.get("refused")).contains("summary"));

        // 输入越过终止点
        Path t2 = copy(e, "t2-");
        List<Object> in = new ArrayList<>(e.inputs);
        Map<String, Object> late = new java.util.LinkedHashMap<>();
        late.put("tick", 120);
        late.put("kind", "hold");
        late.put("actor", "mender");
        in.add(late);
        Files.writeString(t2.resolve(e.base + ".inputs.json"), JsonWriter.write(in));
        assertEquals(2, offline(t2.resolve(e.base + ".outcome.json").toString()).code);

        // 换了场景
        Path t3 = copy(e, "t3-");
        Files.writeString(t3.resolve(e.base + ".encounter.json"), e.docs.get(e.base + ".encounter.json").replaceFirst("\\{", "{ "));
        Cli c3 = offline(t3.resolve(e.base + ".outcome.json").toString());
        assertEquals(2, c3.code);
        assertTrue(String.valueOf(c3.out.get("refused")).contains("sha256"));

        // 丢掉一部分真实输入：重演结果不同，报告第一处差异
        Path t4 = copy(e, "t4-");
        List<Object> fewer = e.inputs.stream().filter(o -> !"pose".equals(((Map<?, ?>) o).get("kind")) || (Long) ((Map<?, ?>) o).get("tick") < 40).toList();
        Files.writeString(t4.resolve(e.base + ".inputs.json"), JsonWriter.write(fewer));
        Cli c4 = offline(t4.resolve(e.base + ".outcome.json").toString());
        assertEquals(1, c4.code);
        Map<String, Object> frames = (Map<String, Object>) ((Map<String, Object>) c4.out.get("checks")).get("frames");
        assertEquals(Boolean.FALSE, frames.get("ok"));
        assertEquals(40L, frames.get("firstDiffTick"));
        Map<String, Object> trail = (Map<String, Object>) ((Map<String, Object>) c4.out.get("checks")).get("digestTrail");
        assertEquals(40L, trail.get("firstDiffTick"));

        // 旧版导出（只有 controlHistory，没有 inputs.json），如实报告不可重现
        Path t5 = copy(e, "t5-");
        Map<String, Object> legacy = new java.util.LinkedHashMap<>(e.side);
        legacy.remove("rerun");
        Files.writeString(t5.resolve(e.base + ".outcome.json"), JsonWriter.pretty(legacy, 2));
        Cli c5 = offline(t5.resolve(e.base + ".outcome.json").toString());
        assertEquals(4, c5.code);
        assertTrue(String.valueOf(c5.out.get("refused")).contains("controlHistory"));
    }

    static Path copy(Exported e, String prefix) throws Exception {
        Path d = Fakes.tmp(prefix);
        for (Map.Entry<String, String> x : e.docs.entrySet()) Files.writeString(d.resolve(x.getKey()), x.getValue());
        return d;
    }

    /** 掉线：接管中玩家下线，自动退出并交还；之后正常 stop 保留最终帧再回收。重演到同一 tick。 */
    @Test
    @SuppressWarnings("unchecked")
    void disconnectThenNormalStopReplays() throws Exception {
        Rig r = rig("prism-choir", 0, 5);
        tickTo(r, 25, null);
        Vec3 sp = r.s.simulation().actor("starcaller").pos();
        r.port.poses.put(U, poseAt(r.s, sp.x(), sp.z(), 0));
        r.s.join(U);
        r.s.take(U, "starcaller", false);
        tickTo(r, 100, "starcaller");
        until(r, "starcaller", () -> r.s.cast(U, "star_bolt", null));
        tickTo(r, 130, "starcaller");
        r.port.poses.remove(U);
        r.s.tick();
        assertFalse(r.s.hasParticipant(U), "下线即退出");
        tickTo(r, 220, null);
        assertEquals("auto", r.s.simulation().actor("starcaller").control());
        r.s.stop(false);
        assertEquals(CombatSession.State.STOPPED, r.s.state());
        for (int k = 0; k < 10; k++) r.s.tick();
        assertEquals(CombatSession.State.CLOSED, r.s.state());

        Exported e = export(r.s, "drop-");
        assertAnonymous(e, r.port);
        Map<String, Object> rr = rerun(e.side);
        assertEquals("stopped", rr.get("termination"));
        assertEquals(220L, rr.get("stopTick"));
        assertTrue(((List<Map<String, Object>>) e.side.get("controlHistory")).stream()
                .anyMatch(h -> "leave".equals(h.get("op")) && "离线".equals(h.get("detail"))));
        assertNotNull(find(e.inputs, m -> "auto".equals(m.get("control")) && (Long) m.get("tick") == 130L), "掉线时的交还是一条真实输入");
        assertAllChecksOk(r.s.verify());
        assertEquals(0, offline(e.dir.resolve(e.base + ".outcome.json").toString()).code);
    }

    /** 正常终局：有接管和技能输入的局跑到结局，CLI simulate --inputs 的输出与插件导出逐字节一致。 */
    @Test
    @SuppressWarnings("unchecked")
    void naturalEndWithInputsMatchesCliByteForByte() throws Exception {
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 30, null);
        Vec3 sp = r.s.simulation().actor("starcaller").pos();
        r.port.poses.put(U, poseAt(r.s, sp.x(), sp.z(), 0));
        r.s.join(U);
        r.s.take(U, "starcaller", false);
        tickTo(r, 120, "starcaller");
        until(r, "starcaller", () -> r.s.cast(U, "star_bolt", null));
        tickTo(r, 200, "starcaller");
        r.s.untake(U, "test");
        r.s.leave(U, "test");
        Fakes.runToEnd(r.s);
        assertEquals("finished", r.s.result());
        assertFalse(r.s.pureAuto());

        Exported e = export(r.s, "natural-");
        assertAnonymous(e, r.port);
        Map<String, Object> rr = rerun(e.side);
        assertEquals("natural", rr.get("end"));
        assertEquals(r.s.outcome().reason(), rr.get("termination"));
        assertEquals(r.s.cliCommand(), e.side.get("reproduce"));
        assertTrue(r.s.cliCommand().contains("--inputs " + e.base + ".inputs.json"));
        assertAllChecksOk(r.s.verify());

        Path cliOut = e.dir.resolve("cli.replay.json");
        Map<String, Object> cli = (Map<String, Object>) Json.parse(CliParityTest.cli("simulate", e.dir.resolve(e.base + ".encounter.json").toString(),
                "--seed", "7", "--inputs", e.dir.resolve(e.base + ".inputs.json").toString(), "--out", cliOut.toString()));
        assertEquals(e.docs.get(e.base + ".replay.json"), Files.readString(cliOut), "有输入的完整局：CLI --inputs 与插件导出逐字节一致");
        assertEquals(r.s.digest(), ((Map<String, Object>) cli.get("outcome")).get("digest"));
        assertEquals(0, offline(e.dir.resolve(e.base + ".outcome.json").toString()).code);
    }

    /** 场景自带 inputs（bramble-gate 的导演脚本）与录下的玩家输入合并后，重演仍一致。 */
    @Test
    void scenarioWithOwnInputsReplays() throws Exception {
        Rig r = rig("bramble-gate", 0, 0);
        tickTo(r, 15, null);
        String actor = null;
        for (String a : r.s.takeable()) if (!"scripted".equals(r.s.simulation().actor(a).control())) { actor = a; break; }
        assertNotNull(actor, String.valueOf(r.s.takeable()));
        Vec3 p = r.s.simulation().actor(actor).pos();
        r.port.poses.put(U, poseAt(r.s, p.x(), p.z(), 0));
        r.s.join(U);
        assertTrue(r.s.take(U, actor, false).startsWith("§a"));
        tickTo(r, 140, actor);
        r.s.untake(U, "test");
        tickTo(r, 300, null);
        r.s.stop(true);
        Exported e = export(r.s, "bramble-");
        assertTrue(e.inputs.stream().noneMatch(o -> !String.valueOf(((Map<?, ?>) o).get("note")).startsWith("player#")
                && "director".equals(((Map<?, ?>) o).get("kind"))), "场景自带的导演输入不重复录入");
        assertAllChecksOk(r.s.verify());
        assertEquals(0, offline(e.dir.resolve(e.base + ".outcome.json").toString()).code);
    }

    /** 纯自动：inputs.json 为空数组，标记 auto；截断时用离线入口复现。 */
    @Test
    @SuppressWarnings("unchecked")
    void pureAutoIsMarkedAndTruncatedAutoReplaysOffline() throws Exception {
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 333, null);
        r.s.stop(true);
        Exported e = export(r.s, "auto-");
        assertEquals("[]", e.docs.get(e.base + ".inputs.json").trim());
        assertEquals("auto", rerun(e.side).get("mode"));
        assertEquals(Boolean.TRUE, e.side.get("pureAuto"));
        assertAllChecksOk(r.s.verify());
        assertEquals(0, offline(e.dir.resolve(e.base + ".outcome.json").toString()).code);
    }

    /** 无法用场景格式表达的外部输入（核心当时已拒绝）：录制不完整，标为不可重现，离线入口不给结论。 */
    @Test
    void inexpressibleInputMakesTheRunIrreproducible() throws Exception {
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 10, null);
        r.s.simulation().submit(Input.actor(10, "starcaller", new Decision.Cast("no_such_ability", null, null, "x")));
        tickTo(r, 30, null);
        r.s.stop(true);
        Exported e = export(r.s, "irr-");
        assertEquals("irreproducible", r.s.rerunMode());
        assertTrue(String.valueOf(e.side.get("reproduce")).startsWith("not reproducible"));
        assertEquals(4, offline(e.dir.resolve(e.base + ".outcome.json").toString()).code);
    }

    /** 接管正在蓄力的角色：只告知，不中止施法、不动冷却；AI 发起的蓄力到点自动释放后提示一次。 */
    @Test
    void takeDuringAiChargeInformsWithoutResetting() throws Exception {
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 30, null);
        ActorView v = r.s.simulation().actor("starcaller");
        assertEquals("charge", v.castStage());
        assertEquals("nova_lance", v.castAbility());
        int gcd = v.gcdReadyTick(), cd = v.cooldownReadyTick("nova_lance"), end = v.castStageEndTick();
        Vec3 sp = v.pos();
        r.port.poses.put(U, poseAt(r.s, sp.x(), sp.z(), 0));
        r.s.join(U);
        String msg = r.s.take(U, "starcaller", false);
        assertTrue(msg.contains("正在蓄力") && msg.contains("现在即可 /scb release") && msg.contains("tick " + end + " 自动释放"), msg);
        tickTo(r, 32, "starcaller");
        v = r.s.simulation().actor("starcaller");
        assertEquals("charge", v.castStage(), "接管没有中止 AI 的蓄力");
        assertEquals(gcd, v.gcdReadyTick());
        assertEquals(cd, v.cooldownReadyTick("nova_lance"));
        assertTrue(r.events.stream().noneMatch(e -> e.type().equals("interrupt") && "starcaller".equals(e.actor())));
        tickTo(r, end + 2, "starcaller");
        assertEquals(1, r.port.msgs(U).stream().filter(m -> m.contains("AI 发起的 nova_lance 已在 tick " + end + " 释放")).count(), r.port.msgs(U).toString());
    }

    /** /scb untake：命令回显一次，会话不再另发；自动交还恰好通知一次；/scb leave 一条消息说清两件事。 */
    @Test
    void untakeMessageIsSentExactlyOnce() throws Exception {
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 40, null);
        Vec3 sp = r.s.simulation().actor("starcaller").pos();
        r.port.poses.put(U, poseAt(r.s, sp.x(), sp.z(), 0));
        r.s.join(U);
        r.s.take(U, "starcaller", false);
        tickTo(r, 45, "starcaller");
        String back = r.s.untake(U, "主动交还");
        assertEquals("§7starcaller 已交还 AI（主动交还）", back);
        assertEquals(0, r.port.msgs(U).stream().filter(m -> m.contains("已交还")).count(), "命令路径只由命令回显一次");

        r.s.take(U, "starcaller", false);
        tickTo(r, 47, "starcaller");
        r.port.poses.put(U, poseAt(r.s, 60, 0, 0));
        r.s.tick();
        assertEquals(1, r.port.msgs(U).stream().filter(m -> m.contains("已交还")).count(), "自动交还通知一次");

        r.port.poses.put(U, poseAt(r.s, sp.x(), sp.z(), 0));
        r.s.take(U, "starcaller", false);
        String left = r.s.leave(U, "主动退出");
        assertTrue(left.contains("已退出") && left.contains("starcaller 已交还 AI"), left);
        assertEquals(1, r.port.msgs(U).stream().filter(m -> m.contains("已交还")).count());
    }

    /** 离线入口只靠插件 classes（核心已内嵌）就能运行：子进程的类路径上没有 Bukkit/Paper。 */
    @Test
    void offlineEntryRunsWithoutBukkitInASeparateJvm() throws Exception {
        Path classes = Path.of(Rerun.class.getProtectionDomain().getCodeSource().getLocation().toURI());
        assertFalse(Files.exists(classes.resolve("org/bukkit")));
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 18, null);
        Vec3 sp = r.s.simulation().actor("warden").pos();
        r.port.poses.put(U, poseAt(r.s, sp.x(), sp.z(), 0));
        r.s.join(U);
        r.s.take(U, "warden", false);
        tickTo(r, 80, "warden");
        r.s.stop(true);
        Exported e = export(r.s, "jvm-");
        Path java = Path.of(System.getProperty("java.home"), "bin", "java");
        Process p = new ProcessBuilder(java.toString(), "-cp", classes.toString(), Rerun.class.getName(), e.base + ".outcome.json")
                .directory(e.dir.toFile()).redirectErrorStream(true).start();
        String out = new String(p.getInputStream().readAllBytes(), StandardCharsets.UTF_8);
        assertEquals(0, p.waitFor(), out);
        assertTrue(out.contains("\"match\": true") && out.contains("re-simulated"), out);
        assertFalse(out.contains("org/bukkit") || out.contains("NoClassDefFoundError"), out);
    }
}
