package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.model.Diagnostic;
import studio.combat.model.Effect;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.model.Vec3;
import studio.combat.replay.ReplaySchema;
import studio.combat.replay.Runs;
import studio.combat.sim.ActorView;
import studio.combat.sim.Decision;
import studio.combat.sim.PathResult;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;
import studio.combat.sim.TelegraphView;
import studio.combat.sim.WorldView;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

/** Static obstacles: XZ collision for every kind of motion, sight per ability, cover per effect, routing, refusals. */
class TerrainTest {
    static final String ALL = "\"zap\", \"zap_any\", \"aim\", \"spot\", \"bolt\", \"ghost\", \"glare\", \"quake\", \"pull\", \"shove\", \"dash\", \"call\"";

    /** A 40 x 30 rect lab (x -20..20, z -15..15, floor y 64). %OBS% / %ACTORS% / %INPUTS% are array bodies. */
    static String lab(String obstacles, String actors, String inputs) {
        return """
            {
              "format": "studio.encounter", "version": 1, "id": "terrain-lab", "seed": 1, "maxTicks": 300,
              "arena": { "shape": "rect", "center": [0, 64, 0], "width": 40, "depth": 30 },
              "terrain": { "obstacles": [ %OBS% ] },
              "abilities": [
                { "id": "zap", "target": "enemy", "range": 40, "requiresSight": true, "triggersGcd": false, "effects": [ { "type": "damage", "amount": 1 } ] },
                { "id": "zap_any", "target": "enemy", "range": 40, "triggersGcd": false, "effects": [ { "type": "damage", "amount": 1 } ] },
                { "id": "aim", "target": "enemy", "range": 40, "requiresSight": true, "windupTicks": 40, "triggersGcd": false, "effects": [ { "type": "damage", "amount": 1 } ] },
                { "id": "spot", "target": "point", "range": 40, "requiresSight": true, "triggersGcd": false, "effects": [ { "type": "cue", "fx": "spot" } ] },
                { "id": "bolt", "target": "enemy", "range": 40, "triggersGcd": false,
                  "effects": [ { "type": "projectile", "speed": 4, "cover": true, "effects": [ { "type": "damage", "amount": 5 } ] } ] },
                { "id": "ghost", "target": "enemy", "range": 40, "triggersGcd": false,
                  "effects": [ { "type": "projectile", "speed": 4, "effects": [ { "type": "damage", "amount": 5 } ] } ] },
                { "id": "glare", "target": "none", "triggersGcd": false,
                  "effects": [ { "type": "area", "shape": "circle", "at": "caster", "radius": 30, "cover": true, "effects": [ { "type": "damage", "amount": 3 } ] } ] },
                { "id": "quake", "target": "none", "triggersGcd": false,
                  "effects": [ { "type": "area", "shape": "circle", "at": "caster", "radius": 30, "effects": [ { "type": "damage", "amount": 3 } ] } ] },
                { "id": "pull", "target": "enemy", "range": 40, "triggersGcd": false,
                  "effects": [ { "type": "move", "who": "target", "mode": "toward", "distance": 30, "ticks": 1 } ] },
                { "id": "shove", "target": "enemy", "range": 40, "triggersGcd": false,
                  "effects": [ { "type": "move", "who": "target", "mode": "away", "distance": 30, "ticks": 2 } ] },
                { "id": "dash", "target": "enemy", "range": 40, "triggersGcd": false,
                  "effects": [ { "type": "move", "who": "caster", "mode": "toward", "distance": 30, "ticks": 1 } ] },
                { "id": "call", "target": "none", "triggersGcd": false, "effects": [ { "type": "spawn", "template": "imp", "count": 8, "spread": 6 } ] }
              ],
              "templates": [ { "id": "imp", "role": "imp", "hp": 10, "radius": 0.4, "brain": { "policy": "idle" } } ],
              "actors": [ %ACTORS% ],
              "inputs": [ %INPUTS% ]
            }
            """.replace("%OBS%", obstacles).replace("%ACTORS%", actors).replace("%INPUTS%", inputs);
    }

    static String box(String id, double x0, double z0, double x1, double z1, String extra) {
        return "{ \"id\": \"" + id + "\", \"min\": [" + x0 + ", 64, " + z0 + "], \"max\": [" + x1 + ", 68, " + z1 + "]" + (extra.isEmpty() ? "" : ", " + extra) + " }";
    }

    static String actor(String id, String team, double x, double z, double r, double speed, String control) {
        return "{ \"id\": \"" + id + "\", \"team\": \"" + team + "\", \"role\": \"x\", \"pos\": [" + x + ", 64, " + z + "], \"hp\": 1000, \"radius\": " + r
                + ", \"moveSpeed\": " + speed + ", \"control\": \"" + control + "\", \"abilities\": [" + ALL + "], \"brain\": { \"policy\": \"idle\" } }";
    }

