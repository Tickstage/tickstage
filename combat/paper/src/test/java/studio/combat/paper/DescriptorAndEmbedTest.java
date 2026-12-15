package studio.combat.paper;

import org.bukkit.configuration.file.YamlConfiguration;
import org.bukkit.plugin.PluginDescriptionFile;
import org.bukkit.plugin.java.JavaPlugin;
import org.junit.jupiter.api.Test;
import studio.combat.paper.engine.CombatSession;

import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Enumeration;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import java.util.stream.Stream;

import static org.junit.jupiter.api.Assertions.*;

/** 插件描述文件能被 Bukkit 解析；测试与打包用的核心就是 core/target 里那一份，没有陈旧类。 */
class DescriptorAndEmbedTest {

    @Test
    void pluginYmlAndConfigParseWithBukkit() throws Exception {
        PluginDescriptionFile d;
        try (InputStream in = getClass().getClassLoader().getResourceAsStream("plugin.yml")) {
            d = new PluginDescriptionFile(in);
        }
        assertEquals("StudioCombat", d.getName());
        assertFalse(d.getVersion().contains("${"), "版本号已过滤：" + d.getVersion());
        assertEquals("1.21.11", d.getAPIVersion());
        assertEquals(List.of("StudioFxPlayer"), d.getSoftDepend());
        assertTrue(d.getDepend().isEmpty());
        assertTrue(d.getCommands().containsKey("studiocombat"));
        Set<String> perms = new HashSet<>();
        d.getPermissions().forEach(p -> perms.add(p.getName()));
        assertEquals(Set.of("studiocombat.admin", "studiocombat.play"), perms);
        Class<?> main = Class.forName(d.getMain(), false, getClass().getClassLoader());
        assertTrue(JavaPlugin.class.isAssignableFrom(main));

        YamlConfiguration cfg = new YamlConfiguration();
        try (InputStream in = getClass().getClassLoader().getResourceAsStream("config.yml")) {
            cfg.load(new InputStreamReader(in, StandardCharsets.UTF_8));
        }
        assertEquals(200, cfg.getInt("session.lingerTicks"));
        assertEquals("scripted", cfg.getString("takeover.control"));
        assertEquals("fx-map.json", cfg.getString("fx.mapFile"));
        assertTrue(cfg.isList("encounters.extraFiles"));
    }

    @Test
    void embeddedCoreIsByteIdenticalToCoreJar() throws Exception {
        Path jar = Path.of(System.getProperty("combat.core.jar"));
        Path classes = Path.of(CombatSession.class.getProtectionDomain().getCodeSource().getLocation().toURI());
        Set<String> inJar = new HashSet<>();
        List<String> mismatched = new ArrayList<>();
        try (JarFile jf = new JarFile(jar.toFile())) {
            for (Enumeration<JarEntry> en = jf.entries(); en.hasMoreElements(); ) {
                JarEntry e = en.nextElement();
                if (e.isDirectory() || !e.getName().startsWith("studio/combat/")) continue;
                inJar.add(e.getName());
                Path local = classes.resolve(e.getName());
                byte[] want;
                try (InputStream in = jf.getInputStream(e)) { want = in.readAllBytes(); }
                if (!Files.exists(local) || !java.util.Arrays.equals(want, Files.readAllBytes(local))) mismatched.add(e.getName());
            }
        }
        assertTrue(inJar.contains("studio/combat/sim/Simulation.class"));
        assertEquals(List.of(), mismatched, "target/classes 中的核心与 " + jar + " 不一致");
        // 核心之外只允许 AI 运行时：每个类都能对应到 combat/ai 或 bridge-core 的一个源文件（从源码编进本插件，不嵌第二份核心）
        Path ai = Path.of(System.getProperty("combat.ai.dir"));
        List<Path> aiRoots = List.of(ai.resolve("src/main/java"), ai.resolve("bridge-core/src/main/java"));
        List<String> stale = new ArrayList<>(), aiClasses = new ArrayList<>(), notJava21 = new ArrayList<>();
        try (Stream<Path> files = Files.walk(classes.resolve("studio/combat"))) {
            for (Path p : files.filter(Files::isRegularFile).toList()) {
                String rel = classes.relativize(p).toString().replace('\\', '/');
                if (rel.startsWith("studio/combat/paper/") || inJar.contains(rel)) continue;
                String src = rel.replaceFirst("(\\$[^/]*)?\\.class$", ".java");
                if (rel.endsWith(".class") && aiRoots.stream().anyMatch(r -> Files.isRegularFile(r.resolve(src)))) {
                    aiClasses.add(rel);
                    byte[] b = Files.readAllBytes(p);
                    if (((b[6] & 0xff) << 8 | (b[7] & 0xff)) != 65) notJava21.add(rel);
                } else stale.add(rel);
            }
        }
        assertEquals(List.of(), stale, "target/classes 里有既不属于核心 jar、也不属于 AI 源码的类（核心改动后请 mvn clean package）");
        assertTrue(aiClasses.contains("studio/combat/ai/bridge/runtime/AiRuntime.class"), "AI 运行时已编进插件");
        assertEquals(List.of(), notJava21, "AI 类以 Java 21（class 65）编译");
        for (String c : aiClasses) assertFalse(inJar.contains(c), "AI 类与核心类不重名：" + c);
        for (String banned : List.of("studio/combat/ai/sim/", "studio/combat/ai/cli/", "studio/combat/ai/bridge/BridgeMain", "studio/combat/ai/bridge/CoreBridge"))
            assertTrue(aiClasses.stream().noneMatch(c -> c.startsWith(banned)), "插件不含 " + banned);
        assertTrue(Files.isRegularFile(classes.resolve("schema/profile.schema.json")), "档案 schema 随插件分发");
    }
}
