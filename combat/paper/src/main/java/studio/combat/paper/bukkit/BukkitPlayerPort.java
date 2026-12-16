package studio.combat.paper.bukkit;

import net.kyori.adventure.text.serializer.legacy.LegacyComponentSerializer;
import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.entity.Player;
import org.bukkit.util.Vector;
import org.bukkit.GameMode;
import org.bukkit.NamespacedKey;
import org.bukkit.attribute.AttributeModifier;
import org.bukkit.attribute.Attribute;
import org.bukkit.attribute.AttributeInstance;
import org.bukkit.event.entity.EntityDamageEvent;
import studio.combat.paper.engine.DropTable;
import studio.combat.paper.engine.LivePlayerPort;
import studio.combat.paper.engine.LiveRules;

import java.io.IOException;
import java.util.HashMap;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;

final class BukkitPlayerPort implements LivePlayerPort {
    private static final NamespacedKey LIVE_MAX = new NamespacedKey("studiocombat", "live_max_health");
    private final BukkitRewards rewards;

    BukkitPlayerPort(StudioCombatPlugin plugin) {
        rewards = new BukkitRewards(plugin);
    }
    private final Map<UUID, Double> applyingCoreDamage = new HashMap<>();

    private static AttributeInstance health(Player p) { return Objects.requireNonNull(p.getAttribute(Attribute.MAX_HEALTH)); }

    @Override public boolean eligible(UUID id) {
        Player p = Bukkit.getPlayer(id);
        return p != null && p.isOnline() && !p.isDead() && p.getGameMode() != GameMode.CREATIVE && p.getGameMode() != GameMode.SPECTATOR;
    }

    @Override public double maxHealth(UUID id) { return health(Objects.requireNonNull(Bukkit.getPlayer(id))).getValue(); }

    @Override public void bind(UUID id, double actorMax, LiveRules rules) {
        if (!rules.directHp() || !eligible(id)) return;
        AttributeInstance max = health(Objects.requireNonNull(Bukkit.getPlayer(id)));
        if (max.getModifier(LIVE_MAX) != null) max.removeModifier(LIVE_MAX);
        try {
            max.addTransientModifier(new AttributeModifier(LIVE_MAX, actorMax / max.getValue() - 1,
                    AttributeModifier.Operation.MULTIPLY_SCALAR_1));
            if (Math.abs(max.getValue() - actorMax) > 1e-5)
                throw new IllegalArgumentException("原版最大生命无法与角色同步，请使用 scaled 模式");
        } catch (RuntimeException e) {
            restore(id);
            throw e;
        }
    }

    @Override public void restore(UUID id) {
        Player p = Bukkit.getPlayer(id);
        if (p != null) restore(p, health(p));
    }

    static void restore(Player p, AttributeInstance max) {
        if (max.getModifier(LIVE_MAX) == null) return;
        double fraction = p.getHealth() / max.getValue();
        max.removeModifier(LIVE_MAX);
        if (!p.isDead()) p.setHealth(Math.clamp(fraction * max.getValue(), 0.001, max.getValue()));
    }

    @Override public void applyDamage(UUID id, double amount, boolean lethal, boolean core) {
        Player p = Bukkit.getPlayer(id);
        if (p == null || !eligible(id) || applyingCoreDamage.containsKey(id)) return;
        double before = p.getHealth();
        double damage = lethal ? Math.max(before, amount) : Math.min(amount, Math.max(0, before - 0.001));
        if (core) applyingCoreDamage.put(id, damage);
        try {
            p.setNoDamageTicks(0);
            if (damage > 0) p.damage(damage);
            if (!p.isDead() && lethal) p.setHealth(0);
            else if (core && !p.isDead()) syncHealth(id, before - damage);
        } finally {
            applyingCoreDamage.remove(id);
        }
    }

    @SuppressWarnings({"deprecation", "removal"})
    void lockDamage(EntityDamageEvent event) {
        Double amount = applyingCoreDamage.get(event.getEntity().getUniqueId());
        if (amount == null) return;
        event.setDamage(amount);
        for (var modifier : EntityDamageEvent.DamageModifier.values())
            if (modifier != EntityDamageEvent.DamageModifier.BASE && event.isApplicable(modifier)) event.setDamage(modifier, 0);
    }

    @Override public void applyHeal(UUID id, double amount) {
        Player p = Bukkit.getPlayer(id);
        if (p != null) syncHealth(id, p.getHealth() + amount);
    }

    @Override public void syncHealth(UUID id, double hp) {
        Player p = Bukkit.getPlayer(id);
        if (p == null || !eligible(id)) return;
        double target = Math.clamp(hp, 0.001, health(p).getValue());
        if (Math.abs(p.getHealth() - target) > 1e-5) p.setHealth(target);
    }

    @Override public void displace(UUID id, double[] destination) {
        Player p = Bukkit.getPlayer(id);
        if (p == null || !eligible(id)) return;
        Location from = p.getLocation(), safe = from;
        double dx = destination[0] - from.getX(), dz = destination[2] - from.getZ();
        double distance = Math.hypot(dx, dz);
        if (distance < 0.001 || distance > 16) return;
        int steps = (int) Math.ceil(distance / 0.2);
        for (int i = 1; i <= steps; i++) {
            Location next = from.clone().add(dx * i / steps, 0, dz * i / steps);
            if (!next.getWorld().getWorldBorder().isInside(next) || p.collidesAt(next)
                    || next.clone().subtract(0, 0.1, 0).getBlock().isPassable()) break;
            safe = next;
        }
        if (safe != from) p.teleport(safe);
    }

    @Override public void reward(UUID id, DropTable.Reward reward, String world, double[] deathPoint) throws IOException {
        rewards.deliver(id, reward, world, deathPoint);
    }

    void deliverPending(Player player) { rewards.claim(player); }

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
