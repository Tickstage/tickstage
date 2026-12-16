package studio.combat.paper;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import studio.combat.json.Json;
import studio.combat.paper.engine.*;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.jupiter.api.Assertions.*;

class LiveCombatTest {
    @TempDir Path root;
    final ProjectRegistry<String> registry = new ProjectRegistry<>();
    final AtomicInteger stops = new AtomicInteger();
    final UUID player = UUID.randomUUID();
    final Port port = new Port();
    final List<String> log = new ArrayList<>();
    final StageProbe stage = new StageProbe();
    final List<FxSink.Pose> poses = new ArrayList<>();
    final Fakes.FakeSink sink = new Fakes.FakeSink(Set.of("prism_shatter")) {
        @Override public Handle play(FxMap.Entry entry, String world, Pose pose, String tag) {
            assertTrue(entry.followYaw());
            assertEquals("halo", entry.channel());
            assertEquals(100, entry.timeoutTicks());
            poses.add(pose);
            var handle = new Fakes.FakeHandle() {
                @Override public void move(Pose p) { poses.add(p); }
            };
            handles.add(handle);
            return handle;
        }
    };

    private static class StageProbe extends Fakes.FakeStage {
        int interactions, bars, tickets = 1;
        RigActor rig;
        @Override public void syncLive(ActorView actor, ActorFrame frame, boolean controlled) {
            if (actor.id().equals("prism")) {
                rig.initial(frame);
                interactions = bars = actor.alive() ? 1 : 0;
            }
        }
        @Override public FxSink.Pose bone(String actor, String bone) { return rig.bone(bone); }
        @Override public int liveInteractions() { return interactions; }
        @Override public int activeBossBars() { return bars; }
        @Override public int chunkTickets() { return tickets; }
        @Override public int liveEntities() { return super.liveEntities() + interactions; }
        @Override public void dispose() { super.dispose(); interactions = bars = tickets = 0; }
    }

    private static class Port extends Fakes.FakePort implements LivePlayerPort {
        double hp = 20, max = 20;
        int restores, moves;
        boolean eligible = true, failReward;
        final List<Double> damage = new ArrayList<>(), heals = new ArrayList<>();
        final List<DropTable.Reward> rewards = new ArrayList<>();
        @Override public void bind(UUID id, double actorMax, LiveRules rules) { if (rules.directHp()) max = actorMax; }
        @Override public void restore(UUID id) { restores++; max = 20; }
        @Override public double maxHealth(UUID id) { return max; }
        @Override public boolean eligible(UUID id) { return eligible; }
        @Override public void applyDamage(UUID id, double amount, boolean lethal, boolean core) {
            assertTrue(core);
            damage.add(amount);
            hp = lethal ? 0 : hp - amount;
        }
        @Override public void applyHeal(UUID id, double amount) { heals.add(amount); hp += amount; }
        @Override public void syncHealth(UUID id, double health) { hp = health; }
        @Override public void displace(UUID id, double[] dest) {
            moves++;
            poses.put(id, new Pose("arena_world", dest[0], dest[1], dest[2], 0, 65.62, 0, 0, 1, false));
        }
        @Override public void reward(UUID id, DropTable.Reward reward, String world, double[] point) throws java.io.IOException {
            if (failReward) throw new java.io.IOException("mailbox unavailable");
            rewards.add(reward);
        }
    }

    private Path project() { return root.resolve("projects/crystal"); }

    private void install() throws Exception {
        Path fixture = Path.of(getClass().getResource("/projects/crystal").toURI());
        try (var files = Files.walk(fixture)) {
            for (Path path : files.toList()) {
                Path dst = project().resolve(fixture.relativize(path));
                if (Files.isDirectory(path)) Files.createDirectories(dst);
                else Files.copy(path, dst);
            }
        }
        Files.writeString(root.resolve("fx-map.json"), "{\"format\":\"studio.combat.fxmap\",\"version\":1,\"map\":{}}");
        reload("initial");
    }

    private void reload(String settings) throws Exception {
        registry.reload(root, settings, new Scenarios(root.resolve("encounters"), List.of(), getClass().getClassLoader()),
                "fx-map.json", item -> assertTrue(item.material().startsWith("minecraft:")), stops::incrementAndGet);
    }

