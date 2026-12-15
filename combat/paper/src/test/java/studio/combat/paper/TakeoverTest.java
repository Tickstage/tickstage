package studio.combat.paper;

import org.junit.jupiter.api.Assumptions;
import org.junit.jupiter.api.Test;
import studio.combat.json.Json;
import studio.combat.model.Vec3;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.CoreCaps;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.PlayerPort;
import studio.combat.replay.Runs;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.UUID;

import static org.junit.jupiter.api.Assertions.*;

/** 玩家自愿加入、接管、施放、交还；核心缺 submitPose 时拒绝位置接管而 AI 照常。 */
class TakeoverTest {
    static final UUID U = UUID.fromString("00000000-0000-0000-0000-00000000abcd");

    /** 场景中心 (0,64,0) 对齐到世界 (1000.5, 70, -200.5)。 */
    static PlayerPort.Pose at(double sx, double sz, float yaw) {
        return new PlayerPort.Pose("arena_world", 1000.5 + sx, 70, -200.5 + sz, yaw, 71.62, 0, -0.5, 0.866, false);
    }

    record Rig(CombatSession s, Fakes.FakeStage stage, Fakes.FakePort port, List<CombatEvent> events) {}

    static Rig rig(CoreCaps caps) throws Exception {
        Fakes.FakeStage stage = new Fakes.FakeStage();
        Fakes.FakePort port = new Fakes.FakePort();
        CombatSession s = Fakes.open("tk", Fakes.builtin("prism-choir"), null, stage, FxSink.absent("none"), FxMap.empty("none"), caps,
                Fakes.cfg(0, 0), port, new ArrayList<>());
        List<CombatEvent> events = new ArrayList<>();
        s.simulation().addListener(new CombatListener() { @Override public void onEvent(CombatEvent e) { events.add(e); } });
        return new Rig(s, stage, port, events);
    }

    static void ticks(CombatSession s, int n) { for (int k = 0; k < n; k++) s.tick(); }

    @Test
    void probeFindsPlannedSignaturesOnlyWhenPresent() {
        CoreCaps none = CoreCaps.probe(Object.class);
        assertFalse(none.pose());
        assertFalse(none.close());
        assertThrows(UnsupportedOperationException.class, () -> none.submitPose(new Object(), 0, "a", Vec3.ZERO, 0));
        none.close(new Object());

        CoreCaps caps = CoreCaps.probe(StubSim.class);
        assertTrue(caps.pose());
        assertTrue(caps.close());
        StubSim stub = new StubSim();
        caps.submitPose(stub, 12, "starcaller", new Vec3(1, 64, 2), 90);
        caps.close(stub);
        assertEquals(1, stub.poses.size());
        assertEquals(12, stub.poses.get(0)[0]);
        assertEquals("starcaller", stub.poses.get(0)[1]);
        assertEquals(1, stub.closes);

        // 当前打包的核心：探测结果必须与类上是否真有这些方法一致
        CoreCaps real = Fakes.realCaps();
        boolean hasPose = false, hasClose = false;
        for (var m : studio.combat.sim.Simulation.class.getMethods()) {
            if (m.getName().equals("submitPose") && m.getParameterCount() == 4) hasPose = true;
            if (m.getName().equals("close") && m.getParameterCount() == 0) hasClose = true;
        }
        assertEquals(hasPose, real.pose());
        assertEquals(hasClose, real.close());
    }

    @Test
    void poseTakeoverRefusedWithoutCoreSupportAndAiKeepsFighting() throws Exception {
        CoreCaps caps = Fakes.realCaps();
        Assumptions.assumeFalse(caps.pose(), "当前核心已有 submitPose，本用例只针对缺失时");
        Rig r = rig(caps);
        r.port.poses.put(U, at(2, -6, 0));
        ticks(r.s, 20);
        assertTrue(r.s.join(U).startsWith("§a"));
        String msg = r.s.take(U, "starcaller", false);
        assertTrue(msg.contains("submitPose") && msg.contains("拒绝"), msg);
        assertNull(r.s.controlledBy(U));
        assertTrue(r.s.pureAuto(), "拒绝的接管不产生任何输入");
        Fakes.runToEnd(r.s);
        assertEquals(Runs.light(r.s.encounter(), 7).digest(), r.s.simulation().digest(), "AI 对战不受影响");
    }

