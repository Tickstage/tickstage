package studio.combat.paper;

import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import studio.combat.model.Vec3;
import studio.combat.paper.engine.Rerun;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.jar.JarFile;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;
import static studio.combat.paper.RerunTest.*;

class PluginJarIT {
    @Test
    void packagedClassesMatchReactorAndExcludeServerDependencies() throws Exception {
        Set<String> names = new HashSet<>();
        try (JarFile plugin = new JarFile(Path.of(System.getProperty("paper.jar")).toFile())) {
            for (var entry : plugin.stream().toList()) {
                String name = entry.getName();
                if (!name.endsWith(".class")) continue;
                assertTrue(names.add(name), name);
                assertTrue(name.startsWith("studio/combat/"), name);
                try (InputStream actual = plugin.getInputStream(entry);
                     InputStream expected = getClass().getResourceAsStream("/" + name)) {
                    assertNotNull(expected, name);
                    byte[] bytes = actual.readAllBytes();
                    assertArrayEquals(expected.readAllBytes(), bytes, name);
                    assertEquals(65, (bytes[6] & 255) << 8 | (bytes[7] & 255), name);
                }
            }
            for (String file : List.of("plugin.yml", "schema/profile.schema.json", "studio/combat/sim/Simulation.class",
                    "studio/combat/ai/bridge/runtime/AiRuntime.class", "studio/combat/paper/bukkit/StudioCombatPlugin.class"))
                assertNotNull(plugin.getEntry(file), file);
        }
    }

    @Test
    void offlineEntryRunsWithoutBukkitInASeparateJvm() throws Exception {
        Path plugin = Path.of(System.getProperty("paper.jar"));
        Rig r = rig("prism-choir", 0, 0);
        tickTo(r, 18, null);
        Vec3 sp = r.s().simulation().actor("warden").pos();
        r.port().poses.put(U, poseAt(r.s(), sp.x(), sp.z(), 0));
        r.s().join(U);
        r.s().take(U, "warden", false);
        tickTo(r, 80, "warden");
        r.s().stop(true);
        Exported e = export(r.s(), "jvm-");
        Path java = Path.of(System.getProperty("java.home"), "bin", "java");
        Process p = new ProcessBuilder(java.toString(), "-cp", plugin.toString(), Rerun.class.getName(), e.base() + ".outcome.json")
                .directory(e.dir().toFile()).redirectErrorStream(true).start();
        String out = new String(p.getInputStream().readAllBytes(), StandardCharsets.UTF_8);
        assertEquals(0, p.waitFor(), out);
        assertTrue(out.contains("\"match\": true") && out.contains("re-simulated"), out);
        assertFalse(out.contains("org/bukkit") || out.contains("NoClassDefFoundError"), out);
    }
}
