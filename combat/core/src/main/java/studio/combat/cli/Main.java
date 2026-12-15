package studio.combat.cli;

import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.model.Describe;
import studio.combat.model.Diagnostic;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.model.EncounterSchema;
import studio.combat.replay.ReplayDiff;
import studio.combat.replay.ReplaySchema;
import studio.combat.replay.Reports;
import studio.combat.replay.Runs;
import studio.combat.sim.Outcome;

import java.io.IOException;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * studio-combat CLI. Every command prints exactly one JSON document to stdout.
 * Exit codes: 0 ok, 1 invalid input / failed expectation, 2 usage error, 3 I/O error, 4 internal error.
 */
public final class Main {
    private final PrintStream out;

    private Main(PrintStream out) { this.out = out; }

    public static void main(String[] args) {
        PrintStream ps = new PrintStream(System.out, true, StandardCharsets.UTF_8);
        System.exit(new Main(ps).dispatch(args));
    }

    /** Entry point for tests: returns the exit code, writes JSON to {@code out}. */
    public static int run(String[] args, PrintStream out) { return new Main(out).dispatch(args); }

    static final class Usage extends RuntimeException { Usage(String m) { super(m); } }

    private static final class Args {
        final List<String> pos = new ArrayList<>();
        final Map<String, List<String>> opts = new LinkedHashMap<>();

        Args(String[] a, int from, List<String> flags) {
            for (int i = from; i < a.length; i++) {
                String s = a[i];
                if (s.startsWith("--")) {
                    String k = s.substring(2), v = null;
                    int eq = k.indexOf('=');
                    if (eq >= 0) { v = k.substring(eq + 1); k = k.substring(0, eq); }
                    else if (!flags.contains(k)) {
                        if (i + 1 >= a.length) throw new Usage("--" + k + " needs a value");
                        v = a[++i];
                    }
                    opts.computeIfAbsent(k, x -> new ArrayList<>()).add(v == null ? "true" : v);
                } else pos.add(s);
            }
        }

        String opt(String k, String def) { List<String> l = opts.get(k); return l == null ? def : l.get(l.size() - 1); }

        int intOpt(String k, int def, int min) {
            String v = opt(k, null);
            if (v == null) return def;
            try {
                int n = Integer.parseInt(v);
                if (n < min) throw new Usage("--" + k + " must be >= " + min);
                return n;
            } catch (NumberFormatException e) {
                throw new Usage("--" + k + " must be an integer, got \"" + v + "\"");
            }
        }
        List<String> all(String k) { return opts.getOrDefault(k, List.of()); }
        boolean flag(String k) { return opts.containsKey(k); }
        String need(int i, String what) { if (pos.size() <= i) throw new Usage("missing " + what); return pos.get(i); }

        void allow(String... known) {
            for (String k : opts.keySet()) {
                boolean ok = false;
                for (String n : known) if (n.equals(k)) ok = true;
                if (!ok) throw new Usage("unknown option --" + k + "; " + studio.combat.model.Schema.suggest(k, List.of(known)));
            }
        }
    }

    private int dispatch(String[] a) {
        if (a.length == 0 || a[0].equals("help") || a[0].equals("--help")) { print(help()); return 0; }
        try {
            return switch (a[0]) {
                case "validate" -> validate(new Args(a, 1, List.of()));
                case "describe" -> describe(new Args(a, 1, List.of()));
                case "schema" -> schema(new Args(a, 1, List.of()));
                case "simulate" -> simulate(new Args(a, 1, List.of("no-explain", "summary-only")));
                case "sweep" -> sweep(new Args(a, 1, List.of("per-seed")));
                case "diff" -> diff(new Args(a, 1, List.of()));
                default -> throw new Usage("unknown command \"" + a[0] + "\"; " + studio.combat.model.Schema.suggest(a[0],
                        List.of("validate", "describe", "schema", "simulate", "sweep", "diff", "help")));
            };
        } catch (Usage u) {
            print(fail("usage", null, u.getMessage(), "run `help` for the command list"));
            return 2;
        } catch (IOException e) {
            print(fail("io", null, e.toString(), "check the path and permissions"));
            return 3;
        } catch (RuntimeException e) {
            print(fail("internal", null, e.toString(), "this is a bug in studio-combat; please report the command and input"));
            return 4;
        }
    }