    private ProjectRegistry.Project duel() { return registry.current().projects().get("crystal:duel"); }

    private CombatSession open() {
        stage.rig = new RigActor(duel().actors().entries().getFirst().rig(), 1);
        port.poses.put(player, new PlayerPort.Pose("arena_world", 0, 64, 0, 0, 65.62, 0, 0, 1, false));
        var session = CombatSession.openLive("match", duel(), 7L, "arena_world", 0, 64, 0, stage, sink,
                Fakes.realCaps(), Fakes.cfg(0, 0), port, log::add);
        assertTrue(session.join(player, "prism").startsWith("§c"));
        assertFalse(session.hasParticipant(player));
        assertTrue(session.join(player).startsWith("§a"));
        assertEquals("hero", session.controlledBy(player));
        assertFalse(session.join(UUID.randomUUID()).startsWith("§a"));
        return session;
    }

    @Test void liveRecordingReplaysWithCoreCli() throws Exception {
        install();
        var session = open();
        for (int i = 0; i < 10; i++) session.tick();
        assertTrue(stage.actors.get("hero").bodyHidden());
        assertEquals(List.of(5.0, 1.0), port.damage);
        assertEquals(14, port.hp);
        assertEquals(3, port.moves);
        assertEquals(-0.6, port.pose(player).z(), 1e-6);
        assertEquals(1, stage.liveInteractions());
        assertEquals(1, stage.activeBossBars());
        assertEquals(1, sink.running());
        assertEquals(-1, poses.getFirst().x(), 1e-6);
        assertEquals(66.25, poses.getFirst().y());
        assertEquals(180, poses.getFirst().yaw());
        assertTrue(poses.stream().anyMatch(p -> p.y() == 67.25 && p.yaw() == 270 && Math.abs(p.z() - 1) < 1e-6));
        assertTrue(session.cast(player, "restore", null).startsWith("§a"));
        session.tick();
        assertEquals(List.of(2.0), port.heals);
        assertEquals(16, port.hp);
        assertFalse(session.attack(UUID.randomUUID(), "prism", 20, 1));
        assertTrue(session.attack(player, "prism", 9, 1));
        assertFalse(session.attack(player, "prism", 9, 1));
        session.tick();
        assertEquals(12, session.simulation().actor("prism").hp());
        assertTrue(session.attack(player, "prism", 9, 1));
        session.tick();
        assertEquals("party", session.outcome().winner());
        assertEquals(1, port.rewards.size());
        assertEquals(2, port.rewards.getFirst().items().size());
        assertEquals(3, port.rewards.getFirst().items().getFirst().amount());
        checkClosed(session);

        var docs = session.exportDocuments();
        String base = session.snapshot().base();
        for (String suffix : List.of(".encounter.json", ".inputs.json", ".replay.json"))
            Files.writeString(root.resolve(base + suffix), docs.get(base + suffix));
        String inputs = docs.get(base + ".inputs.json");
        assertTrue(inputs.contains("external_damage"));
        assertTrue(inputs.contains("player#1:melee"));
        Path replay = root.resolve("cli.replay.json");
        String result = CliParityTest.cli("simulate", root.resolve(base + ".encounter.json").toString(), "--seed", "7",
                "--inputs", root.resolve(base + ".inputs.json").toString(), "--out", replay.toString());
        Map<?, ?> outcome = (Map<?, ?>) ((Map<?, ?>) Json.parse(result)).get("outcome");
        assertEquals(session.outcome().winner(), outcome.get("winner"));
        assertEquals(session.digest(), outcome.get("digest"));
        String live = docs.get(base + ".replay.json"), offline = Files.readString(replay);
        assertEquals(List.of(11L), events(live, "phase", "tick"));
        assertEquals(List.of("pulse", "restore", "strike"), events(live, "cast", "ability"));
        assertEquals(events(live, "phase", "tick"), events(offline, "phase", "tick"));
        assertEquals(events(live, "cast", "ability"), events(offline, "cast", "ability"));
        assertEquals(live, offline);
        assertEquals(true, session.verify().get("match"));
    }

    private static List<?> events(String replay, String type, String key) {
        List<?> rows = (List<?>) ((Map<?, ?>) Json.parse(replay)).get("events");
        return rows.stream().map(e -> (Map<?, ?>) e).filter(e -> type.equals(e.get("type"))).map(e -> e.get(key)).toList();
    }

