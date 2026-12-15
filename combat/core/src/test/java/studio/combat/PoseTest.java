package studio.combat;

import org.junit.jupiter.api.Test;
import studio.combat.json.JsonWriter;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.model.Vec3;
import studio.combat.replay.InputRecorder;
import studio.combat.replay.ReplayRecorder;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.Decision;
import studio.combat.sim.Input;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;
import studio.combat.sim.WorldView;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

/** Externally authoritative positions (player / director takeover) via submitPose and kind=pose inputs. */
class PoseTest {
    /** Collects events and one actor's post-tick pose. */
    static final class Watch implements CombatListener {
        final String actor;
        final List<CombatEvent> events = new ArrayList<>();
        final Map<Integer, Vec3> pos = new HashMap<>();
        final Map<Integer, Double> yaw = new HashMap<>();

        Watch(Simulation sim, String actor) { this.actor = actor; sim.addListener(this); }

        @Override public void onEvent(CombatEvent e) { events.add(e); }

        @Override public void onTickEnd(int tick, WorldView w) {
            if (w.actor(actor) == null) return;
            pos.put(tick, w.actor(actor).pos());
            yaw.put(tick, w.actor(actor).yaw());
        }

        List<CombatEvent> of(String type) { return events.stream().filter(e -> e.type().equals(type)).toList(); }

        List<String> poseRejects() {
            return of("reject").stream().filter(e -> "pose".equals(e.data().get("source"))).map(e -> e.tick() + ":" + e.data().get("code")).toList();
        }
    }

    static void stepThrough(Simulation s, int tick) { while (s.tick() <= tick && !s.finished()) s.step(); }

    static List<String> codes(Simulation s) {
        var o = s.outcome();
        assertNotNull(o);
        return o.rejections().stream().map(d -> d.tick() + ":" + d.code()).toList();
    }

    @Test
    void poseAppliesBeforeSameTickInputs() {
        Encounter e = Fx.load(Fx.duel(""));
        Simulation s = new Simulation(e);
        Watch w = new Watch(s, "hero");
        s.submitPose(5, "hero", new Vec3(0, 64, 3.5), 135);
        s.submit(Input.actor(5, "hero", new Decision.Cast("near", "brute", null, "melee right after the step")));
        stepThrough(s, 5);
        assertTrue(w.of("reject").isEmpty(), w.of("reject").toString());
        CombatEvent cast = w.of("cast").get(0);
        assertEquals(5, cast.tick());
        assertEquals("near", cast.ability());
        assertEquals(1, w.of("hit").size(), "near (range 2) lands only because the pose moved the hero first");
        assertEquals(0, w.pos.get(5).x());
        assertEquals(3.5, w.pos.get(5).z());
        assertEquals(135, w.yaw.get(5), "the posed yaw survives the cast's automatic facing in the same tick");

        Simulation noPose = new Simulation(e);
        Watch w2 = new Watch(noPose, "hero");
        noPose.submit(Input.actor(5, "hero", new Decision.Cast("near", "brute", null, "melee without stepping")));
        stepThrough(noPose, 5);
        assertEquals("out_of_range", w2.of("reject").get(0).data().get("code"));

        Simulation latePose = new Simulation(e);
        Watch w3 = new Watch(latePose, "hero");
        latePose.submitPose(6, "hero", new Vec3(0, 64, 3.5), 135);
        latePose.submit(Input.actor(5, "hero", new Decision.Cast("near", "brute", null, "pose arrives one tick too late")));
        stepThrough(latePose, 6);
        assertEquals("out_of_range", w3.of("reject").get(0).data().get("code"));
        assertEquals(3.5, w3.pos.get(6).z());
    }

