package studio.combat.paper;

import org.junit.jupiter.api.Test;
import studio.combat.model.Vec3;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.SceneTransform;
import studio.combat.paper.engine.SessionConfig;
import studio.combat.paper.engine.Shapes;
import studio.combat.replay.Runs;
import studio.combat.sim.Geometry;

import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.stream.Stream;

import static org.junit.jupiter.api.Assertions.*;

/** 交付特效映射/降级、打包边界（无 StudioFxPlayer 也能加载）、形状与坐标换算。 */
class FxAndPackagingTest {
    static final String MAP = """
            { "format": "studio.combat.fxmap", "version": 1, "defaults": { "cooldownTicks": 0 },
              "map": { "fx.slam_arc": { "effect": "rune_crystal", "at": "actor" },
                       "fx.star_gather": { "effect": "missing_effect", "at": "actor" },
                       "fx.mend_beam": { "effect": "rune_crystal", "at": "target", "on": ["hit"] } } }""";

    @Test
    void withoutStudioFxPlayerDegradesVisiblyAndCombatIsUnchanged() throws Exception {
        List<String> log = new ArrayList<>();
        CombatSession s = Fakes.open("nofx", Fakes.builtin("prism-choir"), null, new Fakes.FakeStage(),
                FxSink.absent("未安装 StudioFxPlayer，使用内置粒子"), Fakes.mapOf(MAP), Fakes.realCaps(), Fakes.cfg(0, 0), new Fakes.FakePort(), log);
        Fakes.runToEnd(s);
        assertTrue(s.fx().counter("plugin_missing") > 10);
        assertEquals(0, s.fx().counter("played"));
        assertEquals(1, log.stream().filter(m -> m.contains("StudioFxPlayer 不可用")).count(), "缺失只告警一次：" + log);
        assertEquals(Runs.light(s.encounter(), 7).digest(), s.simulation().digest());
        assertTrue(String.valueOf(s.perf().get("fx")).contains("absent"));
    }

    @Test
    void mappedEffectsPlayUnknownOnesAreDiagnosedAndLimitsHold() throws Exception {
        List<String> log = new ArrayList<>();
        Fakes.FakeSink sink = new Fakes.FakeSink(Set.of("rune_crystal"));
        SessionConfig cfg = new SessionConfig(0, 0, true, "scripted", 8, 2, 0.5, 5, 1, 1);
        CombatSession s = Fakes.open("fx", Fakes.builtin("prism-choir"), null, new Fakes.FakeStage(), sink, Fakes.mapOf(MAP), Fakes.realCaps(), cfg,
                new Fakes.FakePort(), log);
        int maxRunning = 0;
        while (s.state() == CombatSession.State.RUNNING) {
            s.tick();
            maxRunning = (int) Math.max(maxRunning, sink.running());
            if (sink.handles.size() % 3 == 0) sink.handles.forEach(h -> h.running = false);
        }
        assertTrue(s.fx().counter("played") > 0);
        assertTrue(s.fx().counter("unknown_effect") > 0);
        assertEquals(1, log.stream().filter(m -> m.contains("missing_effect")).count(), "未知特效按 id 只告警一次");
        assertTrue(maxRunning <= 1, "maxActive=1");
        assertTrue(s.fx().counter("limited") > 0);
        assertEquals(0, sink.running(), "结束回收时停止全部句柄");
        assertTrue(sink.plays.stream().allMatch(p -> p.equals("rune_crystal@arena_world")));
        assertTrue(((List<?>) s.fx().stats().get("unmappedFx")).contains("fx.star_bolt"), "未映射的 fx 被列出");
    }

    @Test
    void fxMapReportsProblemsAndDefaultMapIsClean() throws Exception {
        FxMap bad = FxMap.parse("""
                { "format": "studio.combat.fxmap", "version": 1,
                  "map": { "a": { "effect": "x", "at": "nowhere" }, "b": { "efect": "x" }, "c": { "effect": "ok", "x-note": 1 } } }""", "t");
        assertEquals(1, bad.entries().size());
        assertTrue(bad.problems().stream().anyMatch(p -> p.contains("bad_enum")));
        assertTrue(bad.problems().stream().anyMatch(p -> p.contains("unknown_field: map.b.efect")));
        assertTrue(FxMap.parse("{", "t").problems().get(0).startsWith("json_syntax"));
        try (InputStream in = getClass().getClassLoader().getResourceAsStream("fx-map.json")) {
            FxMap def = FxMap.parse(new String(in.readAllBytes(), StandardCharsets.UTF_8), "default");
            assertEquals(List.of(), def.problems());
            assertTrue(def.entries().values().stream().allMatch(e -> e.effect().equals("rune_crystal")));
        }
    }

