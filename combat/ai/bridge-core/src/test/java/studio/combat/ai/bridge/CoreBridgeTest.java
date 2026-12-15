package studio.combat.ai.bridge;

import static org.junit.jupiter.api.Assertions.*;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import org.junit.jupiter.api.Test;
import studio.combat.ai.api.DecisionTrace;
import studio.combat.ai.api.Limits;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.team.TeamCoordinator;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.sim.Outcome;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

/** 在 combat/core 的真实规则下跑 combat-ai 小队（prism-choir 遭遇），核对合法性、确定性与可解释性。 */
class CoreBridgeTest {
    static final Path ROOT = Path.of(System.getProperty("studio.root", "../../.."));
    static final Map<String, String> PARTY = Map.of("warden", "warden.json", "mender", "mender.json",
            "starcaller", "starcaller.json", "binder", "binder.json");

    record Run(Outcome outcome, List<DecisionTrace> traces) {}

    static Encounter encounter() throws Exception {
        return EncounterLoader.load(Files.readString(ROOT.resolve("examples/combat/prism-choir.encounter.json")));
    }

    static Run run(long seed, boolean ai) throws Exception {
        Encounter e = encounter();
        Simulation sim = new Simulation(e, SimOptions.defaults().withSeed(seed));
        CoreBridge bridge = new CoreBridge(e, Limits.DEFAULT, Registry.withBuiltins());
        bridge.team("party", TeamCoordinator.fromJson(J.obj(Json.parse("""
                {"duties":[{"duty":"tank","prefer":["guardian"],"fallback":"highestMaxHp"},{"duty":"healer","prefer":["healer"]}]}"""), "t")));
        if (ai) {
            for (var p : new TreeMap<>(PARTY).entrySet()) {
                Map<String, Object> json = J.obj(Json.read(ROOT.resolve("examples/ai/core-bridge").resolve(p.getValue())), "p");
                bridge.attach(sim, p.getKey(), AgentProfile.fromJson(json, Registry.withBuiltins()));
            }
        }
        return new Run(sim.run(), bridge.traces());
    }

    @Test
    void aiPartyPlaysUnderCoreRulesDeterministicallyAndExplainably() throws Exception {
        Run a = run(11, true), b = run(11, true), base = run(11, false);
        assertEquals(a.outcome().digest(), b.outcome().digest(), "same seed, same run");
        assertEquals(Json.writeCompact(a.traces().stream().map(DecisionTrace::toJson).toList()),
                Json.writeCompact(b.traces().stream().map(DecisionTrace::toJson).toList()));

        Map<String, Integer> perActor = new TreeMap<>();
        Map<String, Map<String, Integer>> options = new TreeMap<>();
        int evades = 0;
        for (DecisionTrace t : a.traces()) {
            perActor.merge(t.actorId(), 1, Integer::sum);
            if (t.chosen() != null) options.computeIfAbsent(t.actorId(), k -> new TreeMap<>()).merge(t.chosen().optionId(), 1, Integer::sum);
            if (t.chosen() != null && t.chosen().optionId().equals("evade_hazard")) {
                evades++;
                assertFalse(((List<?>) t.perception().get("hazards")).isEmpty(), "evasion is explained by a perceived telegraph");
            }
            assertTrue(t.tick() - t.perceivedTick() >= 0);
        }
        assertEquals(PARTY.keySet(), perActor.keySet());
        assertTrue(evades > 0, "party reacts to core telegraphs");
        long rejected = a.outcome().rejections().stream().filter(d -> PARTY.containsKey(actorOf(d))).count();
        int decisions = perActor.values().stream().mapToInt(Integer::intValue).sum();
        System.out.println("[bridge] decisions=" + decisions + " partyRejections=" + rejected + " evades=" + evades);
        System.out.println("[bridge] options=" + options);
        System.out.println("[bridge] ai   outcome: " + summary(a.outcome()));
        System.out.println("[bridge] core outcome: " + summary(base.outcome()));
        if (System.getProperty("bridge.debug") != null) {
            System.out.println("[bridge] ai stats " + a.outcome().stats());
            System.out.println("[bridge] core stats " + base.outcome().stats());
            System.out.println("[bridge] rejections " + a.outcome().rejections());
            for (DecisionTrace t : a.traces()) {
                if (t.actorId().equals(System.getProperty("bridge.actor", "warden")) && t.tick() > 600 && t.tick() < 680) {
                    System.out.println("[trace] " + t.tick() + " " + (t.chosen() == null ? "-" : t.chosen().label()) + " rej="
                            + t.rejected().stream().map(c -> c.label() + ":" + c.rejectReason()).toList());
                }
            }
        }
        assertTrue(rejected <= decisions / 10, "core rejects few of our intents: " + rejected + "/" + decisions);
        assertTrue(options.get("mender").containsKey("mend"));
        assertTrue(options.get("warden").containsKey("slam") || options.get("warden").containsKey("engage"));
        assertTrue(options.get("starcaller").containsKey("bolt"));
        assertTrue(options.get("binder").containsKey("lumen"));
    }

    @Test
    void aiPartyIsCompetitiveAcrossSeeds() throws Exception {
        int aiWins = 0, coreWins = 0;
        double aiBossDmg = 0, coreBossDmg = 0;
        StringBuilder sb = new StringBuilder();
        for (long seed = 1; seed <= 6; seed++) {
            Outcome ai = run(seed, true).outcome(), core = run(seed, false).outcome();
            if ("party".equals(ai.winner())) aiWins++;
            if ("party".equals(core.winner())) coreWins++;
            aiBossDmg += ((Number) ai.stats().get("colossus").get("damageTaken")).doubleValue() / 6;
            coreBossDmg += ((Number) core.stats().get("colossus").get("damageTaken")).doubleValue() / 6;
            sb.append(String.format("seed %d: ai %s/%d  core %s/%d%n", seed, ai.winner(), ai.durationTicks(), core.winner(),
                    core.durationTicks()));
            if (System.getProperty("bridge.debug") != null) {
                sb.append("   ai   ").append(ai.stats()).append('\n').append("   core ").append(core.stats()).append('\n');
            }
        }
        System.out.print("[bridge] seeds\n" + sb);
        System.out.printf("[bridge] wins ai=%d/6 core=%d/6  avg boss damage ai=%.0f core=%.0f%n", aiWins, coreWins, aiBossDmg, coreBossDmg);
        // 档案是首版草稿：只要求在 core 真实规则下打出与内置策略同量级的输出（≥80%），不要求胜率持平
        assertTrue(aiBossDmg >= 0.8 * coreBossDmg, "ai boss damage " + aiBossDmg + " vs core " + coreBossDmg);
    }

    static String actorOf(Object diag) {
        try {
            Object v = diag.getClass().getMethod("actor").invoke(diag);
            return v == null ? "" : v.toString();
        } catch (ReflectiveOperationException e) {
            return diag.toString();
        }
    }

    static String summary(Outcome o) {
        return o.reason() + " winner=" + o.winner() + " ticks=" + o.durationTicks() + " rejections=" + o.rejectionCount()
                + " phases=" + o.phases();
    }
}
