package studio.combat.ai;

import static org.junit.jupiter.api.Assertions.*;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.CandidateTrace;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.DecisionContext;
import studio.combat.ai.api.Intent;
import studio.combat.ai.api.Limits;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.api.SelfState;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;
import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.ai.perception.Perceiver;
import studio.combat.ai.team.Blackboard;
import studio.combat.ai.utility.Behavior;
import studio.combat.ai.utility.Condition;
import studio.combat.ai.utility.Registry;
import studio.combat.ai.utility.UtilityBrain;

class UtilityBrainTest {
    final GridMap map = Fixtures.map(
            "####################",
            "#..................#",
            "#..................#",
            "#..................#",
            "#........oo........#",
            "#........oo........#",
            "#..................#",
            "#..................#",
            "#..................#",
            "####################");

    static Decision decide(UtilityBrain b, Observation o, long seed) {
        return b.decide(o, new DecisionContext(DecisionContext.derive(seed, o.self().id(), o.tick()), Limits.DEFAULT));
    }

    static CandidateTrace rejected(Decision d, String label) {
        return d.trace().rejected().stream().filter(c -> c.label().equals(label)).findFirst()
                .orElseThrow(() -> new AssertionError("no rejected " + label + " in " + d.trace().toJson()));
    }

    private Observation observe(PerceivedActor me, List<PerceivedActor> others, SelfState self, BoardView board,
                                List<PerceivedHazard> hz, int tick) {
        List<PerceivedActor> all = new ArrayList<>(others);
        all.add(me);
        Fixtures.World w = new Fixtures.World(map).constant(0, tick, all, hz);
        return w.observe(new Perceiver(me.id(), Fixtures.perception(30, 360, 2.5, 0, 50)), tick, self, board);
    }

    @Test
    void rejectionReasonsCooldownRangeAndLineOfSight() {
        PerceivedActor me = Fixtures.actor("me", "party", "astromancer", 9.5, 3.4, 0, 100);
        PerceivedActor far = Fixtures.actor("far", "foe", "boss", 2.5, 8.5, 0, 100);
        PerceivedActor behindPillar = Fixtures.actor("hid", "foe", "add", 9.5, 5.6, 0, 100);
        SelfState self = Fixtures.self(me, List.of(Fixtures.skill("bolt", "damage", "enemy", 5, 0, true),
                Fixtures.skill("nuke", "damage", "enemy", 30, 40, false)));
        Observation o = observe(me, List.of(far, behindPillar), self, BoardView.EMPTY, List.of(), 10);
        assertEquals("hearing", o.actor("hid").source());
        UtilityBrain b = new UtilityBrain(Fixtures.profile("""
                {"id":"t","role":"astromancer","skillLevel":"master","noiseScale":0,
                 "options":[
                  {"id":"bolt","targets":"visibleEnemies","action":{"type":"cast","skill":"bolt"},
                   "conditions":[{"skillReady":true},{"inRange":true},{"lineOfSight":true}]},
                  {"id":"nuke","targets":"visibleEnemies","action":{"type":"cast","skill":"nuke"},"weight":5,
                   "conditions":[{"skillReady":true}]},
                  {"id":"wait","weight":0.01,"action":{"type":"idle"}}]}"""), Registry.withBuiltins());
        Decision d = decide(b, o, 1);
        assertEquals("out_of_range", rejected(d, "bolt@far").rejectReason());
        assertEquals("no_line_of_sight", rejected(d, "bolt@hid").rejectReason());
        assertEquals("cooldown", rejected(d, "nuke@far").rejectReason());
        assertEquals("wait", d.trace().chosen().label());
        assertTrue(d.trace().counterfactuals().stream().anyMatch(c -> "blocked_better".equals(c.get("kind"))
                && "cooldown".equals(c.get("blockedBy"))), "explains that nuke would have won without cooldown");
    }

