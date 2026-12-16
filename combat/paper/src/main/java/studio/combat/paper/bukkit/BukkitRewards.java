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

import org.bukkit.persistence.PersistentDataType;
import studio.combat.paper.engine.RewardMailbox;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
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

    private final StudioCombatPlugin plugin;
    private final RewardMailbox mailbox;
    private final NamespacedKey receipt;

    BukkitRewards(StudioCombatPlugin plugin) {
        this.plugin = plugin;
        this.mailbox = new RewardMailbox(plugin.getDataFolder().toPath().resolve("pending-rewards"), plugin::warn);
        this.receipt = new NamespacedKey(plugin, "last_reward");
    }

    void deliver(UUID id, DropTable.Reward reward, String world, double[] point) throws IOException {
        List<ItemStack> stacks = new ArrayList<>();
        for (var rolled : reward.items()) {
            ItemStack stack = item(rolled.item());
            for (int n = rolled.amount(); n > 0; n -= stack.getMaxStackSize())
                stacks.add(stack.asQuantity(Math.min(stack.getMaxStackSize(), n)));
        }
        if (reward.ground() && Bukkit.getWorld(world) != null) {
            Location at = new Location(Bukkit.getWorld(world), point[0], point[1], point[2]);
            for (ItemStack part : stacks) at.getWorld().dropItemNaturally(at, part);
            if (reward.xp() > 0) at.getWorld().spawn(at, ExperienceOrb.class, orb -> orb.setExperience(reward.xp()));
            return;
        }
        mailbox.enqueue(id, reward.xp(), ItemStack.serializeItemsAsBytes(stacks));
        Player player = Bukkit.getPlayer(id);
        if (player != null && player.isOnline()) claim(player);
        else plugin.getLogger().info("离线奖励已保存 " + id);
    }

    void claim(Player player) {
        if (!player.isOnline()) return;
        try {
            int n = mailbox.claim(player.getUniqueId(), new RewardMailbox.Recipient() {
                @Override public String receipts() {
                    return player.getPersistentDataContainer().get(receipt, PersistentDataType.STRING);
                }

                @Override public void deposit(int xp, byte[] stacks) {
                    ItemStack[] items;
                    try { items = ItemStack.deserializeItemsFromBytes(stacks); }
                    catch (RuntimeException e) { throw new RewardMailbox.InvalidReward(e); }
                    var overflow = player.getInventory().addItem(items);
                    if (!overflow.isEmpty()) {
                        for (ItemStack rest : overflow.values()) player.getWorld().dropItem(player.getLocation(), rest);
                        player.sendMessage("背包已满，未装入的战利品已放在脚下。");
                    }
                    if (xp > 0) player.giveExp(xp);
                }

                @Override public void saveReceipts(String value) {
                    player.getPersistentDataContainer().set(receipt, PersistentDataType.STRING, value);
                    player.saveData();
                }
            });
            if (n > 0) plugin.getLogger().info("已发放 " + n + " 份奖励 " + player.getUniqueId());
        } catch (IOException | RuntimeException e) {
            plugin.warn("待发奖励领取失败 " + player.getUniqueId() + " " + e);
        }
    }
}