    static String move(int tick, String actor, double x, double z) { return Fx.in(tick, actor, "move", "\"point\": [" + x + ", 64, " + z + "]"); }

    static String pose(int tick, String actor, double x, double z) { return Fx.in(tick, actor, "pose", "\"point\": [" + x + ", 64, " + z + "], \"yaw\": 0"); }

    static String poses(int from, int to, String actor, double x, double z) {
        List<String> l = new ArrayList<>();
        for (int t = from; t <= to; t++) l.add(pose(t, actor, x, z));
        return String.join(", ", l);
    }

    // ------------------------------------------------------------------ replay helpers

    @SuppressWarnings("unchecked")
    static List<Map<String, Object>> list(Object o) { return (List<Map<String, Object>>) o; }

    static double[] pos(Map<String, Object> m) {
        List<?> p = (List<?>) m.get("pos");
        return new double[]{((Number) p.get(0)).doubleValue(), ((Number) p.get(1)).doubleValue(), ((Number) p.get(2)).doubleValue()};
    }

    /** Positions of one actor per frame index (null where absent). */
    static List<double[]> track(Map<String, Object> replay, String id) {
        List<double[]> out = new ArrayList<>();
        for (Map<String, Object> f : list(replay.get("frames"))) {
            double[] p = null;
            for (Map<String, Object> a : list(f.get("actors"))) if (id.equals(a.get("id"))) p = pos(a);
            out.add(p);
        }
        return out;
    }

    static double boxDist(double[] b, double x, double z) {
        double dx = Math.max(Math.max(b[0] - x, 0), x - b[2]), dz = Math.max(Math.max(b[1] - z, 0), z - b[3]);
        return Math.sqrt(dx * dx + dz * dz);
    }

    /** Segment p -> q (XZ) passes through the open interior of box w (slab test). */
    static boolean crosses(double[] w, double[] p, double[] q) {
        double lo = 0, hi = 1;
        double[] o = {p[0], p[2]}, d = {q[0] - p[0], q[2] - p[2]}, mn = {w[0] + 1e-6, w[1] + 1e-6}, mx = {w[2] - 1e-6, w[3] - 1e-6};
        for (int k = 0; k < 2; k++) {
            if (Math.abs(d[k]) < 1e-15) { if (o[k] <= mn[k] || o[k] >= mx[k]) return false; continue; }
            double t1 = (mn[k] - o[k]) / d[k], t2 = (mx[k] - o[k]) / d[k];
            lo = Math.max(lo, Math.min(t1, t2));
            hi = Math.min(hi, Math.max(t1, t2));
        }
        return lo < hi;
    }

    /**
     * Independent of the engine's geometry: in every frame each body keeps its radius off every wall, and between consecutive
     * frames its center never passes through a wall (what tunnelling would look like; a chord round a corner is fine).
     */
    @SuppressWarnings("unchecked")
    static void assertNeverInsideWalls(Map<String, Object> replay) {
        Map<String, Object> terrain = (Map<String, Object>) replay.get("terrain");
        List<double[]> walls = new ArrayList<>();
        for (Map<String, Object> o : list(terrain.get("obstacles"))) {
            if (!Boolean.TRUE.equals(o.get("active")) || !((List<?>) o.get("blocks")).contains("move")) continue;
            List<?> mn = (List<?>) o.get("min"), mx = (List<?>) o.get("max");
            walls.add(new double[]{((Number) mn.get(0)).doubleValue(), ((Number) mn.get(2)).doubleValue(), ((Number) mx.get(0)).doubleValue(), ((Number) mx.get(2)).doubleValue()});
        }
        for (Map<String, Object> a : list(replay.get("actors"))) {
            String id = (String) a.get("id");
            double r = ((Number) a.get("radius")).doubleValue();
            List<double[]> tr = track(replay, id);
            for (int k = 0; k < tr.size(); k++) {
                double[] p = tr.get(k), q = k + 1 < tr.size() ? tr.get(k + 1) : null;
                if (p == null) continue;
                for (double[] w : walls) {
                    assertTrue(boxDist(w, p[0], p[2]) >= r - 2e-4, id + " overlaps a wall at frame " + k + " (" + p[0] + ", " + p[2] + ")");
                    if (q != null) assertFalse(crosses(w, p, q), id + " passed through a wall between frames " + k + " and " + (k + 1));
                }
            }
        }
    }

    static List<Map<String, Object>> events(Fx.Run run, String type, String actor) {
        List<Map<String, Object>> l = new ArrayList<>();
        for (Map<String, Object> e : run.events(type)) if (actor == null || actor.equals(e.get("actor"))) l.add(e);
        return l;
    }

