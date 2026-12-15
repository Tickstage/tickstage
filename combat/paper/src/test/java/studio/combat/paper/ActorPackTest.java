package studio.combat.paper;

import org.junit.jupiter.api.Test;
import studio.combat.json.Json;
import studio.combat.paper.engine.ActorFrame;
import studio.combat.paper.engine.ActorLook;
import studio.combat.paper.engine.ActorModels;
import studio.combat.paper.engine.ActorPack;
import studio.combat.paper.engine.ActorRig;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.RigActor;
import studio.combat.paper.engine.Stage;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.*;
import static org.junit.jupiter.api.Assumptions.assumeTrue;

/**
 * 角色包（actor-pack）表现层：骨架解析、动作→片段→帧的查表与 studio-actor-pack 离线参考逐值一致、
 * 只发变化、接管隐藏、回退、预算与整局回收；以及不改变战斗结果。不依赖 Bukkit。
 */
class ActorPackTest {

    /** studio-actor-pack 的 QA 产物目录（`out/actor-pack-qa`）；没构建时相关用例跳过。 */
    static Path qa() { return Fakes.examples().getParent().getParent().resolve("out/actor-pack-qa"); }

    static Path packDir() { return qa().resolve("server/plugins/StudioCombat/actor-pack"); }

    static ActorFrame frame(String action, int tick, double progress, boolean alive, boolean hidden, int glow) {
        return new ActorFrame(1, 64, 2, 30f, action, progress, alive, 1, "x", glow, hidden, tick);
    }

    // ------------------------------------------------------------------ 合成骨架（不依赖构建产物）

    static String tinyRig() {
        String c0 = "[1,0,0,0, 0,1,0,0, 0,0,1,0]";
        StringBuilder moving = new StringBuilder("[");
        for (int f = 0; f < 4; f++) moving.append(f == 0 ? "" : ",").append("1,0,0,").append(f).append(", 0,1,0,0, 0,0,1,0");
        moving.append("]");
        return """
                { "format": "studio.actor.rig", "version": 1, "id": "tiny", "height": 2.0, "radius": 0.5,
                  "parts": [ { "name": "body", "item": "studioactor:tiny/body" }, { "name": "orb", "item": "studioactor:tiny/orb", "emissive": true } ],
                  "rest": [ %s, %s ],
                  "clips": {
                    "idle@loop": { "mode": "loop", "frames": 4, "tracks": [ %s, %s ] },
                    "death@hold": { "mode": "hold", "frames": 4, "tracks": [ %s, %s ] },
                    "cast@progress": { "mode": "progress", "frames": 4, "tracks": [ %s, %s ] },
                    "hit@once": { "mode": "once", "frames": 4, "tracks": [ %s, %s ] } },
                  "actions": { "idle": "idle@loop", "dead": "death@hold", "cast": "cast@progress", "release": "hit@once" } }
                """.formatted(c0, c0, c0, moving, c0, moving, c0, moving, c0, moving);
    }

    static class RecParts implements RigActor.Parts {
        final List<String> log = new ArrayList<>();
        int transforms, moves;
        Boolean hidden;
        int glow = -2;
        final Map<Integer, float[]> last = new HashMap<>();

        @Override public void transform(int part, float[] m12, int interp) { transforms++; last.put(part, m12.clone()); log.add("t" + part + "@" + interp); }
        @Override public void hidden(boolean h) { hidden = h; log.add("hide=" + h); }
        @Override public void glow(int rgb) { glow = rgb; log.add("glow=" + rgb); }
        @Override public void move(double x, double y, double z, float yaw) { moves++; }
    }

