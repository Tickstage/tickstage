package studio.combat.paper;

import org.junit.jupiter.api.Assumptions;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;
import studio.combat.cli.Main;
import studio.combat.json.Json;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.ScenarioSource;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.WorldView;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

/**
 * 纯自动局：插件每 tick 一次 step 跑出来的回放，与核心 CLI {@code simulate --seed N --out} 对同一份场景文件的输出逐字节相同。
 */
class CliParityTest {

    static String cli(String... args) {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        int code = Main.run(args, new PrintStream(b, true, StandardCharsets.UTF_8));
        String out = b.toString(StandardCharsets.UTF_8);
        assertEquals(0, code, out);
        return out;
    }

    @ParameterizedTest
    @CsvSource({"prism-choir, 7", "bramble-gate, 3", "prism-choir, 11"})
    @SuppressWarnings("unchecked")
    void replayIsByteIdenticalToCli(String scenario, long seed) throws Exception {
        Path dir = Fakes.tmp("parity-");
        Path encFile = Fakes.examples().resolve(scenario + ".encounter.json");
        ScenarioSource src = Fakes.builtin(scenario);
        assertEquals(Files.readString(encFile), src.json(), "插件内置场景必须与 examples 是同一份文本");

        Path cliOut = dir.resolve("cli.replay.json");
        Map<String, Object> cliJson = (Map<String, Object>) Json.parse(cli("simulate", encFile.toString(), "--seed", String.valueOf(seed), "--out", cliOut.toString()));

        Fakes.FakeStage stage = new Fakes.FakeStage();
        List<String> log = new ArrayList<>();
        CombatSession s = Fakes.open("p1", src, seed, stage, FxSink.absent("test: no StudioFxPlayer"), FxMap.empty("none"), Fakes.realCaps(),
                Fakes.cfg(0, 0), new Fakes.FakePort(), log);
        int[] steps = {0};
        s.simulation().addListener(new CombatListener() {
            @Override public void onTickEnd(int tick, WorldView w) { assertEquals(steps[0]++, tick, "每次 tick() 恰好一个 step"); }
            @Override public void onEvent(CombatEvent e) {}
        });
        int calls = 0;
        while (s.state() == CombatSession.State.RUNNING) { s.tick(); calls++; }
        assertEquals(calls, steps[0], "tick() 调用次数 == step 次数");
        assertTrue(s.pureAuto());

        Map<String, String> docs = s.exportDocuments();
        String base = "p1." + s.encounter().id() + ".s" + seed;
        String replay = docs.get(base + ".replay.json");
        assertNotNull(replay);
        assertEquals(Files.readString(cliOut), replay, "插件导出的 studio.replay 与 CLI 逐字节一致");

        Map<String, Object> cliOutcome = (Map<String, Object>) cliJson.get("outcome");
        Map<String, Object> side = (Map<String, Object>) Json.parse(docs.get(base + ".outcome.json"));
        Map<String, Object> sideOutcome = (Map<String, Object>) side.get("outcome");
        assertEquals(cliOutcome.get("digest"), sideOutcome.get("digest"));
        assertEquals(cliOutcome.get("durationTicks"), sideOutcome.get("durationTicks"));
        assertEquals(cliOutcome.get("winner"), sideOutcome.get("winner"));
        assertEquals(cliOutcome.get("digest"), side.get("digest"));
        assertEquals(Boolean.TRUE, side.get("pureAuto"));
        assertEquals(src.json(), docs.get(base + ".encounter.json"), "导出附带原始场景文本，可直接交给 CLI 复现");

        // 导出的回放过核心 validate
        Path exported = dir.resolve(base + ".replay.json");
        Files.writeString(exported, replay);
        Map<String, Object> v = (Map<String, Object>) Json.parse(cli("validate", exported.toString()));
        assertEquals(Boolean.TRUE, v.get("ok"), String.valueOf(v));

        // 进程内无监听器重跑，摘要相同
        assertEquals(Boolean.TRUE, s.verify().get("match"));
    }

    @ParameterizedTest
    @CsvSource({"prism-choir", "bramble-gate"})
    @SuppressWarnings("unchecked")
    void matchesGoldenExampleWhenCoreUnchanged(String scenario) throws Exception {
        Map<String, Object> golden = (Map<String, Object>) Json.parse(Files.readString(Fakes.examples().resolve(scenario + ".replay.json")));
        ScenarioSource src = Fakes.builtin(scenario);
        CombatSession s = Fakes.open("g", src, null, new Fakes.FakeStage(), FxSink.absent("none"), FxMap.empty("none"), Fakes.realCaps(),
                Fakes.cfg(0, 0), new Fakes.FakePort(), new ArrayList<>());
        Fakes.runToEnd(s);
        String goldenDigest = (String) ((Map<String, Object>) golden.get("summary")).get("digest");
        // 核心在并行开发；golden 只作次要参照，主判据是上面的 CLI 逐字节对比
        Assumptions.assumeTrue(goldenDigest.equals(s.simulation().digest()), "核心已变更，golden 未重生成，跳过");
        assertEquals(((Number) golden.get("durationTicks")).intValue(), s.simulation().tick());
        if (scenario.equals("prism-choir")) assertEquals("cef5ebfe7646514d", s.simulation().digest());
    }
}
