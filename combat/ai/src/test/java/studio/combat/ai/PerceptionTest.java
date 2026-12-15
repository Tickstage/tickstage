package studio.combat.ai;

import static org.junit.jupiter.api.Assertions.*;

import java.util.List;
import org.junit.jupiter.api.Test;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.Json;
import studio.combat.ai.perception.Perceiver;
import studio.combat.ai.team.Blackboard;

class PerceptionTest {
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

    // 观察者在 (9.5, 1.5)，面朝 +Z（yaw 0）
    final PerceivedActor me = Fixtures.actor("me", "party", "healer", 9.5, 1.5, 0, 100);

    private Observation look(PerceivedActor enemy, Perceiver p) {
        Fixtures.World w = new Fixtures.World(map).constant(0, 20, List.of(me, enemy), List.of());
        return w.observe(p, 20, Fixtures.self(me, List.of()), BoardView.EMPTY);
    }

    @Test
    void enemyInFrontAndInSightIsVisible() {
        Observation o = look(Fixtures.actor("e", "foe", "boss", 3.5, 6.5, 0, 100), new Perceiver("me", Fixtures.perception(20, 160, 2, 0, 50)));
        assertTrue(o.actor("e").visible());
        assertEquals("sight", o.actor("e").source());
    }

    @Test
    void blindSpotBehindIsNotSeenButHearingRangeIs() {
        Perceiver p = new Perceiver("me", Fixtures.perception(20, 120, 2, 0, 50));
        // 正右侧 6 格（方位角约 -87°）：超出 120° 视野角
        PerceivedActor behind = new PerceivedActor("e", "foe", "boss", "e", new Vec3(15.5, 0, 1.2), 0, 100, 100, "idle", null, true, true, 0, "sight");
        Observation o = look(behind, p);
        assertNull(o.actor("e"), "enemy at the side/back outside FOV must be invisible");
        PerceivedActor close = new PerceivedActor("e", "foe", "boss", "e", new Vec3(10.9, 0, 1.2), 0, 100, 100, "idle", null, true, true, 0, "sight");
        Observation o2 = look(close, new Perceiver("me", Fixtures.perception(20, 120, 2, 0, 50)));
        assertEquals("hearing", o2.actor("e").source(), "inside hearing range regardless of facing");
    }

    @Test
    void pillarBlocksLineOfSight() {
        Perceiver p = new Perceiver("me", Fixtures.perception(20, 360, 1, 0, 50));
        Observation o = look(Fixtures.actor("e", "foe", "boss", 9.5, 7.5, 0, 100), p);
        assertNull(o.actor("e"), "enemy directly behind the pillar is hidden");
    }

    @Test
    void memoryKeepsLastKnownPositionThenForgets() {
        Perceiver p = new Perceiver("me", Fixtures.perception(20, 360, 1, 0, 10));
        PerceivedActor e = Fixtures.actor("e", "foe", "boss", 3.5, 6.5, 0, 100);
        Fixtures.World w = new Fixtures.World(map).constant(0, 5, List.of(me, e), List.of());
        // 第 6 tick 起敌人躲到柱子后面
        PerceivedActor hidden = Fixtures.actor("e", "foe", "boss", 9.5, 7.5, 0, 40);
        w.constant(6, 40, List.of(me, hidden), List.of());
        w.observe(p, 5, Fixtures.self(me, List.of()), BoardView.EMPTY);
        Observation o = w.observe(p, 12, Fixtures.self(me, List.of()), BoardView.EMPTY);
        PerceivedActor m = o.actor("e");
        assertNotNull(m);
        assertFalse(m.visible());
        assertEquals("memory", m.source());
        assertEquals(5, m.lastSeenTick());
        assertEquals(3.5, m.pos().x(), 1e-9, "remembers the old position, not the true one");
        assertEquals(100, m.hp(), 1e-9, "remembers old hp, not the hidden true hp");
        Observation later = w.observe(p, 30, Fixtures.self(me, List.of()), BoardView.EMPTY);
        assertNull(later.actor("e"), "forgotten after memoryTicks");
    }

    @Test
    void teammateSightingsAreSharedViaBlackboard() {
        Perceiver p = new Perceiver("me", Fixtures.perception(20, 360, 1, 0, 50));
        PerceivedActor hidden = Fixtures.actor("e", "foe", "boss", 9.5, 7.5, 0, 100);
        Fixtures.World w = new Fixtures.World(map).constant(0, 20, List.of(me, hidden), List.of());
        Blackboard b = new Blackboard();
        b.postSighting(Fixtures.at(hidden, 18));
        Observation o = w.observe(p, 20, Fixtures.self(me, List.of()), b.view(20));
        assertNotNull(o.actor("e"));
        assertEquals("team", o.actor("e").source());
        assertFalse(o.actor("e").visible());
    }

