package studio.combat.paper;

import org.bukkit.configuration.file.YamlConfiguration;
import org.bukkit.plugin.PluginDescriptionFile;
import org.bukkit.plugin.java.JavaPlugin;
import org.junit.jupiter.api.Test;

import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.*;

class DescriptorTest {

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
}