    static final String HEALER = """
            {"id":"h","role":"healer","skillLevel":"master","noiseScale":0,
             "options":[
              {"id":"heal","targets":"allies","action":{"type":"cast","skill":"mend"},"weight":2,
               "claim":"heal:{target}","claimTtlTicks":30,
               "conditions":[{"fact":"target.hpRatio","op":"<","value":0.9},{"notClaimed":"heal:{target}"},{"inRange":true}],
               "considerations":[{"input":"target.missingHpRatio","range":[0,1]}]},
              {"id":"wait","weight":0.01,"action":{"type":"idle"}}]}""";

    @Test
    void sharedBlackboardPreventsDuplicateSupport() {
        PerceivedActor h1 = Fixtures.actor("h1", "party", "healer", 5.5, 2.5, 0, 100);
        PerceivedActor h2 = Fixtures.actor("h2", "party", "healer", 6.5, 2.5, 0, 100);
        PerceivedActor tank = Fixtures.actor("tank", "party", "guardian", 6.5, 6.5, 0, 20);
        PerceivedActor dps = Fixtures.actor("dps", "party", "astromancer", 4.5, 6.5, 0, 60);
        UtilityBrain brain = new UtilityBrain(Fixtures.profile(HEALER), Registry.withBuiltins());
        Blackboard board = new Blackboard();
        var mend = List.of(Fixtures.skill("mend", "heal", "ally", 12, 0, false));
        Observation o1 = observe(h1, List.of(h2, tank, dps), Fixtures.self(h1, mend), board.view(10), List.of(), 10);
        Decision d1 = decide(brain, o1, 3);
        assertEquals("heal@tank", d1.trace().chosen().label(), "first healer takes the most wounded");
        board.applyClaims("h1", 10, d1.claims());
        Observation o2 = observe(h2, List.of(h1, tank, dps), Fixtures.self(h2, mend), board.view(10), List.of(), 10);
        Decision d2 = decide(brain, o2, 3);
        assertEquals("heal@dps", d2.trace().chosen().label(), "second healer does not double-heal the tank");
        CandidateTrace r = rejected(d2, "heal@tank");
        assertEquals("claimed_by_teammate", r.rejectReason());
        assertTrue(r.rejectDetail().contains("h1"));
    }

    @Test
    void evadesPublishedHazardAndExplainsIt() {
        PerceivedActor me = Fixtures.actor("me", "party", "healer", 4.5, 2.5, 0, 100);
        PerceivedActor boss = Fixtures.actor("boss", "foe", "boss", 15.5, 2.5, 0, 100);
        PerceivedHazard h = new PerceivedHazard("hz1", "boss", "spike", "circle", new Vec3(4.5, 0, 2.5), 2.0, 0, 5, 40, 5, 100);
        UtilityBrain b = new UtilityBrain(Fixtures.profile("""
                {"id":"e","role":"healer","skillLevel":"master","noiseScale":0,
                 "options":[
                  {"id":"evade","weight":3,"action":{"type":"move","mode":"escape"},
                   "conditions":[{"fact":"self.inDanger","op":">","value":0.5}],
                   "considerations":[{"input":"self.dangerUrgency","curve":{"type":"points","points":[[0,0.5],[1,1]]}}]},
                  {"id":"poke","weight":1,"targets":"visibleEnemies","action":{"type":"cast","skill":"mote"}},
                  {"id":"wait","weight":0.01,"action":{"type":"idle"}}]}"""), Registry.withBuiltins());
        SelfState self = Fixtures.self(me, List.of(Fixtures.skill("mote", "damage", "enemy", 30, 0, false)));
        Observation o = observe(me, List.of(boss), self, BoardView.EMPTY, List.of(h), 20);
        Decision d = decide(b, o, 1);
        assertEquals("evade", d.trace().chosen().optionId());
        Intent.MoveTo mv = assertInstanceOf(Intent.MoveTo.class, d.intent());
        assertFalse(h.contains(mv.destination(), 0.3), "destination must be outside the hazard");
        assertTrue(JsonWriter.write(d.trace().perception()).contains("hz1"));
        Observation calm = observe(me, List.of(boss), self, BoardView.EMPTY, List.of(), 20);
        assertEquals("poke", decide(b, calm, 1).trace().chosen().optionId());
    }