    @Test
    void poseNeverCancelsCastsAndOverridesWalkingAndSeparation() {
        Encounter e = Fx.load(Fx.duel(""), "abilities[id=smite].windupTicks=30");
        Simulation s = new Simulation(e);
        Watch w = new Watch(s, "hero");
        Watch b = new Watch(s, "brute");
        s.submit(Input.actor(0, "hero", new Decision.Cast("smite", "brute", null, "long windup")));
        for (int t = 1; t <= 20; t++) s.submitPose(t, "hero", new Vec3(-0.2 * t, 64, -5), 90);
        stepThrough(s, 31);
        assertTrue(w.of("interrupt").isEmpty(), "strafing during the windup must not cancel it");
        assertEquals(30, w.of("release").get(0).tick());
        for (int t = 1; t <= 20; t++) {
            assertEquals(-0.2 * t, w.pos.get(t).x(), "tick " + t);
            assertEquals(-5, w.pos.get(t).z());
            assertEquals(90, w.yaw.get(t), "no turning toward the cast target on posed ticks");
        }

        // Body separation: the posed hero overlaps the brute and stays put; the brute takes the whole overlap.
        s.submitPose(40, "hero", new Vec3(0, 64, 4.4), 0);
        Vec3 bruteBefore = s.actor("brute").pos();
        stepThrough(s, 40);
        assertEquals(4.4, w.pos.get(40).z());
        assertEquals(0, w.pos.get(40).x());
        assertEquals(1.0, w.pos.get(40).distXZ(b.pos.get(40)), 1e-9);
        assertEquals(bruteBefore.z() + 0.4, b.pos.get(40).z(), 1e-9);

        // Walking: a move issued in the posed tick waits; the stale destination is kept and walking resumes next tick.
        s.submitPose(50, "hero", new Vec3(0, 64, 0), 0);
        s.submit(Input.actor(50, "hero", new Decision.Move(new Vec3(5, 64, -5), null, "walk off")));
        stepThrough(s, 51);
        assertEquals(new Vec3(0, 64, 0), w.pos.get(50));
        assertEquals(s.actor("hero").moveSpeed() / 20, w.pos.get(51).distXZ(new Vec3(0, 64, 0)), 1e-9);
        assertEquals(new Vec3(5, 64, -5), s.actor("hero").moveTarget());
    }

    @Test
    void illegalPosesAreRefusedWithCodesNeverThrown() {
        Encounter e = Fx.load(Fx.duel(""), "actors[id=brute].control=\"auto\"", "actors[id=brute].brain={\"policy\":\"idle\"}");
        Simulation s = new Simulation(e);
        Watch w = new Watch(s, "hero");
        s.submitPose(2, "hero", new Vec3(1, 64, -5), 0);
        s.submitPose(2, "hero", new Vec3(2, 64, -5), 0);
        s.submitPose(3, "ghost", new Vec3(0, 64, 0), 0);
        s.submitPose(4, "hero", new Vec3(Double.NaN, 64, 0), 0);
        s.submitPose(4, "hero", new Vec3(0, 64, -4), Double.POSITIVE_INFINITY);
        s.submitPose(4, "hero", null, 0);
        s.submitPose(5, "brute", new Vec3(0, 64, 4), 0);
        for (int t = 6; t <= 10; t++) s.submitPose(t, "hero", new Vec3(30, 64, 0), 0);
        s.submitPose(11, "hero", new Vec3(19.9, 64, 0), -270);
        stepThrough(s, 11);
        s.submitPose(3, "hero", new Vec3(0, 64, 0), 0);
        s.step();
        assertEquals(new Vec3(1, 64, -5), w.pos.get(2), "the first pose of a tick counts");
        assertEquals(19.5, w.pos.get(11).x(), 1e-12, "inside the floor but within a body radius of the edge: clamped");
        assertEquals(90, w.yaw.get(11), 1e-12, "yaw is wrapped to (-180, 180]");
        assertEquals(List.of("2:duplicate_pose", "4:invalid_pose", "4:invalid_pose", "4:invalid_pose", "5:not_controllable",
                "6:outside_arena", "7:outside_arena", "8:outside_arena", "9:outside_arena", "10:outside_arena", "12:late"), w.poseRejects());
        for (CombatEvent r : w.of("reject")) {
            assertNotNull(r.actor());
            assertNotNull(r.pos(), "a refusal carries the authoritative position for the host to snap to");
            assertEquals("pose", r.data().get("choice"));
        }
        s.close();
        Simulation done = new Simulation(e);
        // Same pattern through a finished run: a same-code streak is listed once, but every refusal is counted.
        for (int t = 6; t <= 10; t++) done.submitPose(t, "hero", new Vec3(30, 64, 0), 0);
        done.submitPose(3, "ghost", new Vec3(0, 64, 0), 0);
        done.submitPose(4, "hero", new Vec3(Double.NaN, 64, 0), 0);
        done.submitPose(4, "hero", null, 0);
        done.run();
        assertEquals(List.of("3:unknown_actor", "4:invalid_pose", "6:outside_arena"), codes(done));
        assertEquals(8, done.outcome().rejectionCount());
    }

