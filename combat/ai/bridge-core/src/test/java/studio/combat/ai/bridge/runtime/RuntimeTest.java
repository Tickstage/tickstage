package studio.combat.ai.bridge.runtime;

import static org.junit.jupiter.api.Assertions.*;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.junit.jupiter.api.Test;
import studio.combat.ai.api.Limits;
import studio.combat.ai.bridge.CoreBridge;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.team.TeamCoordinator;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;
import studio.combat.model.Diagnostic;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.replay.ReplaySchema;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

/** studio-ai 运行时：core 结算一致性、决策生命周期、低内存批测、阶段/召唤/强制目标、配置校验与 CLI 契约。 */
class RuntimeTest {
    static final Path ROOT = Path.of(System.getProperty("studio.root", "../../.."));
    static final Path RT = ROOT.resolve("examples/ai/runtime");
    static final Path OUT = Path.of("target", "runtime-test");

    static RuntimeConfig cfg(String name) throws Exception { return RuntimeConfig.load(RT.resolve(name)); }

    static Runner.RunResult run(RuntimeConfig c, long seed, AiRuntime.Level l) {
        return Runner.run(c, seed, new AiRuntime.Options(l, null, false, false, null), false);
    }

    static DecisionRecord find(List<DecisionRecord> rs, String actor, int tick) {
        for (DecisionRecord r : rs) if (r.actor.equals(actor) && r.tick == tick) return r;
        return null;
    }

    /** 旧 BridgeMain 的做法：CoreBridge + 默认 party 分工 + core-bridge 档案。 */
    static String legacyDigest(long seed) throws Exception {
        Encounter e = EncounterLoader.load(Files.readString(ROOT.resolve("examples/combat/prism-choir.encounter.json")));
        Simulation sim = new Simulation(e, SimOptions.defaults().withSeed(seed));
        CoreBridge b = new CoreBridge(e, Limits.DEFAULT, Registry.withBuiltins());
        b.team("party", TeamCoordinator.fromJson(J.obj(Json.parse("""
                {"duties":[{"duty":"tank","prefer":["guardian"],"fallback":"highestMaxHp"},{"duty":"healer","prefer":["healer"]}]}"""), "t")));
        for (String id : List.of("binder", "mender", "starcaller", "warden"))
            b.attach(sim, id, AgentProfile.fromJson(J.obj(Json.read(ROOT.resolve("examples/ai/core-bridge/" + id + ".json")), "p"),
                    Registry.withBuiltins()));
        return sim.run().digest();
    }

    @Test
    void staleHealIsRecordedAsCoreRejectionWithClaimReleasedAndSettlementUnchanged() throws Exception {
        RuntimeConfig c = cfg("prism-choir.legacy-profiles.runtime.json");
        Runner.RunResult r = run(c, 11, AiRuntime.Level.SUMMARY);
        assertEquals(legacyDigest(11), r.outcome().digest(), "same profiles settle exactly like the legacy bridge");

        DecisionRecord m = find(r.rt().records(), "mender", 1232);
        assertNotNull(m);
        assertEquals("mend@warden", m.label);
        assertEquals(1226, m.perceivedTick);
        assertEquals("rejected", m.verdict());
        assertEquals("invalid_target", m.code());
        assertEquals("rejected", m.outcome());
        assertEquals("rejected:invalid_target", m.claimRelease);
        assertEquals("stale_perception", m.diagnosis.get("kind"));
        assertEquals(1228, m.diagnosis.get("targetDiedAtTick"));

        // 性质：每个被拒决策都有记录，带认领的都撤回了；被拒的决策不会冒充命中
        int rejected = 0;
        for (DecisionRecord d : r.rt().records()) {
            if (!"rejected".equals(d.verdict())) continue;
            rejected++;
            if (!d.claims.isEmpty()) assertNotNull(d.claimRelease, d.id());
            assertEquals(0, d.effects(), d.id());
        }
        assertEquals(r.outcome().rejectionCount(), rejected, "every core rejection of an AI intent is in the ledger");
        assertSeqOrdered(r.rt().records());
        assertEquals(0, r.rt().frameFallbacks(), "every perceived frame came from the archive, never the live world");
    }

    static void assertSeqOrdered(List<DecisionRecord> rs) {
        for (int i = 1; i < rs.size(); i++) assertTrue(rs.get(i - 1).seq < rs.get(i).seq, "ledger is in decision order at " + i);
    }

