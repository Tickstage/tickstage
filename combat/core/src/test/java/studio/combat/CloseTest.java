package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.json.JsonWriter;
import studio.combat.model.Encounter;
import studio.combat.model.Vec3;
import studio.combat.replay.ReplayRecorder;
import studio.combat.sim.CloseReport;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.Decision;
import studio.combat.sim.Input;
import studio.combat.sim.Rng;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;
import studio.combat.sim.WorldView;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.jupiter.api.Assertions.*;

/** Session end and resource release: close() after a natural end, a timeout, or a forced exit at any moment. */
class CloseTest {
    static final Encounter PRISM = DeterminismTest.PRISM;

    /** Counts everything that reaches a listener, to prove nothing fires after close. */
    static final class Probe implements CombatListener {
        final List<CloseReport> closes = new ArrayList<>();
        int events, ticks, afterClose;

        @Override public void onEvent(CombatEvent e) { events++; if (!closes.isEmpty()) afterClose++; }
        @Override public void onTickEnd(int tick, WorldView w) { ticks++; if (!closes.isEmpty()) afterClose++; }
        @Override public void onClose(CloseReport r) { closes.add(r); }
    }

    static String digestAfter(int ticks) {
        Simulation s = new Simulation(PRISM, SimOptions.defaults().withSeed(7));
        for (int k = 0; k < ticks; k++) s.step();
        return s.digest();
    }

    @Test
    @SuppressWarnings("unchecked")
    void closeAfterTheNaturalEndReportsLeftoversWithoutRewritingHistory() throws Exception {
        Simulation sim = new Simulation(PRISM, SimOptions.defaults().withSeed(PRISM.seed()));
        ReplayRecorder rec = new ReplayRecorder(sim, 100);
        Probe probe = new Probe();
        sim.addListener(probe);
        var outcome = sim.run();
        String before = JsonWriter.pretty(rec.toJson(), 2);
        assertEquals(java.nio.file.Files.readString(Fx.examples().resolve("prism-choir.replay.json")), before);

        sim.close();
        CloseReport r = sim.closeReport();
        assertNotNull(r);
        assertEquals(List.of(r), probe.closes);
        assertTrue(r.finished());
        assertFalse(r.midTick());
        assertEquals("closed", r.reason());
        assertSame(outcome, r.outcome());
        assertSame(outcome, sim.outcome());
        assertEquals(1599, r.tick());
        assertEquals(outcome.digest(), r.digest());
        assertTrue(r.spawned().contains("binder.lumen_sprite.6"), r.toString());
        assertTrue(r.actors().containsAll(r.spawned()));
        assertTrue(r.projectiles().contains(162L), r.toString());
        assertEquals(0, r.droppedInputs());
        assertTrue(r.droppedJobs() > 0, "pending timers were discarded");

        List<Object> frames = (List<Object>) rec.toJson().get("frames");
        Map<String, Object> last = (Map<String, Object>) frames.get(frames.size() - 1);
        assertEquals(1598, last.get("tick"));
        assertTrue(((List<Map<String, Object>>) last.get("actors")).stream().anyMatch(a -> "binder.lumen_sprite.6".equals(a.get("id"))),
                "the final frame keeps the leftover summon; the host cleans it up from the report");
        assertEquals(before, JsonWriter.pretty(rec.toJson(), 2), "close never rewrites the recorded history");

        sim.close();
        sim.close("again");
        sim.step();
        sim.submit(Input.actor(sim.tick(), "starcaller", new Decision.Hold(null, "after close")));
        sim.submitPose(sim.tick(), "starcaller", new Vec3(0, 64, 0), 0);
        sim.addListener(new Probe());
        assertEquals(1, probe.closes.size(), "close is idempotent");
        assertEquals(0, probe.afterClose);
        assertEquals(1599, sim.tick());
        assertEquals(outcome.digest(), sim.digest());
        assertTrue(sim.telegraphs().isEmpty());
        assertSame(outcome, sim.run());
    }

    @Test
    void closeAfterATimeoutKeepsTheTimeoutOutcome() {
        Encounter e = Fx.load(Fx.duel(""), "maxTicks=50");
        Simulation sim = new Simulation(e);
        var o = sim.run();
        assertEquals("timeout", o.reason());
        sim.close("arena_reset");
        CloseReport r = sim.closeReport();
        assertTrue(r.finished());
        assertEquals("arena_reset", r.reason());
        assertEquals("timeout", r.outcome().reason());
        assertEquals(50, r.tick());
        assertEquals(List.of("hero", "brute"), r.actors());
        assertEquals(o, sim.outcome());
    }

    @Test
    void forcedExitBetweenTicksStopsEverythingAndLeavesNoOutcome() {
        for (int at : new int[]{0, 1, 500, 1200}) {
            Simulation sim = new Simulation(PRISM, SimOptions.defaults().withSeed(7));
            Probe probe = new Probe();
            sim.addListener(probe);
            for (int k = 0; k < at; k++) sim.step();
            sim.submit(Input.actor(at + 5, "starcaller", new Decision.Hold(null, "queued, never applied")));
            sim.submitPose(at + 5, "starcaller", new Vec3(0, 64, -9), 0);
            sim.close("server_stop");
            CloseReport r = sim.closeReport();
            assertFalse(r.finished());
            assertFalse(r.midTick());
            assertNull(r.outcome());
            assertNull(sim.outcome(), "an early close never fabricates an outcome");
            assertEquals(at, r.tick());
            assertEquals(digestAfter(at), r.digest(), "the digest of the committed prefix is unchanged");
            assertEquals(1, r.droppedPoses());
            assertTrue(r.droppedInputs() >= 1);
            if (at == 0) assertEquals(5, r.actors().size());
            assertNull(sim.run(), "run() returns instead of spinning on a closed session");
            for (int k = 0; k < 50; k++) sim.step();
            assertEquals(at, sim.tick());
            assertEquals(0, probe.afterClose);
            assertEquals(1, probe.closes.size());
        }
    }