    @Test
    void deadSummonsCannotBePosedLiveScriptedSummonsCan() {
        Encounter e = Fx.load(Fx.duel(""));
        Simulation s = new Simulation(e);
        Watch w = new Watch(s, "brute.imp.2");
        s.submit(Input.actor(0, "brute", new Decision.Cast("call", null, null, "summon")));
        s.submit(Input.actor(1, "hero", new Decision.Cast("smite", "brute.imp.1", null, "kill one")));
        for (String imp : List.of("brute.imp.1", "brute.imp.2"))
            s.submit(Input.director(2, new Input.Director("control", imp, null, null, null, null, "scripted", null)));
        s.submitPose(3, "brute.imp.1", new Vec3(0, 64, 0), 0);
        s.submitPose(3, "brute.imp.2", new Vec3(3, 64, 0), 45);
        stepThrough(s, 3);
        assertEquals(List.of("3:dead"), w.poseRejects());
        assertEquals(new Vec3(3, 64, 0), w.pos.get(3));
    }

    @Test
    void forcedMotionRootAndResyncKeepTheSimulationAuthoritative() {
        Encounter e = Fx.load(Fx.duel(""),
                "abilities[id=bolt].effects=[{\"type\":\"move\",\"who\":\"target\",\"mode\":\"away\",\"distance\":4,\"ticks\":4}]",
                "abilities[id=dot].effects=[{\"type\":\"status\",\"status\":\"dazed\"}]",
                "statuses[id=dazed].flags=[\"root\"]");
        Simulation s = new Simulation(e);
        Watch w = new Watch(s, "hero");
        s.submit(Input.actor(10, "brute", new Decision.Cast("bolt", "hero", null, "knockback")));
        s.submit(Input.actor(30, "brute", new Decision.Cast("dot", "hero", null, "root")));
        Vec3 stand = new Vec3(0, 64, -5);
        for (int t = 1; t <= 15; t++) s.submitPose(t, "hero", stand, 0);
        stepThrough(s, 15);
        CombatEvent kb = w.of("displace").get(0);
        assertEquals(10, kb.tick());
        assertEquals("hero", kb.actor());
        assertEquals(-6, w.pos.get(10).z(), 1e-9, "the pose at tick 10 applies, then the knockback's first step moves it");
        assertEquals(-9, w.pos.get(13).z(), 1e-9, "the host ignored the knockback: the simulation completes it anyway");
        assertEquals(-9, w.pos.get(15).z(), 1e-9, "after it the stale position is refused until the host resyncs");
        assertEquals(List.of("11:forced_motion", "12:forced_motion", "13:forced_motion", "14:desync", "15:desync"), w.poseRejects());
        Vec3 sim = s.actor("hero").pos();
        s.submitPose(16, "hero", sim.add(new Vec3(0.5, 0, 0)), 0);
        s.submitPose(17, "hero", stand, 0);
        stepThrough(s, 17);
        assertEquals(stand, w.pos.get(17), "once resynced, poses are authoritative again");

        s.submitPose(31, "hero", stand.add(new Vec3(1, 0, 0)), 10);
        s.submitPose(32, "hero", stand, 45);
        s.submitPose(33, "hero", stand.add(new Vec3(0.03, 0, 0)), 50);
        stepThrough(s, 33);
        assertTrue(s.actor("hero").hasFlag("root"));
        assertEquals(List.of("11:forced_motion", "12:forced_motion", "13:forced_motion", "14:desync", "15:desync", "31:rooted"), w.poseRejects());
        assertEquals(45, w.yaw.get(32), "a rooted actor may still turn");
        assertEquals(stand, w.pos.get(33), "a near-identical pose under root keeps the simulated position exactly");
        assertEquals(50, w.yaw.get(33));
    }