    @Test
    void recordingLevelNeverChangesTheRunAndRunsRepeat() throws Exception {
        RuntimeConfig c = cfg("prism-choir.runtime.json");
        String none = run(c, 5, AiRuntime.Level.NONE).outcome().digest();
        Runner.RunResult full = Runner.run(c, 5, new AiRuntime.Options(AiRuntime.Level.FULL, null, true, true, null), true);
        assertEquals(none, full.outcome().digest());
        Runner.RunResult s1 = run(c, 5, AiRuntime.Level.SUMMARY), s2 = run(c, 5, AiRuntime.Level.SUMMARY);
        assertEquals(none, s1.outcome().digest());
        assertEquals(Json.writeCompact(s1.rt().ledgerJson(5)), Json.writeCompact(s2.rt().ledgerJson(5)));
        List<Diagnostic> ds = ReplaySchema.schema().validate(full.replay());
        assertTrue(ds.stream().noneMatch(Diagnostic::isError), ds.toString());
        assertTrue(run(c, 5, AiRuntime.Level.NONE).rt().records().isEmpty(), "level none keeps no records");
    }

    @Test
    void sweepResultsDoNotDependOnThreadCount() throws Exception {
        RuntimeConfig c = cfg("prism-choir.party-ai.runtime.json");
        List<Long> seeds = List.of(1L, 2L, 3L, 4L, 5L, 6L);
        List<Runner.SeedRow> a = Runner.sweep(c, seeds, 1, true, null), b = Runner.sweep(c, seeds, 3, true, null);
        assertEquals(Json.writeCompact(Runner.summarize(a, true)), Json.writeCompact(Runner.summarize(b, true)));
        for (int i = 0; i < seeds.size(); i++) assertEquals(a.get(i).ai().digest(), b.get(i).ai().digest());
        // 同种子对照的 core 基线就是 core 自己的轻量运行
        assertEquals(studio.combat.replay.Runs.light(c.encounter, 3).digest(), a.get(2).core().digest());
    }

    @Test
    void bossPhasesSummonsAndForcedTargetAreHonoured() throws Exception {
        RuntimeConfig c = cfg("prism-choir.runtime.json");
        Encounter.ActorDef boss = c.encounter.actors().stream().filter(x -> x.id().equals("colossus")).findFirst().orElseThrow();
        Set<String> phasesSeen = new HashSet<>(), summonTemplates = new HashSet<>();
        int forced = 0, taunted = 0;
        for (long seed : List.of(11L, 3L)) {
            Runner.RunResult r = run(c, seed, AiRuntime.Level.SUMMARY);
            assertSeqOrdered(r.rt().records());
            assertEquals(0, r.rt().frameFallbacks());
            for (DecisionRecord d : r.rt().records()) {
                if (d.forcedFocus != null) {
                    // 性质：被强制期间，所有针对敌人的施法都打被强制目标；追向其他敌人的移动都被改写
                    taunted++;
                    Encounter.AbilityDef ab = d.submitAbility == null ? null : c.encounter.abilities().get(d.submitAbility);
                    boolean released = d.constraint != null && "released_target_dead".equals(d.constraint.get("applied"));
                    if (ab != null && "enemy".equals(ab.target()) && !released) assertEquals(d.forcedFocus, d.submitTarget, d.id());
                    if ("move".equals(d.submitKind) && d.target != null && !d.target.equals(d.forcedFocus)
                            && !d.target.equals(d.actor) && d.constraint == null) {
                        boolean enemy = c.encounter.actors().stream().anyMatch(x -> x.id().equals(d.target) && !x.team().equals(boss.team()));
                        assertFalse(enemy, d.id() + " chased " + d.target + " while forced onto " + d.forcedFocus);
                    }
                }
                if (d.actor.equals("colossus")) {
                    phasesSeen.add(d.phase);
                    assertTrue(d.policy.contains("colossus-" + d.phase), d.id() + " uses the profile of its phase: " + d.policy);
                    if (d.submitAbility != null) {
                        Encounter.PhaseDef p = boss.phases().stream().filter(x -> x.id().equals(d.phase)).findFirst().orElseThrow();
                        List<String> usable = p.abilities() != null ? p.abilities() : boss.abilities();
                        assertTrue(usable.contains(d.submitAbility), d.id() + " submitted " + d.submitAbility + " outside phase " + d.phase);
                    }
                }
                if (d.actor.contains(".lumen_sprite.")) summonTemplates.add("lumen_sprite");
                if (d.actor.contains(".shard_wisp.")) summonTemplates.add("shard_wisp");
                if (d.constraint != null) {
                    forced++;
                    String by = (String) d.constraint.get("forcedBy");
                    switch ((String) d.constraint.get("applied")) {
                        case "retarget" -> assertEquals(by, d.submitTarget);
                        case "approach" -> assertEquals("move", d.submitKind);
                        case "released_target_dead" -> assertNull(d.constraint.get("claimsSkipped"), d.id());
                        default -> assertEquals("hold", d.submitKind);
                    }
                }
            }
        }
        assertEquals(Set.of("facet", "shatter"), phasesSeen);
        assertEquals(Set.of("lumen_sprite", "shard_wisp"), summonTemplates);
        assertTrue(forced > 0, "taunt forces the boss onto the taunter");
        assertTrue(taunted > forced, "compliant taunted decisions are marked too");
    }

