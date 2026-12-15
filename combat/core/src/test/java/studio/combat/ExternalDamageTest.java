package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.json.JsonWriter;
import studio.combat.model.EncounterLoader;
import studio.combat.replay.InputRecorder;
import studio.combat.sim.Input;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

class ExternalDamageTest {
    @Test void shieldPhaseDeathAndExactRerun() {
        String json = Fx.duel(Fx.cast(0, "hero", "guard", null));
        Simulation sim = new Simulation(Fx.load(json), SimOptions.defaults());
        InputRecorder inputs = new InputRecorder(sim);
        sim.submit(Input.externalDamage(1, "brute", "hero", 122.125, "swing"));
        sim.submit(Input.externalDamage(2, "hero", "brute", 301, null));
        sim.submit(Input.externalDamage(50, "hero", "brute", 800, "last"));
        sim.run();
        assertEquals(977.875, sim.actor("hero").hp());
        assertEquals(0, sim.actor("hero").shield());
        assertEquals("p2", sim.actor("brute").phase());
        assertEquals("a", sim.outcome().winner());
        assertEquals(3, inputs.size());
        String extra = JsonWriter.write(inputs.toJson());
        assertTrue(extra.contains("swing"));
        var replay = EncounterLoader.check(json, List.of(), extra);
        assertTrue(replay.errors().isEmpty());
        var run = Fx.run(replay.encounter(), 1);
        assertEquals(sim.digest(), run.sim().digest());
        assertEquals(2, run.tickOf("phase"));
        assertEquals("external_attack", run.events("hit").getFirst().get("ability"));
    }

    @Test void refusesInvalidAndDeadActors() {
        var r = Fx.run(Fx.load(Fx.duel("")), 1, s -> {
            for (double n : new double[]{0, -1, Double.NaN, Double.POSITIVE_INFINITY})
                s.submit(Input.externalDamage(0, "hero", "brute", n, null));
            for (String id : new String[]{"hero", "missing", null})
                s.submit(Input.externalDamage(1, "hero", id, 1, null));
            s.submit(Input.externalDamage(2, "missing", "brute", 1, null));
            s.submit(Input.externalDamage(3, "hero", "brute", 1000, null));
            s.submit(Input.externalDamage(3, "hero", "brute", 1, null));
            s.submit(Input.externalDamage(3, "brute", "hero", 1, null));
        });
        assertEquals(1, r.events("hit").size());
        assertEquals(10, r.events("reject").size());
        assertEquals(1000, r.sim().actor("hero").hp());
    }

    @Test void requiresTargetAndAmount() {
        var result = EncounterLoader.check(Fx.duel("""
                {"tick":1,"kind":"external_damage","actor":"hero"}
                """), List.of());
        assertEquals(2, result.errors().size());
    }
}
