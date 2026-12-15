package studio.fx.player.bukkit;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Set;
import java.util.stream.Collectors;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/** 加载器：版本匹配、资源包哈希匹配、服务器能力检查、重复 id、坏文件隔离。不依赖服务器运行时。 */
class EffectRegistryTest {
    static final Path FIXTURES = Path.of(System.getProperty("studiofx.delivery", "..")).resolve("fixtures/playback");

    static final EffectRegistry.ServerCheck ALL_OK = new EffectRegistry.ServerCheck() {
        public String particle(String key, Class<?> expected) { return null; }
        public String sound(String key) { return null; }
    };

    static EffectRegistry.Settings settings(String sha1, boolean enforce) {
        return new EffectRegistry.Settings("1.21.11", false, sha1, enforce);
    }

    static Set<String> codes(EffectRegistry r, String file) {
        return r.problems().stream().filter(p -> p.file().equals(file)).flatMap(p -> p.issues().stream())
            .map(i -> i.code() + " " + i.pointer()).collect(Collectors.toSet());
    }

    @Test
    void loadsValidAndIsolatesBadFiles(@TempDir Path dir) throws Exception {
        Files.copy(FIXTURES.resolve("valid/minimal.fxp.json"), dir.resolve("a.fxp.json"));
        Files.copy(FIXTURES.resolve("invalid/op_order.fxp.json"), dir.resolve("b.fxp.json"));
        Files.writeString(dir.resolve("c.fxp.json"), "{broken");
        Files.writeString(dir.resolve("ignored.json"), "{}");
        EffectRegistry r = EffectRegistry.load(dir, settings("", true), ALL_OK, p -> Void.class);
        assertEquals(Set.of("fixture"), r.effects().keySet());
        assertEquals(Set.of("op_order /timeline/2/ops/2/op"), codes(r, "b.fxp.json"));
        assertEquals(Set.of("invalid_json "), codes(r, "c.fxp.json"));
        assertTrue(r.warnings().stream().anyMatch(w -> w.contains("resource-pack.sha1")), "未配置哈希时给出警告");
    }

    @Test
    void duplicateIdIsRejected(@TempDir Path dir) throws Exception {
        Files.copy(FIXTURES.resolve("valid/minimal.fxp.json"), dir.resolve("a.fxp.json"));
        Files.copy(FIXTURES.resolve("valid/minimal.fxp.json"), dir.resolve("b.fxp.json"));
        EffectRegistry r = EffectRegistry.load(dir, settings("", true), ALL_OK, p -> Void.class);
        assertEquals(1, r.effects().size());
        assertEquals(Set.of("duplicate_id /effect/id"), codes(r, "b.fxp.json"));
    }

    @Test
    void resourcePackHashMustMatchWhenEnforced(@TempDir Path dir) throws Exception {
        Files.copy(FIXTURES.resolve("valid/minimal.fxp.json"), dir.resolve("a.fxp.json"));
        String other = "1".repeat(40);
        EffectRegistry strict = EffectRegistry.load(dir, settings(other, true), ALL_OK, p -> Void.class);
        assertTrue(strict.effects().isEmpty());
        assertEquals(Set.of("version_mismatch /resourcePack/sha1"), codes(strict, "a.fxp.json"));
        EffectRegistry lenient = EffectRegistry.load(dir, settings(other, false), ALL_OK, p -> Void.class);
        assertEquals(1, lenient.effects().size());
        assertTrue(lenient.warnings().stream().anyMatch(w -> w.contains("version_mismatch")));
        EffectRegistry match = EffectRegistry.load(dir, settings("0".repeat(40), true), ALL_OK, p -> Void.class);
        assertEquals(1, match.effects().size());
    }

    @Test
    void serverVersionMismatchIsRejected(@TempDir Path dir) throws Exception {
        Files.copy(FIXTURES.resolve("valid/minimal.fxp.json"), dir.resolve("a.fxp.json"));
        EffectRegistry r = EffectRegistry.load(dir, new EffectRegistry.Settings("1.21.10", false, "", true), ALL_OK, p -> Void.class);
        assertTrue(r.effects().isEmpty());
        assertEquals(Set.of("version_mismatch /target/minecraft"), codes(r, "a.fxp.json"));
    }

    @Test
    void serverCapabilityFailuresBlockLoading(@TempDir Path dir) throws Exception {
        Files.copy(FIXTURES.resolve("valid/minimal.fxp.json"), dir.resolve("a.fxp.json"));
        EffectRegistry.ServerCheck strict = new EffectRegistry.ServerCheck() {
            public String particle(String key, Class<?> expected) {
                return key.equals("minecraft:dust") ? "数据类型不符" : null;
            }

            public String sound(String key) {
                return "服务器不认识 " + key;
            }
        };
        EffectRegistry r = EffectRegistry.load(dir, settings("", true), strict, p -> Void.class);
        assertTrue(r.effects().isEmpty());
        List<String> codes = r.problems().get(0).issues().stream().map(i -> i.code()).sorted().toList();
        assertEquals(List.of("unknown_reference", "unsupported_particle"), codes);
    }
}
