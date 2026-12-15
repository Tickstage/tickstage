package studio.fx.player.format;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Set;
import java.util.TreeSet;
import org.junit.jupiter.api.Test;

class PlaybackParserTest {
    static final Path DELIVERY = Path.of(System.getProperty("studiofx.delivery", "..")).toAbsolutePath().normalize();
    static final Path FIXTURES = DELIVERY.resolve("fixtures/playback");

    private static Set<String> codes(PlaybackParser.Result r) {
        Set<String> s = new TreeSet<>();
        r.errors().forEach(i -> s.add(i.code() + " " + i.pointer()));
        return s;
    }

    @Test
    void sharedInvalidFixturesReportExactlyTheSameIssuesAsThePacker() throws IOException {
        JsonObject expected = JsonParser.parseString(Files.readString(FIXTURES.resolve("invalid/expected.json"))).getAsJsonObject();
        int n = 0;
        try (DirectoryStream<Path> ds = Files.newDirectoryStream(FIXTURES.resolve("invalid"), "*.fxp.json")) {
            for (Path p : ds) {
                String name = p.getFileName().toString().replace(".fxp.json", "");
                Set<String> want = new TreeSet<>();
                for (JsonElement e : expected.getAsJsonArray(name)) {
                    want.add(e.getAsJsonObject().get("code").getAsString() + " " + e.getAsJsonObject().get("pointer").getAsString());
                }
                PlaybackParser.Result r = PlaybackParser.parse(Files.readString(p));
                assertEquals(want, codes(r), "夹具 " + name);
                assertFalse(r.ok());
                n++;
            }
        }
        assertTrue(n >= 25, "夹具数量 " + n);
    }

    @Test
    void minimalFixtureParses() throws Exception {
        Playback pb = PlaybackParser.parseOrThrow(Files.readString(FIXTURES.resolve("valid/minimal.fxp.json")));
        assertEquals("fixture", pb.id());
        assertEquals(20, pb.durationTicks());
        assertEquals(7, pb.opCount());
        assertTrue(pb.timeline().get(0).get(0) instanceof Op.Spawn);
        Op.TransformTo t = (Op.TransformTo) pb.timeline().get(1).get(0);
        assertEquals(9, t.duration());
        Op.Particle dust = (Op.Particle) pb.timeline().get(10).get(1);
        assertEquals(ParticleKind.DUST, dust.kind());
        assertEquals("core", dust.entity());
    }

    @Test
    void shippedExamplePlaybackParses() throws Exception {
        Path p = DELIVERY.resolve("dist/rune_crystal/effects/rune_crystal.fxp.json");
        assertTrue(Files.exists(p), "缺少 " + p + "（先运行 scripts/build-all.sh）");
        Playback pb = PlaybackParser.parseOrThrow(Files.readString(p));
        assertEquals("rune_crystal", pb.id());
        assertEquals("1.21.11", pb.minecraft());
        assertEquals(75, pb.resourcePackFormat());
        assertEquals(6, pb.models().size());
        long swaps = pb.timeline().values().stream().flatMap(l -> l.stream()).filter(o -> o instanceof Op.Model).count();
        assertTrue(swaps >= 3);
        JsonObject manifest = JsonParser.parseString(Files.readString(DELIVERY.resolve("dist/rune_crystal/manifest.json"))).getAsJsonObject();
        assertEquals(manifest.getAsJsonObject("resourcePack").get("sha1").getAsString(), pb.packSha1(), "播放文件与清单中的资源包哈希一致");
    }

    @Test
    void garbageAndHugeInputsAreRejectedWithoutThrowing() {
        assertEquals(Set.of("invalid_json "), codes(PlaybackParser.parse("{not json")));
        assertEquals(Set.of("wrong_type "), codes(PlaybackParser.parse("[]")));
        PlaybackParser.Result r = PlaybackParser.parse("x".repeat((int) PlaybackParser.MAX_INPUT_BYTES + 1));
        assertEquals(Set.of("input_too_large "), codes(r));
    }

    @Test
    void xPrefixedExtensionsAreAllowed() throws Exception {
        JsonObject o = JsonParser.parseString(Files.readString(FIXTURES.resolve("valid/minimal.fxp.json"))).getAsJsonObject();
        o.addProperty("x-editor", "anything");
        assertNotNull(PlaybackParser.parseOrThrow(o.toString()));
    }

    @Test
    void parsedPlaybackIsImmutable() throws Exception {
        Playback pb = PlaybackParser.parseOrThrow(Files.readString(FIXTURES.resolve("valid/minimal.fxp.json")));
        Op.Spawn s = (Op.Spawn) pb.timeline().get(0).get(0);
        s.transform().translation()[0] = 99;
        assertEquals(0.0, ((Op.Spawn) pb.timeline().get(0).get(0)).transform().translation()[0]);
        org.junit.jupiter.api.Assertions.assertThrows(UnsupportedOperationException.class, () -> pb.timeline().get(0).clear());
    }
}
