package studio.combat.paper;

import org.junit.jupiter.api.Test;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.ScenarioSource;
import studio.combat.paper.engine.Scenarios;
import studio.combat.model.EncounterException;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.UUID;

import static org.junit.jupiter.api.Assertions.*;

/** 内置场景、数据目录与配置额外文件里的用户 studio.encounter；非法场景给出完整诊断。 */
class ScenariosTest {
    @Test
    void listsBuiltinsUserDirectoryAndExtraFiles() throws Exception {
        Path dir = Fakes.tmp("scen-");
        Path enc = Files.createDirectories(dir.resolve("encounters"));
        Files.writeString(enc.resolve("my-gate.encounter.json"), Files.readString(Fakes.examples().resolve("bramble-gate.encounter.json")));
        Files.writeString(enc.resolve("broken.json"), "{\"format\":\"studio.encounter\",\"version\":1,\"id\":\"x\"}");
        Path extra = dir.resolve("elsewhere.encounter.json");
        Files.writeString(extra, Files.readString(Fakes.examples().resolve("prism-choir.encounter.json")));
        Scenarios sc = new Scenarios(enc, List.of(extra), getClass().getClassLoader());

        assertEquals(List.of("prism-choir", "bramble-gate", "broken", "my-gate", "elsewhere"), new ArrayList<>(sc.list().keySet()));
        ScenarioSource mine = sc.resolve("my-gate");
        assertEquals(enc.resolve("my-gate.encounter.json").toString(), mine.origin());
        assertEquals(64, mine.sha256().length());
        assertThrows(IllegalArgumentException.class, () -> sc.resolve("nope"));

        CombatSession s = Fakes.open("u1", mine, 5L, new Fakes.FakeStage(), FxSink.absent("none"), FxMap.empty("none"), Fakes.realCaps(),
                Fakes.cfg(0, 0), new Fakes.FakePort(), new ArrayList<>());
        Fakes.runToEnd(s);
        assertEquals(5, s.seed());
        assertEquals(CombatSession.State.CLOSED, s.state());

        EncounterException ex = assertThrows(EncounterException.class, () -> Fakes.open("u2", sc.resolve("broken"), null, new Fakes.FakeStage(),
                FxSink.absent("none"), FxMap.empty("none"), Fakes.realCaps(), Fakes.cfg(0, 0), new Fakes.FakePort(), new ArrayList<>()));
        assertTrue(ex.diagnostics().size() > 1, "一次列出全部错误");
    }

    @Test
    void takeRequiresStandingInTheArena() throws Exception {
        Fakes.FakePort port = new Fakes.FakePort();
        CombatSession s = Fakes.open("far", Fakes.builtin("prism-choir"), null, new Fakes.FakeStage(), FxSink.absent("none"), FxMap.empty("none"),
                new Fakes.RecordingCaps(), Fakes.cfg(0, 0), port, new ArrayList<>());
        UUID u = UUID.randomUUID();
        port.poses.put(u, TakeoverTest.at(60, 0, 0));
        s.tick();
        s.join(u);
        assertTrue(s.take(u, "warden", false).contains("走进场地"));
        assertNull(s.controlledBy(u));
        assertTrue(s.pureAuto());
        s.stop(true);
    }
}