    @Test
    void customBehaviorConditionAndFactArePluggableAndIsolated() {
        Registry reg = Registry.withBuiltins()
                .fact("custom.alwaysHalf", ctx -> 0.5)
                .condition("hasEnemies", Condition.named("hasEnemies", ctx -> ctx.obs().enemies().isEmpty()
                        ? Condition.Check.fail("no_enemies", null) : Condition.Check.OK))
                .behavior("stepBack", p -> ctx -> Behavior.Plan.ok(new Intent.MoveTo(
                        List.of(ctx.obs().self().pos().add(new Vec3(0, 0, -1))), "stepBack")))
                .behavior("explode", p -> ctx -> { throw new IllegalStateException("boom"); });
        UtilityBrain b = new UtilityBrain(Fixtures.profile("""
                {"id":"c","skillLevel":"master","noiseScale":0,
                 "options":[
                  {"id":"broken","weight":10,"action":{"type":"explode"}},
                  {"id":"retreat","weight":2,"action":{"type":"stepBack"},"conditions":[{"custom":"hasEnemies"}],
                   "considerations":[{"input":"custom.alwaysHalf"}]},
                  {"id":"wait","weight":0.01,"action":{"type":"idle"}}]}""", reg), reg);
        PerceivedActor me = Fixtures.actor("me", "party", "x", 4.5, 3.5, 0, 100);
        Observation o = observe(me, List.of(Fixtures.actor("e", "foe", "boss", 4.5, 7.5, 0, 100)),
                Fixtures.self(me, List.of()), BoardView.EMPTY, List.of(), 5);
        Decision d = decide(b, o, 1);
        assertEquals("retreat", d.trace().chosen().optionId());
        assertEquals(1.0, d.trace().chosen().score(), 1e-9, "weight 2 × 0.5");
        CandidateTrace broken = rejected(d, "broken");
        assertEquals("behavior_error", broken.rejectReason());
        assertTrue(broken.rejectDetail().contains("boom"));
    }

    @Test
    void weightsFlipChoiceExactlyAsCounterfactualPredicts() {
        PerceivedActor me = Fixtures.actor("me", "party", "x", 4.5, 3.5, 0, 100);
        PerceivedActor e = Fixtures.actor("e", "foe", "boss", 4.5, 7.5, 0, 50);
        SelfState self = Fixtures.self(me, List.of(Fixtures.skill("a", "damage", "enemy", 10, 0, false),
                Fixtures.skill("b", "damage", "enemy", 10, 0, false)));
        Observation o = observe(me, List.of(e), self, BoardView.EMPTY, List.of(), 5);
        String tpl = """
                {"id":"w","skillLevel":"master","noiseScale":0,"inertia":0,"options":[
                  {"id":"a","weight":1.0,"targets":"visibleEnemies","action":{"type":"cast","skill":"a"},
                   "considerations":[{"input":"target.hpRatio"}]},
                  {"id":"b","weight":%s,"targets":"visibleEnemies","action":{"type":"cast","skill":"b"},
                   "considerations":[{"input":"target.missingHpRatio","curve":{"type":"power","exponent":2}}]}]}""";
        Decision d = decide(new UtilityBrain(Fixtures.profile(tpl.formatted("1.0")), Registry.withBuiltins()), o, 1);
        assertEquals("a@e", d.trace().chosen().label());
        Map<String, Object> cf = d.trace().counterfactuals().get(0);
        assertEquals("b@e", cf.get("candidate"));
        double mult = ((Number) cf.get("flipWeightMultiplier")).doubleValue();
        Decision under = decide(new UtilityBrain(Fixtures.profile(tpl.formatted(Double.toString(mult * 0.98))), Registry.withBuiltins()), o, 1);
        Decision over = decide(new UtilityBrain(Fixtures.profile(tpl.formatted(Double.toString(mult * 1.02))), Registry.withBuiltins()), o, 1);
        assertEquals("a@e", under.trace().chosen().label());
        assertEquals("b@e", over.trace().chosen().label());
    }

