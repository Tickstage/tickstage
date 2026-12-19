package studio.combat.paper.bukkit;

import org.bukkit.Bukkit;
import org.bukkit.entity.Player;
import org.bukkit.entity.TextDisplay;
import org.bukkit.plugin.Plugin;
import studio.combat.paper.engine.PlateVisibility;

import java.util.UUID;
import java.util.function.Consumer;

final class BukkitPlateViewers implements PlateVisibility.Viewers<TextDisplay> {
    private final Plugin plugin;
    private final Consumer<String> warn;
    private boolean warned;

    BukkitPlateViewers(Plugin plugin, Consumer<String> warn) {
        this.plugin = plugin;
        this.warn = warn;
    }

    @Override
    public boolean hide(UUID viewer, TextDisplay plate) {
        Player p = Bukkit.getPlayer(viewer);
        if (p == null || !p.isOnline() || !plate.isValid() || !plugin.isEnabled()) return false;
        try {
            p.hideEntity(plugin, plate);
            return true;
        } catch (RuntimeException ex) {
            fail("隐藏", ex);
            return false;
        }
    }

    @Override
    public void show(UUID viewer, TextDisplay plate) {
        Player p = Bukkit.getPlayer(viewer);
        if (p == null) return;
        try {
            p.showEntity(plugin, plate);
        } catch (RuntimeException ex) {
            fail("恢复", ex);
        }
    }

    private void fail(String op, RuntimeException ex) {
        if (warned) return;
        warned = true;
        warn.accept("[plate-visibility] " + op + "名牌失败（之后同类错误不再提示）：" + ex);
    }
}
