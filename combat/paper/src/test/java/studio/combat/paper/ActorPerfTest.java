package studio.combat.paper;

import org.junit.jupiter.api.Test;
import studio.combat.json.JsonWriter;
import studio.combat.paper.engine.ActorFrame;
import studio.combat.paper.engine.ActorLook;
import studio.combat.paper.engine.ActorModels;
import studio.combat.paper.engine.ActorPack;
import studio.combat.paper.engine.ActorPerf;
import studio.combat.paper.engine.ActorRig;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.RigActor;
import studio.combat.paper.engine.Stage;

import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.*;
import static org.junit.jupiter.api.Assumptions.assumeTrue;

/** 角色表现层分项计时（{@link ActorPerf}）与去重（位置/名牌未变不再下发）。不依赖 Bukkit。 */
class ActorPerfTest {

    static ActorFrame at(double x, int tick, String label) {
        return new ActorFrame(x, 64, 2, 30f, "idle", -1, true, 1, label, -1, false, tick);
    }

    @Test
    void rigActorSkipsUnchangedMoves() throws Exception {
        RigActor a = new RigActor(ActorRig.parse(ActorPackTest.tinyRig(), "tiny"), 2);
        ActorPackTest.RecParts out = new ActorPackTest.RecParts();
        a.initial(at(1, 0, "x"));
        for (int t = 0; t < 10; t++) a.update(at(1, t, "x"), out);
        assertEquals(0, out.moves, "生成位置即实体位置，静止时不再下发 move");
        assertEquals(10, a.movesSkipped());
        a.update(at(1.5, 10, "x"), out);
        a.update(at(1.5, 11, "x"), out);
        assertEquals(1, out.moves, "位置变化下发一次");
        a.invalidate();
        a.update(at(1.5, 12, "x"), out);
        assertEquals(2, out.moves, "实体重建后保守地重新下发");
    }

    /** 计数替身：记录名牌与 move 调用次数。 */
    static final class CountingParts extends ActorPackTest.RecParts implements ActorModels.Spawned {
        int plates;
        boolean valid = true;

        @Override public boolean valid() { return valid; }
        @Override public void remove() {}
        @Override public int live() { return 3; }
        @Override public void plate(double x, double y, double z, float yaw, String label) { plates++; }
    }

    @Test
    void actorModelsRecordsPhasesAndSkipsUnchangedPlates() throws Exception {
        ActorPack pack = ActorPack.load(ActorPackTest.tinyPack(64));
        List<CountingParts> made = new ArrayList<>();
        ActorPerf perf = new ActorPerf();
        ActorModels m = new ActorModels(pack, (rig, init, f, interp) -> {
            CountingParts p = new CountingParts();
            made.add(p);
            return p;
        }, w -> {}, "perf", perf);
        perf.beginTick(0, 0);
        m.beginTick();
        assertTrue(m.spawn("a", ActorPackTest.look("studio:tiny", ""), at(1, 0, "x")));
        assertFalse(m.spawn("u", ActorPackTest.look("studio:none", ""), at(1, 0, "x")));
        for (int t = 1; t <= 6; t++) {
            perf.beginTick(m.createdThisTick(), 0);
            m.beginTick();
            m.update("a", at(1, t, t < 4 ? "x" : "y"));
        }
        CountingParts p = made.get(0);
        assertEquals(2, p.plates, "首次 + 文本变化各一次，其余未变跳过");
        assertEquals(5, m.platesSkipped());
        assertEquals(0, p.moves);
        assertEquals(7, m.movesSkipped(), "首次 apply 与 6 次静止 update 都没有 move");

        made.get(0).valid = false;
        perf.beginTick(0, 0);
        m.update("a", at(1, 7, "y"));
        assertEquals(2, made.size());
        assertEquals(1, made.get(1).plates, "重建后名牌重新下发");

        Map<String, Object> r = perf.report(0, 0, Map.of("extra", 1));
        Map<?, ?> phases = (Map<?, ?>) r.get("phases");
        assertEquals(2, count(phases, "bind"), "映射与未映射查找都计入 bind");
        assertEquals(1, count(phases, "decide"));
        assertEquals(1, count(phases, "entityInit"));
        assertEquals(1, count(phases, "firstApply"));
        assertEquals(7, count(phases, "apply"));
        assertEquals(1, count(phases, "respawn"));
        assertFalse(phases.containsKey("modelSpawn"), "顶层项由 Stage 记录");
        assertEquals(8, r.get("renders"));
        List<?> spawns = (List<?>) r.get("spawns");
        assertEquals(1, spawns.size());
        assertEquals("rig", ((Map<?, ?>) spawns.get(0)).get("look"));
        assertEquals(1, ((Map<?, ?>) spawns.get(0)).get("render"));
        assertEquals(1, r.get("extra"));
        assertTrue(((Number) r.get("jvmSession")).intValue() >= 1);
    }

    static int count(Map<?, ?> phases, String key) {
        Map<?, ?> m = (Map<?, ?>) phases.get(key);
        return m == null ? 0 : ((Number) m.get("n")).intValue();
    }

