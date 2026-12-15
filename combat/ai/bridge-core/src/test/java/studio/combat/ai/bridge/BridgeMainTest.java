package studio.combat.ai.bridge;

import static org.junit.jupiter.api.Assertions.*;

import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import studio.combat.ai.json.Json;
import studio.combat.ai.json.SchemaValidator;
import studio.combat.model.Diagnostic;
import studio.combat.replay.ReplaySchema;

class BridgeMainTest {
    static final Path ROOT = CoreBridgeTest.ROOT;

    @Test
    void writesCoreReplayAndAiDecisionsThatValidate(@TempDir Path out) throws Exception {
        Path cb = ROOT.resolve("examples/ai/core-bridge");
        int code = BridgeMain.run(new String[] {"run", ROOT.resolve("examples/combat/prism-choir.encounter.json").toString(),
                "--seed", "3", "--out", out.toString(),
                "--profile", "warden=" + cb.resolve("warden.json"), "--profile", "mender=" + cb.resolve("mender.json"),
                "--profile", "starcaller=" + cb.resolve("starcaller.json"), "--profile", "binder=" + cb.resolve("binder.json")});
        assertEquals(0, code);
        Object replay = studio.combat.json.Json.parse(java.nio.file.Files.readString(out.resolve("replay.json")));
        List<Diagnostic> ds = ReplaySchema.schema().validate(replay);
        assertTrue(ds.stream().noneMatch(Diagnostic::isError), ds.toString());
        Object decisions = Json.read(out.resolve("decisions.json"));
        assertEquals(List.of(), SchemaValidator.validate(decisions, "decisions"));
        assertFalse(((List<?>) ((Map<?, ?>) decisions).get("decisions")).isEmpty());
    }

    @Test
    void reportsBadInputWithExitCodes(@TempDir Path out) {
        assertEquals(2, BridgeMain.run(new String[] {"run"}));
        assertEquals(2, BridgeMain.run(new String[] {"run", "x.json", "--seed", "abc", "--profile", "a=b"}));
        assertEquals(1, BridgeMain.run(new String[] {"run", out.resolve("missing.json").toString(), "--profile", "a=b"}));
        String enc = ROOT.resolve("examples/combat/prism-choir.encounter.json").toString();
        assertEquals(1, BridgeMain.run(new String[] {"run", enc, "--profile", "nobody=" + ROOT.resolve("examples/ai/core-bridge/warden.json"),
                "--out", out.toString()}));
    }
}