    @Test
    void framesSelectionChangeOnlyUpdatesHideAndGlow() throws Exception {
        ActorRig rig = ActorRig.parse(tinyRig(), "tiny");
        ActorRig.Clip loop = rig.clip("idle@loop");
        assertEquals(List.of(0, 1, 3, 0, 1), List.of(loop.frameAt(0, -1), loop.frameAt(5, -1), loop.frameAt(-1, -1), loop.frameAt(8, -1), loop.frameAt(9, -1)));
        assertEquals(3, rig.clip("death@hold").frameAt(99, -1));
        assertEquals(-1, rig.clip("hit@once").frameAt(4, -1), "once 播完回静止姿态");
        assertEquals(2, rig.clip("cast@progress").frameAt(0, 0.6));
        assertEquals(1, rig.clip("cast@progress").frameAt(1, -1), "没有进度时按时间 hold");
        assertSame(loop, rig.clipFor("stunned"), "未映射动作回落 idle");

        RigActor a = new RigActor(rig, 2);
        RecParts out = new RecParts();
        float[][] init = a.initial(frame("idle", 100, -1, true, false, -1));
        assertEquals(0f, init[1][3]);
        for (int t = 100; t < 120; t++) a.update(frame("idle", t, -1, true, false, -1), out);
        // 每 2 tick 最多发一次；常量部件 body 从不重发；orb 每次都在变（帧 0→2→0…不重复的才发）
        assertTrue(out.log.stream().noneMatch(s -> s.startsWith("t0")), out.log.toString());
        long orb = out.log.stream().filter(s -> s.startsWith("t1")).count();
        assertTrue(orb >= 5 && orb <= 10, "orb 发送次数 " + orb);
        assertTrue(out.log.stream().filter(s -> s.startsWith("t")).allMatch(s -> s.endsWith("@2")), "插值时长 = step");
        assertEquals(-1, out.glow);

        // 受击发光、接管隐藏：隐藏期间不发矩阵；取消隐藏时全量重发
        a.update(frame("idle", 120, -1, true, false, 0xFF4444), out);
        assertEquals(0xFF4444, out.glow);
        int before = out.transforms;
        for (int t = 121; t < 130; t++) a.update(frame("idle", t, -1, true, true, -1), out);
        assertEquals(Boolean.TRUE, out.hidden);
        assertEquals(before, out.transforms);
        a.update(frame("idle", 130, -1, true, false, -1), out);
        assertEquals(Boolean.FALSE, out.hidden);
        assertEquals(before + 2, out.transforms, "取消隐藏后两个部件都重发");

        // 动作切换立即发送；死亡 hold 到末帧后不再发送
        a.update(frame("idle", 131, -1, false, false, -1), out);
        assertEquals("dead", a.action());
        for (int t = 132; t < 160; t++) a.update(frame("idle", t, -1, false, false, -1), out);
        assertEquals(3f, out.last.get(1)[3], "停在死亡片段末帧");
        int settled = out.transforms;
        for (int t = 160; t < 200; t++) a.update(frame("idle", t, -1, false, false, -1), out);
        assertEquals(settled, out.transforms, "静止后不再发送");

        // 重建：invalidate 后全量重发且不插值，仍处于隐藏会重新隐藏
        a.invalidate();
        RecParts fresh = new RecParts();
        a.update(frame("idle", 200, -1, false, false, -1), fresh);
        assertEquals(2, fresh.transforms);
        assertTrue(fresh.log.contains("t0@0") && fresh.log.contains("t1@0"), fresh.log.toString());
    }

    /** 计数替身：记录部件发送并模拟实体失效。 */
    static final class FakeSpawned extends RecParts implements ActorModels.Spawned {
        final int size;
        boolean valid = true, removed;
        String plate;

        FakeSpawned(int size) { this.size = size; }

        @Override public boolean valid() { return valid; }
        @Override public void remove() { removed = true; }
        @Override public int live() { return removed ? 0 : valid ? size : size - 1; }
        @Override public void plate(double x, double y, double z, float yaw, String label) { plate = label + "@" + y; }
    }

    static final class FakeFactory implements ActorModels.Factory {
        final Map<String, List<FakeSpawned>> byRig = new HashMap<>();
        final List<FakeSpawned> all = new ArrayList<>();

        @Override
        public ActorModels.Spawned spawn(ActorRig rig, float[][] initial, ActorFrame f, int interp) {
            FakeSpawned s = new FakeSpawned(rig.parts().size() + 1);
            all.add(s);
            byRig.computeIfAbsent(rig.id(), k -> new ArrayList<>()).add(s);
            return s;
        }
    }

    static Path tinyPack(int budget) throws Exception {
        Path dir = Fakes.tmp("actorpack-models");
        Files.createDirectories(dir.resolve("rigs"));
        Files.writeString(dir.resolve("rigs/tiny.rig.json"), tinyRig());
        Files.writeString(dir.resolve("actors.json"), """
                { "format": "studio.actorpack.server", "version": 1, "resourcePack": { "sha1": "abc" },
                  "limits": { "maxEntitiesPerSession": %d, "updateEveryTicks": 2 },
                  "actors": [ { "id": "tiny", "rig": "rigs/tiny.rig.json", "models": ["studio:tiny"] } ] }
                """.formatted(budget));
        return dir;
    }

