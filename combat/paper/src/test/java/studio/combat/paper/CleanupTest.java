package studio.combat.paper;

import org.junit.jupiter.api.Test;
import studio.combat.json.Json;
import studio.combat.paper.engine.ActorFrame;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.ScenarioSource;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.*;

/** 结束/超时/停止/强停/禁用时的回收，以及多局互不影响、实体预算和最终帧保留。 */
class CleanupTest {
    static final String MAP = """
            { "format": "studio.combat.fxmap", "version": 1, "defaults": { "cooldownTicks": 0 },
              "map": { "fx.slam_arc": { "effect": "rune_crystal", "at": "actor" },
                       "fx.star_gather": { "effect": "rune_crystal", "at": "actor" } } }""";

    record Rig(CombatSession s, Fakes.FakeStage stage, Fakes.FakeSink sink, int[] closed) {}

    static Rig rig(String id, ScenarioSource src, int linger, int stopLinger) {
        Fakes.FakeStage stage = new Fakes.FakeStage();
        Fakes.FakeSink sink = new Fakes.FakeSink(Set.of("rune_crystal"));
        CombatSession s = Fakes.open(id, src, null, stage, sink, Fakes.mapOf(MAP), Fakes.realCaps(), Fakes.cfg(linger, stopLinger),
                new Fakes.FakePort(), new ArrayList<>());
        int[] closed = {0};
        s.onClosed(() -> closed[0]++);
        return new Rig(s, stage, sink, closed);
    }

    static void assertReclaimed(Rig r) {
        assertEquals(CombatSession.State.CLOSED, r.s.state());
        assertTrue(r.stage.disposed);
        assertEquals(1, r.stage.disposeCalls, "dispose 只执行一次");
        assertEquals(0, r.stage.liveEntities());
        assertEquals(0, r.s.residualEntities());
        assertEquals(0, r.sink.running(), "本局全部特效句柄已停止");
        assertEquals(0, r.s.fx().active());
        assertEquals(1, r.closed[0], "onClosed 只回调一次（Bukkit 层据此取消定时任务）");
    }

    @Test
    void timeoutFinishesHoldsFinalFrameThenReclaimsEverything() throws Exception {
        Rig r = rig("t1", Fakes.withOverrides(Fakes.builtin("prism-choir"), "maxTicks=40"), 5, 0);
        Fakes.runToEnd(r.s);
        assertEquals(CombatSession.State.FINISHED, r.s.state());
        assertEquals("timeout", r.s.simulation().outcome().reason());
        assertEquals(40, r.s.simulation().tick());
        assertTrue(r.sink.plays.size() > 0, "映射到的 fx 交给了交付特效");

        // 保留最终帧：实体还在，帧停在最后一个 tick
        assertEquals(r.s.simulation().actors().size(), r.stage.actors.size());
        assertTrue(r.stage.actors.size() >= 5);
        for (ActorFrame f : r.stage.actors.values()) assertEquals(39, f.tick());
        for (int k = 0; k < 4; k++) r.s.tick();
        assertEquals(CombatSession.State.FINISHED, r.s.state());
        assertFalse(r.stage.disposed);
        r.s.tick();
        assertReclaimed(r);

        // 回收后再调用 tick() 不再推进
        for (int k = 0; k < 10; k++) r.s.tick();
        assertEquals(40, r.s.simulation().tick());
        assertEquals(1, r.closed[0]);

        // 最终帧真实保留在回放里
        @SuppressWarnings("unchecked")
        Map<String, Object> replay = (Map<String, Object>) Json.parse(r.s.exportDocuments().get("t1.prism-choir.s7.replay.json"));
        List<?> frames = (List<?>) replay.get("frames");
        assertEquals(40, frames.size());
        assertEquals(39L, ((Map<?, ?>) frames.get(39)).get("tick"));
        assertNotNull(replay.get("summary"));
    }

    @Test
    void naturalEndWithZeroLingerReclaimsImmediately() throws Exception {
        Rig r = rig("n1", Fakes.builtin("bramble-gate"), 0, 0);
        Fakes.runToEnd(r.s);
        assertReclaimed(r);
        assertEquals("finished", r.s.result());
    }

