package studio.combat.ai.bridge.runtime;

import java.io.IOException;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.Set;
import studio.combat.sim.Simulation;

public final class StudioAiHost {
    private StudioAiHost() {}

    public record Settings(boolean ledger, int maxKeptRecords, boolean compact, Set<String> actors) {
        public static final Settings LIGHT = new Settings(false, 0, true, null);

        public static Settings debug(int maxKeptRecords) { return new Settings(true, maxKeptRecords, true, null); }

        AiRuntime.Options options() {
            return new AiRuntime.Options(ledger ? AiRuntime.Level.SUMMARY : AiRuntime.Level.NONE, actors, false, false, null,
                    compact, Math.max(0, maxKeptRecords));
        }
    }

    public static RuntimeConfig load(Path config) throws IOException, RuntimeConfig.Invalid {
        return RuntimeConfig.load(config);
    }

    public static Session attach(RuntimeConfig cfg, Simulation sim, Settings s) {
        if (sim.encounter() != cfg.encounter && !sim.encounter().id().equals(cfg.encounter.id()))
            throw new IllegalArgumentException("simulation runs encounter " + sim.encounter().id() + " but the config binds " + cfg.encounter.id());
        if (sim.tick() != 0) throw new IllegalStateException("attach before the first step (simulation is at tick " + sim.tick() + ")");
        return new Session(new AiRuntime(cfg, sim, s.options()));
    }

    public static final class Session {
        private final AiRuntime rt;

        Session(AiRuntime rt) { this.rt = rt; }

        public List<String> aiActors() { return rt.aiActors(); }

        public Map<String, Object> stats() { return rt.statsJson(); }

        public List<Object> notable() { return rt.notableJson(); }

        public List<DecisionRecord> records() { return rt.records(); }

        public void writeLedger(Path file, long seed) throws IOException { rt.writeLedger(file, seed); }

        public void finish() { rt.finish(); }

        public int trackedAgents() { return rt.agentCount(); }
    }
}