    static ActorLook look(String model, String role) {
        return new ActorLook("stone", "stone", "stone", 1, 2, 0xFFFFFF, false, false, model, role);
    }

    @Test
    void actorModelsBudgetRespawnOnceAndDispose() throws Exception {
        ActorPack pack = ActorPack.load(tinyPack(7));
        FakeFactory fac = new FakeFactory();
        List<String> warns = new ArrayList<>();
        ActorModels m = new ActorModels(pack, fac, warns::add, "s1");
        ActorFrame f = frame("idle", 0, -1, true, false, -1);

        m.beginTick();
        assertTrue(m.spawn("a", look("studio:tiny", ""), f));
        assertTrue(m.spawn("b", look("STUDIO:TINY", ""), f));
        assertEquals(6, m.budgetUsed());
        assertEquals(6, m.createdThisTick());
        assertFalse(m.spawn("c", look("studio:tiny", ""), f), "超预算回退方块外观");
        assertFalse(m.spawn("c", look("studio:tiny", ""), f));
        assertFalse(m.spawn("d", look("studio:other", "boss"), f), "未映射回退");
        assertFalse(m.spawn("e", look("studio:other", "boss"), f));
        assertEquals(2, warns.size(), "每种回退只告警一次：" + warns);
        assertTrue(warns.get(0).contains("超过本局预算") && warns.get(1).contains("没有映射"), warns.toString());
        assertFalse(m.update("c", f), "未接管的角色交回调用方");
        assertTrue(fac.all.get(0).plate.startsWith("x@"), "名牌随角色");

        // 失效：整组删除并补建一次（全量重发、不插值），再失效则 gone，计入 lost
        FakeSpawned first = fac.all.get(0);
        first.valid = false;
        assertTrue(m.update("a", frame("idle", 1, -1, true, false, -1)));
        assertTrue(first.removed);
        assertEquals(3, fac.all.size());
        FakeSpawned second = fac.all.get(2);
        assertTrue(second.log.contains("t0@0") && second.log.contains("t1@0"), second.log.toString());
        assertEquals(9, m.created());
        second.valid = false;
        assertTrue(m.update("a", frame("idle", 2, -1, true, false, -1)));
        assertEquals(3, fac.all.size(), "第二次失效不再补建");
        assertEquals(1, m.lost());
        assertTrue(m.update("a", frame("idle", 3, -1, true, false, -1)));
        assertEquals(3, fac.all.size());
        assertEquals(3, m.live(), "gone 的角色不计入存活");

        // 移除释放预算；dispose 清零且之后不再生成
        assertTrue(m.remove("b"));
        assertTrue(fac.all.get(1).removed);
        assertEquals(3, m.budgetUsed());
        assertTrue(m.spawn("c", look("studio:tiny", ""), f), "预算释放后可再接管");
        m.dispose();
        assertEquals(0, m.live());
        assertEquals(0, m.actors());
        assertEquals(0, m.budgetUsed());
        assertTrue(fac.all.stream().allMatch(s -> s.removed), "所有实体组都被删除");
        assertFalse(m.spawn("z", look("studio:tiny", ""), f));
        m.beginTick();
        assertEquals(0, m.createdThisTick());
    }

