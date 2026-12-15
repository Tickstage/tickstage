package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.json.JsonWriter;
import studio.combat.model.Encounter;
import studio.combat.replay.Runs;
import studio.combat.sim.Outcome;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

import static org.junit.jupiter.api.Assertions.*;

class DeterminismTest {
    static final Encounter PRISM = Fx.load(Fx.example("prism-choir.encounter.json"));
    static final Encounter BRAMBLE = Fx.load(Fx.example("bramble-gate.encounter.json"));

    @Test
    void sameSeedSameReplayBytes() {
        for (Encounter e : List.of(PRISM, BRAMBLE)) {
            String a = JsonWriter.write(Runs.recorded(e, 11, true, 100));
            String b = JsonWriter.write(Runs.recorded(e, 11, true, 100));
            assertEquals(a, b, e.id() + ": two runs with the same seed must produce byte-identical replays");
        }
    }

    @Test
    void traceDoesNotChangeTheRun() {
        for (long s = 1; s <= 5; s++) {
            Outcome light = Runs.light(PRISM, s);
            Object summary = Runs.recorded(PRISM, s, true, 100).get("summary");
            assertEquals(light.digest(), ((java.util.Map<?, ?>) summary).get("digest"), "recording/explain must not perturb state, seed " + s);
        }
    }

    @Test
    void differentSeedsDiverge() {
        Set<String> digests = new HashSet<>();
        for (long s = 1; s <= 12; s++) digests.add(Runs.light(PRISM, s).digest());
        assertTrue(digests.size() >= 11, "seeds should produce different fights, got " + digests.size() + " distinct digests");
    }

    @Test
    void parallelRunsReproduceSequentialRuns() throws Exception {
        List<String> seq = new ArrayList<>();
        for (long s = 1; s <= 24; s++) seq.add(Runs.light(PRISM, s).digest());
        ExecutorService ex = Executors.newFixedThreadPool(8);
        try {
            List<Future<String>> fs = new ArrayList<>();
            for (long s = 24; s >= 1; s--) {
                long seed = s;
                fs.add(ex.submit(() -> Runs.light(PRISM, seed).digest()));
            }
            List<String> par = new ArrayList<>();
            for (Future<String> f : fs) par.add(0, f.get());
            assertEquals(seq, par, "each run must be reproducible regardless of which thread or order runs it");
        } finally {
            ex.shutdownNow();
        }
    }
}
