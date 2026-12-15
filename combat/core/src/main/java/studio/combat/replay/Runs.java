package studio.combat.replay;

import studio.combat.model.Encounter;
import studio.combat.sim.Outcome;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

import java.util.Map;

/** One-call helpers: a light run (no trace, no listeners) or a fully recorded run. */
public final class Runs {
    private Runs() {}

    public static Outcome light(Encounter e, long seed) {
        return new Simulation(e, SimOptions.defaults().withSeed(seed).withExplain(false)).run();
    }

    public static Map<String, Object> recorded(Encounter e, long seed, boolean explain, int checkpointEvery) {
        Simulation sim = new Simulation(e, SimOptions.defaults().withSeed(seed).withExplain(explain));
        ReplayRecorder rec = new ReplayRecorder(sim, checkpointEvery);
        sim.run();
        return rec.toJson();
    }
}