    @Test
    void packIndexResolvesAndFallsBackExplicitly() throws Exception {
        Path dir = Fakes.tmp("actorpack");
        assertNull(ActorPack.load(dir), "没有 actors.json：保持方块外观");
        Files.createDirectories(dir.resolve("rigs"));
        Files.writeString(dir.resolve("rigs/tiny.rig.json"), tinyRig());
        Files.writeString(dir.resolve("rigs/bad.rig.json"), "{ \"format\": \"studio.actor.rig\", \"version\": 1 }");
        Files.writeString(dir.resolve("actors.json"), """
                { "format": "studio.actorpack.server", "version": 1, "resourcePack": { "sha1": "abc" },
                  "limits": { "maxEntitiesPerSession": 9, "updateEveryTicks": 3 },
                  "actors": [
                    { "id": "tiny", "rig": "rigs/tiny.rig.json", "models": ["studio:Tiny"], "roles": ["guardian"] },
                    { "id": "bad", "rig": "rigs/bad.rig.json", "models": ["studio:bad"] },
                    { "id": "gone", "rig": "rigs/gone.rig.json", "models": ["studio:gone"] },
                    { "id": "escape", "rig": "../outside.json", "models": ["studio:x"] } ] }
                """);
        ActorPack p = ActorPack.load(dir);
        assertEquals(1, p.entries().size());
        assertEquals(3, p.problems().size(), p.problems().toString());
        assertTrue(p.problems().stream().anyMatch(s -> s.contains("缺少骨架文件")));
        assertTrue(p.problems().stream().anyMatch(s -> s.contains("骨架无效")));
        assertTrue(p.problems().stream().anyMatch(s -> s.contains("越出")));
        assertEquals(9, p.maxEntitiesPerSession());
        assertEquals(3, p.updateEveryTicks());
        assertEquals("tiny", p.resolve("STUDIO:tiny", "").id(), "model 忽略大小写");
        assertEquals("tiny", p.resolve("studio:other", "Guardian").id(), "按 role 匹配");
        assertNull(p.resolve("studio:bad", "boss"), "坏骨架不参与匹配");
        ActorPack.Loaded l1 = ActorPack.loadCached(dir), l2 = ActorPack.loadCached(dir);
        assertTrue(l1.fresh() || !l2.fresh());
        assertFalse(l2.fresh(), "未变化时复用缓存（只告警一次）");
        assertSame(l1.pack(), l2.pack());
    }

    // ------------------------------------------------------------------ 离线参考对照

    @Test
    @SuppressWarnings("unchecked")
    void bakedRigsMatchStudioModelReference() throws Exception {
        assumeTrue(Files.isRegularFile(packDir().resolve("actors.json")), "先运行 studio-actor-pack build（见 docs/actor-pack.md）");
        ActorPack pack = ActorPack.load(packDir());
        assertEquals(List.of(), pack.problems());
        assertEquals(5, pack.entries().size());
        int cases = 0;
        for (ActorPack.Entry e : pack.entries()) {
            Map<String, Object> ref = (Map<String, Object>) Json.parse(Files.readString(qa().resolve("reference/" + e.id() + ".reference.json")));
            float[][] rest = new float[e.rig().parts().size()][12];
            e.rig().sample(null, -1, rest);
            assertMatrices((List<Object>) ref.get("rest"), rest, e.id() + " rest");
            for (Object co : (List<Object>) ref.get("cases")) {
                Map<String, Object> c = (Map<String, Object>) co;
                String action = (String) c.get("action");
                boolean dead = action.equals("dead");
                String sent = action.equals("__unmapped__") ? "no_such_action" : dead ? "idle" : action;
                int local = ((Number) c.get("localTick")).intValue();
                double progress = ((Number) c.get("progress")).doubleValue();
                RigActor a = new RigActor(e.rig(), 2);
                a.pose(frame(sent, 500, -1, !dead, false, -1));
                float[][] got = a.pose(frame(sent, 500 + local, progress, !dead, false, -1));
                assertMatrices((List<Object>) c.get("matrices"), got, e.id() + " " + action + " t=" + local + " p=" + progress);
                cases++;
            }
        }
        assertTrue(cases > 200, "对照用例数 " + cases);
    }

    static void assertMatrices(List<Object> expected, float[][] got, String what) {
        assertEquals(expected.size(), got.length, what);
        for (int p = 0; p < got.length; p++) {
            List<?> row = (List<?>) expected.get(p);
            for (int k = 0; k < 12; k++) {
                double want = ((Number) row.get(k)).doubleValue();
                assertEquals(want, got[p][k], 1e-4, what + " part " + p + "[" + k + "]");
            }
        }
    }

    // ------------------------------------------------------------------ 整局

    /** 与 DisplayStage 相同：骨架角色交给 {@link ActorModels}，部件实体用计数替身；回退角色记 4 个方块实体。 */
    static final class ModelStage implements Stage {
        final FakeFactory factory = new FakeFactory();
        final ActorModels models;
        final Set<String> blocks = new HashSet<>();
        final Set<String> actionsSeen = new HashSet<>();
        final List<String> warns = new ArrayList<>();
        int maxLive, fallbacks;
        long created;
        boolean disposed;