    @Test
    void normalStopLingersForceStopIsImmediate() throws Exception {
        Rig a = rig("s1", Fakes.builtin("prism-choir"), 100, 3);
        for (int k = 0; k < 60; k++) a.s.tick();
        String msg = a.s.stop(false);
        assertTrue(msg.contains("保留"), msg);
        assertEquals(CombatSession.State.STOPPED, a.s.state());
        assertEquals("stopped", a.s.result());
        for (int k = 0; k < 3; k++) a.s.tick();
        assertReclaimed(a);
        assertEquals(60, a.s.simulation().tick(), "停止后不再 step");

        Rig b = rig("s2", Fakes.builtin("prism-choir"), 100, 100);
        for (int k = 0; k < 60; k++) b.s.tick();
        b.s.stop(true);
        assertReclaimed(b);
        assertEquals("forced", b.s.result());

        // 截断的回放是真实的 60 帧，没有伪造 summary
        @SuppressWarnings("unchecked")
        Map<String, Object> replay = (Map<String, Object>) Json.parse(b.s.exportDocuments().get("s2.prism-choir.s7.replay.json"));
        assertEquals(60, ((List<?>) replay.get("frames")).size());
        assertNull(replay.get("summary"));
        @SuppressWarnings("unchecked")
        Map<String, Object> side = (Map<String, Object>) Json.parse(b.s.exportDocuments().get("s2.prism-choir.s7.outcome.json"));
        assertNull(side.get("outcome"));
        assertEquals(b.s.simulation().digest(), side.get("digest"));
        assertEquals(60L, side.get("ticksProcessed"));
    }

    @Test
    void cleanupWhileRunningAsOnDisableOrReload() throws Exception {
        Rig r = rig("d1", Fakes.builtin("prism-choir"), 100, 100);
        for (int k = 0; k < 300; k++) r.s.tick();
        r.s.cleanup("plugin_disable");
        assertReclaimed(r);
        assertEquals("aborted:plugin_disable", r.s.result());
        r.s.cleanup("again");
        assertEquals(1, r.stage.disposeCalls);
        assertThrows(IllegalStateException.class, () -> rig("x", Fakes.builtin("prism-choir"), 0, 0).s.exportDocuments(), "运行中不可导出");
    }

    @Test
    void sessionsAreIndependent() throws Exception {
        Rig a = rig("a", Fakes.builtin("prism-choir"), 100, 100);
        Rig b = rig("b", Fakes.builtin("bramble-gate"), 100, 100);
        for (int k = 0; k < 120; k++) { a.s.tick(); b.s.tick(); }
        int bStops = b.sink.handles.stream().mapToInt(h -> h.stops).sum();
        a.s.stop(true);
        assertReclaimed(a);
        assertEquals(bStops, b.sink.handles.stream().mapToInt(h -> h.stops).sum(), "a 的回收不触碰 b 的特效句柄");
        assertEquals(CombatSession.State.RUNNING, b.s.state());
        assertFalse(b.stage.disposed);
        assertTrue(b.stage.liveEntities() > 0);
        for (int k = 0; k < 50; k++) b.s.tick();
        assertEquals(170, b.s.simulation().tick());
        b.s.stop(true);
        assertReclaimed(b);
    }

    @Test
    void entityAndParticleBudget() throws Exception {
        Rig r = rig("budget", Fakes.builtin("prism-choir"), 0, 0);
        Fakes.runToEnd(r.s);
        long everShown = r.s.simulation().allActors().size();
        assertEquals(everShown, r.stage.spawns, "每个角色只创建一次实体组");
        assertEquals(everShown * 4, r.stage.created);
        assertTrue(r.s.stats().maxCreatedPerTick() <= 4 * 5, "单 tick 最多为开局 5 名角色建实体：" + r.s.stats().maxCreatedPerTick());
        assertTrue(r.s.stats().maxParticlesPerTick() < 3000, "单 tick 粒子有上限：" + r.s.stats().maxParticlesPerTick());
        assertTrue(r.stage.removes > 0, "召唤物移除时回收其实体");
    }
}