    private void checkClosed(CombatSession session) {
        assertTrue(session.coreClosed());
        assertEquals(CombatSession.State.CLOSED, session.state());
        assertEquals(0, session.residualEntities());
        assertEquals(0, stage.liveInteractions() + stage.activeBossBars() + stage.chunkTickets() + stage.liveEntities());
        assertEquals(0, sink.running());
        assertEquals(0, session.fx().active());
        assertEquals(1, port.restores);
        assertTrue(session.participantIds().isEmpty());
        session.cleanup("again");
        assertEquals(1, stage.disposeCalls);
        assertEquals(1, port.restores);
    }

    @Test void forcedCleanupRestoresDirectHealthAndInterruptsActiveFx() throws Exception {
        install();
        Path meta = project().resolve("encounters/duel.meta.json");
        Files.writeString(meta, Files.readString(meta).replace("\"live\": {", "\"live\": {\"hpSyncMode\": \"direct\","));
        reload("direct");
        CombatSession session = open();
        for (int i = 0; i < 7; i++) session.tick();
        assertEquals(100, port.max);
        assertEquals(70, port.hp);
        assertEquals(1, sink.running());
        assertEquals(1, stage.liveInteractions());
        session.cleanup("reload");
        assertEquals(20, port.max);
        checkClosed(session);
    }

    @Test void rejectedReloadKeepsWholeSnapshotAndRunningSession() throws Exception {
        install();
        var initial = registry.current();
        for (String path : List.of("encounters/duel.encounter.json", "encounters/duel.meta.json", "fx-bindings.json",
                "actor-pack/actors.json", "actor-pack/rigs/prism_colossus.rig.json", "project-bundle.json")) {
            Path file = project().resolve(path);
            String saved = Files.readString(file);
            Files.writeString(file, "{");
            assertThrows(IllegalArgumentException.class, () -> reload("bad"), path);
            assertSame(initial, registry.current());
            assertEquals(1, stops.get());
            Files.writeString(file, saved);
        }
        Path meta = project().resolve("encounters/duel.meta.json");
        Files.writeString(meta, Files.readString(meta).replace("DamageScale\": 2", "DamageScale\": 4"));
        reload("new");
        assertEquals(2, stops.get());
        assertEquals(4, duel().rules().damageScale());
        assertEquals(2, initial.projects().get("crystal:duel").rules().damageScale());
    }

    @Test void netDamageHandlesImmunityAbsorptionAndCooldown() throws Exception {
        install();
        assertEquals(0, LiveRules.net(hit(50, 10, true)));
        assertEquals(0, LiveRules.net(hit(5, 5, false)));
        assertEquals(8, LiveRules.net(hit(18, 10, false)));
        assertEquals(0.2, duel().rules().scale(20, 100));
        assertEquals(4, duel().rules().attack(5, 0.5));
        assertEquals(12, duel().rules().attack(20, 1));
    }

    private static CombatEvent hit(int amount, int absorbed, boolean immune) {
        return new CombatEvent(0, 1, "hit", "a", "b", null, null, Map.of("amount", amount, "absorbed", absorbed, "immune", immune));
    }

    @Test void weaponOnlySlotAndInvalidPlayers() throws Exception {
        install();
        Path meta = project().resolve("encounters/duel.meta.json");
        Files.writeString(meta, Files.readString(meta).replace("\"primaryAbility\": \"strike\"", "\"primaryAbility\": null"));
        reload("weapon");
        var session = open();
        port.eligible = false;
        assertFalse(session.attack(player, "prism", 10, 1));
        assertTrue(session.cast(player, "strike", "prism").startsWith("§c"));
        session.tick();
        port.eligible = true;
        assertFalse(session.attack(player, "hero", 10, 1));
        assertFalse(session.attack(player, "prism", Double.NaN, 1));
        assertTrue(session.attack(player, "prism", 4, 1));
        session.tick();
        assertEquals(10, session.simulation().actor("prism").hp());
        session.leave(player, "leave");
        assertFalse(session.attack(player, "prism", 10, 1));
        session.cleanup("end");
        checkClosed(session);
    }

