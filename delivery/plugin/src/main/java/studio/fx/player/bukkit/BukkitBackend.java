package studio.fx.player.bukkit;

import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import org.bukkit.Bukkit;
import org.bukkit.Color;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.NamespacedKey;
import org.bukkit.Particle;
import org.bukkit.Registry;
import org.bukkit.SoundCategory;
import org.bukkit.World;
import org.bukkit.entity.Display;
import org.bukkit.entity.ItemDisplay;
import org.bukkit.inventory.ItemStack;
import org.bukkit.inventory.meta.ItemMeta;
import org.bukkit.persistence.PersistentDataType;
import org.bukkit.util.Transformation;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import studio.fx.player.format.Op;
import studio.fx.player.format.ParticleKind;
import studio.fx.player.format.Playback;
import studio.fx.player.format.Transform;
import studio.fx.player.runtime.AnchorPose;
import studio.fx.player.runtime.EffectInstance;
import studio.fx.player.runtime.FxBackend;

/** 基于 ItemDisplay 实体的执行端。实体不持久化（不写入存档），并打上标签与实例 id 以便孤儿清理。 */
final class BukkitBackend implements FxBackend {
    static final String TAG = "studiofx.display";

    private record H(ItemDisplay entity) implements Handle {}

    private final NamespacedKey instanceKey;
    private final Map<String, ItemStack> stacks = new HashMap<>();
    private final Map<String, Particle> particles = new HashMap<>();
    private int followSmoothing;

    BukkitBackend(NamespacedKey instanceKey, int followSmoothing) {
        this.instanceKey = instanceKey;
        this.followSmoothing = followSmoothing;
    }

    void setFollowSmoothing(int ticks) {
        this.followSmoothing = Math.max(0, Math.min(59, ticks));
    }

    private ItemStack stack(String model) {
        return stacks.computeIfAbsent(model, m -> {
            ItemStack s = new ItemStack(Material.PAPER);
            ItemMeta meta = s.getItemMeta();
            meta.setItemModel(NamespacedKey.fromString(m));
            s.setItemMeta(meta);
            return s;
        }).clone();
    }

    static Transformation toBukkit(Transform t) {
        double[] tr = t.translation(), q = t.rotation(), s = t.scale();
        return new Transformation(
            new Vector3f((float) tr[0], (float) tr[1], (float) tr[2]),
            new Quaternionf((float) q[0], (float) q[1], (float) q[2], (float) q[3]),
            new Vector3f((float) s[0], (float) s[1], (float) s[2]),
            new Quaternionf());
    }

    private static Location loc(AnchorPose pose, boolean followYaw) {
        World w = Bukkit.getWorld(pose.world());
        if (w == null) {
            throw new IllegalStateException("世界 " + pose.world() + " 未加载");
        }
        return new Location(w, pose.x(), pose.y(), pose.z(), followYaw ? pose.yaw() : 0f, 0f);
    }

    @Override
    public Handle spawn(EffectInstance owner, Playback.EntitySpec spec, String model, Transform initial, AnchorPose pose, boolean followYaw) {
        Location l = loc(pose, followYaw);
        ItemDisplay d = l.getWorld().spawn(l, ItemDisplay.class, e -> {
            e.setPersistent(false);
            e.addScoreboardTag(TAG);
            e.getPersistentDataContainer().set(instanceKey, PersistentDataType.STRING, owner.id().toString());
            e.setItemStack(stack(model));
            e.setItemDisplayTransform(ItemDisplay.ItemDisplayTransform.NONE);
            e.setBillboard(Display.Billboard.valueOf(spec.billboard().toUpperCase(Locale.ROOT)));
            if (spec.brightness() != null) {
                e.setBrightness(new Display.Brightness(spec.brightness(), spec.brightness()));
            }
            e.setViewRange((float) spec.viewRange());
            e.setInterpolationDelay(0);
            e.setInterpolationDuration(0);
            e.setTeleportDuration(followSmoothing);
            e.setTransformation(toBukkit(initial));
        });
        return new H(d);
    }

    @Override
    public void setModel(Handle h, String model) {
        ((H) h).entity.setItemStack(stack(model));
    }

    @Override
    public void setTransform(Handle h, Transform target, int duration) {
        ItemDisplay e = ((H) h).entity;
        // 每次改变换都重新设置插值起点，客户端从当前显示值过渡到目标
        e.setInterpolationDelay(0);
        e.setInterpolationDuration(duration);
        e.setTransformation(toBukkit(target));
    }

    @Override
    public void moveTo(Handle h, AnchorPose pose, boolean followYaw) {
        ((H) h).entity.teleport(loc(pose, followYaw));
    }

    @Override
    public boolean isAlive(Handle h) {
        return ((H) h).entity.isValid();
    }

    @Override
    public void remove(Handle h) {
        ItemDisplay e = ((H) h).entity;
        if (e.isValid()) {
            e.remove();
        }
    }

    Particle particle(String key) {
        return particles.computeIfAbsent(key, k -> Registry.PARTICLE_TYPE.get(NamespacedKey.fromString(k)));
    }

    private static Color color(double[] c) {
        return Color.fromRGB((int) Math.round(c[0] * 255), (int) Math.round(c[1] * 255), (int) Math.round(c[2] * 255));
    }

    @Override
    public void particle(AnchorPose pose, Op.Particle op, double[] p) {
        Particle particle = particle(op.particle());
        Object data = switch (op.kind()) {
            case NONE -> null;
            case DUST -> new Particle.DustOptions(color(op.color()), (float) op.size());
            case DUST_TRANSITION -> new Particle.DustTransition(color(op.color()), color(op.toColor()), (float) op.size());
            case COLOR -> color(op.color());
        };
        double[] s = op.spread();
        loc(pose, false).getWorld().spawnParticle(particle, p[0], p[1], p[2], op.count(), s[0], s[1], s[2], op.speed(), data, op.force());
    }

    static SoundCategory category(String c) {
        return switch (c) {
            case "master" -> SoundCategory.MASTER;
            case "music" -> SoundCategory.MUSIC;
            case "record" -> SoundCategory.RECORDS;
            case "weather" -> SoundCategory.WEATHER;
            case "block" -> SoundCategory.BLOCKS;
            case "hostile" -> SoundCategory.HOSTILE;
            case "neutral" -> SoundCategory.NEUTRAL;
            case "ambient" -> SoundCategory.AMBIENT;
            case "voice" -> SoundCategory.VOICE;
            case "ui" -> SoundCategory.UI;
            default -> SoundCategory.PLAYERS;
        };
    }

    @Override
    public void sound(AnchorPose pose, Op.Sound op, double[] p) {
        World w = loc(pose, false).getWorld();
        w.playSound(new Location(w, p[0], p[1], p[2]), op.sound(), category(op.category()), (float) op.volume(), (float) op.pitch());
    }

    static Class<?> expectedDataType(ParticleKind k) {
        return switch (k) {
            case NONE -> Void.class;
            case DUST -> Particle.DustOptions.class;
            case DUST_TRANSITION -> Particle.DustTransition.class;
            case COLOR -> Color.class;
        };
    }
}
