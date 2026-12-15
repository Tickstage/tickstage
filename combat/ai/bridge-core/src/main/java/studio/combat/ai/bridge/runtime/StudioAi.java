package studio.combat.ai.bridge.runtime;

import java.io.IOException;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.json.JsonException;
import studio.combat.json.JsonWriter;
import studio.combat.model.Diagnostic;
import studio.combat.replay.Reports;

/**
 * studio-ai：以 combat/core 为唯一结算源的 AI 运行时命令行。每条命令只向 stdout 写一个 JSON 文档。
 * 退出码：0 成功；1 输入无效（配置/档案/遭遇/指纹不符）；2 用法错误；3 读写失败；4 内部错误（含检测到不确定性）。
 */
public final class StudioAi {
    static final List<String> COMMANDS = List.of("run", "sweep", "explain", "whatif", "validate", "help");

    private final PrintStream out;

    private StudioAi(PrintStream out) { this.out = out; }

    public static void main(String[] args) {
        PrintStream json = new PrintStream(System.out, true, StandardCharsets.UTF_8);
        System.setOut(new PrintStream(System.err, true, StandardCharsets.UTF_8));
        System.exit(new StudioAi(json).dispatch(args));
    }

    /** 测试入口：返回退出码，JSON 写到 out。 */
    public static int run(String[] args, PrintStream out) { return new StudioAi(out).dispatch(args); }

    static final class Usage extends RuntimeException { Usage(String m) { super(m); } }

    static final class Failure extends RuntimeException {
        final int code;
        final List<Diagnostic> errors, warnings;

        Failure(int code, List<Diagnostic> errors, List<Diagnostic> warnings) {
            super(errors.isEmpty() ? "failure" : errors.get(0).message());
            this.code = code;
            this.errors = errors;
            this.warnings = warnings;
        }
    }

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

        long longOpt(String k, long def) {
            String v = opt(k, null);
            if (v == null) return def;
            try { return Long.parseLong(v); } catch (NumberFormatException e) { throw new Usage("--" + k + " must be an integer, got \"" + v + "\""); }
        }

        int intOpt(String k, int def, int min) {
            long v = longOpt(k, def);
            if (v < min || v > Integer.MAX_VALUE) throw new Usage("--" + k + " must be >= " + min);
            return (int) v;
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

        Set<String> actors() {
            String v = opt("actors", opt("actor", null));
            if (v == null) return null;
            Set<String> s = new LinkedHashSet<>();
            for (String x : v.split(",")) if (!x.isBlank()) s.add(x.trim());
            return s;
        }
    }

    private int dispatch(String[] a) {
        String cmd = a.length == 0 ? "help" : a[0];
        try {
            return switch (cmd) {
                case "help", "--help", "-h" -> {
                    Map<String, Object> h = help();
                    if (a.length > 0) { print(h); yield 0; }
                    // 没给命令是用法错误：仍附上帮助，但 ok=false 与退出码 2 一致
                    h.put("ok", false);
                    h.put("exitCode", 2);
                    h.put("errors", List.of(Diagnostic.error("usage", null, "missing command", "one of " + COMMANDS).toJson()));
                    print(h);
                    yield 2;
                }
                case "run" -> run(new Args(a, 1, List.of("traces")));
                case "sweep" -> sweep(new Args(a, 1, List.of("per-seed")));
                case "explain" -> explain(new Args(a, 1, List.of("traces")));
                case "whatif", "diff" -> whatif(new Args(a, 1, List.of()));
                case "validate" -> validate(new Args(a, 1, List.of()));
                default -> throw new Usage("unknown command \"" + cmd + "\"; " + studio.combat.model.Schema.suggest(cmd, COMMANDS));
            };
        } catch (Usage u) {
            print(fail(cmd, 2, List.of(Diagnostic.error("usage", null, u.getMessage(), "run `studio-ai help` for commands and options")), List.of()));
            return 2;
        } catch (Failure f) {
            print(fail(cmd, f.code, f.errors, f.warnings));
            return f.code;
        } catch (NoSuchFileException e) {
            print(fail(cmd, 3, List.of(Diagnostic.error("io", e.getFile(), "file not found: " + e.getFile(), "relative paths resolve against the current directory")), List.of()));
            return 3;
        } catch (IOException e) {
            print(fail(cmd, 3, List.of(Diagnostic.error("io", null, e.toString(), "check the path and permissions")), List.of()));
            return 3;
        } catch (RuntimeException e) {
            print(fail(cmd, 4, List.of(Diagnostic.error("internal", null, e.toString(), "a bug in studio-ai; report the command and inputs")), List.of()));
            return 4;
        } catch (OutOfMemoryError | StackOverflowError e) {
            print(fail(cmd, 4, List.of(Diagnostic.error("resource_exhausted", null, e.toString(),
                    "record less (--record summary/none, --actors a,b, drop --traces) or raise the heap via STUDIO_AI_JAVA_OPTS=-Xmx...")), List.of()));
            return 4;
        }
    }

