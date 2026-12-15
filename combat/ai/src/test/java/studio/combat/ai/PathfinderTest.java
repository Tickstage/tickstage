package studio.combat.ai;

import static org.junit.jupiter.api.Assertions.*;

import org.junit.jupiter.api.Test;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Pathfinder;
import studio.combat.ai.geom.Vec3;

class PathfinderTest {

    private static void assertNoSolidCrossing(GridMap map, Vec3 from, Pathfinder.Result r) {
        Vec3 p = from;
        for (Vec3 w : r.waypoints()) {
            int steps = (int) Math.ceil(p.flatDist(w) / 0.1);
            for (int s = 0; s <= steps; s++) {
                Vec3 q = p.add(w.sub(p).scale(steps == 0 ? 0 : (double) s / steps));
                assertTrue(map.walkableAt(q), "path crosses solid at " + q);
            }
            p = w;
        }
    }

    @Test
    void shortStraightPathIsDirect() {
        GridMap map = Fixtures.openMap(20, 20);
        Vec3 from = new Vec3(2.5, 0, 2.5), to = new Vec3(12.5, 0, 2.5);
        Pathfinder.Result r = Pathfinder.toPoint(map, from, to, 0.1, Pathfinder.CellCost.NONE, 1000);
        assertEquals(Pathfinder.Status.FOUND, r.status());
        assertEquals(1, r.waypoints().size(), "open line should be smoothed to one waypoint");
        assertEquals(10.0, Pathfinder.pathLength(from, r.waypoints()), 1e-6);
    }

    @Test
    void detoursAroundWallWithoutCuttingCorners() {
        GridMap map = Fixtures.map(
                "##########",
                "#........#",
                "#........#",
                "#.######.#",
                "#........#",
                "#........#",
                "##########");
        Vec3 from = new Vec3(4.5, 0, 1.5), to = new Vec3(4.5, 0, 5.5);
        Pathfinder.Result r = Pathfinder.toPoint(map, from, to, 0.1, Pathfinder.CellCost.NONE, 1000);
        assertEquals(Pathfinder.Status.FOUND, r.status());
        double len = Pathfinder.pathLength(from, r.waypoints());
        assertTrue(len > 4.0 + 1.0, "must go around the wall, got " + len);
        assertNoSolidCrossing(map, from, r);
        assertTrue(r.waypoints().size() >= 2);
    }

    @Test
    void enclosedTargetIsUnreachableAndBudgetIsEnforced() {
        GridMap map = Fixtures.map(
                "#########",
                "#.......#",
                "#.#####.#",
                "#.#...#.#",
                "#.#####.#",
                "#.......#",
                "#########");
        Vec3 from = new Vec3(1.5, 0, 1.5), inside = new Vec3(4.5, 0, 3.5);
        Pathfinder.Result r = Pathfinder.toPoint(map, from, inside, 0.1, Pathfinder.CellCost.NONE, 1000);
        assertEquals(Pathfinder.Status.UNREACHABLE, r.status());
        Pathfinder.Result capped = Pathfinder.toPoint(Fixtures.openMap(60, 60), new Vec3(1.5, 0, 1.5),
                new Vec3(58.5, 0, 58.5), 0.1, Pathfinder.CellCost.NONE, 20);
        assertEquals(Pathfinder.Status.BUDGET_EXCEEDED, capped.status());
        assertTrue(capped.expansions() <= 21);
    }

    @Test
    void hazardCostMakesPathGoAroundDangerWhenAlternativeExists() {
        GridMap map = Fixtures.openMap(20, 20);
        Vec3 from = new Vec3(2.5, 0, 10.5), to = new Vec3(17.5, 0, 10.5), danger = new Vec3(10, 0, 10.5);
        Pathfinder.CellCost cost = (i, k) -> map.center(i, k).flatDist(danger) <= 3 ? 30 : 0;
        Pathfinder.Result r = Pathfinder.toPoint(map, from, to, 0.1, cost, 4000);
        assertEquals(Pathfinder.Status.FOUND, r.status());
        Vec3 p = from;
        for (Vec3 w : r.waypoints()) {
            for (int s = 0; s <= 20; s++) {
                Vec3 q = p.add(w.sub(p).scale(s / 20.0));
                assertTrue(q.flatDist(danger) > 2.5, "path enters danger at " + q);
            }
            p = w;
        }
        Pathfinder.Result direct = Pathfinder.toPoint(map, from, to, 0.1, Pathfinder.CellCost.NONE, 4000);
        assertTrue(Pathfinder.pathLength(from, r.waypoints()) > Pathfinder.pathLength(from, direct.waypoints()));
    }

    @Test
    void lineOfSightBlockedByPillarButNotByRubble() {
        GridMap map = Fixtures.map(
                "#########",
                "#.......#",
                "#...o...#",
                "#.......#",
                "#...,...#",
                "#.......#",
                "#########");
        assertFalse(map.lineOfSight(new Vec3(4.5, 0, 1.5), new Vec3(4.5, 0, 3.5)));
        assertTrue(map.lineOfSight(new Vec3(4.5, 0, 3.5), new Vec3(4.5, 0, 5.5)), "rubble does not block sight");
        assertFalse(map.walkable(4, 4), "rubble blocks walking");
    }
}
