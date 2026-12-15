package studio.combat.paper;

import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.model.Overrides;
import studio.combat.model.Vec3;
import studio.combat.paper.engine.ActorFrame;
import studio.combat.paper.engine.ActorLook;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.CoreCaps;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.PlayerPort;
import studio.combat.paper.engine.ScenarioSource;
import studio.combat.paper.engine.Scenarios;
import studio.combat.paper.engine.SessionConfig;
import studio.combat.paper.engine.Stage;
import studio.combat.sim.Simulation;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.UUID;

final class Fakes {
    private Fakes() {}

    static Path examples() { return Path.of(System.getProperty("combat.examples")); }

    static Path tmp(String prefix) throws IOException {
        Path base = Path.of(System.getProperty("java.io.tmpdir"));
        Files.createDirectories(base);
        return Files.createTempDirectory(base, prefix);
    }

    /** 内置场景（与插件 jar 里同一份资源）。 */
    static ScenarioSource builtin(String name) throws IOException {
        return new Scenarios(null, List.of(), Fakes.class.getClassLoader()).resolve(name);
    }

    @SuppressWarnings("unchecked")
    static ScenarioSource withOverrides(ScenarioSource s, String... sets) {
        Object tree = Json.parse(s.json());
        for (String o : sets) Overrides.apply(tree, o);
        return new ScenarioSource(s.name() + "+set", "test", JsonWriter.pretty(tree));
    }

    static CombatSession open(String id, ScenarioSource src, Long seed, FakeStage stage, FxSink sink, FxMap map, CoreCaps caps,
                              SessionConfig cfg, FakePort port, List<String> log) {
        return CombatSession.open(id, src, seed, "arena_world", 1000.5, 70, -200.5, stage, sink, map, caps, cfg, port, log::add);
    }

    static CoreCaps realCaps() { return CoreCaps.probe(Simulation.class); }

    /** 记录式 Stage：每个角色计 4 个实体（与 DisplayStage 一致），粒子只计数。 */
    static final class FakeStage implements Stage {
        final Map<String, ActorFrame> actors = new LinkedHashMap<>();
        final Map<String, ActorLook> looks = new HashMap<>();
        long created;
        int createdTick, particlesTick, maxParticlesTick, spawns, removes, sounds;
        long particles;
        boolean disposed;
        int disposeCalls;

        @Override public void beginTick() { createdTick = 0; particlesTick = 0; }

        @Override public void spawnActor(String id, ActorLook look, ActorFrame frame) {
            if (disposed) throw new IllegalStateException("spawn after dispose");
            if (actors.containsKey(id)) throw new IllegalStateException("double spawn " + id);
            actors.put(id, frame);
            looks.put(id, look);
            created += 4;
            createdTick += 4;
            spawns++;
        }

        @Override public void updateActor(String id, ActorFrame frame) {
            if (!actors.containsKey(id)) throw new IllegalStateException("update before spawn " + id);
            actors.put(id, frame);
        }

        @Override public void removeActor(String id) { actors.remove(id); removes++; }

        @Override public void particles(Fx kind, List<double[]> points, int rgb, float size, boolean force) {
            for (double[] p : points) if (!Double.isFinite(p[0] + p[1] + p[2])) throw new IllegalStateException("non-finite particle");
            particles += points.size();
            particlesTick += points.size();
            maxParticlesTick = Math.max(maxParticlesTick, particlesTick);
        }

        @Override public void sound(String key, double[] at, float volume, float pitch) { sounds++; }

        @Override public void dispose() { disposed = true; disposeCalls++; actors.clear(); }

        @Override public int liveEntities() { return disposed ? 0 : actors.size() * 4; }
        @Override public long entitiesCreated() { return created; }
        @Override public int entitiesCreatedThisTick() { return createdTick; }
        @Override public int particlesThisTick() { return particlesTick; }
    }

    static final class FakePort implements PlayerPort {
        final Map<UUID, Pose> poses = new HashMap<>();
        final Map<UUID, List<String>> messages = new HashMap<>();
        final Map<UUID, String> lastBar = new HashMap<>();

        @Override public Pose pose(UUID p) { return poses.get(p); }
        @Override public String name(UUID p) { return "P" + p.toString().substring(0, 4); }
        @Override public void message(UUID p, String text) { messages.computeIfAbsent(p, k -> new ArrayList<>()).add(text); }
        @Override public void actionBar(UUID p, String text) { lastBar.put(p, text); }

        List<String> msgs(UUID p) { return messages.getOrDefault(p, List.of()); }
    }

    static final class FakeHandle implements FxSink.Handle {
        boolean running = true;
        int stops;
        @Override public boolean running() { return running; }
        @Override public void stop() { stops++; running = false; }
    }

    /** 模拟 StudioFxPlayer：只认 effects 里的 id。 */
    static final class FakeSink implements FxSink {
        final Set<String> effects;
        final List<FakeHandle> handles = new ArrayList<>();
        final List<String> plays = new ArrayList<>();

        FakeSink(Set<String> effects) { this.effects = effects; }

        @Override public boolean available() { return true; }
        @Override public String status() { return "fake " + effects; }
        @Override public Set<String> effectIds() { return effects; }

        @Override public Handle playAt(String effectId, String world, double x, double y, double z, float yaw, Integer t, String tag) throws PlayException {
            if (!effects.contains(effectId)) throw new PlayException("UNKNOWN_EFFECT", effectId);
            FakeHandle h = new FakeHandle();
            handles.add(h);
            plays.add(effectId + "@" + world);
            return h;
        }

        long running() { return handles.stream().filter(h -> h.running).count(); }
    }

    /** 能力齐全的核心替身：记录 submitPose / close 调用，不改变模拟。 */
    static final class RecordingCaps implements CoreCaps {
        record Call(int tick, int simTick, String actor, Vec3 pos, double yaw) {}

        final List<Call> calls = new ArrayList<>();
        int closes;

        @Override public boolean pose() { return true; }
        @Override public boolean close() { return true; }

        @Override public void submitPose(Object sim, int tick, String actorId, Vec3 pos, double yawDeg) {
            calls.add(new Call(tick, ((Simulation) sim).tick(), actorId, pos, yawDeg));
        }

        @Override public void close(Object sim) { closes++; }
    }

    static FxMap mapOf(String json) { return FxMap.parse(json, "test"); }

    static SessionConfig cfg(int linger, int stopLinger) { return SessionConfig.defaults().withLinger(linger, stopLinger); }

    static void runToEnd(CombatSession s) {
        int guard = 0;
        while (s.state() == CombatSession.State.RUNNING && guard++ < 100_000) s.tick();
    }
}
