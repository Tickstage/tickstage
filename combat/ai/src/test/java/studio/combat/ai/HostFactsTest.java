package studio.combat.ai;

import static org.junit.jupiter.api.Assertions.*;

import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.TreeMap;
import org.junit.jupiter.api.Test;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.IntentResult;
import studio.combat.ai.api.Limits;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.SelfState;
import studio.combat.ai.api.SkillView;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Condition;
import studio.combat.ai.utility.EvalContext;
import studio.combat.ai.utility.Navigator;
import studio.combat.ai.utility.Registry;

/** 宿主可选提供的公开信息（体型、主人、状态）与时间事实：缺省时与旧行为一致，提供时按 core 语义。 */
class HostFactsTest {
    static final Registry REG = Registry.withBuiltins();

    static AgentProfile profile() {
        return AgentProfile.fromJson(J.obj(Json.parse("""
                {"format":"studio.combat.ai.profile","id":"t","options":[
                  {"id":"hit","targets":"enemies","action":{"type":"cast","skill":"strike"},"conditions":[{"inRange":true}]},
                  {"id":"drop","targets":"enemies","action":{"type":"cast","skill":"meteor"}},
                  {"id":"hold","targets":"none","action":{"type":"idle"}}]}"""), "p"), REG);
    }

    static Observation obs(int tick, PerceivedActor boss, PerceivedActor sprite, Map<String, Double> extras) {
        PerceivedActor me = Fixtures.actor("me", "party", "binder", 10, 10, 0, 100);
        List<SkillView> sk = List.of(new SkillView("strike", "strike", "damage", "enemy", 2.6, 0, 20, 0, 10, 0, false, List.of()),
                new SkillView("meteor", "meteor", "damage", "ground", 2.6, 0, 20, 0, 10, 3.5, false, List.of()));
        SelfState self = new SelfState("me", "party", "binder", "me", me.pos(), 0, 100, 100, true, 0.2, null, 0, sk, extras);
        return new Observation(tick, tick - 6, 20, self, List.of(boss, sprite), List.of(), java.util.Set.of(), BoardView.EMPTY,
                Fixtures.openMap(30, 30), IntentResult.NONE);
    }

    static EvalContext ctx(Observation o, String option, PerceivedActor t) {
        AgentProfile p = profile();
        return new EvalContext(o, p, p.options().stream().filter(x -> x.id().equals(option)).findFirst().orElseThrow(), t,
                new Navigator(o, p.nav(), Limits.DEFAULT), REG, new SplittableRandom(1));
    }

    static PerceivedActor boss(double radius, List<String> statuses) {
        return new PerceivedActor("boss", "foe", "boss", "boss", new Vec3(13.5, 0, 10), 0, 50, 100, "idle", null, true, true, 0,
                "sight", radius, null, statuses);
    }

    @Test
    void rangeUsesTheTargetsBodyOnlyWhenTheHostProvidesIt() {
        PerceivedActor sprite = new PerceivedActor("me.sprite.1", "party", "summon", "s", new Vec3(9, 0, 10), 0, 10, 10, "idle",
                null, true, true, 0, "sight", 0.3, "me", List.of());
        // 中心距离 3.5 > 射程 2.6；体型 1.4 时体表距离 2.1，core 会接受
        Observation legacy = obs(100, boss(0, null), sprite, Map.of()), body = obs(100, boss(1.4, List.of()), sprite, Map.of());
        Condition inRange = Condition.fromJson(Map.of("inRange", true), REG);
        assertFalse(inRange.test(ctx(legacy, "hit", legacy.actor("boss"))).pass());
        assertTrue(inRange.test(ctx(body, "hit", body.actor("boss"))).pass());
        assertEquals(2.1, ctx(body, "hit", body.actor("boss")).fact("target.edgeDistance"), 1e-9);
        assertEquals(3.5, ctx(body, "hit", body.actor("boss")).fact("target.distance"), 1e-9, "target.distance stays centre-to-centre");
        // 对地点施放量到中心（core 的 point 语义），体型不参与
        assertFalse(inRange.test(ctx(body, "drop", body.actor("boss"))).pass());
    }

