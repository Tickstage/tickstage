package studio.fx.player.runtime;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
import java.util.logging.Logger;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import studio.fx.player.format.Playback;
import studio.fx.player.format.PlaybackParser;

class InstanceTest {
    static final Path MINIMAL = Path.of(System.getProperty("studiofx.delivery", ".."))
        .resolve("fixtures/playback/valid/minimal.fxp.json");

    FakeBackend backend;
    InstanceManager manager;
    List<EffectInstance> ended;
    Consumer<EffectInstance> extraOnEnd = i -> {};

    static final class MutableAnchor implements Anchor {
        AnchorPose pose;
        final String key;

        MutableAnchor(String key, AnchorPose pose) {
            this.key = key;
            this.pose = pose;
        }

        public AnchorPose pose() { return pose; }
        public boolean moves() { return true; }
        public String key() { return key; }
    }

    static JsonObject minimalJson() throws Exception {
        return JsonParser.parseString(Files.readString(MINIMAL)).getAsJsonObject();
    }

    static Playback parse(JsonObject o) throws Exception {
        return PlaybackParser.parseOrThrow(o.toString());
    }

    static Playback minimal() throws Exception {
        return parse(minimalJson());
    }

    @BeforeEach
    void setUp() {
        backend = new FakeBackend();
        ended = new ArrayList<>();
        Logger quiet = Logger.getLogger("studiofx-test");
        quiet.setUseParentHandlers(false); // 注入故障的堆栈不刷屏；结束原因由断言检查
        manager = new InstanceManager(backend, quiet, 16, 4, () -> backend.clock, i -> {
            ended.add(i);
            extraOnEnd.accept(i);
        });
    }

    AnchorPose at(double x, double y, double z) {
        return new AnchorPose("world", x, y, z, 0f);
    }

    void step() {
        backend.clock++;
        manager.tickAll();
    }

    void runUntilIdle(int max) {
        for (int i = 0; i < max && manager.size() > 0; i++) {
            step();
        }
    }

    @Test
    void ticksExecuteInCanonicalOrderAndCompleteWithCleanup() throws Exception {
        EffectInstance inst = manager.play(minimal(), Anchor.fixed(at(10, 64, 10)), PlayOptions.DEFAULT);
        runUntilIdle(100);
        assertEquals(List.of(
            "0 spawn core testfx:fixture/a",
            "0 sound minecraft:block.amethyst_block.chime",
            "1 transform core 9",
            "10 model core testfx:fixture/b",
            // 挂在实体上的粒子：位置 = 锚点 + 服务器侧插值后的实体平移(0,2,0) + 偏移(0,0.5,0)
            "10 particle minecraft:dust 10.000 66.500 10.000",
            "10 particle minecraft:end_rod 10.000 64.000 10.000",
            "20 remove core"), backend.log);
        assertEquals(EndReason.COMPLETED, inst.endReason());
        assertEquals(List.of(inst), ended);
        assertEquals(0, backend.live());
        assertEquals(21, inst.age(), "共执行 0..20 共 21 个 tick");
    }

    @Test
    void playInsideSameServerTickIsNotAdvancedTwice() throws Exception {
        EffectInstance inst = manager.play(minimal(), Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT);
        manager.tickAll(); // 同一服务器 tick 内的调度
        assertEquals(1, inst.playbackTick());
        assertFalse(backend.log.stream().anyMatch(l -> l.contains("transform")));
        step();
        assertEquals(2, inst.playbackTick());
    }

    @Test
    void repeatedPlaysAreIsolated() throws Exception {
        Playback pb = minimal();
        EffectInstance a = manager.play(pb, Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT);
        step();
        step();
        EffectInstance b = manager.play(pb, Anchor.fixed(at(100, 0, 0)), PlayOptions.DEFAULT);
        assertNotEquals(a.id(), b.id());
        assertEquals(2, backend.live());
        for (int i = 0; i < 3; i++) {
            step();
        }
        assertTrue(a.end(EndReason.STOPPED, null));
        assertEquals(1, backend.live(), "只移除 a 的实体");
        assertTrue(b.running());
        runUntilIdle(100);
        assertEquals(EndReason.COMPLETED, b.endReason());
        assertEquals(EndReason.STOPPED, a.endReason());
        assertEquals(2, backend.log.stream().filter(l -> l.contains("remove core")).count(), "每个实体只移除一次");
        assertEquals(1, backend.log.stream().filter(l -> l.contains("model core")).count(), "a 停止后不再执行指令");
    }