    @Test
    void poseTakeoverDrivesCoreEachTickAndReturnsToAi() throws Exception {
        Fakes.RecordingCaps caps = new Fakes.RecordingCaps();
        Rig r = rig(caps);
        r.port.poses.put(U, at(3, -5, 45));
        ticks(r.s, 10);
        assertTrue(caps.calls.isEmpty(), "未接管前不提交位姿");
        assertTrue(r.s.cast(U, "star_bolt", null).contains("join"), "未加入者不能施放");
        r.s.join(U);
        assertTrue(r.s.take(U, "colossus.none", false).contains("没有角色"));
        String ok = r.s.take(U, "starcaller", false);
        assertTrue(ok.startsWith("§a已接管"), ok);
        int takeTick = r.s.simulation().tick();
        ticks(r.s, 1);
        assertEquals("scripted", r.s.simulation().actor("starcaller").control());
        assertTrue(r.events.stream().anyMatch(e -> e.type().equals("control") && e.tick() == takeTick && "starcaller".equals(e.actor())));

        assertTrue(caps.calls.isEmpty(), "控制切换在 take 后的那次 step 才生效，此前角色仍是 auto，不提交位姿");

        // 之后每 tick 在 step 之前提交一次：tick 参数 == 将要处理的 tick，坐标为世界→场景
        ticks(r.s, 1);
        assertEquals(1, caps.calls.size());
        Fakes.RecordingCaps.Call c = caps.calls.get(0);
        assertEquals(takeTick + 1, c.tick());
        assertEquals(c.tick(), c.simTick());
        assertEquals("starcaller", c.actor());
        assertEquals(3.0, c.pos().x(), 1e-9);
        assertEquals(64.0, c.pos().y(), 1e-9);
        assertEquals(-5.0, c.pos().z(), 1e-9);
        assertEquals(45.0, c.yaw(), 1e-9);
        ticks(r.s, 4);
        assertEquals(5, caps.calls.size());

        var frame = r.stage.actors.get("starcaller");
        assertTrue(frame.bodyHidden(), "位置接管时隐藏身体，只留名牌");
        assertTrue(frame.label().contains(r.port.name(U)));
        assertNotNull(r.port.lastBar.get(U), "接管者有 actionbar 反馈");

        // 施放：只经核心合法性入口
        String cast = null;
        for (int k = 0; k < 200 && (cast == null || !cast.startsWith("§a")); k++) {
            cast = r.s.cast(U, "star_bolt", null);
            if (!cast.startsWith("§a")) ticks(r.s, 1);
        }
        assertTrue(cast.startsWith("§a已提交"), cast);
        ticks(r.s, 1);
        assertTrue(r.events.stream().anyMatch(e -> e.type().equals("cast") && "starcaller".equals(e.actor()) && "star_bolt".equals(e.ability())));
        String again = r.s.cast(U, "star_bolt", null);
        assertTrue(again.startsWith("§c不能"), "冷却/忙碌由核心判定：" + again);
        String foreign = r.s.cast(U, "facet_cleave", null);
        assertTrue(foreign.contains("[busy]") || foreign.contains("[not_available]"), "不能施放不属于自己的技能：" + foreign);
        assertTrue(r.s.release(U).contains("not_charging"));
        assertFalse(r.s.skills(U).isEmpty());

        // 交还 AI
        r.s.untake(U, "test");
        ticks(r.s, 1);
        assertEquals("auto", r.s.simulation().actor("starcaller").control());
        assertFalse(r.stage.actors.get("starcaller").bodyHidden());
        int n = caps.calls.size();
        ticks(r.s, 3);
        assertEquals(n, caps.calls.size(), "交还后不再提交位姿");

        // 再接管后离开场地：自动交还
        r.s.take(U, "starcaller", false);
        ticks(r.s, 1);
        r.port.poses.put(U, at(40, 0, 0));
        ticks(r.s, 1);
        assertNull(r.s.controlledBy(U));
        assertTrue(r.port.msgs(U).stream().anyMatch(m -> m.contains("离开场地")));
        ticks(r.s, 1);
        assertEquals("auto", r.s.simulation().actor("starcaller").control());

        // 离线：自动退出
        r.port.poses.put(U, at(0, -4, 0));
        r.s.take(U, "mender", false);
        ticks(r.s, 2);
        r.port.poses.remove(U);
        ticks(r.s, 2);
        assertFalse(r.s.hasParticipant(U));
        assertEquals("auto", r.s.simulation().actor("mender").control());

        assertFalse(r.s.pureAuto());
        r.s.stop(true);
        assertEquals(1, caps.closes, "强停后调用一次 Simulation.close()");
        @SuppressWarnings("unchecked")
        Map<String, Object> side = (Map<String, Object>) Json.parse(r.s.exportDocuments().get("tk.prism-choir.s7.outcome.json"));
        assertEquals(Boolean.FALSE, side.get("pureAuto"));
        assertTrue(((List<?>) side.get("controlHistory")).size() >= 4);
        // 替身能力的位姿不进核心，录下的是真实到达核心的控制与技能输入；截断局只能用离线入口复现
        assertEquals(r.s.offlineCommand(), side.get("reproduce"));
        assertEquals("external", ((Map<?, ?>) side.get("rerun")).get("mode"));
        assertEquals(Boolean.TRUE, r.s.verify().get("match"));
    }

