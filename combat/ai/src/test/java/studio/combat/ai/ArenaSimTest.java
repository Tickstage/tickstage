package studio.combat.ai;

import static org.junit.jupiter.api.Assertions.*;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import studio.combat.ai.api.DecisionTrace;
import studio.combat.ai.api.Intent;
import studio.combat.ai.cli.Main;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.sim.ArenaSim;
import studio.combat.ai.sim.Experiment;
import studio.combat.ai.sim.Overrides;
import studio.combat.ai.sim.Scenario;
import studio.combat.ai.sim.Stats;
import studio.combat.ai.utility.Behavior;
import studio.combat.ai.utility.Registry;

class ArenaSimTest {
    static Scenario sc;
    static final List<Long> SEEDS = List.of(1L, 2L, 3L, 4L, 5L, 6L);

    @BeforeAll
    static void load() throws Exception {
        sc = Scenario.load(Fixtures.scenarioPath());
    }

    static ArenaSim.Result run(long seed, String... sets) {
        return new ArenaSim(sc, ArenaSim.Options.of(seed).withOverrides(Overrides.parse(List.of(sets)), 0)).run();
    }

    @SuppressWarnings("unchecked")
    static Map<String, Map<String, Object>> roles(Map<String, Object> agg, String variant) {
        return (Map<String, Map<String, Object>>) ((Map<String, Object>) agg.get(variant)).get("roles");
    }

    static double v(Map<String, Map<String, Object>> roles, String role, String key) {
        return ((Number) roles.get(role).get(key)).doubleValue();
    }

    @Test
    void sameSeedIsByteIdenticalAndDifferentSeedDiffers() {
        ArenaSim.Result a = run(7), b = run(7), c = run(8);
        assertEquals(Json.writeCompact(a.replay()), Json.writeCompact(b.replay()));
        assertEquals(Json.writeCompact(Main.decisionsDocForTest(a)), Json.writeCompact(Main.decisionsDocForTest(b)));
        assertEquals(Json.writeCompact(a.summary()), Json.writeCompact(b.summary()));
        assertNotEquals(Json.writeCompact(Main.decisionsDocForTest(a)), Json.writeCompact(Main.decisionsDocForTest(c)));
    }

    @Test
    void parallelRunsAreIsolatedAndMatchSequential() throws Exception {
        List<Experiment.Variant> vs = List.of(new Experiment.Variant("base", Overrides.NONE, 0),
                new Experiment.Variant("slow", Overrides.parse(List.of("role:healer.perception.reactionDelayTicks=30")), 0));
        var par = Experiment.run(sc, vs, List.of(1L, 2L, 3L, 4L), 8, 120, null);
        var seq = Experiment.run(sc, vs, List.of(1L, 2L, 3L, 4L), 1, 120, null);
        assertEquals(Json.writeCompact(Experiment.aggregate(seq)), Json.writeCompact(Experiment.aggregate(par)));
        for (int i = 0; i < par.size(); i++) {
            assertNull(par.get(i).error());
            assertEquals(Json.writeCompact(seq.get(i).summary()), Json.writeCompact(par.get(i).summary()));
        }
    }

    @Test
    void tickCapIsEnforced() {
        ArenaSim.Result r = new ArenaSim(sc, ArenaSim.Options.of(1).withMaxTicks(50)).run();
        assertEquals("timeout", r.outcome());
        assertEquals(50, r.ticks());
        ArenaSim.Result huge = new ArenaSim(sc, ArenaSim.Options.of(1).withMaxTicks(Integer.MAX_VALUE).light()).run();
        assertTrue(huge.ticks() <= 72000);
    }

