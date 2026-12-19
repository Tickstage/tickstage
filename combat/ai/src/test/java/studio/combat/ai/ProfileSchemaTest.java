package studio.combat.ai;

import static org.junit.jupiter.api.Assertions.*;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.stream.Stream;
import org.junit.jupiter.api.Test;
import studio.combat.ai.json.J;
import studio.combat.json.Json;
import studio.combat.ai.json.SchemaValidator;

class ProfileSchemaTest {

    @Test
    void runtimeProfilesValidateAndLoad() throws Exception {
        Path profiles = Path.of(System.getProperty("studio.root"), "examples/ai/runtime/profiles");
        try (Stream<Path> files = Files.walk(profiles)) {
            var paths = files.filter(p -> p.toString().endsWith(".json")).toList();
            assertFalse(paths.isEmpty());
            for (Path file : paths) {
                assertEquals(List.of(), SchemaValidator.validateProfile(Json.read(file)), file.toString());
                Fixtures.profile(Files.readString(file));
            }
        }
    }

    @Test
    void schemaRejectsBrokenProfile() {
        Map<String, Object> bad = J.obj(Json.parse("""
                {"format":"studio.combat.ai.profile","id":"x","skillLevel":"godlike",
                 "options":[{"id":"o","action":{"type":"move","mode":"teleport"},"targets":"everyone",
                   "conditions":[{"fact":"self.hpRatio","op":"~","value":1}],"surprise":true}]}"""), "p");
        List<String> errs = SchemaValidator.validateProfile(bad);
        String all = String.join("\n", errs);
        assertTrue(all.contains("godlike"), all);
        assertTrue(all.contains("teleport"), all);
        assertTrue(all.contains("everyone"), all);
        assertTrue(all.contains("surprise"), all);
        assertTrue(all.contains("conditions[0]"), all);
    }

}
