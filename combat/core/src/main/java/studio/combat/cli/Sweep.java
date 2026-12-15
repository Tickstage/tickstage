package studio.combat.cli;

import studio.combat.model.Encounter;
import studio.combat.replay.Runs;
import studio.combat.sim.Outcome;
import studio.combat.sim.Rng;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

/** Parallel batch of light runs. Results are reported in seed order, independent of thread scheduling. */
final class Sweep {
    private Sweep() {}

    record Run(long seed, Outcome outcome, double ms, boolean failed) {}

    record Result(List<Run> runs, String expect, int threads) {
        int failures() { int n = 0; for (Run r : runs) if (r.failed) n++; return n; }

        String digestOf(long seed) { for (Run r : runs) if (r.seed == seed) return r.outcome.digest(); return null; }

        List<Object> perSeed() {
            List<Object> l = new ArrayList<>();
            for (Run r : runs) {
                Map<String, Object> m = new LinkedHashMap<>();
                m.put("seed", r.seed);
                m.put("winner", r.outcome.winner());
                m.put("reason", r.outcome.reason());
                m.put("durationTicks", r.outcome.durationTicks());
                m.put("phases", r.outcome.phases());
                m.put("digest", r.outcome.digest());
                m.put("failed", r.failed);
                m.put("ms", Math.round(r.ms * 100) / 100.0);
                l.add(m);
            }
            return l;
        }

        Map<String, Object> summary() {
            Map<String, Object> m = new LinkedHashMap<>();
            int n = runs.size();
            m.put("runs", n);
            m.put("threads", threads);
            Map<String, Integer> winners = new TreeMap<>(), reasons = new TreeMap<>();
            Map<String, Integer> phaseReach = new TreeMap<>();
            List<Integer> dur = new ArrayList<>();
            List<Double> ms = new ArrayList<>();
            long ticks = 0;
            long agg = 0xcbf29ce484222325L;
            for (Run r : runs) {
                Outcome o = r.outcome;
                winners.merge(o.winner() == null ? "(none)" : o.winner(), 1, Integer::sum);
                reasons.merge(o.reason(), 1, Integer::sum);
                for (Map.Entry<String, String> e : o.phases().entrySet()) phaseReach.merge(e.getKey() + ":" + e.getValue(), 1, Integer::sum);
                dur.add(o.durationTicks());
                ms.add(r.ms);
                ticks += o.durationTicks();
                agg = (agg ^ Rng.fnv(r.seed + ":" + o.digest())) * 0x100000001b3L;
            }
            m.put("winners", winners);
            Map<String, Object> rate = new TreeMap<>();
            for (Map.Entry<String, Integer> e : winners.entrySet()) rate.put(e.getKey(), Math.round(1000.0 * e.getValue() / n) / 1000.0);
            m.put("winRate", rate);
            m.put("reasons", reasons);
            m.put("finalPhaseReached", phaseReach);
            dur.sort(Integer::compare);
            Map<String, Object> d = new LinkedHashMap<>();
            d.put("min", dur.get(0));
            d.put("p50", dur.get(n / 2));
            d.put("p90", dur.get(Math.min(n - 1, (int) (n * 0.9))));
            d.put("max", dur.get(n - 1));
            d.put("mean", Math.round(10.0 * ticks / n) / 10.0);
            m.put("durationTicks", d);
            ms.sort(Double::compare);
            double total = 0;
            for (double x : ms) total += x;
            Map<String, Object> c = new LinkedHashMap<>();
            c.put("meanMsPerRun", Math.round(100 * total / n) / 100.0);
            c.put("p50MsPerRun", Math.round(100 * ms.get(n / 2)) / 100.0);
            c.put("maxMsPerRun", Math.round(100 * ms.get(n - 1)) / 100.0);
            c.put("ticksPerSecondPerThread", total > 0 ? Math.round(ticks / (total / 1000)) : null);
            c.put("note", "wall-clock; excluded from aggregateDigest");
            m.put("cost", c);
            m.put("expect", expect);
            m.put("failures", failures());
            List<Long> fs = new ArrayList<>();
            for (Run r : runs) if (r.failed) fs.add(r.seed);
            m.put("failedSeeds", fs.size() > 200 ? fs.subList(0, 200) : fs);
            m.put("aggregateDigest", String.format("%016x", agg));
            return m;
        }
    }

    static Result run(Encounter e, List<Long> seeds, int threads, String expect) {
        ExecutorService ex = Executors.newFixedThreadPool(Math.max(1, threads));
        try {
            List<Future<Run>> fs = new ArrayList<>();
            for (long s : seeds)
                fs.add(ex.submit(() -> {
                    long t0 = System.nanoTime();
                    Outcome o = Runs.light(e, s);
                    double ms = (System.nanoTime() - t0) / 1e6;
                    boolean failed = o.reason().equals("timeout") || (expect != null && !expect.equals(o.winner()));
                    return new Run(s, o, ms, failed);
                }));
            List<Run> runs = new ArrayList<>();
            for (Future<Run> f : fs) runs.add(f.get());
            return new Result(runs, expect, threads);
        } catch (Exception x) {
            throw new IllegalStateException(x);
        } finally {
            ex.shutdownNow();
        }
    }

    static List<Long> pick(Result r, String mode, int sample) {
        List<Long> out = new ArrayList<>();
        switch (mode) {
            case "none" -> {}
            case "all" -> { for (Run x : r.runs) out.add(x.seed); }
            case "sample" -> {
                int n = r.runs.size();
                for (int k = 0; k < Math.min(sample, n); k++) out.add(r.runs.get((int) ((long) k * n / Math.min(sample, n))).seed);
            }
            case "failures" -> { for (Run x : r.runs) if (x.failed && out.size() < sample) out.add(x.seed); }
            default -> throw new Main.Usage("--save must be none, failures, sample or all");
        }
        return out;
    }
}