    private void print(Object json) {
        out.print(Json.write(json));
        out.print('\n');
        out.flush();
    }

    private static Map<String, Object> fail(String cmd, int exit, List<Diagnostic> errors, List<Diagnostic> warnings) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", false);
        m.put("command", cmd);
        m.put("exitCode", exit);
        m.put("errors", Reports.diags(errors, true));
        List<Object> w = new ArrayList<>(Reports.diags(warnings, false));
        m.put("warnings", w);
        return m;
    }

    private static Map<String, Object> help() {
        return J.map("ok", true, "command", "help", "tool", "studio-ai",
                "summary", "AI runtime over combat/core: profiles drive actors, core settles every action. One JSON document on stdout.",
                "exitCodes", J.map("0", "ok", "1", "invalid input (config/profile/encounter/fingerprint)", "2", "usage",
                        "3", "I/O", "4", "internal (incl. nondeterminism)", "5", "launcher could not build or find Java 21"),
                "commands", J.map(
                        "validate", "validate <config.json> [--set S=V]...",
                        "run", "run <config.json> [--seed N] [--record none|summary|full] [--actors a,b] [--traces] [--track ability1,ability2] "
                                + "[--out DIR] [--set S=V]...",
                        "sweep", "sweep <config.json> --seeds 1..200 [--threads N] [--baseline core|none] [--expect TEAM] [--per-seed] "
                                + "[--save none|typical|failures|seeds:1,7] [--track ability1,ability2] [--out DIR] [--set S=V]...",
                        "explain", "explain <config.json> --seed N [--actor X] [--tick T | --from A --to B] [--outcome rejected,interrupted] "
                                + "[--limit N] [--traces]   |   explain --ledger decisions.json [--config C] [filters]",
                        "whatif", "whatif <config.json> --seed N (--set S=V... | --against other.json) [--mode rerun|observation --actor X --tick T] [--max N]",
                        "diff", "alias of whatif (usually with --against other.json)"),
                "set", "S = <actor|template>[@phase].<path> or team:<team>.<path>; list elements by id (options.mend.weight) or index",
                "docs", "docs/ai-runtime.md");
    }

    // ------------------------------------------------------------------ helpers

    private static List<RuntimeConfig.Patch> patches(Args a) {
        List<RuntimeConfig.Patch> l = new ArrayList<>();
        for (String s : a.all("set")) {
            try { l.add(RuntimeConfig.Patch.parse(s)); } catch (IllegalArgumentException e) { throw new Usage(e.getMessage()); }
        }
        return l;
    }

    private static RuntimeConfig load(String file, List<RuntimeConfig.Patch> patches) throws IOException {
        try {
            return RuntimeConfig.load(Path.of(file), patches);
        } catch (RuntimeConfig.Invalid e) {
            throw new Failure(1, e.errors, e.warnings);
        }
    }

    private static AiRuntime.Level level(String s) {
        return switch (s) {
            case "none" -> AiRuntime.Level.NONE;
            case "summary" -> AiRuntime.Level.SUMMARY;
            case "full" -> AiRuntime.Level.FULL;
            default -> throw new Usage("--record must be none, summary or full");
        };
    }

    private static Map<String, Object> head(RuntimeConfig cfg, String cmd, String mode) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", true);
        m.put("command", cmd);
        if (mode != null) m.put("mode", mode);
        m.put("config", cfg.id);
        m.put("encounter", cfg.encounter.id());
        m.put("fingerprint", cfg.fingerprintJson());
        return m;
    }

    private static void unknownActors(RuntimeConfig cfg, Set<String> actors) {
        if (actors == null) return;
        Set<String> known = new LinkedHashSet<>(cfg.actors.keySet());
        for (String a : actors) {
            boolean summon = a.contains(".") && cfg.templates.keySet().stream().anyMatch(t -> a.contains("." + t + "."));
            if (!known.contains(a) && !summon)
                throw new Failure(1, List.of(Diagnostic.error("unknown_actor", "--actor " + a, "no actor \"" + a + "\" in " + cfg.encounter.id(),
                        studio.combat.model.Schema.suggest(a, new ArrayList<>(known)) + "; summons look like owner.template.N")), List.of());
        }
    }

    private static Map<String, Object> trimOutcome(studio.combat.sim.Outcome o) {
        Map<String, Object> m = Reports.outcome(o);
        List<?> rj = (List<?>) m.get("rejections");
        if (rj.size() > 20) m.put("rejections", new ArrayList<>(rj.subList(0, 20)));
        return m;
    }

    // ------------------------------------------------------------------ commands

    private int validate(Args a) throws IOException {
        a.allow("set");
        RuntimeConfig cfg = load(a.need(0, "config file"), patches(a));
        Map<String, Object> m = head(cfg, "validate", null);
        m.put("seed", cfg.seed);
        m.put("bindings", cfg.bindingsJson());
        m.put("errors", List.of());
        m.put("warnings", Reports.diags(cfg.warnings, false));
        print(m);
        return 0;
    }

    private int run(Args a) throws IOException {
        a.allow("seed", "record", "actors", "actor", "traces", "out", "set", "track");
        RuntimeConfig cfg = load(a.need(0, "config file"), patches(a));
        List<String> track = track(a, cfg);
        long seed = a.longOpt("seed", cfg.seed);
        AiRuntime.Level level = level(a.opt("record", "summary"));
        Set<String> actors = a.actors();
        unknownActors(cfg, actors);
        Path outDir = a.opt("out", null) == null ? null : Path.of(a.opt("out", null));
        AbilityTracker tr = track.isEmpty() ? null : new AbilityTracker(cfg.encounter, track);
        Runner.RunResult r = Runner.run(cfg, seed, new AiRuntime.Options(level, actors, a.flag("traces"), false, null),
                level == AiRuntime.Level.FULL && outDir != null, tr);
        Map<String, Object> m = head(cfg, "run", "full_run");
        m.put("seed", seed);
        m.put("record", level.name().toLowerCase());
        m.put("bindings", cfg.bindingsJson());
        m.put("outcome", trimOutcome(r.outcome()));
        m.put("ai", r.rt().statsJson());
        m.put("notable", r.rt().notableJson());
        if (tr != null) m.put("tracked", J.map("abilities", track, "perRun", tr.perRun(), "timeline", tr.timeline()));
        m.put("ms", Math.round(r.ms()));
        Map<String, Object> files = new LinkedHashMap<>();
        if (outDir != null) {
            Files.createDirectories(outDir);
            if (level != AiRuntime.Level.NONE) {
                Path p = outDir.resolve("decisions.json");
                r.rt().writeLedger(p, seed);
                files.put("ledger", p.toString());
            }
            if (r.replay() != null) {
                Path p = outDir.resolve("replay.json");
                Files.writeString(p, JsonWriter.write(r.replay()), StandardCharsets.UTF_8);
                files.put("replay", p.toString());
            }
        }
        m.put("files", files);
        m.put("warnings", Reports.diags(cfg.warnings, false));
        if (outDir != null) {
            Path p = outDir.resolve("summary.json");
            files.put("summary", p.toString());
            Json.writeFile(p, m);
        }
        print(m);
        return 0;
    }

    static List<Long> seeds(String spec) {
        List<Long> out = new ArrayList<>();
        try {
            for (String part : spec.split(",")) {
                part = part.trim();
                int dots = part.indexOf("..");
                if (dots >= 0) {
                    long lo = Long.parseLong(part.substring(0, dots)), hi = Long.parseLong(part.substring(dots + 2));
                    if (hi < lo) throw new Usage("--seeds range " + part + " is empty");
                    if (hi - lo > 100000) throw new Usage("--seeds range too large (max 100001 seeds)");
                    for (long s = lo; s <= hi; s++) out.add(s);
                } else out.add(Long.parseLong(part));
            }
        } catch (NumberFormatException e) {
            throw new Usage("--seeds must look like 1..200 or 1,5,9, got \"" + spec + "\"");
        }
        if (out.size() > 100001) throw new Usage("too many seeds");
        return out;
    }

    /** --track a,b：要追踪施放时刻的技能；必须是遭遇里的技能（否则 unknown_ability，退出码 1）。 */
    private static List<String> track(Args a, RuntimeConfig cfg) {
        List<String> out = new ArrayList<>();
        for (String t : a.opt("track", "").split(",")) {
            t = t.trim();
            if (t.isEmpty()) continue;
            if (!cfg.encounter.abilities().containsKey(t))
                throw new Failure(1, List.of(Diagnostic.error("unknown_ability", "--track", "encounter " + cfg.encounter.id()
                        + " has no ability \"" + t + "\"", studio.combat.model.Schema.suggest(t, new ArrayList<>(cfg.encounter.abilities().keySet())))),
                        List.of());
            out.add(t);
        }
        return out;
    }

    private int sweep(Args a) throws IOException {
        a.allow("seeds", "threads", "baseline", "expect", "per-seed", "save", "out", "set", "track");
        RuntimeConfig cfg = load(a.need(0, "config file"), patches(a));
        List<String> track = track(a, cfg);
        List<Long> seeds = seeds(a.opt("seeds", "1..50"));
        int threads = a.intOpt("threads", Math.max(1, Math.min(8, Runtime.getRuntime().availableProcessors())), 1);
        String base = a.opt("baseline", "core");
        if (!base.equals("core") && !base.equals("none")) throw new Usage("--baseline must be core or none");
        String save = a.opt("save", "none");
        Path outDir = a.opt("out", null) == null ? null : Path.of(a.opt("out", null));
        if (!save.equals("none") && outDir == null) throw new Usage("--save " + save + " needs --out DIR");
        if (!save.equals("none") && !save.equals("typical") && !save.equals("failures") && !save.startsWith("seeds:"))
            throw new Usage("--save must be none, typical, failures or seeds:1,7");
        Runner.resetPeaks();
        long t0 = System.nanoTime();
        List<Runner.SeedRow> rows = Runner.sweep(cfg, seeds, threads, base.equals("core"), a.opt("expect", null), track);
        double wall = (System.nanoTime() - t0) / 1e6;
        Map<String, Object> mem = Runner.memory();
        Map<String, Object> m = head(cfg, "sweep", "full_run_per_seed");
        m.put("seeds", seeds.size() <= 20 ? seeds : seeds.get(0) + ".." + seeds.get(seeds.size() - 1) + " (" + seeds.size() + ")");
        m.put("threads", threads);
        m.put("record", "none (aggregates only; per-run memory independent of decision count)");
        m.putAll(Runner.summarize(rows, base.equals("core")));
        int failures = 0;
        for (Runner.SeedRow r : rows) if (r.failed()) failures++;
        m.put("expect", a.opt("expect", null));
        m.put("failures", failures);
        double ms = 0;
        for (Runner.SeedRow r : rows) ms += r.ms();
        m.put("cost", J.map("wallMs", Math.round(wall), "meanAiRunMs", Math.round(ms / rows.size() * 10) / 10.0,
                "memory", mem, "note", "wall-clock and memory are excluded from aggregateDigest"));
        if (!track.isEmpty()) {
            List<List<AbilityTracker.Cast>> runs = new ArrayList<>();
            for (Runner.SeedRow r : rows) runs.add(r.tracked());
            m.put("tracked", AbilityTracker.summarize(track, AbilityTracker.coreGates(cfg.encounter), runs));
        }
        if (a.flag("per-seed")) m.put("perSeed", Runner.perSeed(rows));

        Map<Long, String> pick = new LinkedHashMap<>();
        if (save.equals("typical")) pick.putAll(Runner.typical(rows));
        else if (save.equals("failures")) { for (Runner.SeedRow r : rows) if (r.failed() && pick.size() < 5) pick.put(r.seed(), "failed"); }
        else if (save.startsWith("seeds:")) for (long s : seeds(save.substring(6))) pick.put(s, "requested");
        List<Object> saved = new ArrayList<>();
        for (var e : pick.entrySet()) {
            long s = e.getKey();
            Runner.RunResult r = Runner.run(cfg, s, new AiRuntime.Options(AiRuntime.Level.FULL, null, false, false, null), true);
            String expected = null;
            for (Runner.SeedRow row : rows) if (row.seed() == s) expected = row.ai().digest();
            if (expected != null && !expected.equals(r.outcome().digest()))
                throw new Failure(4, List.of(Diagnostic.error("nondeterminism", "seed " + s, "recorded rerun digest " + r.outcome().digest()
                        + " != sweep digest " + expected, "recording must not change decisions; this is a bug")), List.of());
            Path dir = outDir.resolve("seed-" + s);
            Files.createDirectories(dir);
            r.rt().writeLedger(dir.resolve("decisions.json"), s);
            Files.writeString(dir.resolve("replay.json"), JsonWriter.write(r.replay()), StandardCharsets.UTF_8);
            Map<String, Object> sum = J.map("seed", s, "why", e.getValue(), "outcome", trimOutcome(r.outcome()), "ai", r.rt().statsJson(),
                    "notable", r.rt().notableJson());
            Json.writeFile(dir.resolve("summary.json"), sum);
            saved.add(J.map("seed", s, "why", e.getValue(), "digest", r.outcome().digest(), "digestMatchesSweep", expected == null ? null : true,
                    "dir", dir.toString()));
        }
        m.put("saved", saved);
        m.put("warnings", Reports.diags(cfg.warnings, false));
        if (outDir != null) {
            Files.createDirectories(outDir);
            Json.writeFile(outDir.resolve("sweep.json"), m);
        }
        print(m);
        return 0;
    }

    @SuppressWarnings("unchecked")
    private int explain(Args a) throws IOException {
        a.allow("seed", "actor", "actors", "tick", "from", "to", "outcome", "limit", "traces", "ledger", "config", "set");
        Set<String> actors = a.actors();
        int limit = a.intOpt("limit", 20, 1);
        Integer tick = a.opt("tick", null) == null ? null : a.intOpt("tick", 0, 0);
        int from = a.intOpt("from", 0, 0), to = a.intOpt("to", Integer.MAX_VALUE, 0);
        Set<String> outcomes = a.opt("outcome", null) == null ? null : new LinkedHashSet<>(List.of(a.opt("outcome", null).split(",")));
        List<Map<String, Object>> recs = new ArrayList<>();
        Map<String, Object> m;
        if (a.opt("ledger", null) != null) {
            if (!a.pos.isEmpty()) throw new Usage("explain --ledger takes no positional config; use --config to check it");
            Map<String, Object> led = J.obj(Json.read(Path.of(a.opt("ledger", null))), "ledger");
            if (!AiRuntime.LEDGER_FORMAT.equals(led.get("format")))
                throw new Failure(1, List.of(Diagnostic.error("ledger_format", a.opt("ledger", null), "not a " + AiRuntime.LEDGER_FORMAT + " file",
                        "pass decisions.json written by run --out or sweep --save")), List.of());
            Map<String, Object> fp = J.objOr(led, "fingerprint");
            if (a.opt("config", null) != null) {
                RuntimeConfig cfg = load(a.opt("config", null), patches(a));
                if (!cfg.fingerprint.equals(fp.get("combined")))
                    throw new Failure(1, List.of(Diagnostic.error("fingerprint_mismatch", a.opt("ledger", null), "ledger was produced from fingerprint "
                            + fp.get("combined") + " but " + cfg.file + " is " + cfg.fingerprint, "config, encounter or a profile changed since the "
                            + "ledger was written; rerun with `explain <config> --seed N`")), List.of());
            }
            for (Object o : J.arrOr(led, "records")) recs.add((Map<String, Object>) o);
            m = new LinkedHashMap<>();
            m.put("ok", true);
            m.put("command", "explain");
            m.put("mode", "ledger");
            m.put("config", led.get("config"));
            m.put("encounter", led.get("encounter"));
            m.put("fingerprint", fp);
            m.put("seed", led.get("seed"));
        } else {
            RuntimeConfig cfg = load(a.need(0, "config file (or --ledger FILE)"), patches(a));
            unknownActors(cfg, actors);
            long seed = a.longOpt("seed", cfg.seed);
            Runner.RunResult r = Runner.run(cfg, seed, new AiRuntime.Options(AiRuntime.Level.SUMMARY, actors, a.flag("traces"), false, null), false);
            for (DecisionRecord d : r.rt().records()) recs.add(d.toJson(a.flag("traces")));
            m = head(cfg, "explain", "full_rerun");
            m.put("seed", seed);
            m.put("outcome", Runner.outcome(r.outcome()));
        }
        List<Object> hit = new ArrayList<>();
        String note = null;
        List<Map<String, Object>> filtered = new ArrayList<>();
        for (Map<String, Object> r : recs) {
            if (actors != null && !actors.contains(r.get("actor"))) continue;
            if (outcomes != null && !outcomes.contains(r.get("outcome"))) continue;
            int t = ((Number) r.get("tick")).intValue();
            if (t < from || t > to) continue;
            filtered.add(r);
        }
        if (tick != null) {
            List<Map<String, Object>> exact = new ArrayList<>();
            for (Map<String, Object> r : filtered) if (((Number) r.get("tick")).intValue() == tick) exact.add(r);
            if (exact.isEmpty()) {
                Map<String, Object> best = null;
                for (Map<String, Object> r : filtered) if (((Number) r.get("tick")).intValue() <= tick) best = r;
                if (best != null) exact.add(best);
                note = "no decision exactly at tick " + tick + "; showing the latest one before it";
            }
            filtered = exact;
        }
        for (Map<String, Object> r : filtered) { if (hit.size() >= limit) break; hit.add(r); }
        m.put("filters", J.map("actors", actors == null ? null : new ArrayList<>(actors), "tick", tick, "from", from == 0 ? null : from,
                "to", to == Integer.MAX_VALUE ? null : to, "outcome", outcomes == null ? null : new ArrayList<>(outcomes), "limit", limit));
        m.put("matched", filtered.size());
        if (note != null) m.put("note", note);
        m.put("legend", J.map("plan", "what the policy selected on the frame of perceivedTick (intent only)",
                "verdict", "core accepted/rejected the submitted intent (code and message from core)",
                "execution", "windup/charge/release or interrupt with reason and stage", "effects", "hits/heals/shields that actually landed; "
                        + "links.exact = tied by projectile/telegraph id or same-tick release, links.inferred = latest release of that ability",
                "outcome", "rejected | interrupted | landed | released_no_effect | released_cancelled | unfinished | moved | held"));
        m.put("records", hit);
        print(m);
        return 0;
    }

    private int whatif(Args a) throws IOException {
        a.allow("seed", "set", "against", "mode", "actor", "tick", "max");
        String file = a.need(0, "config file");
        List<RuntimeConfig.Patch> ps = patches(a);
        if (ps.isEmpty() && a.opt("against", null) == null) throw new Usage("whatif needs --set S=V (one or more) or --against other.json");
        RuntimeConfig base = load(file, List.of());
        RuntimeConfig variant = a.opt("against", null) != null ? load(a.opt("against", null), ps) : load(file, ps);
        if (!base.encounterHash.equals(variant.encounterHash))
            throw new Failure(1, List.of(Diagnostic.error("encounter_mismatch", a.opt("against", null), "the two configs settle different encounters ("
                    + base.encounter.id() + " vs " + variant.encounter.id() + "); whatif compares AI settings on one encounter",
                    "use studio-combat diff for encounter changes")), List.of());
        long seed = a.longOpt("seed", base.seed);
        String mode = a.opt("mode", "rerun");
        Map<String, Object> m = head(base, "whatif", null);
        m.put("seed", seed);
        m.put("variantConfig", J.map("source", a.opt("against", file), "set", a.all("set"), "fingerprint", variant.fingerprintJson()));
        switch (mode) {
            case "rerun" -> m.putAll(Runner.lockstep(base, variant, seed, a.intOpt("max", 8, 1)));
            case "observation" -> {
                String actor = a.opt("actor", null);
                if (actor == null || a.opt("tick", null) == null) throw new Usage("--mode observation needs --actor X --tick T");
                unknownActors(base, Set.of(actor));
                Map<String, Object> r = Runner.recompute(base, variant, seed, actor, a.intOpt("tick", 0, 0), ps);
                if (r == null)
                    throw new Failure(1, List.of(Diagnostic.error("no_decision", "--actor " + actor, actor + " made no AI decision at or after tick "
                            + a.opt("tick", null) + " (dead, core-bound, or the fight ended)", "pick another tick; explain lists decisions")), List.of());
                m.putAll(r);
            }
            default -> throw new Usage("--mode must be rerun or observation");
        }
        m.put("modes", J.map("full_rerun", "both configs replayed from tick 0 with the same seed; every downstream consequence is settled by core",
                "observation_recompute", "one recorded observation re-scored with the variant profile and the same RNG seed; world frozen, no consequences"));
        print(m);
        return 0;
    }
}