    @Test
    void rolesBehaveDistinctly() throws Exception {
        var agg = Experiment.aggregate(Experiment.run(sc, List.of(new Experiment.Variant("base", Overrides.NONE, 0)),
                SEEDS, 6, 120, null));
        var r = roles(agg, "base");
        // 守护：贴身、嘲讽、承伤最多
        assertTrue(v(r, "guardian", "avgDistToBoss") < 4, "guardian stays in melee");
        assertTrue(v(r, "guardian", "avgDistToBoss") < v(r, "healer", "avgDistToBoss") - 4);
        assertTrue(v(r, "guardian", "taunts") >= 3);
        for (String other : List.of("healer", "astromancer", "summoner")) {
            assertEquals(0, v(r, other, "taunts"));
            assertTrue(v(r, "guardian", "damageTaken") > 2 * v(r, other, "damageTaken"), other);
        }
        // 治疗：治疗量远超他人、保持距离
        assertTrue(v(r, "healer", "healingDone") > 1500);
        for (String other : List.of("guardian", "astromancer", "summoner")) assertEquals(0, v(r, other, "healingDone"));
        assertTrue(v(r, "healer", "avgDistToBoss") > 8);
        // 星术：全队输出最高
        for (String other : List.of("guardian", "healer", "summoner")) {
            assertTrue(v(r, "astromancer", "damageDealt") > v(r, other, "damageDealt"), other);
        }
        // 召唤：唯一会召唤的队员，并且给队友上盾
        assertTrue(v(r, "summoner", "summons") >= 2);
        for (String other : List.of("guardian", "healer", "astromancer")) assertEquals(0, v(r, other, "summons"));
        assertTrue(v(r, "summoner", "shieldingDone") > 0);
    }

    @Test
    void numericTuningMateriallyChangesBehavior() throws Exception {
        String delay = "role:%s.perception.reactionDelayTicks=40";
        var vs = List.of(new Experiment.Variant("base", Overrides.NONE, 0),
                new Experiment.Variant("slow", Overrides.parse(List.of(delay.formatted("healer"), delay.formatted("astromancer"),
                        delay.formatted("summoner"), delay.formatted("guardian"))), 0),
                new Experiment.Variant("noTaunt", Overrides.parse(List.of("role:guardian.options.taunt_boss.weight=0",
                        "role:guardian.options.taunt_add.weight=0")), 0),
                new Experiment.Variant("noHeal", Overrides.parse(List.of("role:healer.options.heal_ally.weight=0",
                        "role:healer.options.group_heal.weight=0")), 0));
        var agg = Experiment.aggregate(Experiment.run(sc, vs, SEEDS, 6, 120, null));
        var base = roles(agg, "base");
        var slow = roles(agg, "slow");
        double baseHits = 0, slowHits = 0;
        for (String role : List.of("guardian", "healer", "astromancer", "summoner")) {
            baseHits += v(base, role, "hazardHits");
            slowHits += v(slow, role, "hazardHits");
        }
        assertTrue(slowHits > baseHits * 3 + 2, "slow reactions get hit far more: " + baseHits + " -> " + slowHits);
        var noTaunt = roles(agg, "noTaunt");
        assertEquals(0, v(noTaunt, "guardian", "taunts"));
        assertTrue(v(noTaunt, "guardian", "damageTaken") < 0.5 * v(base, "guardian", "damageTaken"),
                "without taunts the boss stops hitting the guardian");
        var noHeal = roles(agg, "noHeal");
        assertTrue(v(noHeal, "healer", "healingDone") < 0.05 * v(base, "healer", "healingDone"));
        assertTrue(((Number) ((Map<?, ?>) agg.get("slow")).get("victoryRate")).doubleValue()
                < ((Number) ((Map<?, ?>) agg.get("base")).get("victoryRate")).doubleValue());
    }

    @Test
    void reactionDelayIsVisibleInEveryTrace() {
        ArenaSim.Result r = run(3, "role:astromancer.perception.reactionDelayTicks=17");
        int n = 0;
        for (DecisionTrace t : r.decisions()) {
            if (t.actorId().equals("astromancer")) {
                assertEquals(Math.max(0, t.tick() - 17), t.perceivedTick());
                n++;
            }
            if (t.actorId().equals("guardian")) assertEquals(Math.max(0, t.tick() - 6), t.perceivedTick());
        }
        assertTrue(n > 20);
    }