    @Test void lethalHitPreventsFurtherInputs() throws Exception {
        install();
        Path encounter = project().resolve("encounters/duel.encounter.json");
        Files.writeString(encounter, Files.readString(encounter).replace("\"amount\": 25", "\"amount\": 125"));
        reload("lethal");
        var session = open();
        for (int i = 0; i < 7; i++) session.tick();
        assertEquals(0, port.hp);
        assertFalse(session.attack(player, "prism", 20, 1));
        assertEquals("crystal", session.outcome().winner());
        checkClosed(session);
    }

    @Test void badReferencesAndStandaloneFilesCannotReplaceSnapshot() throws Exception {
        install();
        var old = registry.current();
        Path fx = project().resolve("fx-bindings.json");
        String source = Files.readString(fx);
        for (String bad : List.of(source.replace("\"bone\": \"halo\"", "\"bone\": \"unknown\""),
                source.replace("fx.prism_shatter", "fx.other"), source.replace("\"timeoutTicks\": 100", "\"timeoutTicks\": 0"))) {
            Files.writeString(fx, bad);
            assertThrows(IllegalArgumentException.class, () -> reload("bad"));
        }
        Files.writeString(fx, source);
        Files.writeString(Files.createDirectories(root.resolve("encounters")).resolve("other.encounter.json"), "{}");
        assertThrows(IllegalArgumentException.class, () -> reload("bad"));
        assertSame(old, registry.current());
        assertEquals(1, stops.get());
    }

    @Test void deterministicLootAttributionAndIdempotency() throws Exception {
        install();
        var d = duel().rules().drops().get("prism");
        UUID low = UUID.randomUUID(), killer = UUID.randomUUID();
        for (String mode : List.of("killer", "top_damage", "all_contributors")) {
            DropTable table = new DropTable(d.id(), mode, 0.25, true, d.xp(), d.rolls(), d.entries());
            Map<UUID, DropTable.Reward> previous = null;
            for (int i = 0; i < 2; i++) {
                var ledger = new LootLedger(7);
                ledger.hit("mob", player, 12);
                ledger.hit("mob", low, 1);
                ledger.hit("mob", killer, 7);
                var rewards = ledger.death("mob", table, killer, id -> true);
                assertEquals(switch (mode) {
                    case "killer" -> Set.of(killer);
                    case "top_damage" -> Set.of(player);
                    default -> Set.of(player, killer);
                }, rewards.keySet());
                assertTrue(ledger.death("mob", table, killer, id -> true).isEmpty());
                assertTrue(rewards.values().stream().allMatch(DropTable.Reward::ground));
                if (previous != null) assertEquals(previous, rewards);
                previous = rewards;
            }
        }
    }
    @Test void autoHitboxDefersToRuntimeGeometry() throws Exception {
        install();
        Path meta = project().resolve("encounters/duel.meta.json");
        Files.writeString(meta, Files.readString(meta).replace("\"width\": 1.6, \"height\": 3.5", "\"mode\": \"auto\""));
        reload("auto");
        assertFalse(duel().rules().hitboxes().containsKey("prism"));
        Files.writeString(meta, Files.readString(meta).replace("\"auto\"", "\"explicit\""));
        assertThrows(IllegalArgumentException.class, () -> reload("invalid"));
    }

    @Test void brokenNeighborCannotDisableValidBundles() throws Exception {
        Path broken = Files.createDirectories(root.resolve("projects/broken"));
        Files.writeString(broken.resolve("project-bundle.json"), "{");
        install();
        assertEquals(Set.of("crystal:duel"), registry.current().projects().keySet());
        assertNotNull(registry.current().resolve("prism-choir"));
        reload("updated");
        assertEquals("updated", registry.current().settings());
    }

    @org.junit.jupiter.params.ParameterizedTest
    @org.junit.jupiter.params.provider.ValueSource(strings = {"area", "cue"})
    void missingAnchorUsesPointEvenWithAnActor(String type) throws Exception {
        install();
        Files.writeString(project().resolve("fx-bindings.json"), """
                {"format":"tickstage.fx-bindings","version":1,"bindings":{
                  "fx.prism_shatter":{"effectId":"prism_shatter","on":["%s"]}
                }}
                """.formatted(type));
        reload("default");
        var recorder = new Fakes.FakeSink(Set.of("prism_shatter")) {
            @Override public Handle play(FxMap.Entry entry, String world, Pose pose, String tag) throws PlayException {
                poses.add(pose);
                return super.play(entry, world, pose, tag);
            }
        };
        var router = new FxRouter(recorder, duel().fx(), 32, 8, "test", log::add);
        assertTrue(router.route("fx.prism_shatter", type, 0, "arena", new double[]{1, 64, 2}, null, new double[]{5, 64, 6}, 0));
        assertEquals(List.of(new FxSink.Pose(5, 64, 6, 0)), poses);
    }

