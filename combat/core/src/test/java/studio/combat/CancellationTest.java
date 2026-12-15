package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.model.Encounter;

import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

/** Pending work owned by a cancelled scope (phase change, death) must never land. */
class CancellationTest {
    private static String pending() {
        return String.join(",",
                Fx.cast(0, "brute", "doom", "hero"),
                Fx.cast(1, "brute", "delayed", "hero"),
                Fx.cast(2, "brute", "bolt", "hero"),
                Fx.cast(3, "brute", "dot", "hero"),
                Fx.cast(10, "hero", "smite", "brute"));
    }

    private static void assertNoLateHitsOnHero(Fx.Run r, int cutTick) {
        for (Map<String, Object> e : r.events("hit"))
            if ("hero".equals(e.get("target")))
                assertTrue(((Number) e.get("tick")).intValue() <= cutTick, "late hit landed on hero after cancellation: " + e);
    }

    @Test
    void phaseChangeCancelsTelegraphsDelaysProjectilesAndRepeats() {
        Fx.Run r = Fx.run(Fx.load(Fx.duel(pending())), 1);
        assertEquals(10, r.tickOf("phase"));
        assertNoLateHitsOnHero(r, 10);
        List<Map<String, Object>> cancels = r.events("cancel");
        assertTrue(cancels.stream().anyMatch(c -> "telegraph".equals(c.get("kind")) && "phase".equals(c.get("reason")) && ((Number) c.get("tick")).intValue() == 10),
                "telegraph must be announced as cancelled at the phase tick: " + cancels);
        assertTrue(cancels.stream().anyMatch(c -> "projectile".equals(c.get("kind")) && "phase".equals(c.get("reason"))), "projectile in flight must be cancelled");
        assertTrue(r.events("area").stream().noneMatch(a -> "doom".equals(a.get("ability"))), "doom must never resolve");
        // the repeat already pulsed at tick 3 only
        long dotHits = r.events("hit").stream().filter(h -> "dot".equals(h.get("ability"))).count();
        assertEquals(1, dotHits);
        assertEquals(1000, ((Number) r.sim().actor("hero").hp()).doubleValue() + 20, 1e-9);
    }

    @Test
    void deathCancelsEverythingTheCasterStarted() {
        Encounter e = Fx.load(Fx.duel(pending()), "abilities[id=smite].effects[0].amount=5000");
        Fx.Run r = Fx.run(e, 1);
        assertEquals(10, r.tickOf("death"));
        assertNoLateHitsOnHero(r, 10);
        assertTrue(r.events("cancel").stream().allMatch(c -> "death".equals(c.get("reason"))));
        assertEquals("victory", r.sim().outcome().reason());
        assertEquals("a", r.sim().outcome().winner());
        assertEquals(11, r.sim().outcome().durationTicks(), "run ends at the tick the last enemy died");
    }

    @Test
    void ownerDeathDespawnsSummonsAndTheyStopActing() {
        String inputs = String.join(",", Fx.cast(0, "brute", "call", null), Fx.cast(30, "hero", "smite", "brute"));
        Encounter e = Fx.load(Fx.duel(inputs), "abilities[id=smite].effects[0].amount=5000", "maxTicks=200");
        Fx.Run r = Fx.run(e, 1);
        List<Map<String, Object>> spawns = r.events("spawn");
        assertEquals(2, spawns.size());
        assertEquals("brute.imp.1", spawns.get(0).get("actor"));
        assertTrue(r.events("hit").stream().anyMatch(h -> "brute.imp.1".equals(h.get("actor"))), "imps act while the owner lives");
        List<Map<String, Object>> despawns = r.events("despawn");
        assertEquals(2, despawns.size());
        for (Map<String, Object> d : despawns) {
            assertEquals("owner_gone", d.get("reason"));
            assertEquals(30, ((Number) d.get("tick")).intValue());
        }
        for (Map<String, Object> ev : r.events())
            if (String.valueOf(ev.get("actor")).startsWith("brute.imp") && !"despawn".equals(ev.get("type")))
                assertTrue(((Number) ev.get("tick")).intValue() <= 30, "summon acted after cleanup: " + ev);
        @SuppressWarnings("unchecked") List<Map<String, Object>> actors = (List<Map<String, Object>>) r.replay().get("actors");
        assertTrue(actors.stream().anyMatch(a -> "brute.imp.2".equals(a.get("id")) && ((Number) a.get("removedTick")).intValue() == 30));
    }
}
