package studio.combat.paper.bukkit;

import net.kyori.adventure.text.serializer.legacy.LegacyComponentSerializer;
import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.entity.Player;
import org.bukkit.util.Vector;
import studio.combat.paper.engine.PlayerPort;

import java.util.UUID;

/** 只读取玩家位置/视线并发送消息；不改背包、属性、位置或生命。 */
final class BukkitPlayerPort implements PlayerPort {
    private static final LegacyComponentSerializer LEGACY = LegacyComponentSerializer.legacySection();

    @Override
    public Pose pose(UUID id) {
        Player p = Bukkit.getPlayer(id);
        if (p == null || !p.isOnline()) return null;
        Location l = p.getLocation();
        Location eye = p.getEyeLocation();
        Vector d = eye.getDirection();
        return new Pose(l.getWorld().getName(), l.getX(), l.getY(), l.getZ(), l.getYaw(), eye.getY(), d.getX(), d.getY(), d.getZ(), p.isDead());
    }

    @Override
    public String name(UUID id) {
        Player p = Bukkit.getPlayer(id);
        return p == null ? id.toString().substring(0, 8) : p.getName();
    }

    @Override
    public void message(UUID id, String text) {
        Player p = Bukkit.getPlayer(id);
        if (p != null) p.sendMessage(LEGACY.deserialize(text));
    }

    @Override
    public void actionBar(UUID id, String text) {
        Player p = Bukkit.getPlayer(id);
        if (p != null) p.sendActionBar(LEGACY.deserialize(text));
    }
}