    private void print(Object json) { out.print(JsonWriter.pretty(json)); out.flush(); }

    private static Map<String, Object> fail(String code, String path, String msg, String hint) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", false);
        m.put("errors", List.of(Diagnostic.error(code, path, msg, hint).toJson()));
        m.put("warnings", List.of());
        return m;
    }

    private static String read(String p) throws IOException { return Files.readString(Path.of(p), StandardCharsets.UTF_8); }

    /** Loads an encounter or prints diagnostics and returns null. */
    private String inputsFile;

    private Encounter load(String file, List<String> sets, Map<String, Object> report) throws IOException {
        EncounterLoader.Result r = EncounterLoader.check(read(file), sets, inputsFile == null ? null : read(inputsFile));
        report.put("warnings", Reports.diags(r.diagnostics(), false));
        if (r.encounter() == null) {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("ok", false);
            m.put("file", file);
            m.put("errors", Reports.diags(r.diagnostics(), true));
            m.put("warnings", Reports.diags(r.diagnostics(), false));
            print(m);
        }
        return r.encounter();
    }

    // ------------------------------------------------------------------ commands

    private int validate(Args a) throws IOException {
        a.allow("set", "inputs");
        inputsFile = a.opt("inputs", null);
        String file = a.need(0, "file to validate");
        String text = read(file);
        Object tree;
        try { tree = Json.parse(text); } catch (Json.ParseException e) { tree = null; }
        if (tree instanceof Map<?, ?> m && ReplaySchema.FORMAT.equals(m.get("format"))) {
            List<Diagnostic> ds = ReplaySchema.schema().validate(tree);
            Map<String, Object> r = new LinkedHashMap<>();
            r.put("ok", ds.stream().noneMatch(Diagnostic::isError));
            r.put("file", file);
            r.put("format", ReplaySchema.FORMAT);
            r.put("errors", Reports.diags(ds, true));
            r.put("warnings", Reports.diags(ds, false));
            print(r);
            return ds.stream().anyMatch(Diagnostic::isError) ? 1 : 0;
        }
        Map<String, Object> r = new LinkedHashMap<>();
        Encounter e = load(file, a.all("set"), r);
        if (e == null) return 1;
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", true);
        m.put("file", file);
        m.put("format", EncounterSchema.FORMAT);
        m.put("id", e.id());
        m.put("actors", e.actors().size());
        m.put("abilities", e.abilities().size());
        m.put("errors", List.of());
        m.put("warnings", r.get("warnings"));
        print(m);
        return 0;
    }

    private int describe(Args a) throws IOException {
        a.allow("set");
        Map<String, Object> r = new LinkedHashMap<>();
        Encounter e = load(a.need(0, "encounter file"), a.all("set"), r);
        if (e == null) return 1;
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", true);
        m.putAll(Describe.of(e));
        m.put("warnings", r.get("warnings"));
        print(m);
        return 0;
    }

    private int schema(Args a) {
        a.allow();
        String which = a.pos.isEmpty() ? "encounter" : a.pos.get(0);
        switch (which) {
            case "encounter" -> print(EncounterSchema.schema().toJsonSchema("studio.encounter/1", "studio.encounter v1"));
            case "replay" -> print(ReplaySchema.schema().toJsonSchema("studio.replay/1", "studio.replay v1"));
            default -> throw new Usage("schema takes encounter or replay");
        }
        return 0;
    }

    private static long seedOf(Args a, String key, Encounter e) {
        String s = a.opt(key, null);
        if (s == null) return e.seed();
        try { return Long.parseLong(s); } catch (NumberFormatException x) { throw new Usage("--" + key + " must be an integer"); }
    }

    private int simulate(Args a) throws IOException {
        a.allow("seed", "out", "set", "no-explain", "summary-only", "checkpoint-every", "inputs");
        inputsFile = a.opt("inputs", null);
        Map<String, Object> r = new LinkedHashMap<>();
        Encounter e = load(a.need(0, "encounter file"), a.all("set"), r);
        if (e == null) return 1;
        long seed = seedOf(a, "seed", e);
        int cpe = a.intOpt("checkpoint-every", 100, 0);
        long t0 = System.nanoTime();
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", true);
        m.put("id", e.id());
        if (a.flag("summary-only")) {
            Outcome o = Runs.light(e, seed);
            double ms = (System.nanoTime() - t0) / 1e6;
            m.put("outcome", Reports.outcome(o));
            m.put("timing", timing(ms, o.durationTicks()));
        } else {
            Map<String, Object> replay = Runs.recorded(e, seed, !a.flag("no-explain"), cpe);
            double ms = (System.nanoTime() - t0) / 1e6;
            m.put("outcome", replay.get("summary"));
            m.put("timing", timing(ms, ((Number) replay.get("durationTicks")).intValue()));
            String outFile = a.opt("out", null);
            m.put("events", ((List<?>) replay.get("events")).size());
            m.put("frames", ((List<?>) replay.get("frames")).size());
            if (outFile != null) {
                Path p = Path.of(outFile);
                if (p.getParent() != null) Files.createDirectories(p.getParent());
                Files.writeString(p, JsonWriter.pretty(replay, 2), StandardCharsets.UTF_8);
                m.put("replay", outFile);
                m.put("replayBytes", Files.size(p));
            }
        }
        m.put("warnings", r.get("warnings"));
        print(m);
        return 0;
    }

    private static Map<String, Object> timing(double ms, int ticks) {
        Map<String, Object> t = new LinkedHashMap<>();
        t.put("wallMs", Math.round(ms * 100) / 100.0);
        t.put("ticksPerSecond", ms > 0 ? Math.round(ticks / (ms / 1000)) : null);
        t.put("note", "wall-clock timing is informational and excluded from digests");
        return t;
    }

    static List<Long> parseSeeds(String spec) {
        List<Long> seeds = new ArrayList<>();
        for (String part : spec.split(",")) {
            part = part.trim();
            if (part.isEmpty()) continue;
            try {
                int dd = part.indexOf("..");
                if (dd > 0) {
                    long lo = Long.parseLong(part.substring(0, dd)), hi = Long.parseLong(part.substring(dd + 2));
                    if (hi < lo || hi - lo > 1_000_000) throw new Usage("bad seed range " + part);
                    for (long s = lo; s <= hi; s++) seeds.add(s);
                } else seeds.add(Long.parseLong(part));
            } catch (NumberFormatException x) {
                throw new Usage("bad --seeds \"" + spec + "\"; use e.g. 1..200 or 1,5,9");
            }
        }
        if (seeds.isEmpty()) throw new Usage("--seeds is empty");
        return seeds;
    }

    private int sweep(Args a) throws IOException {
        a.allow("seeds", "threads", "save", "out", "expect", "set", "per-seed", "sample", "inputs");
        inputsFile = a.opt("inputs", null);
        Map<String, Object> r = new LinkedHashMap<>();
        Encounter e = load(a.need(0, "encounter file"), a.all("set"), r);
        if (e == null) return 1;
        List<Long> seeds = parseSeeds(a.opt("seeds", "1..50"));
        int threads = a.intOpt("threads", Math.max(1, Runtime.getRuntime().availableProcessors()), 1);
        String save = a.opt("save", "failures");
        String expect = a.opt("expect", null);
        String outDir = a.opt("out", null);
        if (!save.equals("none") && outDir == null) save = "none";
        Sweep.Result res = Sweep.run(e, seeds, threads, expect);
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", true);
        m.put("id", e.id());
        m.putAll(res.summary());
        List<Long> toSave = Sweep.pick(res, save, a.intOpt("sample", 3, 1));
        List<Object> saved = new ArrayList<>();
        for (long s : toSave) {
            Map<String, Object> replay = Runs.recorded(e, s, true, 100);
            Path p = Path.of(outDir, e.id() + ".seed" + s + ".replay.json");
            Files.createDirectories(p.getParent());
            Files.writeString(p, JsonWriter.pretty(replay, 2), StandardCharsets.UTF_8);
            @SuppressWarnings("unchecked") Map<String, Object> sum = (Map<String, Object>) replay.get("summary");
            Map<String, Object> sv = new LinkedHashMap<>();
            sv.put("seed", s);
            sv.put("file", p.toString());
            sv.put("digestMatchesLightRun", sum.get("digest").equals(res.digestOf(s)));
            saved.add(sv);
        }
        m.put("save", save);
        m.put("saved", saved);
        if (a.flag("per-seed")) m.put("perSeed", res.perSeed());
        m.put("warnings", r.get("warnings"));
        print(m);
        return expect != null && res.failures() > 0 ? 1 : 0;
    }

    @SuppressWarnings("unchecked")
    private int diff(Args a) throws IOException {
        a.allow("seed", "seed-b", "set", "set-b", "max");
        String fa = a.need(0, "first file (encounter or replay)");
        String fb = a.pos.size() > 1 ? a.pos.get(1) : fa;
        int max = a.intOpt("max", 12, 1);
        Map<String, Object> ra = replayOf(fa, a, "seed", "set");
        if (ra == null) return 1;
        Map<String, Object> rb = replayOf(fb, a, a.flag("seed-b") ? "seed-b" : "seed", a.flag("set-b") ? "set-b" : (a.pos.size() > 1 ? "set" : "set-b"));
        if (rb == null) return 1;
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", true);
        m.put("a", describeSide(fa, ra));
        m.put("b", describeSide(fb, rb));
        m.putAll(ReplayDiff.diff(ra, rb, max));
        print(m);
        return 0;
    }

    private static Map<String, Object> describeSide(String f, Map<String, Object> r) {
        Map<String, Object> s = new LinkedHashMap<>();
        s.put("source", f);
        s.put("seed", r.get("seed"));
        s.put("durationTicks", r.get("durationTicks"));
        return s;
    }

    @SuppressWarnings("unchecked")
    private Map<String, Object> replayOf(String file, Args a, String seedKey, String setKey) throws IOException {
        String text = read(file);
        Object tree;
        try { tree = Json.parse(text); } catch (Json.ParseException e) { tree = null; }
        if (tree instanceof Map<?, ?> m && ReplaySchema.FORMAT.equals(m.get("format"))) {
            List<Diagnostic> ds = ReplaySchema.schema().validate(m);
            if (ds.stream().anyMatch(Diagnostic::isError)) {
                Map<String, Object> f = new LinkedHashMap<>();
                f.put("ok", false);
                f.put("file", file);
                f.put("errors", Reports.diags(ds, true));
                f.put("warnings", List.of());
                print(f);
                return null;
            }
            return (Map<String, Object>) m;
        }
        Map<String, Object> r = new LinkedHashMap<>();
        Encounter e = load(file, a.all(setKey), r);
        if (e == null) return null;
        return Runs.recorded(e, seedOf(a, seedKey, e), true, 50);
    }

    private static Map<String, Object> help() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("tool", "studio-combat 1.0.0 (studio.encounter v1 -> studio.replay v1)");
        Map<String, Object> c = new LinkedHashMap<>();
        c.put("validate <file> [--set path=value]... [--inputs inputs.json]", "check an encounter (or a replay, detected by format) and list every error with path and hint");
        c.put("describe <encounter> [--set ...]", "compact overview: teams, abilities as effect trees, phases, brains, unused content");
        c.put("schema [encounter|replay]", "JSON Schema generated from the validator's own definitions");
        c.put("simulate <encounter> [--seed N] [--out replay.json] [--no-explain] [--summary-only] [--checkpoint-every N] [--set ...] [--inputs inputs.json]",
                "run one fight; prints outcome and timing; --out writes studio.replay v1; --inputs appends a JSON array of extra inputs");
        c.put("sweep <encounter> --seeds 1..200 [--threads N] [--expect TEAM] [--save none|failures|sample|all --out DIR] [--sample K] [--per-seed] [--set ...] [--inputs f]",
                "batch of light runs (no trace), parallel by run; win/phase/duration/cost statistics; replays saved only for failures or a sample");
        c.put("diff <a> [b] [--seed N] [--seed-b M] [--set ...] [--set-b ...]",
                "first divergent tick between two encounters/replays (or one encounter under two seeds/overrides): actors, fields, events");
        m.put("commands", c);
        m.put("set", "path syntax: key.key[n].key or [id=x] selectors, value parsed as JSON else string; e.g. abilities[id=prism_rain].cooldownTicks=200");
        m.put("exit", "0 ok, 1 invalid input or failed --expect, 2 usage, 3 I/O, 4 internal error");
        return m;
    }
}
