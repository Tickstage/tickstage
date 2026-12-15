package studio.combat.ai.bridge;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.api.DecisionTrace;
import studio.combat.ai.api.Limits;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.team.TeamCoordinator;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;
import studio.combat.json.JsonWriter;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.replay.ReplayRecorder;
import studio.combat.sim.Outcome;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

/**
 * 用 combat-ai 档案驱动 combat/core 遭遇：输出标准 studio.replay 回放和 studio.combat.ai.decisions 决策追踪。
 * <pre>run &lt;encounter.json&gt; --profile actor=file.json... [--team team=coord.json]... [--seed N] [--out DIR]</pre>
 */
public final class BridgeMain {
    static final String DEFAULT_TEAM = """
            {"duties":[{"duty":"tank","prefer":["guardian"],"fallback":"highestMaxHp"},{"duty":"healer","prefer":["healer"]}]}""";

    public static void main(String[] args) {
        System.exit(run(args));
    }

    /** 退出码：0 成功；1 输入文件、遭遇或档案有误；2 用法错误。 */
    static int run(String[] args) {
        if (args.length < 2 || !args[0].equals("run")) {
            System.err.println("用法：run <encounter.json> --profile actor=file.json... [--team team=coord.json]... [--seed N] [--out DIR]");
            return 2;
        }
        Path encFile = Path.of(args[1]);
        Map<String, Path> profiles = new TreeMap<>();
        Map<String, Path> teams = new TreeMap<>();
        long seed = 1;
        Path out = Path.of("out-bridge");
        for (int i = 2; i < args.length; i++) {
            String a = args[i], v = i + 1 < args.length ? args[++i] : null;
            if (v == null) { System.err.println("缺少参数值：" + a); return 2; }
            switch (a) {
                case "--profile", "--team" -> {
                    int eq = v.indexOf('=');
                    if (eq <= 0) { System.err.println(a + " 需要 id=文件"); return 2; }
                    (a.equals("--profile") ? profiles : teams).put(v.substring(0, eq), Path.of(v.substring(eq + 1)));
                }
                case "--seed" -> {
                    try { seed = Long.parseLong(v); } catch (NumberFormatException e) { System.err.println("--seed 需要整数：" + v); return 2; }
                }
                case "--out" -> out = Path.of(v);
                default -> { System.err.println("未知参数：" + a); return 2; }
            }
        }
        if (profiles.isEmpty()) { System.err.println("至少需要一个 --profile"); return 2; }
        try {
            return simulate(encFile, profiles, teams, seed, out);
        } catch (IOException | RuntimeException e) {
            System.err.println("错误：" + e.getClass().getSimpleName() + ": " + e.getMessage());
            return 1;
        }
    }

    private static int simulate(Path encFile, Map<String, Path> profiles, Map<String, Path> teams, long seed, Path out)
            throws IOException {

        Encounter enc = EncounterLoader.load(Files.readString(encFile));
        Simulation sim = new Simulation(enc, SimOptions.defaults().withSeed(seed));
        ReplayRecorder rec = new ReplayRecorder(sim, 100);
        Registry reg = Registry.withBuiltins();
        CoreBridge bridge = new CoreBridge(enc, Limits.DEFAULT, reg);
        if (teams.isEmpty()) bridge.team("party", TeamCoordinator.fromJson(J.obj(Json.parse(DEFAULT_TEAM), "team")));
        for (var t : teams.entrySet())
            bridge.team(t.getKey(), TeamCoordinator.fromJson(J.obj(Json.read(t.getValue()), "team")));
        for (var p : profiles.entrySet())
            bridge.attach(sim, p.getKey(), AgentProfile.fromJson(J.obj(Json.read(p.getValue()), "profile"), reg));

        Outcome o = sim.run();
        Files.createDirectories(out);
        Files.writeString(out.resolve("replay.json"), JsonWriter.write(rec.toJson()));
        List<Object> ds = new ArrayList<>();
        for (DecisionTrace t : bridge.traces()) ds.add(t.toJson());
        Json.writeFileCompact(out.resolve("decisions.json"), J.map("format", "studio.combat.ai.decisions", "version", 1,
                "scenario", enc.id(), "seed", seed, "tps", 20, "decisions", ds));
        System.out.printf("遭遇 %s  种子 %d  胜者 %s（%s）  %d tick  digest %s%n", enc.id(), seed, o.winner(), o.reason(),
                o.durationTicks(), o.digest());
        System.out.printf("AI 决策 %d 条，规则拒绝 %d 条（全体）；输出 %s/replay.json（studio.replay）与 decisions.json%n",
                ds.size(), o.rejectionCount(), out);
        return 0;
    }
}