    @Test
    void aSilentHostCannotUndoAKnockbackWithAStalePose() {
        Encounter e = Fx.load(Fx.duel(""),
                "abilities[id=bolt].effects=[{\"type\":\"move\",\"who\":\"target\",\"mode\":\"away\",\"distance\":4,\"ticks\":4}]");
        Simulation s = new Simulation(e);
        Watch w = new Watch(s, "hero");
        Vec3 stand = new Vec3(0, 64, -5);
        s.submitPose(10, "hero", stand, 0);
        s.submit(Input.actor(10, "brute", new Decision.Cast("bolt", "hero", null, "knockback")));
        s.submitPose(16, "hero", stand, 0);
        stepThrough(s, 16);
        assertEquals(List.of("16:desync"), w.poseRejects(), "no poses during the knockback, then the old spot: refused");
        assertEquals(-9, w.pos.get(16).z(), 1e-9);
        s.submitPose(17, "hero", new Vec3(0.4, 64, -9.3), 0);
        stepThrough(s, 17);
        assertEquals(new Vec3(0.4, 64, -9.3), w.pos.get(17), "a host that followed the displace event is accepted");
    }

    @Test
    void handingTheActorBackToTheBrainEndsTheTakeover() {
        Encounter e = Fx.load(Fx.duel(""), "actors[id=hero].brain={\"policy\":\"idle\"}");
        Simulation s = new Simulation(e);
        Watch w = new Watch(s, "hero");
        for (int t = 1; t <= 22; t++) s.submitPose(t, "hero", new Vec3(0.1 * t, 64, -5), 0);
        s.submit(Input.director(20, new Input.Director("control", "hero", null, null, null, null, "auto", null)));
        stepThrough(s, 22);
        assertEquals(new Vec3(2.0, 64, -5).x(), w.pos.get(20).x(), 1e-12, "poses run before inputs: the tick-20 pose still applies");
        assertEquals(List.of("21:not_controllable", "22:not_controllable"), w.poseRejects());
        assertEquals(w.pos.get(20), w.pos.get(22), "refused ticks fall back to normal simulated movement");
        assertEquals("auto", s.actor("hero").control());
    }