    @Test
    void stopIsIdempotentAndEndsOnce() throws Exception {
        EffectInstance inst = manager.play(minimal(), Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT);
        step();
        assertTrue(manager.stop(inst.id(), EndReason.STOPPED));
        assertFalse(manager.stop(inst.id(), EndReason.STOPPED));
        assertFalse(inst.end(EndReason.ERROR, "again"));
        inst.tick();
        assertEquals(EndReason.STOPPED, inst.endReason());
        assertEquals(1, ended.size());
        assertEquals(0, backend.live());
        assertEquals(0, manager.size());
    }

    @Test
    void untilStoppedHoldsLastStateThenTimesOut() throws Exception {
        JsonObject o = minimalJson();
        o.getAsJsonArray("timeline").remove(3); // 去掉 despawn：实体保留到实例结束
        EffectInstance inst = manager.play(parse(o), Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT.withUntilStopped(true).withTimeoutTicks(30));
        for (int i = 0; i < 25; i++) {
            step();
        }
        assertEquals(EffectInstance.Phase.HOLDING, inst.phase());
        assertEquals(1, backend.live());
        runUntilIdle(100);
        assertEquals(EndReason.TIMEOUT, inst.endReason());
        assertEquals(0, backend.live());
        assertEquals(31, backend.clock, "age 超过 30 后的下一个 tick 结束");
    }

    @Test
    void shortTimeoutOverrideEndsEarly() throws Exception {
        EffectInstance inst = manager.play(minimal(), Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT.withTimeoutTicks(5));
        runUntilIdle(100);
        assertEquals(EndReason.TIMEOUT, inst.endReason());
        assertEquals(6, backend.clock);
        assertEquals(0, backend.live());
    }

    @Test
    void casterGoneAndWorldChangeEndAndClean() throws Exception {
        MutableAnchor a = new MutableAnchor("p1", at(0, 0, 0));
        EffectInstance i1 = manager.play(minimal(), a, PlayOptions.DEFAULT);
        MutableAnchor b = new MutableAnchor("p2", at(0, 0, 0));
        EffectInstance i2 = manager.play(minimal(), b, PlayOptions.DEFAULT);
        step();
        a.pose = null;
        b.pose = new AnchorPose("world_nether", 0, 0, 0, 0f);
        step();
        assertEquals(EndReason.CASTER_GONE, i1.endReason());
        assertEquals(EndReason.WORLD_CHANGED, i2.endReason());
        assertEquals(0, backend.live());
    }

    @Test
    void externallyRemovedEntityEndsInstance() throws Exception {
        EffectInstance inst = manager.play(minimal(), Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT);
        step();
        backend.handles.get(0).alive = false;
        step();
        assertEquals(EndReason.ENTITY_LOST, inst.endReason());
        assertEquals(0, manager.size());
    }

    @Test
    void backendErrorEndsOnlyTheFailingInstance() throws Exception {
        Playback pb = minimal();
        EffectInstance a = manager.play(pb, Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT);
        for (int i = 0; i < 5; i++) {
            step();
        }
        EffectInstance b = manager.play(pb, Anchor.fixed(at(50, 0, 0)), PlayOptions.DEFAULT);
        backend.failOn.add("particle minecraft:dust");
        for (int i = 0; i < 5; i++) {
            step();
        }
        assertEquals(EndReason.ERROR, a.endReason());
        assertTrue(a.endDetail().contains("注入故障"));
        backend.failOn.clear();
        runUntilIdle(100);
        assertEquals(EndReason.COMPLETED, b.endReason());
        assertEquals(0, backend.live());
    }

    @Test
    void removeFailureStillCleansRemainingEntities() throws Exception {
        JsonObject o = minimalJson();
        JsonObject aux = o.getAsJsonArray("entities").get(0).getAsJsonObject().deepCopy();
        aux.addProperty("id", "aux");
        o.getAsJsonArray("entities").add(aux);
        JsonObject spawn = o.getAsJsonArray("timeline").get(0).getAsJsonObject().getAsJsonArray("ops").get(0).getAsJsonObject().deepCopy();
        spawn.addProperty("entity", "aux");
        o.getAsJsonArray("timeline").get(0).getAsJsonObject().getAsJsonArray("ops").add(spawn);
        // 保持指令顺序：spawn 在 sound 之前
        JsonArray ops0 = o.getAsJsonArray("timeline").get(0).getAsJsonObject().getAsJsonArray("ops");
        ops0.set(1, spawn);
        ops0.set(2, JsonParser.parseString("{\"op\":\"sound\",\"sound\":\"minecraft:block.amethyst_block.chime\",\"category\":\"player\",\"volume\":1,\"pitch\":1,\"offset\":[0,0,0]}"));
        EffectInstance inst = manager.play(parse(o), Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT);
        assertEquals(2, backend.live());
        backend.failOn.add("remove core");
        assertTrue(inst.end(EndReason.STOPPED, null));
        assertFalse(backend.handles.get(1).alive, "core 移除失败不影响 aux 被移除");
        assertEquals(1, ended.size());
    }