    @Test
    @SuppressWarnings("unchecked")
    void forcedExitFromInsideAnEventDiscardsThatTick() {
        Simulation sim = new Simulation(PRISM, SimOptions.defaults().withSeed(7));
        ReplayRecorder rec = new ReplayRecorder(sim, 100);
        AtomicInteger at = new AtomicInteger(-1);
        sim.addListener(new CombatListener() {
            @Override public void onEvent(CombatEvent e) {
                if (e.tick() >= 300 && e.type().equals("hit") && at.get() < 0) { at.set(e.tick()); sim.close("player_quit"); }
            }
        });
        Probe late = new Probe();
        sim.addListener(late);
        assertNull(sim.run());
        CloseReport r = sim.closeReport();
        assertTrue(r.midTick());
        assertEquals(at.get(), r.tick(), "the interrupted tick is not committed");
        assertEquals(digestAfter(at.get()), r.digest());
        assertEquals(0, late.afterClose);
        Map<String, Object> doc = rec.toJson();
        assertEquals(at.get(), ((List<Object>) doc.get("frames")).size());
        for (Object o : (List<Object>) doc.get("events")) assertTrue(((Number) ((Map<String, Object>) o).get("tick")).intValue() < at.get());
        assertEquals(List.of(), studio.combat.replay.ReplaySchema.schema().validate(doc));
    }

    @Test
    @SuppressWarnings("unchecked")
    void closeAfterACallbackThrewOutOfStepTreatsThatTickAsUncommitted() {
        Simulation sim = new Simulation(PRISM, SimOptions.defaults().withSeed(7));
        ReplayRecorder rec = new ReplayRecorder(sim, 100);
        AtomicInteger at = new AtomicInteger(-1);
        sim.addListener(new CombatListener() {
            @Override public void onEvent(CombatEvent e) {
                if (e.tick() >= 300 && e.type().equals("hit") && at.get() < 0) { at.set(e.tick()); throw new IllegalStateException("host bug"); }
            }
        });
        assertThrows(IllegalStateException.class, sim::run);
        sim.close("crash");
        CloseReport r = sim.closeReport();
        assertTrue(r.midTick());
        assertEquals(at.get(), r.tick());
        assertEquals(digestAfter(at.get()), r.digest());
        Map<String, Object> doc = rec.toJson();
        assertEquals(at.get(), ((List<Object>) doc.get("frames")).size());
        for (Object o : (List<Object>) doc.get("events")) assertTrue(((Number) ((Map<String, Object>) o).get("tick")).intValue() < at.get());
    }

    @Test
    void closeFromThePolicyOrTheFinalTickEnd() {
        Simulation sim = new Simulation(PRISM, SimOptions.defaults().withSeed(7));
        sim.setPolicy("mender", ctx -> {
            if (ctx.tick() >= 200) sim.close("director_abort");
            return new Decision.Hold(null, "watching");
        });
        assertNull(sim.run());
        assertTrue(sim.closeReport().midTick());
        assertEquals(200, sim.closeReport().tick());

        // The natural pattern: a host listener sees finished() and closes inside the last onTickEnd. A recorder registered
        // after it still gets the final frame, and the outcome is the normal one.
        Simulation fin = new Simulation(PRISM, SimOptions.defaults().withSeed(PRISM.seed()));
        fin.addListener(new CombatListener() {
            @Override public void onTickEnd(int tick, WorldView w) { if (fin.finished()) fin.close("match_over"); }
        });
        ReplayRecorder rec = new ReplayRecorder(fin, 100);
        var o = fin.run();
        CloseReport r = fin.closeReport();
        assertNotNull(o);
        assertFalse(r.midTick());
        assertTrue(r.finished());
        assertSame(o, r.outcome());
        assertEquals(Fx.example("prism-choir.replay.json"), JsonWriter.pretty(rec.toJson(), 2));
    }

    @Test
    void reopeningAfterCloseReproducesTheSameRun() throws Exception {
        String golden = Fx.run(PRISM, 7).sim().digest();
        try (Simulation first = new Simulation(PRISM, SimOptions.defaults().withSeed(7))) {
            for (int k = 0; k < 700; k++) first.step();
        }
        Simulation again = new Simulation(PRISM, SimOptions.defaults().withSeed(7));
        again.run();
        assertEquals(golden, again.digest(), "closing one session leaves no shared state behind");
    }

    /** The 200-seed sweep digest from the v1 acceptance run, with close() after every run. */
    @Test
    void sweepAggregateIsUnchangedWhenEveryRunIsClosed() {
        long agg = 0xcbf29ce484222325L;
        for (long seed = 1; seed <= 200; seed++) {
            Simulation s = new Simulation(PRISM, SimOptions.defaults().withSeed(seed).withExplain(false));
            var o = s.run();
            s.close();
            assertEquals(o.digest(), s.closeReport().digest());
            agg = (agg ^ Rng.fnv(seed + ":" + o.digest())) * 0x100000001b3L;
        }
        assertEquals("6ba52da50f82e6ba", String.format("%016x", agg));
    }
}