    // ------------------------------------------------------------------ motion

    @Test
    void thinWallStopsHighSpeedBodiesOfEverySizeAndSealedSidesAreRefusedWithReason() {
        String json = lab(box("thin", -20, -0.025, 20, 0.025, ""),
                String.join(", ", actor("tiny", "a", 0, -3, 0.1, 64, "scripted"), actor("brute", "b", 0, 3, 0.5, 4, "scripted"),
                        actor("giant", "b", 6, 5, 2, 4, "scripted")),
                String.join(", ", Fx.cast(1, "brute", "pull", "tiny"), Fx.cast(1, "giant", "dash", "tiny"),
                        move(3, "tiny", 0, 10), move(5, "tiny", 15, -3)));
        Fx.Run run = Fx.run(Fx.load(json), 1);
        assertNeverInsideWalls(run.replay());
        for (double[] p : track(run.replay(), "tiny")) assertTrue(p[2] <= -0.125 + 1e-6, "tiny crossed the 0.05 thin wall: z=" + p[2]);
        for (double[] p : track(run.replay(), "giant")) assertTrue(p[2] >= 2.025 - 1e-6, "giant crossed the thin wall: z=" + p[2]);

        Map<String, Object> pulled = events(run, "displace", "tiny").get(0);
        assertEquals("thin", pulled.get("blocked"), "the pull is cut at the wall and says by what");
        assertEquals(-0.1251, ((Number) ((List<?>) pulled.get("to")).get(2)).doubleValue(), 1e-3);
        assertEquals("thin", events(run, "displace", "giant").get(0).get("blocked"));

        Map<String, Object> refused = events(run, "reject", "tiny").get(0);
        assertEquals("unreachable", refused.get("code"));
        assertEquals("move", refused.get("choice"));
        assertTrue(refused.get("path") instanceof List<?>, "a refused move carries the (partial) route: " + refused);
        assertTrue(String.valueOf(refused.get("reason")).contains("no walkable route"), String.valueOf(refused.get("reason")));
        List<double[]> tiny = track(run.replay(), "tiny");
        double[] last = tiny.get(tiny.size() - 1);
        assertEquals(15, last[0], 1e-6, "3.2 blocks per tick along the wall still arrives exactly");
        assertEquals(-3, last[2], 1e-6);
    }

    @Test
    void bodiesTurnThroughTheGateAndTheBigOneWalksAround() {
        String json = lab(String.join(", ", box("west", -20, -0.5, -0.75, 0.5, ""), box("east", 0.75, -0.5, 14, 0.5, "")),
                String.join(", ", actor("small", "a", -4, -6, 0.3, 6, "scripted"), actor("big", "a", 4, -6, 1, 6, "scripted"),
                        actor("fast", "a", 0, -10, 0.5, 64, "scripted"), actor("dummy", "b", -18, 12, 0.5, 0, "scripted")),
                String.join(", ", move(1, "small", -3, 8), move(1, "big", 3, 8), move(1, "fast", 0, 10)));
        Fx.Run run = Fx.run(Fx.load(json), 1);
        assertNeverInsideWalls(run.replay());
        double[][] goals = {{-3, 8}, {3, 8}, {0, 10}};
        String[] ids = {"small", "big", "fast"};
        for (int k = 0; k < 3; k++) {
            List<double[]> tr = track(run.replay(), ids[k]);
            double[] end = tr.get(tr.size() - 1);
            assertEquals(goals[k][0], end[0], 1e-6, ids[k] + " x");
            assertEquals(goals[k][1], end[2], 1e-6, ids[k] + " z");
            for (int i = 1; i < tr.size(); i++)
                if (tr.get(i - 1)[2] < 0 && tr.get(i)[2] >= 0) {
                    double[] a = tr.get(i - 1), b = tr.get(i);
                    double x = a[0] + (b[0] - a[0]) * (0 - a[2]) / (b[2] - a[2]);
                    if (!ids[k].equals("big")) assertTrue(Math.abs(x) < 0.75, ids[k] + " crossed z=0 at x=" + x + ", outside the 1.5 gate");
                    else assertTrue(x > 14, "the 2-wide body cannot use the 1.5 gate and must go round the east end, crossed at x=" + x);
                }
        }
        for (String id : List.of("small", "big")) {
            Map<String, Object> d = events(run, "decision", id).get(0);
            assertTrue(((List<?>) d.get("path")).size() >= 2, id + " decision shows its detour: " + d);
        }
    }