    @Test
    void phaseBoundToCoreUsesTheBuiltInPolicyExplicitly() throws Exception {
        RuntimeConfig c = cfg("prism-choir.boss-phase1-ai.runtime.json");
        Runner.RunResult r = run(c, 11, AiRuntime.Level.SUMMARY);
        assertEquals("shatter", r.outcome().phases().get("colossus"));
        for (DecisionRecord d : r.rt().records()) assertEquals("facet", d.phase, d.id());
        @SuppressWarnings("unchecked")
        Map<String, Object> boss = (Map<String, Object>) ((Map<String, Object>) r.rt().statsJson().get("perActor")).get("colossus");
        assertTrue(((Number) boss.get("coreDecisions")).intValue() > 0);
        assertEquals("core", c.actors.get("colossus").toJson().get("phases") instanceof Map<?, ?> m ? m.get("shatter") : null);
    }

    @Test
    void teamDutiesReadADelayedFrameOfAiMembersOnly() throws Exception {
        RuntimeConfig c = cfg("prism-choir.party-ai.runtime.json");
        Runner.RunResult r = run(c, 11, AiRuntime.Level.FULL);
        List<Object> ev = r.rt().teamEvents();
        assertFalse(ev.isEmpty());
        for (Object o : ev) {
            Map<?, ?> m = (Map<?, ?>) o;
            int tick = ((Number) m.get("tick")).intValue(), info = ((Number) m.get("infoTick")).intValue();
            assertEquals(Math.max(0, tick - 6), info, "duties use the frame of tick - min reaction delay");
            assertEquals("party", m.get("team"));
        }
    }

    @Test
    void otherEncounterWithDirectorSpawnsAndNoPartyNames() throws Exception {
        RuntimeConfig c = cfg("bramble-gate.runtime.json");
        Runner.RunResult r = run(c, 3, AiRuntime.Level.SUMMARY);
        Set<String> actors = new HashSet<>();
        for (DecisionRecord d : r.rt().records()) actors.add(d.actor.replaceAll("\\.\\d+$", ".N"));
        assertTrue(actors.contains("director.thornling.N"), actors.toString());
        assertTrue(actors.contains("bramble_heart.thornling.N"), actors.toString());
        assertFalse(actors.contains("lamplighter"), "scripted actor bound to core never decides");
    }

    static Set<String> codes(String file) {
        RuntimeConfig.Invalid e = assertThrows(RuntimeConfig.Invalid.class, () -> RuntimeConfig.load(RT.resolve("negative").resolve(file)));
        Set<String> s = new HashSet<>();
        for (Diagnostic d : e.errors) s.add(d.code());
        return s;
    }

    @Test
    void invalidConfigsAreRejectedWithStructuredErrors() {
        assertEquals(Set.of("profile_role_mismatch", "profile_skill_unavailable"), codes("wrong-profile.runtime.json"));
        assertEquals(Set.of("profile_id_conflict"), codes("same-id-conflict.runtime.json"));
        assertEquals(Set.of("unknown_key", "unknown_actor", "unbound_actor", "unbound_template"), codes("unbound.runtime.json"));
        assertEquals(Set.of("encounter_mismatch"), codes("encounter-mismatch.runtime.json"));
        assertEquals(Set.of("unknown_phase", "unbound_phase", "profile_skill_unavailable"), codes("bad-phase.runtime.json"));
        assertEquals(Set.of("absolute_path"), codes("absolute-path.runtime.json"));
        assertEquals(Set.of("bad_team"), codes("bad-team-delay.runtime.json"));
    }

    // ------------------------------------------------------------------ CLI

    record Cli(int code, Map<String, Object> json) {}

    static Cli cli(String... args) {
        ByteArrayOutputStream bo = new ByteArrayOutputStream();
        int code = StudioAi.run(args, new PrintStream(bo, true, StandardCharsets.UTF_8));
        String s = bo.toString(StandardCharsets.UTF_8);
        Object parsed = Json.parse(s.trim());
        assertInstanceOf(Map.class, parsed, "stdout is exactly one JSON object");
        @SuppressWarnings("unchecked")
        Map<String, Object> m = (Map<String, Object>) parsed;
        assertEquals(code == 0, m.get("ok"), s);
        return new Cli(code, m);
    }