    @Test
    void slowestTicksKeepLargestSpansWithBreakdown() {
        ActorPerf perf = new ActorPerf();
        long[] work = {1, 8, 2, 7, 3, 6, 4, 5};
        for (int i = 0; i < work.length; i++) {
            perf.beginTick(i, i * 10);
            // 合成起点：本段耗时 = work ms（跨度取 max(墙钟跨度, 顶层之和)，排名不受机器负载影响）
            perf.add(i == 1 ? ActorPerf.Phase.MODEL_SPAWN : ActorPerf.Phase.PARTICLES, System.nanoTime() - work[i] * 1_000_000L);
        }
        Map<String, Object> r = perf.report(99, 990, null);
        List<?> slow = (List<?>) r.get("slowest");
        assertEquals(5, slow.size());
        List<Object> renders = new ArrayList<>();
        for (Object o : slow) renders.add(((Map<?, ?>) o).get("render"));
        // 按跨度从大到小：work 8,7,6,5,4 → render 2,4,6,8,7
        assertEquals(List.of(2, 4, 6, 8, 7), renders);
        Map<?, ?> top = (Map<?, ?>) slow.get(0);
        assertEquals(2, top.get("created"), "下一次 beginTick 带回的上一 tick 新建数");
        assertTrue(((Map<?, ?>) top.get("phases")).containsKey("modelSpawn"));
        assertEquals(2, r.get("stageMaxAtRender"));
        assertEquals(990, ((Map<?, ?>) slow.get(3)).get("particles"), "最后一 tick 由 report 收尾");
        Map<?, ?> early = (Map<?, ?>) r.get("early");
        assertEquals(8, early.get("renders"));
        double stage = ((Number) early.get("stageMs")).doubleValue(), span = ((Number) early.get("spanMs")).doubleValue();
        assertTrue(stage >= 36 * 0.3 && span >= stage, "stage " + stage + " span " + span);
    }

    // ------------------------------------------------------------------ 整局（离线：部件实体为替身，只测纯 Java 部分）

    static final class PerfStage implements Stage {
        final ActorPerf perf = new ActorPerf();
        final ActorModels models;
        int blocks;

        PerfStage(ActorPack pack) {
            models = new ActorModels(pack, new ActorPackTest.FakeFactory(), w -> {}, "perf", perf);
        }

        @Override public void beginTick() {
            perf.beginTick(models.createdThisTick(), 0);
            models.beginTick();
        }

        @Override public void spawnActor(String id, ActorLook look, ActorFrame f) {
            long t0 = System.nanoTime();
            if (models.spawn(id, look, f)) perf.add(ActorPerf.Phase.MODEL_SPAWN, t0);
            else {
                blocks++;
                perf.spawned(id, perf.add(ActorPerf.Phase.BLOCK_SPAWN, t0) - t0, 4, false);
            }
        }

        @Override public void updateActor(String id, ActorFrame f) {
            long t0 = System.nanoTime();
            if (models.update(id, f)) perf.add(ActorPerf.Phase.MODEL_UPDATE, t0);
        }

        @Override public void removeActor(String id) { models.remove(id); }
        @Override public void particles(Fx kind, List<double[]> points, int rgb, float size, boolean force) {}
        @Override public void sound(String key, double[] at, float volume, float pitch) {}
        @Override public void dispose() { models.dispose(); }
        @Override public int liveEntities() { return models.live(); }
        @Override public long entitiesCreated() { return models.created(); }
        @Override public int entitiesCreatedThisTick() { return models.createdThisTick(); }
        @Override public int particlesThisTick() { return 0; }
    }

    @Test
    void fullEncounterReportsFirstSpawnAndKeepsOutcome() throws Exception {
        assumeTrue(Files.isRegularFile(ActorPackTest.packDir().resolve("actors.json")), "先运行 studio-actor-pack build");
        ActorPack pack = ActorPack.load(ActorPackTest.packDir());
        PerfStage stage = new PerfStage(pack);
        CombatSession s = CombatSession.open("perf", Fakes.builtin("prism-choir"), null, "arena_world", 1000.5, 70, -200.5, stage,
                new Fakes.FakeSink(Set.of()), Fakes.mapOf(CleanupTest.MAP), Fakes.realCaps(), Fakes.cfg(0, 0), new Fakes.FakePort(), m -> {});
        Fakes.runToEnd(s);
        Map<String, Object> r = stage.perf.report(0, 0, Map.of("partMovesSkipped", stage.models.movesSkipped(),
                "platesSkipped", stage.models.platesSkipped(), "transformsSent", stage.models.transformsSent()));
        System.out.println("[actor-perf offline] " + JsonWriter.write(r));
        assertEquals(s.ticksProcessed(), r.get("renders"));
        List<?> spawns = (List<?>) r.get("spawns");
        long firstRender = spawns.stream().filter(o -> ((Map<?, ?>) o).get("render").equals(1) && "rig".equals(((Map<?, ?>) o).get("look"))).count();
        assertEquals(5, firstRender, "五个骨架角色都在首次 render 生成：" + spawns);
        Map<?, ?> first = (Map<?, ?>) ((Map<?, ?>) r.get("phases")).get("entityInit");
        assertEquals(5, ((Number) first.get("n")).intValue());
        assertTrue(stage.models.movesSkipped() > 0 && stage.models.platesSkipped() > 0 && stage.models.transformsSent() > 0, "回收后计数仍含已移除角色");

        // 计时与去重不影响战斗：与方块替身同摘要
        Fakes.FakeStage plain = new Fakes.FakeStage();
        CombatSession b = CombatSession.open("pp", Fakes.builtin("prism-choir"), null, "arena_world", 1000.5, 70, -200.5, plain,
                new Fakes.FakeSink(Set.of()), Fakes.mapOf(CleanupTest.MAP), Fakes.realCaps(), Fakes.cfg(0, 0), new Fakes.FakePort(), m -> {});
        Fakes.runToEnd(b);
        assertEquals(b.digest(), s.digest());
    }
}