    @Test
    void separationNeverPushesABodyIntoAWall() {
        String json = lab(box("wall", -10, 0, 10, 1, ""),
                String.join(", ", actor("small", "a", 0, -0.35, 0.3, 4, "scripted"), actor("big", "b", 0, -5, 1.5, 4, "scripted")),
                move(1, "big", 0, -0.5));
        Fx.Run run = Fx.run(Fx.load(json), 1);
        assertNeverInsideWalls(run.replay());
    }

    @Test
    void sealedRoomsAreRefusedAndADynamicallyBlockedMoveIsDroppedSoMixedControlNeverLocks() {
        String room = String.join(", ", box("n", 7, 2.5, 13, 3, ""), box("s", 7, -3, 13, -2.5, ""), box("w", 7, -3, 7.5, 3, ""), box("e", 12.5, -3, 13, 3, ""));
        String corridor = String.join(", ", box("cl", -3, -8, -1, 8, ""), box("cr", 1, -8, 3, 8, ""));
        String json = lab(room + ", " + corridor,
                String.join(", ", actor("prisoner", "a", 10, 0, 0.5, 4, "scripted"), actor("plug", "b", 0, 0, 0.9, 0, "scripted"),
                        actor("runner", "a", 0, -11, 0.5, 4, "mixed").replace("{ \"policy\": \"idle\" }", "{ \"rangeMax\": 30 }")),
                String.join(", ", move(1, "prisoner", 0, 0), move(1, "runner", 0, 10), poses(1, 299, "plug", 0, 0)));
        Fx.Run run = Fx.run(Fx.load(json), 1);
        assertNeverInsideWalls(run.replay());
        Map<String, Object> sealed = events(run, "reject", "prisoner").get(0);
        assertEquals("unreachable", sealed.get("code"));
        assertNotNull(sealed.get("path"));

        Map<String, Object> stuck = null;
        for (Map<String, Object> e : events(run, "reject", "runner")) if ("stuck".equals(e.get("code"))) { stuck = e; break; }
        assertNotNull(stuck, "the runner pinned by a posed body gives up its move instead of pushing forever");
        assertEquals("input", stuck.get("source"));
        int at = ((Number) stuck.get("tick")).intValue();
        assertTrue(at < 120, "dropped within the stuck window, at " + at);
        boolean policyResumed = false;
        for (Map<String, Object> e : events(run, "decision", "runner"))
            if (((Number) e.get("tick")).intValue() > at && "policy".equals(e.get("source"))) policyResumed = true;
        assertTrue(policyResumed, "mixed lock released: the brain decides again after the dropped input move");
    }

    @Test
    void pathBudgetRefusesWithAPartialRoute() {
        List<String> walls = new ArrayList<>();
        for (int k = 0; k < 8; k++) {
            double z = -10 + 2.6 * k;
            walls.add(k % 2 == 0 ? box("w" + k, -20, z, 15, z + 0.4, "") : box("w" + k, -15, z, 20, z + 0.4, ""));
        }
        String json = lab(String.join(", ", walls),
                String.join(", ", actor("walker", "a", 0, -13, 0.5, 4, "scripted"), actor("dummy", "b", 0, 14, 0.5, 0, "scripted")),
                move(1, "walker", 0, 13));
        Encounter roomy = Fx.load(json), tight = Fx.load(json, "terrain.pathBudget=16");

        Simulation ok = new Simulation(roomy);
        PathResult full = ok.path(new Vec3(0, 64, -13), new Vec3(0, 64, 13), 0.5);
        assertTrue(full.ok(), full.reason());
        assertTrue(full.points().size() >= 8, "the snake needs a waypoint per wall end: " + full.points());
        assertNull(ok.check("walker", new Decision.Move(new Vec3(0, 64, 13), null, "t")));

        Simulation sim = new Simulation(tight);
        PathResult cut = sim.path(new Vec3(0, 64, -13), new Vec3(0, 64, 13), 0.5);
        assertFalse(cut.ok());
        assertEquals("path_budget", cut.code());
        assertTrue(cut.expanded() > 16);
        WorldView.Rejection r = sim.check("walker", new Decision.Move(new Vec3(0, 64, 13), null, "t"));
        assertEquals("path_budget", r.code());
        Fx.Run run = Fx.run(tight, 1);
        Map<String, Object> rej = events(run, "reject", "walker").get(0);
        assertEquals("path_budget", rej.get("code"));
        assertFalse(((List<?>) rej.get("path")).isEmpty(), "the partial route toward the goal is in the reject event");
    }

    // ------------------------------------------------------------------ sight and cover

