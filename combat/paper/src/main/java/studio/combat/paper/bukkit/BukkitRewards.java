package studio.combat.paper.bukkit;

import net.kyori.adventure.text.minimessage.MiniMessage;
import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.NamespacedKey;
import org.bukkit.Registry;
import org.bukkit.entity.ExperienceOrb;
import org.bukkit.entity.Player;
import org.bukkit.inventory.ItemStack;
import studio.combat.paper.engine.DropTable;

import java.util.UUID;

final class BukkitRewards {
    private static final MiniMessage TEXT = MiniMessage.miniMessage();

    private static NamespacedKey key(String raw) {
        NamespacedKey key = NamespacedKey.fromString(raw);
        if (key == null) throw new IllegalArgumentException("无效的资源键 " + raw);
        return key;
    }

    @SuppressWarnings("deprecation")
    static ItemStack item(DropTable.Item def) {
        Material material = Material.matchMaterial(def.material());
        if (material == null || !material.isItem() || material.isAir()) throw new IllegalArgumentException("无效的掉落物 " + def.material());
        ItemStack stack = new ItemStack(material);
        var meta = stack.getItemMeta();
        if (def.name() != null) meta.displayName(TEXT.deserialize(def.name()));
        if (!def.lore().isEmpty()) meta.lore(def.lore().stream().map(TEXT::deserialize).toList());
        if (def.model() != null) meta.setItemModel(key(def.model()));
        if (def.customModelData() != null) meta.setCustomModelData(def.customModelData());
        def.enchantments().forEach((name, level) -> {
            var enchant = Registry.ENCHANTMENT.get(key(name));
            if (enchant == null) throw new IllegalArgumentException("无效的附魔 " + name);
            meta.addEnchant(enchant, level, true);
        });
        stack.setItemMeta(meta);
        return stack;
    }

    static void deliver(UUID id, DropTable.Reward reward, String world, double[] point) {
        Player p = Bukkit.getPlayer(id);
        if (p == null || !p.isOnline()) return;
        Location at = reward.ground() ? new Location(Bukkit.getWorld(world), point[0], point[1], point[2]) : p.getLocation();
        boolean overflow = false;
        for (var rolled : reward.items()) {
            ItemStack stack = item(rolled.item());
            for (int n = rolled.amount(); n > 0; ) {
                ItemStack part = stack.asQuantity(Math.min(stack.getMaxStackSize(), n));
                n -= part.getAmount();
                if (reward.ground()) at.getWorld().dropItemNaturally(at, part);
                else for (ItemStack rest : p.getInventory().addItem(part).values()) {
                    at.getWorld().dropItem(at, rest);
                    overflow = true;
                }
            }
        }
        if (overflow) p.sendMessage("背包已满，未装入的战利品已放在脚下。");
        if (reward.xp() > 0) {
            if (reward.ground()) at.getWorld().spawn(at, ExperienceOrb.class, orb -> orb.setExperience(reward.xp()));
            else p.giveExp(reward.xp());
        }
    }
}