    /** 打包的核心已有 submitPose / close 时，用真实核心走完位置接管：角色位置与朝向确实跟随玩家。 */
    @Test
    void realCorePoseTakeoverMovesTheActorAndCloses() throws Exception {
        CoreCaps caps = Fakes.realCaps();
        Assumptions.assumeTrue(caps.pose() && caps.close(), "当前核心还没有 submitPose/close");
        Rig r = rig(caps);
        ticks(r.s, 10);
        Vec3 sp = r.s.simulation().actor("starcaller").pos();
        r.port.poses.put(U, at(sp.x(), sp.z(), 30));
        r.s.join(U);
        assertTrue(r.s.take(U, "starcaller", false).startsWith("§a已接管"));
        ticks(r.s, 2);
        assertEquals("scripted", r.s.simulation().actor("starcaller").control());
        int followed = 0;
        for (int k = 1; k <= 20; k++) {
            double x = sp.x() + (sp.x() > 0 ? -0.2 : 0.2) * k;
            r.port.poses.put(U, at(x, sp.z(), 30 + k));
            ticks(r.s, 1);
            var v = r.s.simulation().actor("starcaller");
            if (Math.abs(v.pos().x() - x) < 1e-6 && Math.abs(v.pos().z() - sp.z()) < 1e-6 && Math.abs(v.yaw() - (30 + k)) < 1e-6) followed++;
        }
        assertTrue(followed >= 15, "角色位置/朝向跟随玩家的 tick 数：" + followed);
        assertTrue(r.events.stream().noneMatch(e -> e.type().equals("reject") && "pose".equals(e.data().get("source"))
                && "not_controllable".equals(e.data().get("code"))), "控制切换生效前不提交位姿");

        // 站到场地外（仍在 leaveDistance 内）：暂停提交而不是每 tick 被核心拒绝
        long rejectsBefore = r.events.stream().filter(e -> e.type().equals("reject") && "pose".equals(e.data().get("source"))).count();
        r.port.poses.put(U, at(17, 0, 0));
        ticks(r.s, 5);
        assertEquals(rejectsBefore, r.events.stream().filter(e -> e.type().equals("reject") && "pose".equals(e.data().get("source"))).count());
        assertEquals("starcaller", r.s.controlledBy(U));
        assertFalse(r.stage.actors.get("starcaller").bodyHidden(), "暂停跟随时显示角色真实位置");
        assertEquals(1, r.port.msgs(U).stream().filter(m -> m.contains("场地外")).count());
        assertTrue(r.port.lastBar.get(U).contains("位置暂停"));

        assertFalse(r.s.pureAuto());
        r.s.stop(true);
        assertEquals(Boolean.TRUE, studio.combat.sim.Simulation.class.getMethod("closed").invoke(r.s.simulation()), "强停后核心已 close");
        assertNotNull(studio.combat.sim.Simulation.class.getMethod("closeReport").invoke(r.s.simulation()));
        assertFalse(r.s.exportDocuments().isEmpty(), "close 之后仍可从快照导出");
    }

    @Test
    void naturalEndCallsCloseOnce() throws Exception {
        Fakes.RecordingCaps caps = new Fakes.RecordingCaps();
        Rig r = rig(caps);
        Fakes.runToEnd(r.s);
        assertEquals(1, caps.closes);
        assertEquals(CombatSession.State.CLOSED, r.s.state());
        assertTrue(r.s.pureAuto());
        assertEquals(Runs.light(r.s.encounter(), 7).digest(), r.s.simulation().digest(), "纯自动局用替身能力也与 CLI 一致");
    }

    @Test
    void skillsOnlyTakeoverIsExplicitAndUsesMixed() throws Exception {
        Rig r = rig(Fakes.realCaps());
        r.port.poses.put(U, at(0, -6, 0));
        ticks(r.s, 30);
        r.s.join(U);
        String ok = r.s.take(U, "starcaller", true);
        assertTrue(ok.contains("仅技能"), ok);
        ticks(r.s, 1);
        assertEquals("mixed", r.s.simulation().actor("starcaller").control());
        assertFalse(r.stage.actors.get("starcaller").bodyHidden(), "仅技能接管时身体仍由模拟驱动并显示");
        assertTrue(String.valueOf(r.s.status().get("actors")).contains("skills-only"));
        String cast = null;
        for (int k = 0; k < 200 && (cast == null || !cast.startsWith("§a")); k++) {
            cast = r.s.cast(U, "star_bolt", null);
            if (!cast.startsWith("§a")) ticks(r.s, 1);
        }
        assertTrue(cast.startsWith("§a"), cast);
        int at = r.s.simulation().tick();
        ticks(r.s, 1);
        assertTrue(r.events.stream().anyMatch(e -> e.tick() == at && "starcaller".equals(e.actor()) && "input".equals(e.data().get("source"))),
                "玩家输入经核心处理（decision 或 reject，source=input）");
        r.s.leave(U, "test");
        ticks(r.s, 1);
        assertEquals("auto", r.s.simulation().actor("starcaller").control());
    }
}