    @Test
    void followsMovingCasterAndRotatesOffsetsByYaw() throws Exception {
        JsonObject o = minimalJson();
        o.getAsJsonObject("anchor").addProperty("followYaw", true);
        JsonObject endRod = o.getAsJsonArray("timeline").get(2).getAsJsonObject().getAsJsonArray("ops").get(2).getAsJsonObject();
        endRod.add("offset", JsonParser.parseString("[0,0,1]"));
        MutableAnchor a = new MutableAnchor("p1", new AnchorPose("world", 0, 64, 0, 0f));
        manager.play(parse(o), a, PlayOptions.DEFAULT);
        step();
        a.pose = new AnchorPose("world", 5, 64, 0, 90f); // 面朝西（-X）
        for (int i = 0; i < 9; i++) {
            step();
        }
        assertTrue(backend.log.contains("2 move core 5.0 64.0 0.0 90"), backend.log.toString());
        assertEquals(1, backend.log.stream().filter(l -> l.split(" ")[1].equals("move")).count(), "锚点不动时不重复移动");
        assertTrue(backend.log.contains("10 particle minecraft:end_rod 4.000 64.000 0.000"), "前方 1 格 = -X：" + backend.log);
    }

    @Test
    void fixedAnchorNeverMoves() throws Exception {
        manager.play(minimal(), Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT);
        runUntilIdle(100);
        assertFalse(backend.log.stream().anyMatch(l -> l.split(" ")[1].equals("move")));
    }

    @Test
    void limitsAreEnforced() throws Exception {
        manager.setLimits(3, 2);
        Playback pb = minimal();
        manager.play(pb, new MutableAnchor("p1", at(0, 0, 0)), PlayOptions.DEFAULT);
        manager.play(pb, new MutableAnchor("p1", at(0, 0, 0)), PlayOptions.DEFAULT);
        assertThrows(InstanceManager.LimitException.class, () -> manager.play(pb, new MutableAnchor("p1", at(0, 0, 0)), PlayOptions.DEFAULT));
        manager.play(pb, new MutableAnchor("p2", at(0, 0, 0)), PlayOptions.DEFAULT);
        assertThrows(InstanceManager.LimitException.class, () -> manager.play(pb, Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT));
        assertThrows(IllegalArgumentException.class, () -> manager.play(pb, new MutableAnchor("p3", null), PlayOptions.DEFAULT));
        assertEquals(3, manager.size());
    }

    @Test
    void reentrantPlayFromEndCallbackIsSafe() throws Exception {
        Playback pb = minimal();
        List<EffectInstance> chained = new ArrayList<>();
        extraOnEnd = i -> {
            if (chained.isEmpty()) {
                try {
                    chained.add(manager.play(pb, Anchor.fixed(at(1, 1, 1)), PlayOptions.DEFAULT));
                } catch (InstanceManager.LimitException e) {
                    throw new AssertionError(e);
                }
            }
        };
        manager.play(pb, Anchor.fixed(at(0, 0, 0)), PlayOptions.DEFAULT);
        for (int i = 0; i < 20; i++) {
            step();
        }
        assertEquals(1, chained.size());
        assertTrue(chained.get(0).running());
        runUntilIdle(100);
        assertEquals(0, backend.live());
    }

    @Test
    void stopAllOnDisableAndDeathOption() throws Exception {
        Playback pb = minimal();
        manager.play(pb, new MutableAnchor("p1", at(0, 0, 0)), PlayOptions.DEFAULT.withStopOnCasterDeath(false));
        manager.play(pb, new MutableAnchor("p1", at(0, 0, 0)), PlayOptions.DEFAULT);
        assertEquals(1, manager.stopOnDeath("p1"));
        assertEquals(1, manager.size());
        assertEquals(1, manager.stopAll(EndReason.PLUGIN_DISABLE));
        assertEquals(0, manager.size());
        assertEquals(0, backend.live());
        assertEquals(EndReason.PLUGIN_DISABLE, ended.get(1).endReason());
    }
}