        ModelStage(ActorPack pack) { models = new ActorModels(pack, factory, warns::add, "ap"); }

        @Override public void beginTick() { models.beginTick(); }

        @Override public void spawnActor(String id, ActorLook look, ActorFrame f) {
            if (!models.spawn(id, look, f)) {
                fallbacks++;
                blocks.add(id);
                created += 4;
            }
            maxLive = Math.max(maxLive, liveEntities());
        }

        @Override public void updateActor(String id, ActorFrame f) {
            if (models.update(id, f)) actionsSeen.add(models.action(id));
        }

        @Override public void removeActor(String id) {
            models.remove(id);
            blocks.remove(id);
        }

        @Override public void particles(Fx kind, List<double[]> points, int rgb, float size, boolean force) {}
        @Override public void sound(String key, double[] at, float volume, float pitch) {}
        @Override public void dispose() { disposed = true; models.dispose(); blocks.clear(); }
        @Override public int liveEntities() { return models.live() + blocks.size() * 4; }
        @Override public long entitiesCreated() { return created + models.created(); }
        @Override public int entitiesCreatedThisTick() { return models.createdThisTick(); }
        @Override public int particlesThisTick() { return 0; }
    }

    @Test
    void fullEncounterUsesModelsWithinBudgetReclaimsAndKeepsOutcome() throws Exception {
        assumeTrue(Files.isRegularFile(packDir().resolve("actors.json")), "先运行 studio-actor-pack build");
        ActorPack pack = ActorPack.load(packDir());
        ModelStage stage = new ModelStage(pack);
        CombatSession s = CombatSession.open("ap", Fakes.builtin("prism-choir"), null, "arena_world", 1000.5, 70, -200.5, stage,
                new Fakes.FakeSink(Set.of()), Fakes.mapOf(CleanupTest.MAP), Fakes.realCaps(), Fakes.cfg(0, 0), new Fakes.FakePort(), m -> {});
        Fakes.runToEnd(s);
        String digest = s.digest();
        int ticks = s.ticksProcessed();
        s.tick();
        assertEquals(CombatSession.State.CLOSED, s.state());
        assertTrue(stage.disposed);
        assertEquals(0, stage.liveEntities());
        assertEquals(0, s.residualEntities());

        // 示例包只给五个主角色做了骨架；召唤物（lumen_sprite、shard_wisp）按设计回退方块外观，每种 model 告警一次
        assertTrue(stage.fallbacks > 0 && stage.warns.size() == 2, stage.warns.toString());
        assertTrue(stage.warns.stream().allMatch(w -> w.contains("没有映射") && (w.contains("studio:lumen_sprite") || w.contains("studio:shard_wisp"))),
                stage.warns.toString());
        assertEquals(Set.of("prism_colossus", "hero_guardian", "hero_healer", "hero_starcaller", "hero_binder"), stage.factory.byRig.keySet());
        assertTrue(stage.factory.all.stream().allMatch(p -> p.removed), "整局结束后全部实体组被删除");
        assertTrue(stage.maxLive <= pack.maxEntitiesPerSession() + 4 * stage.fallbacks, "预算 " + stage.maxLive);
        assertTrue(stage.actionsSeen.containsAll(List.of("idle", "move", "cast")), stage.actionsSeen.toString());
        long sent = stage.factory.all.stream().mapToLong(p -> p.transforms).sum();
        long upper = (long) ticks * 44;
        assertTrue(sent > 0 && sent < upper / 2, "只发变化：" + sent + " / 上限 " + upper);

        // 表现层不影响战斗：同场景同种子用旧的方块替身跑出相同摘要
        Fakes.FakeStage plain = new Fakes.FakeStage();
        CombatSession b = CombatSession.open("bp", Fakes.builtin("prism-choir"), null, "arena_world", 1000.5, 70, -200.5, plain,
                new Fakes.FakeSink(Set.of()), Fakes.mapOf(CleanupTest.MAP), Fakes.realCaps(), Fakes.cfg(0, 0), new Fakes.FakePort(), m -> {});
        Fakes.runToEnd(b);
        assertEquals(b.digest(), digest);
        assertEquals(b.ticksProcessed(), ticks);
    }
}