    /** StudioFxPlayer 的类型只能出现在桥接类里，否则插件缺失时会 NoClassDefFoundError；引擎包不得引用 Bukkit。 */
    @Test
    void onlyTheBridgeReferencesStudioFxAndEngineIsBukkitFree() throws Exception {
        Path classes = Path.of(CombatSession.class.getProtectionDomain().getCodeSource().getLocation().toURI()).resolve("studio/combat/paper");
        List<String> fxRefs = new ArrayList<>(), bukkitInEngine = new ArrayList<>();
        try (Stream<Path> files = Files.walk(classes)) {
            for (Path p : files.filter(f -> f.toString().endsWith(".class")).toList()) {
                String text = new String(Files.readAllBytes(p), StandardCharsets.ISO_8859_1);
                String rel = classes.relativize(p).toString().replace('\\', '/');
                if (text.contains("studio/fx/player")) fxRefs.add(rel);
                if (rel.startsWith("engine/") && text.contains("org/bukkit")) bukkitInEngine.add(rel);
            }
        }
        assertFalse(fxRefs.isEmpty());
        assertTrue(fxRefs.stream().allMatch(r -> r.startsWith("bukkit/StudioFxBridge")), "引用 StudioFxPlayer 的类：" + fxRefs);
        assertEquals(List.of(), bukkitInEngine);
        try (InputStream in = getClass().getClassLoader().getResourceAsStream("plugin.yml")) {
            String yml = new String(in.readAllBytes(), StandardCharsets.UTF_8);
            assertTrue(yml.contains("softdepend: [StudioFxPlayer]"));
            assertFalse(yml.contains("\ndepend:"), "StudioFxPlayer 只能是软依赖");
            assertTrue(yml.contains("studiocombat.admin") && yml.contains("studiocombat.play"));
        }
    }

    @Test
    void shapesMatchCoreGeometryAndStayWithinBudget() {
        Vec3 c = new Vec3(0, 64, 0);
        List<Shapes.Spec> specs = List.of(
                new Shapes.Spec("circle", c, 0, 16, 0, 360, 0, 0),
                new Shapes.Spec("ring", c, 30, 15, 5, 360, 0, 0),
                new Shapes.Spec("sector", c, 180, 6.5, 0, 100, 0, 0),
                new Shapes.Spec("rect", c, -90, 0, 0, 0, 3, 14));
        for (Shapes.Spec s : specs) {
            List<Vec3> o = Shapes.outline(s, 0.5);
            assertFalse(o.isEmpty());
            assertTrue(o.size() <= Shapes.MAX_POINTS);
            for (Vec3 p : o) assertTrue(Geometry.touches(s.shape(), s.center(), s.yaw(), s.radius(), s.inner(), s.angleDeg(), s.width(), s.length(), p, 0.05),
                    s.shape() + " outline point outside core shape: " + p);
            for (Vec3 p : Shapes.fill(s, 1.0)) assertTrue(Geometry.touches(s.shape(), s.center(), s.yaw(), s.radius(), s.inner(), s.angleDeg(), s.width(), s.length(), p, 1e-6));
            assertTrue(Shapes.progress(s, 0.5, 0.75).size() <= Shapes.MAX_POINTS);
        }
        // rect yaw -90 朝 +X：前方点在内、后方点不在
        Shapes.Spec rect = specs.get(3);
        assertTrue(Shapes.fill(rect, 1.0).stream().allMatch(p -> p.x() >= -1e-9));
    }

    @Test
    void sceneTransformRoundTrips() {
        SceneTransform tf = new SceneTransform("w", 1000.5, 70, -200.5, new Vec3(0, 64, 0));
        double[] w = tf.toWorld(new Vec3(3, 64, -5));
        assertArrayEquals(new double[]{1003.5, 70, -205.5}, w, 1e-12);
        Vec3 back = tf.toScene(w[0], w[1], w[2]);
        assertEquals(new Vec3(3, 64, -5), back);
    }
}
