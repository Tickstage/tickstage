package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.model.Diagnostic;
import studio.combat.model.EncounterException;
import studio.combat.model.EncounterLoader;

import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

class ValidationTest {
    private static List<Diagnostic> errors(String json, String... sets) { return EncounterLoader.check(json, List.of(sets)).errors(); }

    private static Diagnostic find(List<Diagnostic> ds, String code, String path) {
        return ds.stream().filter(d -> d.code().equals(code) && path.equals(d.path())).findFirst()
                .orElseThrow(() -> new AssertionError("no " + code + " at " + path + " in " + ds));
    }

    @Test
    void examplesAreValid() {
        assertTrue(errors(Fx.example("prism-choir.encounter.json")).isEmpty());
        assertTrue(errors(Fx.example("bramble-gate.encounter.json")).isEmpty());
    }

    @Test
    void typoGetsPathAndSuggestion() {
        String bad = Fx.duel("").replace("\"warnTicks\": 40", "\"warnTiks\": 40");
        Diagnostic d = find(errors(bad), "unknown_field", "$.abilities[7].effects[0].warnTiks");
        assertEquals("did you mean \"warnTicks\"?", d.hint());
    }

    @Test
    void reportsEveryStructuralProblemAtOnce() {
        String bad = Fx.duel("")
                .replace("\"shape\": \"circle\", \"radius\": 3", "\"shape\": \"circel\", \"radius\": -3")
                .replace("\"maxTicks\": 400", "\"maxTicks\": 4.5")
                .replace("\"type\": \"delay\"", "\"type\": \"dellay\"");
        List<Diagnostic> ds = errors(bad);
        find(ds, "bad_enum", "$.abilities[7].effects[0].shape");
        find(ds, "out_of_range", "$.abilities[7].effects[0].radius");
        find(ds, "bad_type", "$.maxTicks");
        Diagnostic u = find(ds, "bad_enum", "$.abilities[8].effects[0].type");
        assertEquals("did you mean \"delay\"?", u.hint());
        assertTrue(ds.size() >= 4);
    }

    @Test
    void semanticReferencesAndOrdering() {
        String bad = Fx.duel(Fx.cast(500, "nobody", "smite", "brute") + "," + "{ \"tick\": 3, \"kind\": \"cast\", \"actor\": \"hero\" }")
                .replace("\"abilities\": [\"doom\", \"poke\"]", "\"abilities\": [\"doom\", \"pokee\"]")
                .replace("\"hpBelow\": 0.8", "\"hpBelow\": 0.8, \"x-note\": \"extension keys are ignored\"")
                .replace("{ \"id\": \"poke\",", "{ \"id\": \"jab\",")
                .replace("\"template\": \"imp\"", "\"template\": \"imps\"");
        List<Diagnostic> ds = errors(bad);
        find(ds, "duplicate_id", "$.abilities[2].id");
        Diagnostic ref = find(ds, "unknown_ref", "$.actors[1].phases[1].abilities[1]");
        assertNotNull(ref.hint());
        find(ds, "unknown_ref", "$.abilities[12].effects[0].template");
        Diagnostic inputActor = find(ds, "unknown_ref", "$.inputs[0].actor");
        assertEquals(500, inputActor.tick());
        assertEquals("nobody", inputActor.actor());
        Diagnostic missing = find(ds, "missing_field", "$.inputs[1].ability");
        assertEquals(3, missing.tick());
        assertEquals("hero", missing.actor());
    }

    @Test
    void phaseOrderResourcesCyclesTeams() {
        String base = Fx.duel("");
        find(errors(base.replace("{ \"id\": \"p1\" }", "{ \"id\": \"p1\", \"hpBelow\": 0.9 }")), "bad_value", "$.actors[1].phases[0].hpBelow");
        find(errors(base, "actors[id=hero].resources={}"), "missing_resource", "$.actors[0].resources");
        find(errors(base, "templates[id=imp].abilities=[\"call\"]"), "spawn_cycle", "$.templates");
        find(errors(base, "actors[id=brute].team=\"a\""), "one_team", "$.actors");
        find(errors(base, "version=2"), "unsupported_version", "$.version");
        find(errors(base, "actors[id=hero].pos=[0,64,90]"), "outside_arena", "$.actors[0].pos");
    }

    @Test
    void syntaxErrorsCarryLineAndColumn() {
        Diagnostic d = errors("{\n  \"format\": \"studio.encounter\",\n  \"version\": 1,,\n}").get(0);
        assertEquals("json_syntax", d.code());
        assertTrue(d.hint().contains("line 3"), d.hint());
    }

    @Test
    void loadThrowsWithAllDiagnostics() {
        EncounterException ex = assertThrows(EncounterException.class, () -> EncounterLoader.load("{\"format\":\"studio.encounter\",\"version\":1}"));
        assertTrue(ex.diagnostics().size() >= 5, "missing id, seed, maxTicks, arena, abilities, actors: " + ex.diagnostics());
    }

    @Test
    void badOverridesAreDiagnostics() {
        List<Diagnostic> ds = errors(Fx.duel(""), "abilities[id=nope].cooldownTicks=3");
        assertEquals("bad_override", ds.get(0).code());
    }
}