    @Test void vanishedSummonLeavesFxAtItsLastPoseUntilPlaybackEnds() throws Exception {
        install();
        var router = new FxRouter(sink, duel().fx(), 32, 8, "test", log::add);
        var start = new FxSink.Pose(1, 64, 2, 0);
        var stage = new Fakes.FakeStage() {
            FxSink.Pose pose = start;
            @Override public FxSink.Pose bone(String actor, String bone) { return pose; }
        };
        assertTrue(router.route("fx.prism_shatter", "cast", 0, "arena", null, null, null, 0, "summon", stage));
        stage.pose = new FxSink.Pose(4, 64, 3, 45);
        router.follow(stage, a -> null);
        stage.pose = null;
        router.follow(stage, a -> null);
        stage.pose = start;
        router.follow(stage, a -> null);
        assertEquals(1, sink.running());
        assertEquals(List.of(start.offset(0.25), new FxSink.Pose(4, 64.25, 3, 45)), poses);
        sink.handles.getFirst().running = false;
        router.beginTick();
        assertEquals(0, router.active());
    }

    @Test void actorlessAreaAndCueUseTheirWorldPosition() throws Exception {
        install();
        Path fx = project().resolve("fx-bindings.json");
        String id = "ts_studioactor_prism_choir_choir_hum_a993a84733777abf";
        Files.writeString(fx, """
                {"format":"tickstage.fx-bindings","version":1,"bindings":{
                  "fx.prism_shatter":{"effectId":"%s","at":"actor","on":["area","cue"],"yOffset":0.25}
                }}
                """.formatted(id));
        reload("cue");
        var recorder = new Fakes.FakeSink(Set.of(id)) {
            @Override public Handle play(FxMap.Entry entry, String world, Pose pose, String tag) throws PlayException {
                poses.add(pose);
                return super.play(entry, world, pose, tag);
            }
        };
        var router = new FxRouter(recorder, duel().fx(), 32, 8, "test", m -> {});
        for (String type : List.of("area", "cue"))
            assertTrue(router.route("fx.prism_shatter", type, 0, "arena", null, null, new double[]{5, 64, 6}, 0));
        assertEquals(2, poses.size());
        assertEquals(new FxSink.Pose(5, 64.25, 6, 0), poses.getLast());
        assertEquals(List.of(id + "@arena", id + "@arena"), recorder.plays);
    }

    @Test void followingActorMovesAndTurnsWithoutReplaying() throws Exception {
        install();
        Path fx = project().resolve("fx-bindings.json");
        Files.writeString(fx, Files.readString(fx).replace("\"at\": \"bone\", \"bone\": \"halo\"", "\"at\": \"actor\""));
        Path encounter = project().resolve("encounters/duel.encounter.json");
        Files.writeString(encounter, Files.readString(encounter).replace("\"actor\": \"prism\"", "\"actor\": \"hero\"")
                .replace("\"target\": \"hero\"","\"target\": \"prism\"").replace("[\"strike\", \"restore\"]","[\"strike\", \"restore\", \"pulse\"]"));
        reload("follow");
        var session = open();
        session.tick();
        session.tick();
        port.poses.put(player, new PlayerPort.Pose("arena_world", 1, 64, 0, 90, 65.62, -1, 0, 0, false));
        session.tick();
        assertEquals(1, sink.handles.size());
        assertEquals(new FxSink.Pose(1, 64.25, 0, 90), poses.getLast());
        session.cleanup("done");
        checkClosed(session);
    }