    @Test
    void hiddenFuturePhaseDoesNotLeakIntoPartyDecisions() {
        // 只改 Boss 二阶段（隐藏、未来）的数据：技能威力、二阶段档案权重、入场召唤数
        Overrides hidden = Overrides.parse(List.of("scenario.skills.shatter_nova.power=999",
                "scenario.skills.shatter_nova.innerRadius=1"));
        ArenaSim.Result a = run(5);
        @SuppressWarnings("unchecked")
        Map<String, Object> json = sc.json();
        Map<String, Object> boss = null;
        for (Object o : J.arrOr(json, "actors")) if ("colossus".equals(J.obj(o, "a").get("id"))) boss = J.obj(o, "a");
        Map<String, Object> p2 = J.obj(J.arrOr(boss, "phases").get(1), "p2");
        J.obj(J.obj(p2.get("onEnter"), "on").get("summon"), "s").put("count", 4.0);
        for (Object opt : J.arrOr(J.obj(p2.get("profile"), "p"), "options")) J.obj(opt, "o").put("weight", 3.0);
        hidden.applyToScenario(json);
        ArenaSim.Result b = new ArenaSim(Scenario.fromJson(json), ArenaSim.Options.of(5)).run();

        int shift = phaseShiftTick(a);
        assertTrue(shift > 0, "phase 2 reached");
        assertEquals(shift, phaseShiftTick(b));
        List<String> pa = partyTraces(a, shift), pb = partyTraces(b, shift);
        assertFalse(pa.isEmpty());
        assertEquals(pa, pb, "party decisions before the phase shift are byte-identical");
        Set<String> secret = Set.of("shatter_nova", "shard_call");
        for (DecisionTrace t : a.decisions()) {
            if (!t.actorId().equals("colossus") && t.tick() <= shift && !t.actorId().startsWith("colossus")) {
                @SuppressWarnings("unchecked")
                List<Object> known = (List<Object>) t.perception().get("knownEnemySkills");
                for (String s : secret) assertFalse(known.contains(s), t.actorId() + "@" + t.tick() + " knows " + s);
            }
        }
        assertTrue(a.decisions().stream().anyMatch(t -> t.actorId().equals("healer")
                && ((List<?>) t.perception().get("knownEnemySkills")).contains("shatter_nova")),
                "learned only after seeing it");
    }

    private static int phaseShiftTick(ArenaSim.Result r) {
        for (Object e : J.arrOr(r.replay(), "events")) {
            Map<String, Object> m = J.obj(e, "e");
            if ("phase_shift".equals(m.get("type"))) return ((Number) m.get("tick")).intValue();
        }
        return -1;
    }

    private static List<String> partyTraces(ArenaSim.Result r, int before) {
        List<String> out = new ArrayList<>();
        for (DecisionTrace t : r.decisions()) {
            if (t.tick() < before && Set.of("guardian", "healer", "astromancer", "summoner").contains(t.actorId())) {
                out.add(Json.writeCompact(t.toJson()));
            }
        }
        return out;
    }

