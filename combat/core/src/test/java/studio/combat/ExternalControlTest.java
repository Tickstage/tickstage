package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.model.Encounter;
import studio.combat.model.Vec3;
import studio.combat.sim.Decision;
import studio.combat.sim.Input;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.jupiter.api.Assertions.*;

/** External brains and inputs get exactly the same legality checks as the built-in policy. */
class ExternalControlTest {
    @Test
    void injectedPolicyCannotCheat() {
        Encounter e = Fx.load(Fx.duel(""), "actors[id=hero].control=\"auto\"", "maxTicks=120");
        AtomicInteger asked = new AtomicInteger();
        Fx.Run r = Fx.run(e, 1, sim -> sim.setPolicy("hero", ctx -> {
            int k = asked.getAndIncrement() % 4;
            return switch (k) {
                case 0 -> new Decision.Cast("near", "brute", null, "out of range on purpose");
                case 1 -> new Decision.Cast("doom", "brute", null, "ability hero does not know");
                case 2 -> new Decision.Cast("smite", "hero", null, "enemy ability on self");
                default -> new Decision.Cast("big", "brute", null, "cost check");
            };
        }));
        assertTrue(asked.get() > 20);
        List<String> codes = r.sim().outcome().rejections().stream().map(d -> d.code()).distinct().sorted().toList();
        assertTrue(codes.containsAll(List.of("not_available", "out_of_range")), codes.toString());
        assertTrue(r.events("reject").stream().allMatch(e2 -> "policy".equals(e2.get("source"))));
        double brute = r.sim().actor("brute").hp();
        assertTrue(brute >= 1000 - 1, "only the one affordable 'big' may land: " + brute);
    }

    @Test
    void autoActorsIgnoreInputsMixedActorsLetInputsPreempt() {
        Encounter e = Fx.load(Fx.duel(""), "actors[id=hero].control=\"mixed\"", "actors[id=brute].control=\"auto\"",
                "actors[id=hero].brain={\"rangeMin\":6,\"rangeMax\":12,\"rules\":[{\"ability\":\"poke\"}]}",
                "actors[id=brute].brain={\"policy\":\"idle\"}", "maxTicks=100");
        Simulation sim = new Simulation(e, SimOptions.defaults());
        studio.combat.replay.ReplayRecorder rec = new studio.combat.replay.ReplayRecorder(sim, 0);
        sim.submit(Input.actor(10, "brute", new Decision.Move(new Vec3(5, 64, 5), null, "should be refused")));
        sim.submit(Input.actor(12, "hero", new Decision.Move(new Vec3(-8, 64, -8), null, "external move wins")));
        while (sim.tick() < 14) sim.step();
        assertEquals(new Vec3(-8, 64, -8), sim.actor("hero").moveTarget(), "policy must not overwrite a pending external move");
        sim.submit(Input.actor(5, "hero", new Decision.Hold(null, "too late")));
        sim.run();
        List<String> codes = sim.outcome().rejections().stream().map(d -> d.tick() + ":" + d.code()).toList();
        assertTrue(codes.contains("10:not_controllable"), codes.toString());
        assertTrue(codes.contains("14:late"), codes.toString());
        @SuppressWarnings("unchecked") List<Map<String, Object>> ev = (List<Map<String, Object>>) rec.toJson().get("events");
        assertTrue(ev.stream().anyMatch(x -> "decision".equals(x.get("type")) && "input".equals(x.get("source")) && "hero".equals(x.get("actor"))));
        assertTrue(ev.stream().anyMatch(x -> "release".equals(x.get("type")) && "hero".equals(x.get("actor"))), "policy resumes after the input completes");
    }

