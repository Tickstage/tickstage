package studio.combat.paper;

import org.junit.jupiter.api.Test;
import studio.combat.paper.engine.ActorPerf;
import studio.combat.paper.engine.BlockLookPath;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

/** 方块外观生成路径（{@link BlockLookPath}）：快照缓存、回退、强制旧路径与分项计时归属。不依赖 Bukkit。 */
class BlockLookPathTest {

    /** 记录调用顺序的替身；快照与实体都用字符串表示。 */
    static final class Rec implements BlockLookPath.Backend<String, String, String, String> {
        final List<String> calls = new ArrayList<>();
        RuntimeException snapshotFails, entityFails;

        @Override public String blockKey(String material) {
            calls.add("key " + material);
            return material.equals("NOT_A_BLOCK") ? "minecraft:stone" : "minecraft:" + material.toLowerCase();
        }

        @Override public String snapshot(String snbt) {
            calls.add("snapshot " + snbt);
            if (snapshotFails != null) throw snapshotFails;
            return "S" + snbt;
        }

        @Override public String fromSnapshot(String snapshot, String at) {
            calls.add("fromSnapshot " + at);
            if (entityFails != null) throw entityFails;
            return "snap@" + at;
        }

        @Override public String blockData(String key) {
            calls.add("blockData " + key);
            return "D" + key;
        }

        @Override public String fromBlockData(String data, String at) {
            calls.add("fromBlockData " + data + " " + at);
            return "data@" + at;
        }

        long count(String prefix) { return calls.stream().filter(c -> c.startsWith(prefix)).count(); }
    }

    @Test
    void snbtCarriesOnlyTheBlockKey() {
        assertEquals("{id:\"minecraft:block_display\",block_state:{Name:\"minecraft:end_rod\"}}", BlockLookPath.snbt("minecraft:end_rod"));
        assertThrows(IllegalArgumentException.class, () -> BlockLookPath.snbt("minecraft:end_rod\"}},Tags:[\"x"));
        assertThrows(IllegalArgumentException.class, () -> BlockLookPath.snbt("END_ROD"));
    }

    @Test
    void modeParsing() {
        assertEquals(BlockLookPath.Mode.SNAPSHOT, BlockLookPath.Mode.parse(null));
        assertEquals(BlockLookPath.Mode.SNAPSHOT, BlockLookPath.Mode.parse("snapshot"));
        assertEquals(BlockLookPath.Mode.BLOCK_DATA, BlockLookPath.Mode.parse(" BlockData "));
    }

    @Test
    void snapshotPathParsesOncePerBlockAndNeverCreatesBlockData() {
        Rec b = new Rec();
        ActorPerf perf = new ActorPerf();
        List<String> warns = new ArrayList<>();
        BlockLookPath<String, String, String, String> p = new BlockLookPath<>(BlockLookPath.Mode.SNAPSHOT, b, perf, warns::add, "t");
        perf.beginTick(0, 0);
        assertEquals("snap@a", p.spawn("SEA_LANTERN", "a"));
        assertEquals("snap@b", p.spawn("END_ROD", "b"));
        assertEquals("snap@c", p.spawn("SEA_LANTERN", "c"));
        assertEquals(2, b.count("snapshot "), "同一方块只解析一次：" + b.calls);
        assertEquals(2, b.count("key "), "材质名解析按名缓存");
        assertEquals(0, b.count("blockData"), "快照路径不创建 Bukkit BlockData");
        assertTrue(warns.isEmpty());

        Map<String, Object> r = perf.report(0, 0, Map.of("blockLook", p.report()));
        Map<?, ?> phases = (Map<?, ?>) r.get("phases");
        assertEquals(3, ActorPerfTest.count(phases, "blockResolve"));
        assertEquals(3, ActorPerfTest.count(phases, "blockState"));
        assertEquals(3, ActorPerfTest.count(phases, "blockEntity"));
        assertEquals(0.0, ((Number) r.get("stageMsTotal")).doubleValue(), "子项不计入顶层之和");
        assertEquals(Map.of("mode", "snapshot", "viaSnapshot", 3, "viaBlockData", 0, "snapshots", 2), r.get("blockLook"));
    }

    @Test
    void failingSnapshotFallsBackOnceForTheSession() {
        Rec b = new Rec();
        b.entityFails = new IllegalArgumentException("Error creating new entity.");
        List<String> warns = new ArrayList<>();
        BlockLookPath<String, String, String, String> p = new BlockLookPath<>(BlockLookPath.Mode.SNAPSHOT, b, new ActorPerf(), warns::add, "t");
        assertEquals("data@a", p.spawn("SEA_LANTERN", "a"), "本次即回退，不丢外观");
        assertEquals("data@b", p.spawn("END_ROD", "b"));
        assertEquals(1, b.count("fromSnapshot"), "失败后本局不再尝试快照：" + b.calls);
        assertEquals(1, warns.size());
        assertTrue(warns.get(0).contains("Error creating new entity."), warns.get(0));
        assertEquals(List.of("fromBlockData Dminecraft:sea_lantern a", "fromBlockData Dminecraft:end_rod b"),
                b.calls.stream().filter(c -> c.startsWith("fromBlockData")).toList());
        Map<String, Object> r = p.report();
        assertEquals(0, r.get("viaSnapshot"));
        assertEquals(2, r.get("viaBlockData"));
        assertEquals("IllegalArgumentException: Error creating new entity.", r.get("fallback"));
    }

    @Test
    void forcedBlockDataModeKeepsTheOldPath() {
        Rec b = new Rec();
        ActorPerf perf = new ActorPerf();
        BlockLookPath<String, String, String, String> p = new BlockLookPath<>(BlockLookPath.Mode.BLOCK_DATA, b, perf, w -> fail(w), "t");
        perf.beginTick(0, 0);
        assertEquals("data@a", p.spawn("NOT_A_BLOCK", "a"));
        assertEquals(List.of("key NOT_A_BLOCK", "blockData minecraft:stone", "fromBlockData Dminecraft:stone a"), b.calls);
        Map<?, ?> phases = (Map<?, ?>) perf.report(0, 0, null).get("phases");
        assertEquals(1, ActorPerfTest.count(phases, "blockState"), "createBlockData 单独计时");
        assertEquals(1, ActorPerfTest.count(phases, "blockEntity"));
        assertEquals("blockData", p.report().get("mode"));
    }
}