    @Test
    void ownSummonsFollowTheOwnerFieldElseTheArenaSimNaming() {
        PerceivedActor withOwner = new PerceivedActor("me.sprite.1", "party", "summon", "s", new Vec3(9, 0, 10), 0, 10, 10, "idle",
                null, true, true, 0, "sight", 0, "me", null);
        PerceivedActor noOwner = new PerceivedActor("me.sprite.1", "party", "summon", "s", new Vec3(9, 0, 10), 0, 10, 10, "idle",
                null, true, true, 0, "sight");
        PerceivedActor arena = new PerceivedActor("me#sprite1", "party", "summon", "s", new Vec3(9, 0, 10), 0, 10, 10, "idle",
                null, true, true, 0, "sight");
        assertEquals(1.0, ctx(obs(1, boss(0, null), withOwner, Map.of()), "hold", null).fact("self.ownSummons"));
        assertEquals(0.0, ctx(obs(1, boss(0, null), noOwner, Map.of()), "hold", null).fact("self.ownSummons"), "historical value kept");
        assertEquals(1.0, ctx(obs(1, boss(0, null), arena, Map.of()), "hold", null).fact("self.ownSummons"));
    }

    @Test
    void statusFactsAreUnknownUnlessProjected() {
        PerceivedActor s = Fixtures.actor("x", "party", "summon", 9, 10, 0, 10);
        Map<String, Double> ex = new TreeMap<>(Map.of("statuses", 1.0, "status.guarded", 1.0));
        Observation known = obs(1, boss(1.4, List.of("thornlight")), s, ex), unknown = obs(1, boss(0, null), s, Map.of());
        assertEquals(1.0, ctx(known, "hold", known.actor("boss")).fact("target.status.thornlight"));
        assertEquals(0.0, ctx(known, "hold", known.actor("boss")).fact("target.status.aegis_taunt"));
        assertEquals(1.0, ctx(known, "hold", null).fact("self.status.guarded"));
        assertEquals(0.0, ctx(known, "hold", null).fact("self.status.dazzled"));
        assertTrue(Double.isNaN(ctx(unknown, "hold", unknown.actor("boss")).fact("target.status.thornlight")));
        assertTrue(Double.isNaN(ctx(unknown, "hold", null).fact("self.status.guarded")));
    }

    @Test
    void timeGatesReadTheDecisionTickNotThePerceivedFrame() {
        PerceivedActor s = Fixtures.actor("x", "party", "summon", 9, 10, 0, 10);
        Condition after = Condition.fromJson(Map.of("afterTick", 2200.0), REG), before = Condition.fromJson(Map.of("beforeTick", 2200.0), REG);
        Observation at = obs(2200, boss(0, null), s, Map.of()), early = obs(2199, boss(0, null), s, Map.of());
        assertTrue(after.test(ctx(at, "hold", null)).pass(), "perceived frame is 2194 but the gate uses the real tick");
        assertFalse(after.test(ctx(early, "hold", null)).pass());
        assertEquals("time_gate", after.test(ctx(early, "hold", null)).reason());
        assertTrue(before.test(ctx(early, "hold", null)).pass());
        assertEquals(2200.0, ctx(at, "hold", null).fact("time.tick"));
        assertEquals(110.0, ctx(at, "hold", null).fact("time.seconds"));
        Map<String, Double> ex = Map.of("phase.enteredTick", 1500.0);
        assertEquals(700.0, ctx(obs(2200, boss(0, null), s, ex), "hold", null).fact("self.phaseTicks"));
        assertTrue(Double.isNaN(ctx(at, "hold", null).fact("self.phaseTicks")));
    }

    @Test
    void publicFieldsRoundTripAndStayOutOfLegacyJson() {
        PerceivedActor legacy = Fixtures.actor("a", "t", "r", 1, 2, 0, 5);
        assertFalse(legacy.toJson().containsKey("radius"));
        assertFalse(legacy.toJson().containsKey("statuses"));
        PerceivedActor full = new PerceivedActor("a", "t", "r", "a", new Vec3(1, 0, 2), 0, 5, 10, "idle", null, true, true, 3,
                "sight", 0.5, "o", List.of("x"));
        assertEquals(full, PerceivedActor.fromJson(full.toJson()));
        assertEquals(full.radius(), full.asMemory().radius());
        assertEquals(full.statuses(), full.withSource("team", false).statuses());
    }
}
