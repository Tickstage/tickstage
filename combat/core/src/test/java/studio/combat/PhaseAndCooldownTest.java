package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.model.Diagnostic;

import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

class PhaseAndCooldownTest {
    private static List<String> codes(Fx.Run r) { return r.sim().outcome().rejections().stream().map(d -> d.tick() + ":" + d.code()).toList(); }

    @Test
    void phaseSwitchInterruptsCastSwapsAbilitiesAndGrantsTransitionImmunity() {
        String inputs = String.join(",",
                Fx.cast(5, "brute", "charge_up", "hero"),
                Fx.cast(10, "hero", "smite", "brute"),
                Fx.cast(20, "hero", "free", "brute"),
                Fx.cast(31, "brute", "dot", "hero"),
                Fx.cast(32, "brute", "poke", "hero"));
        Fx.Run r = Fx.run(Fx.load(Fx.duel(inputs)), 1);
        Map<String, Object> phase = r.events("phase").get(0);
        assertEquals("p2", phase.get("phase"));
        assertEquals("p1", phase.get("from"));
        assertEquals("hp", phase.get("cause"));
        Map<String, Object> intr = r.events("interrupt").get(0);
        assertEquals("charge_up", intr.get("ability"));
        assertEquals("phase", intr.get("reason"));
        assertEquals(10, ((Number) intr.get("tick")).intValue());
        Map<String, Object> immune = r.events("hit").stream().filter(h -> ((Number) h.get("tick")).intValue() == 20).findFirst().orElseThrow();
        assertEquals(true, immune.get("immune"), "damage during transition must be negated");
        assertTrue(codes(r).contains("31:not_available"), "p1-only ability must be rejected in p2: " + codes(r));
        assertTrue(r.events("release").stream().anyMatch(e -> "poke".equals(e.get("ability")) && "brute".equals(e.get("actor"))));
        assertTrue(r.events("hit").stream().noneMatch(h -> "charge_up".equals(h.get("ability"))));
    }

    @Test
    void transitionBlocksActionsAndDirectorPhaseIsForwardOnly() {
        String inputs = String.join(",",
                Fx.cast(10, "hero", "smite", "brute"),
                Fx.cast(15, "brute", "poke", "hero"),
                "{ \"tick\": 40, \"kind\": \"director\", \"op\": \"phase\", \"actor\": \"brute\", \"phase\": \"p1\" }");
        Fx.Run r = Fx.run(Fx.load(Fx.duel(inputs)), 1);
        assertTrue(codes(r).contains("15:transitioning"), codes(r).toString());
        assertTrue(codes(r).contains("40:bad_phase"), codes(r).toString());
    }

    @Test
    void cooldownGcdAndResourcesAreEnforcedExactly() {
        String inputs = String.join(",",
                Fx.cast(0, "hero", "jab", "brute"),
                Fx.cast(20, "hero", "jab", "brute"),
                Fx.cast(39, "hero", "jab", "brute"),
                Fx.cast(40, "hero", "jab", "brute"),
                Fx.cast(45, "hero", "poke", "brute"),
                Fx.cast(46, "hero", "free", "brute"),
                Fx.cast(60, "hero", "big", "brute"),
                Fx.cast(80, "hero", "big", "brute"),
                Fx.cast(81, "hero", "near", "brute"));
        Fx.Run r = Fx.run(Fx.load(Fx.duel(inputs)), 1);
        assertEquals(List.of("20:cooldown", "39:cooldown", "45:gcd", "80:resource", "81:out_of_range"), codes(r));
        Diagnostic cd = r.sim().outcome().rejections().get(0);
        assertEquals("hero", cd.actor());
        assertEquals("ready in 20 ticks", cd.hint());
        List<Object> releasedAt = r.events("release").stream().map(e -> e.get("tick")).toList();
        assertEquals(List.of(0, 40, 46, 60), releasedAt.stream().map(o -> ((Number) o).intValue()).toList());
    }

    @Test
    void interruptLockoutPutsTheInterruptedAbilityOnCooldown() {
        String inputs = String.join(",",
                Fx.cast(0, "brute", "charge_up", "hero"),
                Fx.cast(20, "hero", "kick", "brute"),
                Fx.cast(30, "brute", "charge_up", "hero"),
                Fx.cast(80, "brute", "charge_up", "hero"));
        Fx.Run r = Fx.run(Fx.load(Fx.duel(inputs)), 1);
        Map<String, Object> intr = r.events("interrupt").get(0);
        assertEquals("interrupted", intr.get("reason"));
        assertEquals("hero", intr.get("target"), "interrupt event names who interrupted");
        assertEquals(60, ((Number) intr.get("lockout")).intValue());
        assertTrue(codes(r).contains("30:cooldown"));
        assertEquals(2, r.events("cast").stream().filter(e -> "charge_up".equals(e.get("ability"))).count());
    }
}