    @org.junit.jupiter.params.ParameterizedTest
    @org.junit.jupiter.params.provider.ValueSource(strings = {"ally", "none"})
    void nonOffensivePrimaryUsesWeapon(String target) throws Exception {
        install();
        Path file = project().resolve("encounters/duel.encounter.json");
        Files.writeString(file, Files.readString(file).replace("\"strike\", \"target\": \"enemy\"",
                "\"strike\", \"target\": \"" + target + "\""));
        reload("weapon");
        var session = open();
        assertTrue(session.attack(player, "prism", 4, 1));
        session.tick();
        assertEquals(10, session.simulation().actor("prism").hp());
        assertTrue(session.recordedInputs().stream().anyMatch(row -> "external_damage".equals(((Map<?, ?>) row).get("kind"))));
        session.cleanup("end");
    }

    @Test void queuedKillingBlowBelongsToDisconnectedAttacker() throws Exception {
        install();
        Path meta = project().resolve("encounters/duel.meta.json");
        Files.writeString(meta, Files.readString(meta).replace("all_contributors", "killer"));
        Path encounter = project().resolve("encounters/duel.encounter.json");
        Files.writeString(encounter, Files.readString(encounter).replace("\"hp\": 18", "\"hp\": 6"));
        reload("killer");
        var session = open();
        assertTrue(session.attack(player, "prism", 9, 1));
        port.poses.remove(player);
        session.tick();
        assertEquals("party", session.outcome().winner());
        assertEquals(1, port.rewards.size());
    }

    @Test void mailboxWriteFailureDoesNotAbortVictory() throws Exception {
        install();
        port.failReward = true;
        var session = open();
        for (int hit = 0; hit < 2; hit++) {
            assertTrue(session.attack(player, "prism", 9, 1));
            session.tick();
        }
        assertEquals("finished", session.result());
        assertTrue(log.stream().anyMatch(msg -> msg.contains(player.toString()) && msg.contains("mailbox unavailable")));
        checkClosed(session);
    }

    @Test void disconnectBeforeKillingTickRetainsEarnedReward() throws Exception {
        install();
        var session = open();
        assertTrue(session.attack(player, "prism", 9, 1));
        session.tick();
        assertTrue(session.attack(player, "prism", 9, 1));
        port.poses.remove(player);
        session.tick();
        assertEquals("party", session.outcome().winner());
        assertEquals(1, port.rewards.size());
        session.cleanup("twice");
        assertEquals(1, port.rewards.size());
    }

    @Test void defaultBudgetCanAbsorbEncounterBursts() {
        assertTrue(SessionConfig.defaults().fxMaxActive() >= 32);
        assertTrue(SessionConfig.defaults().fxMaxPerTick() >= 8);
    }

    @Test void mixedReloadKeepsLastGoodProjectAndDoesNotStopRunningMatches() throws Exception {
        install();
        String first = "ts_studioactor_prism_choir_prism_shatter_3355c011bad5a086";
        String second = "ts_studioactor_paper_party_ai_prism_shatter_30f344a1d5545198";
        Path fx = project().resolve("fx-bindings.json");
        Files.writeString(fx, Files.readString(fx).replace("\"effectId\": \"prism_shatter\"", "\"effectId\": \"" + first + "\""));
        Path other = project().resolveSibling("choir");
        try (var files = Files.walk(project())) {
            for (Path file : files.toList()) {
                Path dst = other.resolve(project().relativize(file));
                if (Files.isDirectory(file)) Files.createDirectories(dst);
                else Files.writeString(dst, Files.readString(file).replace("\"projectId\": \"crystal\"", "\"projectId\": \"choir\"")
                        .replace(first, second));
            }
        }
        reload("both");
        var original = duel();
        var changed = other.resolve("encounters/duel.meta.json");
        Files.writeString(changed, Files.readString(changed).replace("\"vanillaDamageScale\": 2", "\"vanillaDamageScale\": 4"));
        Files.writeString(fx, "{");
        reload("one broken");
        assertEquals(2, stops.get());
        assertSame(original, duel());
        assertEquals(4, registry.current().projects().get("choir:duel").rules().damageScale());
        var effects = registry.current().projectEffects();
        assertEquals(first, effects.get("crystal").get("fx.prism_shatter").effect());
        assertEquals(second, effects.get("choir").get("fx.prism_shatter").effect());
        assertSame(duel().fx(), effects.get("crystal"));
        assertSame(registry.current().projects().get("choir:duel").fx(), effects.get("choir"));
        assertTrue(registry.current().problems().stream().anyMatch(p -> p.contains("crystal")));
    }
}