    @Test
    void sightIsChosenPerAbilityAndCoverPerEffect() {
        String obstacles = String.join(", ", box("pillar", -2, -0.5, 2, 0.5, ""), box("rail", 6, -0.25, 10, 0.25, "\"blocks\": [\"move\"]"));
        String actors = String.join(", ", actor("hero", "a", 0, -5, 0.5, 4, "scripted"), actor("mate", "a", 8, -5, 0.5, 4, "scripted"),
                actor("foe", "b", 0, 5, 0.5, 4, "scripted"), actor("foe2", "b", 8, 3, 0.5, 4, "scripted"));
        Encounter enc = Fx.load(lab(obstacles, actors, ""));
        Simulation s = new Simulation(enc);
        assertTrue(s.hasTerrain());
        assertEquals("no_line_of_sight", s.check("hero", Decision.cast("zap", "foe", "t")).code());
        assertNull(s.check("hero", Decision.cast("zap_any", "foe", "t")), "abilities without requiresSight ignore walls (v1 behaviour)");
        assertNull(s.check("mate", Decision.cast("zap", "foe", "t")));
        assertNull(s.check("mate", Decision.cast("zap", "foe2", "t")), "a move-only rail does not block sight");
        assertEquals("no_line_of_sight", s.check("hero", Decision.castAt("spot", new Vec3(0, 64, 5), "t")).code());
        assertNull(s.check("hero", Decision.castAt("spot", new Vec3(5, 64, 0), "t")));
        assertFalse(s.canSee("hero", "foe"));
        assertTrue(s.canSee("mate", "foe"));
        assertFalse(s.walkable(new Vec3(8, 64, 0), 0.5), "but it blocks walking");

        String inputs = String.join(", ", Fx.cast(1, "mate", "aim", "foe"), poses(10, 89, "foe", -1, 2),
                Fx.cast(15, "hero", "bolt", "foe"), Fx.cast(15, "hero", "ghost", "foe"), poses(90, 100, "foe", 0, 5),
                Fx.cast(95, "foe", "glare", null), Fx.cast(97, "foe", "quake", null));
        Fx.Run run = Fx.run(Fx.load(lab(obstacles, actors, inputs)), 1);

        Map<String, Object> lost = events(run, "interrupt", "mate").get(0);
        assertEquals("no_line_of_sight", lost.get("reason"), "the target stepped behind the pillar during the windup");
        assertEquals(41, ((Number) lost.get("tick")).intValue());

        Map<String, Object> absorbed = events(run, "cancel", "hero").get(0);
        assertEquals("obstructed", absorbed.get("reason"));
        assertEquals("pillar", absorbed.get("obstacle"));
        double[] impact = pos(absorbed);
        assertTrue(Math.abs(impact[0]) <= 2 + 1e-3 && Math.abs(impact[2]) <= 0.5 + 1e-3, "impact point lies on the pillar: " + List.of(impact[0], impact[2]));
        boolean ghostHit = false;
        for (Map<String, Object> h : events(run, "hit", "hero")) if ("ghost".equals(h.get("ability"))) ghostHit = true;
        assertTrue(ghostHit, "a projectile without cover flies through (v1 behaviour)");

        Map<String, Object> glare = null, quake = null;
        for (Map<String, Object> e : events(run, "area", "foe")) {
            if ("glare".equals(e.get("ability"))) glare = e;
            if ("quake".equals(e.get("ability"))) quake = e;
        }
        assertEquals(List.of("mate"), glare.get("hits"));
        assertEquals(List.of("hero"), glare.get("covered"), "the pillar shields hero from the cover area");
        assertEquals(Boolean.TRUE, glare.get("cover"));
        assertEquals(List.of("hero", "mate"), quake.get("hits"), "an area without cover crosses obstacles");
        assertNull(quake.get("covered"));
    }

    @Test
    void telegraphQueriesIncludeCover() {
        Encounter enc = Fx.load(lab(box("pillar", -2, -0.5, 2, 0.5, ""),
                String.join(", ", actor("hero", "a", 0, -5, 0.5, 4, "scripted"), actor("foe", "b", 0, 5, 0.5, 4, "scripted")), ""));
        Simulation s = new Simulation(enc);
        TelegraphView covered = new TelegraphView(1, "foe", "b", "glare", "circle", new Vec3(0, 64, 5), 0, 30, 0, 0, 0, 0, "enemies", 0, 10, true);
        TelegraphView open = new TelegraphView(2, "foe", "b", "quake", "circle", new Vec3(0, 64, 5), 0, 30, 0, 0, 0, 0, "enemies", 0, 10);
        assertTrue(covered.touches(new Vec3(0, 64, -5), 0.5), "touches stays the pure shape test");
        assertFalse(s.telegraphHits(covered, new Vec3(0, 64, -5), 0.5));
        assertTrue(s.telegraphHits(covered, new Vec3(8, 64, -5), 0.5));
        assertTrue(s.telegraphHits(open, new Vec3(0, 64, -5), 0.5));
    }

