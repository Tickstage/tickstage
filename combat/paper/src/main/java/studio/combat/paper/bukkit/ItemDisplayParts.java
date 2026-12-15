package studio.combat.paper.bukkit;

import org.bukkit.Color;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.NamespacedKey;
import org.bukkit.World;
import org.bukkit.entity.Display;
import org.bukkit.entity.Entity;
import org.bukkit.entity.ItemDisplay;
import org.bukkit.entity.TextDisplay;
import net.kyori.adventure.text.serializer.legacy.LegacyComponentSerializer;
import org.bukkit.inventory.ItemStack;
import org.bukkit.inventory.meta.ItemMeta;
import org.joml.Matrix4f;
import studio.combat.paper.engine.ActorModels;
import studio.combat.paper.engine.ActorRig;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/**
 * 角色包部件：每个部件一个 ItemDisplay（纸 + {@code item_model} 组件，{@code item_display=none}），
 * 都站在角色脚底、跟随 yaw，形状和动作全部来自 transformation 矩阵；外加一个名牌。实体标签与回收规则同 {@link DisplayStage}。
 */
final class ItemDisplayParts implements ActorModels.Spawned {
    private final World world;
    private final List<ItemDisplay> parts = new ArrayList<>();
    private final List<ItemStack> stacks = new ArrayList<>();
    private final TextDisplay plate;
    private String label;

    ItemDisplayParts(World world, ActorRig rig, float[][] initial, Location at, int interp, Consumer<Entity> tag, TextDisplay plate) {
        this.world = world;
        this.plate = plate;
        float w = (float) (rig.radius() * 2 + 1.0), h = (float) (rig.height() + 1.0);
        for (int i = 0; i < rig.parts().size(); i++) {
            ActorRig.Part p = rig.parts().get(i);
            ItemStack stack = stack(p.item());
            stacks.add(stack);
            Matrix4f m = matrix(initial[i]);
            parts.add(world.spawn(at, ItemDisplay.class, d -> {
                tag.accept(d);
                d.setItemStack(stack);
                d.setItemDisplayTransform(ItemDisplay.ItemDisplayTransform.NONE);
                d.setTeleportDuration(2);
                d.setInterpolationDelay(0);
                d.setInterpolationDuration(interp);
                d.setTransformationMatrix(m);
                // 部件偏离实体原点很远：按骨架包围盒设置剔除盒，避免原点出屏时整块消失。
                d.setDisplayWidth(w);
                d.setDisplayHeight(h);
                if (p.fullbright()) d.setBrightness(new Display.Brightness(15, 15));
            }));
        }
    }

    static ItemStack stack(String item) {
        ItemStack s = new ItemStack(Material.PAPER);
        ItemMeta meta = s.getItemMeta();
        meta.setItemModel(NamespacedKey.fromString(item));
        s.setItemMeta(meta);
        return s;
    }

    /** 3×4 行主序 → JOML（列主序构造）。 */
    static Matrix4f matrix(float[] r) {
        return new Matrix4f(
                r[0], r[4], r[8], 0f,
                r[1], r[5], r[9], 0f,
                r[2], r[6], r[10], 0f,
                r[3], r[7], r[11], 1f);
    }

    @Override
    public boolean valid() {
        for (ItemDisplay d : parts) if (!d.isValid()) return false;
        return plate.isValid();
    }

    @Override
    public void remove() {
        for (ItemDisplay d : parts) if (d.isValid()) d.remove();
        if (plate.isValid()) plate.remove();
    }

    @Override
    public int live() {
        int n = plate.isValid() ? 1 : 0;
        for (ItemDisplay d : parts) if (d.isValid()) n++;
        return n;
    }

    @Override
    public void plate(double x, double y, double z, float yaw, String text) {
        Location loc = new Location(world, x, y, z, yaw, 0);
        Location cur = plate.getLocation();
        if (cur.getWorld() != world || cur.distanceSquared(loc) >= 1e-6 || Math.abs(cur.getYaw() - yaw) >= 0.05f) plate.teleport(loc);
        if (!text.equals(label)) {
            label = text;
            plate.text(LegacyComponentSerializer.legacySection().deserialize(text));
        }
    }

    @Override
    public void transform(int part, float[] m12, int interpTicks) {
        ItemDisplay d = parts.get(part);
        d.setInterpolationDelay(0);
        d.setInterpolationDuration(interpTicks);
        d.setTransformationMatrix(matrix(m12));
    }

    @Override
    public void hidden(boolean hidden) {
        for (int i = 0; i < parts.size(); i++) parts.get(i).setItemStack(hidden ? ItemStack.empty() : stacks.get(i));
    }

    @Override
    public void glow(int rgb) {
        for (ItemDisplay d : parts) {
            d.setGlowing(rgb >= 0);
            if (rgb >= 0) d.setGlowColorOverride(Color.fromRGB(rgb & 0xFFFFFF));
        }
    }

    @Override
    public void move(double x, double y, double z, float yaw) {
        Location loc = new Location(world, x, y, z, yaw, 0);
        for (ItemDisplay d : parts) {
            Location cur = d.getLocation();
            if (cur.getWorld() == world && cur.distanceSquared(loc) < 1e-6 && Math.abs(cur.getYaw() - yaw) < 0.05f) continue;
            d.teleport(loc);
        }
    }
}