    @SuppressWarnings("unchecked")
    @Test
    void cliContract() throws Exception {
        String full = RT.resolve("prism-choir.runtime.json").toString(), legacy = RT.resolve("prism-choir.legacy-profiles.runtime.json").toString();
        assertEquals(0, cli("run", full, "--seed", "3", "--record", "none").code());
        assertEquals(2, cli("run", full, "--seed", "abc").code());
        assertEquals(2, cli("run", full, "--bogus", "1").code());
        assertEquals(2, cli("frobnicate").code());
        assertEquals(3, cli("run", RT.resolve("missing.runtime.json").toString()).code());
        Cli bad = cli("validate", RT.resolve("negative/wrong-profile.runtime.json").toString());
        assertEquals(1, bad.code());
        assertEquals(1, ((Number) bad.json().get("exitCode")).intValue());
        assertEquals(1, cli("run", full, "--actor", "nobody").code());

        Cli ex = cli("explain", legacy, "--seed", "11", "--actor", "mender", "--tick", "1232");
        Map<String, Object> rec = (Map<String, Object>) ((List<Object>) ex.json().get("records")).get(0);
        assertEquals("rejected", ((Map<String, Object>) rec.get("verdict")).get("status"));
        assertEquals("full_rerun", ex.json().get("mode"));

        Path dir = OUT.resolve("legacy-11");
        assertEquals(0, cli("run", legacy, "--seed", "11", "--record", "summary", "--out", dir.toString()).code());
        Cli fromLedger = cli("explain", "--ledger", dir.resolve("decisions.json").toString(), "--config", legacy, "--actor", "mender",
                "--outcome", "rejected");
        assertEquals(2, ((Number) fromLedger.json().get("matched")).intValue());
        Cli mismatch = cli("explain", "--ledger", dir.resolve("decisions.json").toString(), "--config", full);
        assertEquals(1, mismatch.code());
        assertEquals("fingerprint_mismatch", ((Map<String, Object>) ((List<Object>) mismatch.json().get("errors")).get(0)).get("code"));

        Cli wi = cli("whatif", legacy, "--seed", "11", "--set", "mender.options.mend.weight=1.0");
        Map<String, Object> div = (Map<String, Object>) wi.json().get("firstDecisionDivergence");
        assertEquals("same_observation_different_choice", div.get("cause"));
        Map<String, Object> ev = (Map<String, Object>) wi.json().get("firstEventDivergence");
        List<Map<String, Object>> causes = (List<Map<String, Object>>) ev.get("causes");
        assertFalse(causes.isEmpty(), "settlement divergence names its cause");
        Map<String, Object> c0 = causes.get(0);
        assertEquals("mender", c0.get("actor"));
        assertEquals("decision_differs", c0.get("cause"));
        assertEquals(((Map<String, Object>) div.get("a")).get("id"), ((Map<String, Object>) c0.get("decisionA")).get("id"));
        assertEquals(div.get("tick"), wi.json().get("firstStateDivergenceTick"));
        assertEquals(2, cli("whatif", legacy, "--seed", "11").code());
        Cli ob = cli("whatif", legacy, "--seed", "11", "--mode", "observation", "--actor", "mender", "--tick", "1232",
                "--set", "mender.options.mend.conditions.0.value=0");
        assertEquals(true, ((Map<String, Object>) ob.json().get("baseline")).get("reproducesRecorded"));
        assertEquals(true, ob.json().get("changed"));
        assertEquals(1, cli("whatif", legacy, "--seed", "11", "--set", "nobody.options.x.weight=1").code());

        Path sw = OUT.resolve("sweep");
        Cli s = cli("sweep", RT.resolve("prism-choir.party-ai.runtime.json").toString(), "--seeds", "1..8", "--threads", "2",
                "--save", "typical", "--out", sw.toString());
        List<Object> saved = (List<Object>) s.json().get("saved");
        assertFalse(saved.isEmpty());
        for (Object o : saved) {
            Map<String, Object> m = (Map<String, Object>) o;
            assertEquals(true, m.get("digestMatchesSweep"));
            Object replay = studio.combat.json.Json.parse(Files.readString(Path.of((String) m.get("dir")).resolve("replay.json")));
            assertTrue(ReplaySchema.schema().validate(replay).stream().noneMatch(Diagnostic::isError));
        }
        List<String> missing = new ArrayList<>();
        for (String k : List.of("ai", "core", "paired", "cost")) if (!s.json().containsKey(k)) missing.add(k);
        assertEquals(List.of(), missing);
    }
}