    // ------------------------------------------------------------------ poses, spawns, summons

    @Test
    void posesSpawnsAndSummonsNeverLandInWalls() {
        String obstacles = String.join(", ", box("wall", -10, -0.25, 10, 0.25, ""), box("block", 12, 4, 16, 8, ""));
        String json = lab(obstacles,
                String.join(", ", actor("summoner", "a", 0, -1.2, 0.5, 4, "scripted"), actor("player", "a", -5, -5, 0.5, 4, "scripted"),
                        actor("dummy", "b", 0, 10, 0.5, 0, "scripted")),
                String.join(", ", pose(2, "player", -5, 0), pose(3, "player", -5, -0.4), Fx.cast(5, "summoner", "call", null),
                        "{ \"tick\": 6, \"kind\": \"director\", \"op\": \"spawn\", \"template\": \"imp\", \"pos\": [14, 64, 6], \"team\": \"b\" }"));
        Fx.Run run = Fx.run(Fx.load(json), 1);
        assertNeverInsideWalls(run.replay());
        Map<String, Object> rej = events(run, "reject", "player").get(0);
        assertEquals("obstructed", rej.get("code"));
        assertEquals("pose", rej.get("source"));
        assertEquals(-0.7501, track(run.replay(), "player").get(3)[2], 1e-6, "an overlapping pose is pushed out like the arena edge clamps");
        int imps = 0;
        for (Map<String, Object> sp : run.events("spawn")) {
            double[] p = pos(sp);
            if ("summoner".equals(sp.get("owner"))) {
                imps++;
                assertTrue(p[2] <= -0.65 + 1e-6 || Math.abs(p[0]) >= 10.4 - 1e-6, "summons appear on the caster's side of the wall: " + List.of(p[0], p[2]));
            } else assertTrue(boxDist(new double[]{12, 4, 16, 8}, p[0], p[2]) >= 0.4 - 1e-6, "director spawn pushed out of the block");
        }
        assertEquals(8, imps);
    }

    // ------------------------------------------------------------------ validation

    @Test
    void terrainValidationReportsEverythingAtOnce() {
        String obstacles = String.join(", ", box("flat", 0, 0, 0, 2, ""), "{ \"id\": \"low\", \"min\": [5, 64, 5], \"max\": [6, 64.8, 6] }",
                "{ \"id\": \"high\", \"min\": [8, 70, 8], \"max\": [9, 72, 9] }", box("dup", -9, -9, -8, -8, ""), box("dup", -7, -9, -6, -8, ""),
                box("none", 3, 3, 4, 4, "\"blocks\": []"), box("rest", -3, 9, -2, 10, "\"hieght\": 3"));
        String json = lab(obstacles, String.join(", ", actor("inwall", "a", -8.5, -8.5, 0.5, 4, "scripted"), actor("b1", "b", 10, 10, 0.5, 4, "scripted")), "");
        EncounterLoader.Result r = EncounterLoader.check(json, List.of());
        assertNull(r.encounter());
        List<String> codes = new ArrayList<>();
        for (Diagnostic d : r.diagnostics()) codes.add(d.code());
        assertTrue(codes.contains("unknown_field"), codes.toString());
        r = EncounterLoader.check(json.replace(", \"hieght\": 3", ""), List.of());
        codes.clear();
        for (Diagnostic d : r.diagnostics()) codes.add(d.severity() + ":" + d.code() + "@" + d.path());
        assertTrue(codes.contains("error:bad_value@$.terrain.obstacles[0]"), codes.toString());
        assertTrue(codes.contains("warning:low_obstacle@$.terrain.obstacles[1]"), codes.toString());
        assertTrue(codes.contains("warning:off_layer@$.terrain.obstacles[2]"), codes.toString());
        assertTrue(codes.contains("error:duplicate_id@$.terrain.obstacles[4].id"), codes.toString());
        assertTrue(codes.contains("error:too_few@$.terrain.obstacles[5].blocks"), codes.toString());
        assertTrue(codes.contains("error:inside_obstacle@$.actors[0].pos"), codes.toString());

        String warnOnly = lab(box("w", -10, -0.25, 10, 0.25, ""), String.join(", ", actor("p", "a", 0, -3, 0.5, 4, "scripted"), actor("q", "b", 0, 3, 0.5, 4, "scripted")),
                pose(3, "p", 0, 0));
        EncounterLoader.Result w = EncounterLoader.check(warnOnly, List.of());
        assertNotNull(w.encounter());
        assertEquals("inside_obstacle", w.diagnostics().get(0).code());
        assertEquals(3, w.diagnostics().get(0).tick());
    }

    // ------------------------------------------------------------------ compatibility