    @Test
    void reactionDelayHazardSeenOnlyAfterDelay() {
        PerceivedHazard h = new PerceivedHazard("hz1", "boss", "spike", "circle", new Vec3(9.5, 0, 1.5), 2, 0, 100, 140, 100, 50);
        Fixtures.World w = new Fixtures.World(map).constant(0, 140, List.of(me), List.of(h));
        Perceiver fast = new Perceiver("me", Fixtures.perception(20, 160, 2, 2, 50));
        Perceiver slow = new Perceiver("me", Fixtures.perception(20, 160, 2, 15, 50));
        int firstFast = -1, firstSlow = -1;
        for (int t = 95; t <= 130; t++) {
            if (firstFast < 0 && !w.observe(fast, t, Fixtures.self(me, List.of()), BoardView.EMPTY).hazards().isEmpty()) firstFast = t;
            if (firstSlow < 0 && !w.observe(slow, t, Fixtures.self(me, List.of()), BoardView.EMPTY).hazards().isEmpty()) firstSlow = t;
        }
        assertEquals(102, firstFast);
        assertEquals(115, firstSlow);
        Observation o = w.observe(new Perceiver("me", Fixtures.perception(20, 160, 2, 15, 50)), 120,
                Fixtures.self(me, List.of()), BoardView.EMPTY);
        assertEquals(105, o.perceivedTick());
        assertEquals(105, o.hazards().get(0).firstSeenTick());
    }

    @Test
    void futureHazardInHostFrameIsFilteredOut() {
        // 即使宿主错误地把未来才发布的预警塞进帧里，感知层也会按 publishTick 过滤
        PerceivedHazard future = new PerceivedHazard("hz9", "boss", "nova", "ring", new Vec3(9.5, 0, 1.5), 8, 3, 60, 90, 60, 80);
        Fixtures.World w = new Fixtures.World(map).rawFrame(50, List.of(me), List.of(future));
        Observation o = w.observe(new Perceiver("me", Fixtures.perception(20, 160, 2, 0, 50)), 50,
                Fixtures.self(me, List.of()), BoardView.EMPTY);
        assertTrue(o.hazards().isEmpty());
        assertFalse(o.knownEnemySkills().contains("nova"));
    }

    @Test
    void hiddenTruthDoesNotChangeObservationBytes() {
        // 两个世界只在「看不见的东西」上不同：柱后敌人的位置/血量/动作，以及尚未发布的预警
        PerceivedActor seen = Fixtures.actor("boss", "foe", "boss", 3.5, 6.5, 0, 100);
        PerceivedActor hiddenA = Fixtures.actor("add", "foe", "add", 9.5, 7.5, 0, 100);
        PerceivedActor hiddenB = new PerceivedActor("add", "foe", "add", "add", new Vec3(10.2, 0, 7.8), 90, 13, 100,
                "cast:secret_skill", "me", true, true, 0, "sight");
        PerceivedHazard future = new PerceivedHazard("hz1", "boss", "secret_nova", "circle", new Vec3(9.5, 0, 1.5), 3, 0, 30, 60, 30, 99);
        Fixtures.World a = new Fixtures.World(map).constant(0, 25, List.of(me, seen, hiddenA), List.of());
        Fixtures.World b = new Fixtures.World(map).constant(0, 25, List.of(me, seen, hiddenB), List.of(future));
        Perceiver pa = new Perceiver("me", Fixtures.perception(20, 360, 1, 3, 50));
        Perceiver pb = new Perceiver("me", Fixtures.perception(20, 360, 1, 3, 50));
        for (int t = 0; t <= 25; t++) {
            Observation oa = a.observe(pa, t, Fixtures.self(me, List.of()), BoardView.EMPTY);
            Observation ob = b.observe(pb, t, Fixtures.self(me, List.of()), BoardView.EMPTY);
            assertEquals(Json.write(oa.toJson()), Json.write(ob.toJson()), "tick " + t);
            assertFalse(ob.knownEnemySkills().contains("secret_skill"));
        }
    }

    @Test
    void knownEnemySkillsOnlyAfterSeeingTheCast() {
        PerceivedActor casting = new PerceivedActor("boss", "foe", "boss", "boss", new Vec3(3.5, 0, 6.5), 0, 100, 100,
                "cast:prism_crush", "me", true, true, 0, "sight");
        PerceivedActor idle = Fixtures.actor("boss", "foe", "boss", 3.5, 6.5, 0, 100);
        Fixtures.World w = new Fixtures.World(map).constant(0, 9, List.of(me, idle), List.of())
                .constant(10, 20, List.of(me, casting), List.of());
        Perceiver p = new Perceiver("me", Fixtures.perception(20, 360, 1, 4, 50));
        assertFalse(w.observe(p, 12, Fixtures.self(me, List.of()), BoardView.EMPTY).knownEnemySkills().contains("prism_crush"));
        assertTrue(w.observe(p, 14, Fixtures.self(me, List.of()), BoardView.EMPTY).knownEnemySkills().contains("prism_crush"));
    }
}
