package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.model.Effect;
import studio.combat.model.EncounterSchema;
import studio.combat.model.Schema;
import studio.combat.replay.ReplaySchema;
import studio.combat.replay.Runs;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.*;

/** The published contracts (schemas, example replays) stay in sync with the implementation. */
class ContractTest {
    @Test
    void everyEffectRecordHasASchemaVariantAndBack() {
        Set<String> records = new HashSet<>();
        for (Class<?> c : Effect.class.getPermittedSubclasses()) records.add(c.getSimpleName());
        assertEquals(EncounterSchema.EFFECTS.size(), records.size());
        for (String type : EncounterSchema.EFFECTS.keySet())
            assertNotNull(EncounterSchema.schema().objects().get("Effect." + type), "schema object for effect " + type);
        Map<String, Object> js = EncounterSchema.schema().toJsonSchema("x", "x");
        @SuppressWarnings("unchecked") Map<String, Object> defs = (Map<String, Object>) js.get("$defs");
        @SuppressWarnings("unchecked") List<Object> oneOf = (List<Object>) ((Map<String, Object>) defs.get("Effect")).get("oneOf");
        assertEquals(EncounterSchema.EFFECTS.size(), oneOf.size());
    }

    @Test
    void exampleEffectTypesCoverMostOfTheVocabulary() {
        Set<String> used = new HashSet<>();
        for (String f : List.of("prism-choir.encounter.json", "bramble-gate.encounter.json")) collect(Json.parse(Fx.example(f)), used);
        Set<String> missing = new HashSet<>(EncounterSchema.EFFECTS.keySet());
        missing.removeAll(used);
        assertTrue(missing.size() <= 2, "examples should exercise the effect vocabulary, missing " + missing);
    }

    @SuppressWarnings("unchecked")
    private static void collect(Object o, Set<String> used) {
        if (o instanceof Map<?, ?> m) {
            if (m.get("type") instanceof String t && m.containsKey("type") && EncounterSchema.EFFECTS.containsKey(t)) used.add(t);
            for (Object v : m.values()) collect(v, used);
        } else if (o instanceof List<?> l) for (Object v : l) collect(v, used);
    }

    @Test
    void replaysConformToTheReplaySchema() {
        for (String f : List.of("prism-choir.encounter.json", "bramble-gate.encounter.json")) {
            Map<String, Object> r = Runs.recorded(Fx.load(Fx.example(f)), 5, true, 100);
            assertEquals(List.of(), ReplaySchema.schema().validate(r), f);
            assertEquals(((List<?>) r.get("frames")).size(), ((Number) r.get("durationTicks")).intValue(), "one frame per processed tick");
            @SuppressWarnings("unchecked") List<Map<String, Object>> frames = (List<Map<String, Object>>) r.get("frames");
            for (int k = 0; k < frames.size(); k++) assertEquals(k, ((Number) frames.get(k).get("tick")).intValue());
        }
    }

    @Test
    @SuppressWarnings("unchecked")
    void everyEventHasASubjectExceptDirectorCues() {
        for (String f : List.of("prism-choir.encounter.json", "bramble-gate.encounter.json")) {
            Map<String, Object> r = Runs.recorded(Fx.load(Fx.example(f)), 9, true, 0);
            for (Object o : (List<Object>) r.get("events")) {
                Map<String, Object> e = (Map<String, Object>) o;
                boolean directorCue = "cue".equals(e.get("type")) && "director".equals(e.get("source"));
                assertEquals(!directorCue, e.get("actor") != null, f + ": " + e);
            }
        }
    }

    @Test
    void replayReadersIgnoreUnknownFields() {
        Map<String, Object> r = Runs.recorded(Fx.load(Fx.example("bramble-gate.encounter.json")), 1, false, 0);
        r.put("futureTopLevel", Map.of("a", 1));
        @SuppressWarnings("unchecked") Map<String, Object> e0 = (Map<String, Object>) ((List<Object>) r.get("events")).get(0);
        e0.put("futureField", 1);
        assertEquals(List.of(), ReplaySchema.schema().validate(r));
    }

    /** Checked-in example replays are exactly what the engine produces. Regenerate: mvn test -Dcombat.regen=true */
    @Test
    void goldenExampleReplays() throws Exception {
        for (String id : List.of("prism-choir", "bramble-gate")) {
            var enc = Fx.load(Fx.example(id + ".encounter.json"));
            String fresh = JsonWriter.pretty(Runs.recorded(enc, enc.seed(), true, 100), 2);
            Path p = Fx.examples().resolve(id + ".replay.json");
            if (Boolean.getBoolean("combat.regen")) Files.writeString(p, fresh);
            assertTrue(Files.exists(p), "missing golden " + p + "; run mvn test -Dcombat.regen=true");
            assertEquals(Files.readString(p), fresh, id + " golden replay drifted from the engine");
        }
    }

    @Test
    void schemaHintsAreUseful() {
        assertEquals("did you mean \"radius\"?", Schema.suggest("radus", List.of("radius", "shape", "at")));
    }
}