    @Test
    void v1ShapesStayAndFlatArenasUseTheOldCodePaths() {
        Encounter prism = Fx.load(Fx.example("prism-choir.encounter.json"));
        assertNull(prism.terrain());
        Encounter rebuilt = new Encounter(prism.id(), prism.name(), prism.seed(), prism.maxTicks(), prism.decisionIntervalTicks(), prism.arena(),
                prism.statuses(), prism.abilities(), prism.templates(), prism.actors(), prism.inputs(), prism.source());
        assertEquals(Runs.light(prism, 3).digest(), Runs.light(rebuilt, 3).digest());
        Encounter.AbilityDef ab = prism.abilities().get("facet_cleave");
        assertFalse(new Encounter.AbilityDef(ab.id(), ab.name(), ab.target(), ab.range(), ab.cost(), ab.cooldownTicks(), ab.windupTicks(), ab.charge(),
                ab.recoveryTicks(), ab.interruptible(), ab.triggersGcd(), ab.anim(), ab.fx(), ab.effects(), ab.tags()).requiresSight());
        assertFalse(new Effect.Area("circle", "caster", 1, 0, 90, 0, 0, 0, "enemies", null, null, List.of()).cover());
        assertFalse(new Effect.Projectile(1, null, List.of()).cover());

        Simulation flat = new Simulation(prism);
        assertFalse(flat.hasTerrain());
        assertTrue(flat.obstacles().isEmpty());
        PathResult straight = flat.path(new Vec3(0, 64, 0), new Vec3(3, 64, 4), 0.5);
        assertEquals(List.of(new Vec3(3, 64, 4)), straight.points());
        assertEquals(5, straight.length(), 1e-12);

        WorldView legacy = new WorldView() {
            public int tick() { return 0; }
            public Encounter encounter() { return prism; }
            public List<ActorView> actors() { return List.of(); }
            public ActorView actor(String id) { return null; }
            public List<TelegraphView> telegraphs() { return List.of(); }
            public Map<String, Double> threat(String actor) { return Map.of(); }
            public Rejection check(String actor, Decision d) { return null; }
            public boolean insideArena(Vec3 p, double margin) { return prism.arena().contains(p, margin); }
            public Vec3 clampToArena(Vec3 p, double margin) { return prism.arena().clamp(p, margin); }
        };
        assertFalse(legacy.hasTerrain());
        assertTrue(legacy.lineOfSight(new Vec3(0, 64, 0), new Vec3(5, 64, 5)));
        assertTrue(legacy.path(new Vec3(0, 64, 0), new Vec3(1, 64, 1), 0.5).ok());
        TelegraphView t = new TelegraphView(1, "x", "a", "y", "circle", new Vec3(0, 64, 0), 0, 2, 0, 0, 0, 0, "enemies", 0, 1);
        assertEquals(t.touches(new Vec3(1, 64, 0), 0.5), legacy.telegraphHits(t, new Vec3(1, 64, 0), 0.5));
    }

    @Test
    @SuppressWarnings("unchecked")
    void declaredButInertTerrainChangesNothingButTheReplayDescription() {
        String src = Fx.example("bramble-gate.encounter.json");
        Map<String, Object> tree = Fx.tree(src);
        tree.put("terrain", Json.parse("{ \"obstacles\": [ { \"id\": \"banner\", \"min\": [0, 70, 0], \"max\": [1, 72, 1] } ] }"));
        Encounter inert = EncounterLoader.fromTree(tree), flat = Fx.load(src);
        assertNotNull(inert.terrain());
        assertFalse(new Simulation(inert).hasTerrain(), "an off-layer obstacle never reaches the simulation");
        for (long seed = 1; seed <= 3; seed++) assertEquals(Runs.light(flat, seed).digest(), Runs.light(inert, seed).digest());
        Map<String, Object> a = Runs.recorded(flat, 2, true, 100), b = Runs.recorded(inert, 2, true, 100);
        assertNull(a.get("terrain"));
        Map<String, Object> terrain = (Map<String, Object>) b.get("terrain");
        assertEquals(Boolean.FALSE, list(terrain.get("obstacles")).get(0).get("active"));
        b.remove("terrain");
        assertEquals(JsonWriter.write(a), JsonWriter.write(b));
    }

    // ------------------------------------------------------------------ the example

    static final String PG = "terrain/pillar-gate";

