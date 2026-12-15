package studio.combat.ai;

import static org.junit.jupiter.api.Assertions.*;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.stream.Stream;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import studio.combat.ai.cli.Main;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.json.SchemaValidator;

class SchemaAndCliTest {

    @Test
    void allExamplesValidateAgainstSchemasAndLoad() throws Exception {
        List<Path> files;
        try (Stream<Path> s = Files.walk(Fixtures.examples())) {
            files = s.filter(p -> p.toString().endsWith(".json")).filter(p -> !runtimeHostFile(p)).sorted().toList();
        }
        assertTrue(files.size() >= 9, "examples present: " + files);
        for (Path f : files) assertEquals(List.of(), Main.validateFile(f), f.toString());
    }

    /** examples/ai/runtime 下的运行时配置与队伍协调器由 bridge-core 的 RuntimeConfig 校验，不是 combat-ai 的文件格式。 */
    static boolean runtimeHostFile(Path p) {
        try {
            Object fmt = J.obj(Json.read(p), "file").get("format");
            if ("studio.combat.ai.runtime".equals(fmt)) return true;
            return fmt == null && p.getParent() != null && p.getParent().getFileName().toString().equals("teams")
                    && p.toString().contains("runtime");
        } catch (RuntimeException | java.io.IOException e) {
            return false;
        }
    }

    @Test
    void schemaRejectsBrokenProfile() {
        Map<String, Object> bad = J.obj(Json.parse("""
                {"format":"studio.combat.ai.profile","id":"x","skillLevel":"godlike",
                 "options":[{"id":"o","action":{"type":"move","mode":"teleport"},"targets":"everyone",
                   "conditions":[{"fact":"self.hpRatio","op":"~","value":1}],"surprise":true}]}"""), "p");
        List<String> errs = SchemaValidator.validate(bad, "profile");
        String all = String.join("\n", errs);
        assertTrue(all.contains("godlike"), all);
        assertTrue(all.contains("teleport"), all);
        assertTrue(all.contains("everyone"), all);
        assertTrue(all.contains("surprise"), all);
        assertTrue(all.contains("conditions[0]"), all);
    }

    @Test
    void cliRunExplainWhatIfCounterfactualExperimentProduceValidOutputs(@TempDir Path tmp) throws Exception {
        String sc = Fixtures.scenarioPath().toString();
        Path out = tmp.resolve("run");
        assertEquals(0, Main.run(new String[]{"run", sc, "--seed", "4", "--out", out.toString(), "--record-observations",
                "--max-ticks", "900"}));
        for (String f : List.of("replay.json", "decisions.json", "summary.json")) {
            assertEquals(List.of(), Main.validateFile(out.resolve(f)), f);
        }
        Map<String, Object> replay = J.obj(Json.read(out.resolve("replay.json"), Json.MAX_ARTIFACT_BYTES), "replay");
        Map<String, Object> frame0 = J.obj(J.arrOr(replay, "frames").get(0), "frame");
        Map<String, Object> actor0 = J.obj(J.arrOr(frame0, "actors").get(0), "actor");
        assertEquals(List.of("id", "team", "role", "name", "pos", "yaw", "hp", "maxHp", "action", "alive"),
                List.copyOf(actor0.keySet()), "generic replay base actor fields");
        assertEquals(0, Main.run(new String[]{"explain", out.resolve("decisions.json").toString(), "--actor", "healer", "--limit", "2"}));
        // whatif 不改参数时必须复现记录中的选择（退出码 0），改参数后仍能运行
        assertEquals(0, Main.run(new String[]{"whatif", sc, out.resolve("decisions.json").toString(), "--actor", "healer",
                "--tick", "200"}));
        assertEquals(0, Main.run(new String[]{"whatif", sc, out.resolve("decisions.json").toString(), "--actor", "astromancer",
                "--tick", "300", "--set", "role:astromancer.options.starbolt.weight=0"}));
        Path cf = tmp.resolve("cf.json");
        assertEquals(0, Main.run(new String[]{"counterfactual", sc, "--seed", "4", "--from-tick", "300", "--max-ticks", "900",
                "--set", "role:healer.options.heal_ally.weight=0", "--out", cf.toString()}));
        assertTrue(Files.size(cf) > 100);
        Path exp = tmp.resolve("exp.json");
        assertEquals(0, Main.run(new String[]{"experiment", sc, "--seeds", "1..2", "--parallel", "2", "--max-ticks", "600",
                "--variant", "fast:*.perception.reactionDelayTicks=2", "--out", exp.toString()}));
        assertEquals(List.of(), Main.validateFile(exp));
        assertEquals(0, Main.run(new String[]{"schema", "profile"}));
        assertEquals(2, Main.run(new String[]{"bogus"}));
    }

    @Test
    void whatIfReproducesEveryRecordedDecisionFromItsObservation(@TempDir Path tmp) throws Exception {
        // 观察 JSON 往返后重算，必须与模拟中实际做出的选择一致（证明决定只依赖观察 + 种子）
        var scenario = studio.combat.ai.sim.Scenario.load(Fixtures.scenarioPath());
        var r = new studio.combat.ai.sim.ArenaSim(scenario, studio.combat.ai.sim.ArenaSim.Options.of(9).withMaxTicks(400)
                .withObservations()).run();
        var map = studio.combat.ai.geom.GridMap.fromJson(J.obj(scenario.json().get("map"), "map"));
        var limits = studio.combat.ai.api.Limits.fromJson(J.objOr(scenario.json(), "limits"));
        int checked = 0;
        for (var t : r.decisions()) {
            var obs = studio.combat.ai.api.Observation.fromJson(J.obj(Json.parse(Json.writeCompact(t.observation())), "o"), map);
            String pid = t.policy().substring("utility:".length());
            var reg = studio.combat.ai.utility.Registry.withBuiltins();
            var brain = new studio.combat.ai.utility.UtilityBrain(studio.combat.ai.utility.AgentProfile.fromJson(
                    MainAccess.findProfile(scenario.json(), pid), reg), reg);
            var d = brain.decide(obs, new studio.combat.ai.api.DecisionContext(
                    studio.combat.ai.api.DecisionContext.derive(9, t.actorId(), t.tick()), limits));
            assertEquals(Json.writeCompact(t.withObservation(null).toJson()), Json.writeCompact(d.trace().toJson()),
                    t.actorId() + "@" + t.tick());
            checked++;
        }
        assertTrue(checked > 100);
    }
}