    @Test
    void directorControlSwitchHandsActorToPolicy() {
        Fx.Run r = Fx.run(Fx.load(Fx.example("bramble-gate.encounter.json")), 3);
        Map<String, Object> ctl = r.events("control").get(0);
        assertEquals(400, ((Number) ctl.get("tick")).intValue());
        assertTrue(r.events("decision").stream().anyMatch(d -> "lamplighter".equals(d.get("actor")) && "policy".equals(d.get("source"))
                && ((Number) d.get("tick")).intValue() >= 400));
        assertTrue(r.events("decision").stream().noneMatch(d -> "lamplighter".equals(d.get("actor")) && "policy".equals(d.get("source"))
                && ((Number) d.get("tick")).intValue() < 400), "scripted actors never consult a policy");
        List<String> codes = r.sim().outcome().rejections().stream().map(d -> d.tick() + ":" + d.code()).toList();
        assertEquals(List.of("60:cooldown", "160:charge_too_short"), codes);
        Map<String, Object> rel = r.events("release").stream().filter(x -> "lamplighter".equals(x.get("actor")) && ((Number) x.get("tick")).intValue() == 170).findFirst().orElseThrow();
        assertEquals(1.35, ((Number) rel.get("scale")).doubleValue(), 1e-9, "early release scales by held/maxTicks");
    }

    @Test
    void mixedInputsPreemptPolicyCastsButStayLegal() {
        var res = studio.combat.model.EncounterLoader.check(Fx.example("prism-choir.encounter.json"), List.of(), Fx.example("prism-choir.mixed-inputs.json"));
        assertTrue(res.errors().isEmpty(), res.errors().toString());
        Fx.Run r = Fx.run(res.encounter(), 7);
        List<Map<String, Object>> pre = r.events("interrupt").stream().filter(x -> "preempted".equals(x.get("reason"))).toList();
        assertEquals(List.of(200, 250), pre.stream().map(x -> ((Number) x.get("tick")).intValue()).toList());
        Map<String, Object> rel = r.events("release").stream().filter(x -> "nova_lance".equals(x.get("ability")) && ((Number) x.get("tick")).intValue() == 280).findFirst().orElseThrow();
        assertEquals(1.56, ((Number) rel.get("scale")).doubleValue(), 1e-9);
        Map<String, Object> ph = r.events("phase").get(0);
        assertEquals("director", ph.get("cause"));
        assertEquals(300, ((Number) ph.get("tick")).intValue());
        List<String> codes = r.sim().outcome().rejections().stream().map(d -> d.tick() + ":" + d.code() + ":" + d.actor()).toList();
        assertEquals(List.of("301:not_controllable:colossus"), codes);
    }

    @Test
    void selfTargetsAreNormalisedAndCannotBeRedirected() {
        String inputs = String.join(",", Fx.cast(0, "hero", "guard", null), Fx.cast(5, "hero", "guard", "brute"));
        Fx.Run r = Fx.run(Fx.load(Fx.duel(inputs), "abilities[id=guard].cooldownTicks=0"), 1);
        Map<String, Object> gain = r.events("shield").get(0);
        assertEquals("hero", gain.get("actor"));
        assertEquals("hero", gain.get("target"), "a scripted self cast without target lands on the caster");
        assertEquals(1, r.events("shield").stream().filter(x -> "gain".equals(x.get("op"))).count());
        assertEquals(List.of("5:invalid_target"), r.sim().outcome().rejections().stream().map(d -> d.tick() + ":" + d.code()).toList());
        Encounter e = Fx.load(Fx.duel(""), "actors[id=hero].control=\"auto\"", "maxTicks=40");
        Fx.Run p = Fx.run(e, 1, sim -> sim.setPolicy("hero", ctx -> new Decision.Cast("guard", "brute", null, "redirect self buff")));
        assertTrue(p.events("shield").isEmpty());
        assertTrue(p.sim().outcome().rejections().stream().allMatch(d -> d.code().equals("invalid_target")));
        Fx.Run nan = Fx.run(Fx.load(Fx.duel(Fx.in(0, "hero", "move", "\"point\": [0, 64, 0]"))), 1,
                sim -> sim.submit(studio.combat.sim.Input.actor(1, "hero", new Decision.Move(new Vec3(Double.NaN, 64, 0), null, "nan"))));
        assertTrue(nan.sim().outcome().rejections().stream().anyMatch(d -> d.code().equals("invalid_target")));
        assertTrue(Double.isFinite(nan.sim().actor("hero").pos().x()));
    }
}