    @Test
    void pillarGateGoldenReplay() throws Exception {
        Encounter enc = Fx.load(Fx.example(PG + ".encounter.json"));
        String fresh = JsonWriter.pretty(Runs.recorded(enc, enc.seed(), true, 100), 2);
        java.nio.file.Path p = Fx.examples().resolve(PG + ".replay.json");
        if (Boolean.getBoolean("combat.terrain.regen")) java.nio.file.Files.writeString(p, fresh);
        assertTrue(java.nio.file.Files.exists(p), "missing golden " + p + "; run mvn test -Dtest=TerrainTest -Dcombat.terrain.regen=true");
        assertEquals(java.nio.file.Files.readString(p), fresh, "pillar-gate golden replay drifted from the engine");
        assertEquals(List.of(), ReplaySchema.schema().validate(Json.parse(fresh)));
    }

    @Test
    @SuppressWarnings("unchecked")
    void pillarGateShowsRoutingSightCoverAndWallsAcrossSeeds() {
        Encounter enc = Fx.load(Fx.example(PG + ".encounter.json"));
        Map<String, Integer> winners = new java.util.TreeMap<>(), seen = new java.util.TreeMap<>();
        for (long seed = 1; seed <= 16; seed++) {
            Map<String, Object> r = Runs.recorded(enc, seed, true, 0);
            Map<String, Object> sum = (Map<String, Object>) r.get("summary");
            assertNotEquals("timeout", sum.get("reason"), "seed " + seed);
            winners.merge(String.valueOf(sum.get("winner")), 1, Integer::sum);
            assertNeverInsideWalls(r);
            for (Map<String, Object> e : list(r.get("events"))) {
                String type = (String) e.get("type");
                if (type.equals("decision") && e.get("path") != null) seen.merge("routed", 1, Integer::sum);
                if (type.equals("decision") && String.valueOf(e.get("reason")).startsWith("flank for sight")) seen.merge("flank", 1, Integer::sum);
                if (type.equals("interrupt") && "no_line_of_sight".equals(e.get("reason"))) seen.merge("sight_lost", 1, Integer::sum);
                if (type.equals("area") && e.get("covered") != null) seen.merge("covered", 1, Integer::sum);
                if (type.equals("cancel") && "obstructed".equals(e.get("reason"))) seen.merge("obstructed", 1, Integer::sum);
                if (type.equals("displace") && e.get("blocked") != null) seen.merge("wall_stop", 1, Integer::sum);
            }
            for (String id : List.of("bulwark", "lumen", "quill", "pip", "keeper")) {
                List<double[]> tr = track(r, id);
                double rad = id.equals("keeper") ? 1.3 : id.equals("pip") ? 0.3 : id.equals("bulwark") ? 0.5 : 0.45;
                for (int k = 1; k < tr.size(); k++) {
                    double[] a = tr.get(k - 1), b = tr.get(k);
                    if (a == null || b == null || (a[2] < 0) == (b[2] < 0)) continue;
                    double x = a[0] + (b[0] - a[0]) * (0 - a[2]) / (b[2] - a[2]);
                    assertTrue(Math.abs(x) <= 2 - rad + 1e-3, id + " crossed the gate line at x=" + x + " (seed " + seed + ")");
                }
            }
        }
        assertTrue(winners.getOrDefault("party", 0) > 0 && winners.getOrDefault("keeper", 0) > 0, "both sides win sometimes: " + winners);
        for (String k : List.of("routed", "flank", "sight_lost", "covered", "obstructed", "wall_stop"))
            assertTrue(seen.getOrDefault(k, 0) > 0, "never saw " + k + ": " + seen);
    }

    @Test
    void pillarGateIsDeterministic() throws Exception {
        Encounter enc = Fx.load(Fx.example(PG + ".encounter.json"));
        assertEquals(JsonWriter.write(Runs.recorded(enc, 11, true, 100)), JsonWriter.write(Runs.recorded(enc, 11, true, 100)));
        List<String> seq = new ArrayList<>();
        for (long s = 1; s <= 8; s++) seq.add(Runs.light(enc, s).digest());
        for (long s = 1; s <= 3; s++)
            assertEquals(seq.get((int) s - 1), ((Map<?, ?>) Runs.recorded(enc, s, true, 100).get("summary")).get("digest"), "recording must not perturb seed " + s);
        java.util.concurrent.ExecutorService ex = java.util.concurrent.Executors.newFixedThreadPool(4);
        try {
            List<java.util.concurrent.Future<String>> fs = new ArrayList<>();
            for (long s = 8; s >= 1; s--) { long seed = s; fs.add(ex.submit(() -> Runs.light(enc, seed).digest())); }
            List<String> par = new ArrayList<>();
            for (java.util.concurrent.Future<String> f : fs) par.add(0, f.get());
            assertEquals(seq, par);
        } finally {
            ex.shutdownNow();
        }
        Simulation sim = new Simulation(enc, SimOptions.defaults().withSeed(1));
        assertEquals(4, sim.obstacles().size(), "the lintel is off the layer");
    }
}