    @Test
    void sameObservationAndSeedGiveIdenticalTraceAndProficiencyMatters() {
        PerceivedActor me = Fixtures.actor("me", "party", "x", 4.5, 3.5, 0, 100);
        PerceivedActor e = Fixtures.actor("e", "foe", "boss", 4.5, 7.5, 0, 50);
        SelfState self = Fixtures.self(me, List.of(Fixtures.skill("a", "damage", "enemy", 10, 0, false),
                Fixtures.skill("b", "damage", "enemy", 10, 0, false)));
        Observation o = observe(me, List.of(e), self, BoardView.EMPTY, List.of(), 5);
        String tpl = """
                {"id":"p","skillLevel":"%s","options":[
                  {"id":"best","weight":1.0,"targets":"visibleEnemies","action":{"type":"cast","skill":"a"}},
                  {"id":"worse","weight":0.8,"targets":"visibleEnemies","action":{"type":"cast","skill":"b"}}]}""";
        UtilityBrain master = new UtilityBrain(Fixtures.profile(tpl.formatted("master")), Registry.withBuiltins());
        UtilityBrain novice = new UtilityBrain(Fixtures.profile(tpl.formatted("novice")), Registry.withBuiltins());
        assertEquals(JsonWriter.write(decide(novice, o, 42).trace().toJson()), JsonWriter.write(decide(novice, o, 42).trace().toJson()));
        int masterWorse = 0, noviceWorse = 0;
        for (long seed = 0; seed < 200; seed++) {
            if (decide(master, o, seed).trace().chosen().optionId().equals("worse")) masterWorse++;
            if (decide(novice, o, seed).trace().chosen().optionId().equals("worse")) noviceWorse++;
        }
        assertEquals(0, masterWorse, "master never picks a 20% worse option");
        assertTrue(noviceWorse > 30, "novice noise/blunders pick the worse option sometimes: " + noviceWorse);
    }

    @Test
    void candidateCapStopsEnumerationWithReason() {
        PerceivedActor me = Fixtures.actor("me", "party", "x", 4.5, 3.5, 0, 100);
        List<PerceivedActor> foes = new ArrayList<>();
        for (int i = 0; i < 10; i++) foes.add(Fixtures.actor("e" + i, "foe", "add", 2.5 + i, 7.5, 0, 50));
        Observation o = observe(me, foes, Fixtures.self(me, List.of(Fixtures.skill("a", "damage", "enemy", 20, 0, false))),
                BoardView.EMPTY, List.of(), 5);
        UtilityBrain b = new UtilityBrain(Fixtures.profile("""
                {"id":"cap","skillLevel":"master","options":[
                  {"id":"hit","targets":"visibleEnemies","action":{"type":"cast","skill":"a"}}]}"""), Registry.withBuiltins());
        Limits tight = new Limits(100, 64, 3, 1000, 8, 8, 8, 4);
        Decision d = b.decide(o, new DecisionContext(DecisionContext.derive(1, "me", 5), tight));
        assertEquals(3, d.trace().candidatesTotal());
        assertTrue(d.trace().failures().stream().anyMatch(f -> f.startsWith("candidate_cap")));
        assertNotNull(d.trace().chosen());
    }

    @Test
    void profileRejectsUnknownBehaviorAndBadCurve() {
        assertThrows(RuntimeException.class, () -> Fixtures.profile("""
                {"id":"bad","options":[{"id":"x","action":{"type":"teleport"}}]}"""));
        assertThrows(RuntimeException.class, () -> Fixtures.profile("""
                {"id":"bad","options":[{"id":"x","action":{"type":"idle"},
                  "considerations":[{"input":"self.hpRatio","curve":{"type":"zigzag"}}]}]}"""));
        assertThrows(RuntimeException.class, () -> J.obj(Json.parse("{\"a\":1,\"a\":2}"), "dup"));
    }
}