    @Test
    void rulesRejectIllegalIntentsAndPolicyCannotWriteWorld() {
        String scenario = """
                {"format":"studio.combat.ai.scenario","version":1,"id":"cheat","seed":1,"maxTicks":60,
                 "map":{"groundY":0,"rows":["##########","#........#","#...##...#","#........#","##########"]},
                 "skills":{"zap":{"kind":"damage","range":3,"castTicks":0,"cooldownTicks":5,"power":50}},
                 "actors":[
                  {"id":"cheater","team":"party","role":"x","pos":[1.5,0,1.5],"yaw":-90,"maxHp":100,"skills":["zap"],
                   "profile":{"id":"c","skillLevel":"master","options":[
                      {"id":"snipe","weight":2,"targets":"enemies","action":{"type":"snipe"}},
                      {"id":"phase","weight":1,"action":{"type":"wallwalk"}}]}},
                  {"id":"dummy","team":"foe","role":"boss","pos":[8.5,0,1.5],"maxHp":500,"skills":[],
                   "profile":{"id":"d","options":[{"id":"wait","action":{"type":"idle"}}]}}]}""";
        Scenario s = Scenario.fromJson(J.obj(Json.parse(scenario), "s"));
        java.util.function.Supplier<Registry> reg = () -> Registry.withBuiltins()
                .behavior("snipe", p -> ctx -> Behavior.Plan.ok(new Intent.Cast("zap", ctx.target().id(), null)))
                .behavior("wallwalk", p -> ctx -> Behavior.Plan.ok(new Intent.MoveTo(List.of(new Vec3(4.5, 0, 2.5)), "wall")));
        ArenaSim.Result r = new ArenaSim(s, ArenaSim.Options.of(1).withRegistry(reg)).run();
        Stats cheater = r.stats().get("cheater");
        assertTrue(cheater.rejectedIntents.getOrDefault("out_of_range", 0) > 0);
        assertEquals(0, r.stats().get("dummy").damageTaken, 1e-9, "illegal casts never touch the world");
        ArenaSim.Result r2 = new ArenaSim(s, ArenaSim.Options.of(1).withRegistry(() -> Registry.withBuiltins()
                .behavior("snipe", p -> ctx -> Behavior.Plan.fail("nope", null))
                .behavior("wallwalk", p -> ctx -> Behavior.Plan.ok(new Intent.MoveTo(List.of(new Vec3(4.5, 0, 2.5)), "wall"))))).run();
        assertTrue(r2.stats().get("cheater").rejectedIntents.getOrDefault("bad_waypoint", 0) > 0);
    }

    @Test
    void tracesExplainChoicesRejectionsDutiesAndClaims() {
        ArenaSim.Result r = run(2);
        Set<String> seenReasons = new java.util.TreeSet<>();
        boolean claimed = false, dutyTank = false, cf = false;
        for (DecisionTrace t : r.decisions()) {
            t.rejected().forEach(c -> seenReasons.add(c.rejectReason()));
            claimed |= !t.claims().isEmpty();
            dutyTank |= t.actorId().equals("guardian") && "tank".equals(t.duty());
            cf |= !t.counterfactuals().isEmpty();
            if (t.chosen() != null) assertNotNull(t.chosen().intent(), "chosen candidate always carries its intent");
        }
        assertTrue(seenReasons.containsAll(List.of("cooldown", "fact_failed", "out_of_range", "would_be_hit_while_casting")),
                seenReasons.toString());
        assertTrue(seenReasons.contains("unreachable") || seenReasons.contains("no_safe_position"), seenReasons.toString());
        assertTrue(claimed && dutyTank && cf);
    }

    @Test
    void counterfactualRunDivergesOnlyAfterInterventionTick() {
        ArenaSim.Result base = new ArenaSim(sc, ArenaSim.Options.of(7)).run();
        ArenaSim.Result var = new ArenaSim(sc, ArenaSim.Options.of(7).withOverrides(
                Overrides.parse(List.of("role:guardian.options.taunt_boss.weight=0")), 600)).run();
        Map<String, Object> rep = Main.compare(base, var);
        Map<String, Object> div = J.obj(rep.get("firstDivergence"), "div");
        assertTrue(((Number) div.get("tick")).intValue() >= 600);
        for (int i = 0; i < base.decisions().size(); i++) {
            DecisionTrace b = base.decisions().get(i);
            if (b.tick() >= 600) break;
            assertEquals(Json.writeCompact(b.toJson()), Json.writeCompact(var.decisions().get(i).toJson()));
        }
    }
}