    @Test
    void recordedLiveSessionReplaysOfflineWithTheSameDigest() {
        String json = Fx.example("prism-choir.encounter.json");
        Simulation live = new Simulation(Fx.load(json), SimOptions.defaults().withSeed(7));
        InputRecorder rec = new InputRecorder(live);
        ReplayRecorder liveReplay = new ReplayRecorder(live, 100);
        live.submit(Input.director(0, new Input.Director("control", "starcaller", null, null, null, null, "mixed", null)));
        for (int t = 1; t <= 400 && !live.finished(); t++) {
            Vec3 p = new Vec3(3 + 4 * StrictMath.sin(t / 37.0), 64 + t * 1e-3, -9 + 2 * StrictMath.cos(t / 23.0));
            if (t == 30) live.submitPose(t, "starcaller", new Vec3(Double.NaN, 64, 0), 0);
            live.submitPose(t, "starcaller", p, t * 7.3 + 1e-7);
            if (t == 60) live.submit(Input.actor(t, "starcaller", new Decision.Cast("star_bolt", "colossus", null, "player bolt")));
            if (t == 61) live.submitPose(t, "starcaller", p.add(new Vec3(1, 0, 0)), 0);
            if (t == 150) live.submit(Input.actor(140, "starcaller", new Decision.Hold(null, "late")));
            if (t == 200) live.submit(Input.actor(t, "starcaller", new Decision.Move(new Vec3(-4, 64, -6), "colossus", "walk with face")));
            live.step();
        }
        live.run();
        assertEquals(1, rec.skipped(), "the NaN pose cannot be written as JSON; it was refused without effect");
        String inputs = JsonWriter.write(rec.toJson());
        var loaded = EncounterLoader.check(json, List.of(), inputs);
        assertTrue(loaded.errors().isEmpty(), loaded.errors().toString());
        Simulation off = new Simulation(loaded.encounter(), SimOptions.defaults().withSeed(7));
        ReplayRecorder offReplay = new ReplayRecorder(off, 100);
        off.run();
        assertEquals(live.digest(), off.digest());
        assertEquals(live.outcome().durationTicks(), off.outcome().durationTicks());
        assertEquals(live.outcome().winner(), off.outcome().winner());
        assertEquals(JsonWriter.write(liveReplay.toJson().get("frames")), JsonWriter.write(offReplay.toJson().get("frames")));
        List<String> liveCodes = codes(live).stream().filter(c -> !c.endsWith(":late") && !c.endsWith(":invalid_pose")).toList();
        assertEquals(liveCodes, codes(off));
        assertTrue(liveCodes.contains("61:duplicate_pose"), liveCodes.toString());
        assertNotEquals(Fx.run(Fx.load(json), 7).sim().digest(), live.digest(), "the takeover really changed the fight");
    }

    @Test
    void playerTakeoverExampleRunsOfflineAndStaysPinned() {
        var res = EncounterLoader.check(Fx.example("prism-choir.encounter.json"), List.of(), Fx.example("prism-choir.player-takeover.json"));
        assertTrue(res.errors().isEmpty(), res.errors().toString());
        assertEquals(List.of(10, 40, 62, 90), res.diagnostics().stream().filter(d -> d.code().equals("not_controllable")).map(d -> d.tick()).toList(),
                "only the generic per-input warnings for cast/release; poses after the director's control switch are not flagged");
        Fx.Run r = Fx.run(res.encounter(), 7);
        assertEquals(List.of("120:outside_arena", "121:duplicate_pose"), codes(r.sim()));
        Map<String, Object> bolt = r.events("cast").stream().filter(x -> "starcaller".equals(x.get("actor")) && "star_bolt".equals(x.get("ability"))).findFirst().orElseThrow();
        assertEquals(10, ((Number) bolt.get("tick")).intValue(), "in range only because the tick-10 pose applied first");
        Map<String, Object> lance = r.events("release").stream().filter(x -> "nova_lance".equals(x.get("ability"))).findFirst().orElseThrow();
        assertEquals(62, ((Number) lance.get("tick")).intValue(), "the charge survived 20 ticks of strafing poses");
        assertTrue(r.events("interrupt").stream().noneMatch(x -> "starcaller".equals(x.get("actor")) && ((Number) x.get("tick")).intValue() < 200));
        assertEquals("9377f8451fd73546", r.sim().digest());
        CliTest.Out o = CliTest.cli("simulate", CliTest.ex("prism-choir.encounter.json"), "--inputs", CliTest.ex("prism-choir.player-takeover.json"), "--summary-only");
        assertEquals(0, o.code());
        @SuppressWarnings("unchecked") Map<String, Object> outcome = (Map<String, Object>) o.json().get("outcome");
        assertEquals("9377f8451fd73546", outcome.get("digest"));
    }
}
