package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.model.Encounter;
import studio.combat.replay.Runs;
import studio.combat.sim.Outcome;

import java.util.List;
import java.util.Map;
import java.util.TreeMap;

import static org.junit.jupiter.api.Assertions.*;

/** Acceptance: prism-choir is a real two-phase fight, not a scripted animation. */
class ScenarioTest {
    @Test
    void prismChoirIsADynamicTwoPhaseFightOfRenderableLength() {
        Encounter e = Fx.load(Fx.example("prism-choir.encounter.json"));
        Map<String, Integer> winners = new TreeMap<>();
        for (long s = 1; s <= 48; s++) {
            Outcome o = Runs.light(e, s);
            winners.merge(String.valueOf(o.winner()), 1, Integer::sum);
            assertEquals("shatter", o.phases().get("colossus"), "seed " + s + " never reached phase 2");
            assertNotEquals("timeout", o.reason(), "seed " + s);
            assertTrue(o.durationTicks() >= 600 && o.durationTicks() <= 2400, "seed " + s + " lasted " + o.durationTicks());
        }
        assertTrue(winners.getOrDefault("party", 0) > 0 && winners.getOrDefault("colossus", 0) > 0, "both outcomes should occur: " + winners);
    }

    @Test
    @SuppressWarnings("unchecked")
    void movementComesFromPerceivedTelegraphs() {
        Map<String, Object> r = Runs.recorded(Fx.load(Fx.example("prism-choir.encounter.json")), 7, true, 0);
        List<Map<String, Object>> ev = (List<Map<String, Object>>) r.get("events");
        long dodges = ev.stream().filter(x -> "decision".equals(x.get("type")) && String.valueOf(x.get("reason")).startsWith("dodge")).count();
        long telegraphs = ev.stream().filter(x -> "telegraph".equals(x.get("type"))).count();
        long missed = ev.stream().filter(x -> "area".equals(x.get("type")) && Boolean.TRUE.equals(x.get("telegraphed")) && ((List<?>) x.get("hits")).isEmpty()).count();
        assertTrue(telegraphs >= 15, "telegraphs " + telegraphs);
        assertTrue(dodges >= 10, "dodges " + dodges);
        assertTrue(missed >= 5, "some telegraphs should be fully dodged: " + missed);
        List<Map<String, Object>> frames = (List<Map<String, Object>>) r.get("frames");
        long moving = frames.stream().flatMap(f -> ((List<Map<String, Object>>) f.get("actors")).stream()).filter(a -> "move".equals(a.get("action"))).count();
        assertTrue(moving > 500, "actor-frames in motion: " + moving);
    }
}
