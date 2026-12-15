package studio.combat;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import studio.combat.cli.Main;
import studio.combat.json.Json;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

class CliTest {
    record Out(int code, Map<String, Object> json) {}

    @SuppressWarnings("unchecked")
    static Out cli(String... args) {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        int code = Main.run(args, new PrintStream(b, true, StandardCharsets.UTF_8));
        return new Out(code, (Map<String, Object>) Json.parse(b.toString(StandardCharsets.UTF_8)));
    }

    static String ex(String f) { return Fx.examples().resolve(f).toString(); }

    @Test
    @SuppressWarnings("unchecked")
    void validateReportsJsonErrors(@TempDir Path dir) throws Exception {
        Path bad = dir.resolve("bad.json");
        Files.writeString(bad, Fx.duel(Fx.cast(5, "hero", "smitee", "brute")).replace("\"radius\": 20", "\"radius\": 20, \"radios\": 3"));
        Out o = cli("validate", bad.toString());
        assertEquals(1, o.code());
        assertEquals(false, o.json().get("ok"));
        List<Map<String, Object>> errs = (List<Map<String, Object>>) o.json().get("errors");
        assertTrue(errs.stream().anyMatch(e -> "$.arena.radios".equals(e.get("path")) && String.valueOf(e.get("hint")).contains("radius")), errs.toString());
        for (Map<String, Object> e : errs) for (String k : List.of("code", "path", "message", "hint", "tick", "actor")) assertTrue(e.containsKey(k));
        Out ok = cli("validate", ex("prism-choir.encounter.json"));
        assertEquals(0, ok.code());
    }

    @Test
    void usageErrorsAreJsonToo() {
        Out o = cli("simulat", "x");
        assertEquals(2, o.code());
        assertTrue(String.valueOf(o.json().get("errors")).contains("simulate"));
        assertEquals(2, cli("sweep", ex("prism-choir.encounter.json"), "--seeds", "abc").code());
        assertEquals(2, cli("sweep", ex("prism-choir.encounter.json"), "--seeds", "1..2", "--threads", "x").code());
        assertEquals(2, cli("simulate", ex("bramble-gate.encounter.json"), "--checkpoint-every", "-1").code());
    }

    @Test
    void malformedReplayInDiffIsAJsonError(@TempDir Path dir) throws Exception {
        Path bad = dir.resolve("bad.replay.json");
        Files.writeString(bad, "{\"format\":\"studio.replay\",\"version\":1,\"id\":\"x\"}");
        Out o = cli("diff", bad.toString(), bad.toString());
        assertEquals(1, o.code());
        assertEquals(false, o.json().get("ok"));
    }

    @Test
    void sweepIsThreadCountIndependent() {
        Out a = cli("sweep", ex("prism-choir.encounter.json"), "--seeds", "1..16", "--threads", "1", "--save", "none");
        Out b = cli("sweep", ex("prism-choir.encounter.json"), "--seeds", "1..16", "--threads", "6", "--save", "none");
        assertEquals(a.json().get("aggregateDigest"), b.json().get("aggregateDigest"));
        assertEquals(a.json().get("winners"), b.json().get("winners"));
        assertEquals(16, ((Number) a.json().get("runs")).intValue());
    }

    @Test
    @SuppressWarnings("unchecked")
    void sweepSavesOnlySelectedReplaysAndTheyMatchLightRuns(@TempDir Path dir) {
        Out o = cli("sweep", ex("prism-choir.encounter.json"), "--seeds", "1..12", "--save", "sample", "--sample", "2", "--out", dir.toString(), "--expect", "party");
        List<Map<String, Object>> saved = (List<Map<String, Object>>) o.json().get("saved");
        assertEquals(2, saved.size());
        for (Map<String, Object> s : saved) {
            assertEquals(true, s.get("digestMatchesLightRun"));
            assertTrue(Files.exists(Path.of((String) s.get("file"))));
        }
    }

    @Test
    @SuppressWarnings("unchecked")
    void diffFindsFirstDivergence(@TempDir Path dir) throws Exception {
        Out same = cli("diff", ex("bramble-gate.encounter.json"), "--seed", "4", "--seed-b", "4");
        assertEquals(true, same.json().get("identical"));
        Out seeds = cli("diff", ex("prism-choir.encounter.json"), "--seed", "1", "--seed-b", "2");
        Map<String, Object> first = (Map<String, Object>) seeds.json().get("firstDivergence");
        assertNotNull(first);
        assertFalse(((List<?>) first.get("subjects")).isEmpty());
        assertNotNull(first.get("explanation"));
        Out tuned = cli("diff", ex("prism-choir.encounter.json"), "--set-b", "abilities[id=star_bolt].effects[0].effects[0].amount=60");
        Map<String, Object> f2 = (Map<String, Object>) tuned.json().get("firstDivergence");
        assertTrue(String.valueOf(f2.get("explanation")).contains("star_bolt") || String.valueOf(f2.get("subjects")).contains("starcaller"), f2.toString());
        Path rep = dir.resolve("a.json");
        cli("simulate", ex("bramble-gate.encounter.json"), "--out", rep.toString());
        Out files = cli("diff", rep.toString(), rep.toString());
        assertEquals(true, files.json().get("identical"));
        assertEquals(0, cli("validate", rep.toString()).code(), "validate accepts replays too");
    }

    @Test
    void schemaAndDescribe() {
        Out s = cli("schema", "encounter");
        assertEquals("https://json-schema.org/draft/2020-12/schema", s.json().get("$schema"));
        assertEquals("studio.replay/1", cli("schema", "replay").json().get("$id"));
        Out d = cli("describe", ex("prism-choir.encounter.json"));
        assertEquals(0, d.code());
        assertEquals(List.of(), d.json().get("unused"));
        assertTrue(String.valueOf(d.json().get("abilities")).contains("area(ring 5..15 @caster warn 44t enemies)"));
    }
}
