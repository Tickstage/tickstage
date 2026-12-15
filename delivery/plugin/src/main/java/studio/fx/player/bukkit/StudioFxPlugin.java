package studio.fx.player.bukkit;

import java.util.Collection;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.UUID;
import java.util.logging.Level;
import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.NamespacedKey;
import org.bukkit.Particle;
import org.bukkit.Registry;
import org.bukkit.World;
import org.bukkit.command.PluginCommand;
import org.bukkit.entity.Entity;
import org.bukkit.entity.ItemDisplay;
import org.bukkit.entity.Player;
import org.bukkit.event.EventHandler;
import org.bukkit.event.EventPriority;
import org.bukkit.event.Listener;
import org.bukkit.event.entity.EntityDeathEvent;
import org.bukkit.event.player.PlayerChangedWorldEvent;
import org.bukkit.event.player.PlayerJoinEvent;
import org.bukkit.event.player.PlayerQuitEvent;
import org.bukkit.event.world.EntitiesLoadEvent;
import org.bukkit.persistence.PersistentDataType;
import org.bukkit.plugin.ServicePriority;
import org.bukkit.plugin.java.JavaPlugin;
import org.bukkit.scheduler.BukkitTask;
import studio.fx.player.api.FxEndEvent;
import studio.fx.player.api.FxException;
import studio.fx.player.api.FxHandle;
import studio.fx.player.api.FxPlayEvent;
import studio.fx.player.api.StudioFxApi;
import studio.fx.player.format.Issue;
import studio.fx.player.format.Playback;
import studio.fx.player.runtime.Anchor;
import studio.fx.player.runtime.EffectInstance;
import studio.fx.player.runtime.EndReason;
import studio.fx.player.runtime.InstanceManager;
import studio.fx.player.runtime.PlayOptions;

public final class StudioFxPlugin extends JavaPlugin implements StudioFxApi, Listener {
    public static final String TARGET_MINECRAFT = "1.21.11";

    private NamespacedKey instanceKey;
    private BukkitBackend backend;
    private InstanceManager manager;
    private EffectRegistry registry;
    private BukkitTask task;
    private boolean stopOnDeathDefault = true;

    @Override
    public void onEnable() {
        saveDefaultConfig();
        instanceKey = new NamespacedKey(this, "instance");
        backend = new BukkitBackend(instanceKey, getConfig().getInt("follow.teleport-duration", 2));
        manager = new InstanceManager(backend, getLogger(), 128, 8, Bukkit::getCurrentTick, this::onInstanceEnd);
        String server = Bukkit.getMinecraftVersion();
        if (!TARGET_MINECRAFT.equals(server)) {
            getLogger().severe("本插件面向 Minecraft " + TARGET_MINECRAFT + "，当前服务器为 " + server
                + "；除非 allow-version-mismatch=true，否则不会加载任何特效");
        }
        int removed = sweepOrphans(null);
        if (removed > 0) {
            getLogger().warning("清理了 " + removed + " 个遗留的特效展示实体");
        }
        reloadEffects();
        getServer().getServicesManager().register(StudioFxApi.class, this, this, ServicePriority.Normal);
        getServer().getPluginManager().registerEvents(this, this);
        PluginCommand cmd = getCommand("studiofx");
        if (cmd != null) {
            FxCommand fc = new FxCommand(this);
            cmd.setExecutor(fc);
            cmd.setTabCompleter(fc);
        }
        task = Bukkit.getScheduler().runTaskTimer(this, this::tickSafely, 1L, 1L);
    }

    @Override
    public void onDisable() {
        if (task != null) {
            task.cancel();
        }
        if (manager != null) {
            int n = manager.stopAll(EndReason.PLUGIN_DISABLE);
            if (n > 0) {
                getLogger().info("插件卸载：停止并清理了 " + n + " 个运行中的特效");
            }
        }
        sweepOrphans(null);
        getServer().getServicesManager().unregisterAll(this);
    }

    private void tickSafely() {
        try {
            manager.tickAll();
        } catch (RuntimeException e) {
            getLogger().log(Level.SEVERE, "特效调度出错", e);
        }
    }

    /** 重新读取配置与 effects 目录。运行中的实例持有各自的播放数据，会继续播完；需要时用 stop all。 */
    /** 重载前结束全部实例，避免旧播放文件与新资源包混用。 */
    int stopForReload() {
        int n = manager.stopAll(EndReason.RELOAD);
        sweepOrphans(null);
        return n;
    }

    synchronized EffectRegistry reloadEffects() {
        reloadConfig();
        manager.setLimits(getConfig().getInt("limits.max-instances", 128), getConfig().getInt("limits.max-per-caster", 8));
        backend.setFollowSmoothing(getConfig().getInt("follow.teleport-duration", 2));
        stopOnDeathDefault = getConfig().getBoolean("stop-on-caster-death", true);
        EffectRegistry.Settings settings = new EffectRegistry.Settings(
            Bukkit.getMinecraftVersion(),
            getConfig().getBoolean("allow-version-mismatch", false),
            getConfig().getString("resource-pack.sha1", "").trim().toLowerCase(),
            getConfig().getBoolean("resource-pack.enforce-match", true));
        EffectRegistry.ServerCheck check = new EffectRegistry.ServerCheck() {
            @Override
            public String particle(String key, Class<?> expectedData) {
                NamespacedKey nk = NamespacedKey.fromString(key);
                Particle p = nk == null ? null : Registry.PARTICLE_TYPE.get(nk);
                if (p == null) {
                    return "服务器不认识粒子 " + key;
                }
                if (!p.getDataType().equals(expectedData)) {
                    return "粒子 " + key + " 的数据类型为 " + p.getDataType().getSimpleName() + "，与播放文件不符";
                }
                return null;
            }

            @Override
            public String sound(String key) {
                if (!key.startsWith("minecraft:")) {
                    return null; // 资源包自定义声音：只在客户端存在，打包器已做闭合检查
                }
                NamespacedKey nk = NamespacedKey.fromString(key);
                return nk != null && Registry.SOUND_EVENT.get(nk) != null ? null : "服务器不认识原版声音 " + key;
            }
        };
        EffectRegistry r = EffectRegistry.load(getDataFolder().toPath().resolve("effects"), settings, check,
            p -> BukkitBackend.expectedDataType(p.kind()));
        for (EffectRegistry.LoadProblem lp : r.problems()) {
            getLogger().severe("未加载 " + lp.file() + "：");
            for (Issue i : lp.issues().subList(0, Math.min(20, lp.issues().size()))) {
                getLogger().severe("  " + i);
            }
        }
        r.warnings().forEach(w -> getLogger().warning(w));
        getLogger().info("已加载 " + r.effects().size() + " 个特效：" + r.effects().keySet());
        this.registry = r;
        return r;
    }

    int sweepOrphans(World only) {
        int n = 0;
        for (World w : only == null ? Bukkit.getWorlds() : List.of(only)) {
            for (ItemDisplay d : w.getEntitiesByClass(ItemDisplay.class)) {
                if (d.getScoreboardTags().contains(BukkitBackend.TAG) && !isOwnedByRunning(d)) {
                    d.remove();
                    n++;
                }
            }
        }
        return n;
    }

    private boolean isOwnedByRunning(Entity e) {
        String id = e.getPersistentDataContainer().get(instanceKey, PersistentDataType.STRING);
        if (id == null || manager == null) {
            return false;
        }
        try {
            return manager.get(UUID.fromString(id)) != null;
        } catch (IllegalArgumentException ex) {
            return false;
        }
    }

    // ------------------------------------------------------------------ 事件

    @EventHandler(priority = EventPriority.MONITOR)
    public void onQuit(PlayerQuitEvent e) {
        manager.stopByKey(e.getPlayer().getUniqueId().toString(), EndReason.CASTER_GONE);
    }

    @EventHandler(priority = EventPriority.MONITOR)
    public void onDeath(EntityDeathEvent e) {
        manager.stopOnDeath(e.getEntity().getUniqueId().toString());
    }

    @EventHandler(priority = EventPriority.MONITOR)
    public void onWorldChange(PlayerChangedWorldEvent e) {
        manager.stopByKey(e.getPlayer().getUniqueId().toString(), EndReason.WORLD_CHANGED);
    }

    @EventHandler
    public void onEntitiesLoad(EntitiesLoadEvent e) {
        for (Entity ent : e.getEntities()) {
            if (ent instanceof ItemDisplay && ent.getScoreboardTags().contains(BukkitBackend.TAG) && !isOwnedByRunning(ent)) {
                ent.remove();
            }
        }
    }

    @EventHandler
    public void onJoin(PlayerJoinEvent e) {
        if (!getConfig().getBoolean("resource-pack.send-on-join", false)) {
            return;
        }
        String url = getConfig().getString("resource-pack.url", "");
        String sha1 = getConfig().getString("resource-pack.sha1", "").trim();
        if (url.isEmpty() || sha1.length() != 40) {
            getLogger().warning("resource-pack.send-on-join 已开启，但 url 或 sha1 未正确配置");
            return;
        }
        UUID packId = UUID.nameUUIDFromBytes(("studiofx:" + sha1).getBytes(java.nio.charset.StandardCharsets.UTF_8));
        e.getPlayer().addResourcePack(packId, url, HexFormat.of().parseHex(sha1),
            getConfig().getString("resource-pack.prompt", ""), getConfig().getBoolean("resource-pack.required", false));
    }

    private void onInstanceEnd(EffectInstance inst) {
        if (inst.endReason() == EndReason.ERROR || inst.endReason() == EndReason.ENTITY_LOST) {
            getLogger().warning("特效 " + inst.playback().key() + " 实例 " + inst.id() + " 结束：" + inst.endReason()
                + (inst.endDetail() == null ? "" : "（" + inst.endDetail() + "）"));
        }
        if (isEnabled()) {
            Bukkit.getPluginManager().callEvent(new FxEndEvent(new Handle(inst), inst.endReason()));
        }
    }

    // ------------------------------------------------------------------ API

    private static void requireMainThread() {
        if (!Bukkit.isPrimaryThread()) {
            throw new IllegalStateException("StudioFxApi 只能在服务器主线程调用");
        }
    }

    record Handle(EffectInstance inst) implements FxHandle {
        public UUID id() { return inst.id(); }
        public String effectId() { return inst.playback().id(); }
        public boolean isRunning() { return inst.running(); }
        public EndReason endReason() { return inst.endReason(); }
        public void stop() {
            requireMainThread();
            inst.end(EndReason.STOPPED, null);
        }
    }

    Map<String, Playback> effects() {
        return registry.effects();
    }

    InstanceManager manager() {
        return manager;
    }

    @Override
    public Set<String> effectIds() {
        return registry.effects().keySet();
    }

    @Override
    public Optional<EffectInfo> effect(String id) {
        Playback p = registry.effects().get(id);
        return p == null ? Optional.empty() : Optional.of(new EffectInfo(p.id(), p.version(), p.namespace(), p.durationTicks(),
            p.timeoutTicks(), p.models(), p.omitted(), p.approximated(), p.packSha1()));
    }

    PlayOptions defaults(PlayOptions o) {
        return o == null ? PlayOptions.DEFAULT.withStopOnCasterDeath(stopOnDeathDefault) : o;
    }

    @Override
    public FxHandle play(String effectId, Entity caster, PlayOptions options) throws FxException {
        requireMainThread();
        Playback pb = lookup(effectId);
        PlayOptions o = defaults(options);
        Location at = caster.getLocation();
        fire(effectId, caster, at, o);
        Anchor anchor;
        if (pb.anchorFixed()) {
            var pose = EntityAnchor.poseOf(at);
            String key = caster.getUniqueId().toString();
            anchor = new Anchor() {
                public studio.fx.player.runtime.AnchorPose pose() { return pose; }
                public boolean moves() { return false; }
                public String key() { return key; }
            };
        } else {
            anchor = new EntityAnchor(caster);
        }
        return start(pb, anchor, o);
    }

    @Override
    public FxHandle playAt(String effectId, Location origin, PlayOptions options) throws FxException {
        requireMainThread();
        if (origin.getWorld() == null) {
            throw new FxException(FxException.Code.INVALID_ANCHOR, "Location 没有世界");
        }
        Playback pb = lookup(effectId);
        PlayOptions o = defaults(options);
        fire(effectId, null, origin, o);
        return start(pb, Anchor.fixed(EntityAnchor.poseOf(origin)), o);
    }

    private Playback lookup(String id) throws FxException {
        Playback pb = registry.effects().get(id);
        if (pb == null) {
            throw new FxException(FxException.Code.UNKNOWN_EFFECT, "未加载的特效 " + id);
        }
        return pb;
    }

    private void fire(String id, Entity caster, Location at, PlayOptions o) throws FxException {
        FxPlayEvent ev = new FxPlayEvent(id, caster, at, o);
        Bukkit.getPluginManager().callEvent(ev);
        if (ev.isCancelled()) {
            throw new FxException(FxException.Code.CANCELLED, "播放被其他插件取消");
        }
    }

    private FxHandle start(Playback pb, Anchor anchor, PlayOptions o) throws FxException {
        try {
            return new Handle(manager.play(pb, anchor, o));
        } catch (InstanceManager.LimitException e) {
            throw new FxException(FxException.Code.LIMIT_REACHED, e.getMessage());
        } catch (IllegalArgumentException e) {
            throw new FxException(FxException.Code.INVALID_ANCHOR, e.getMessage());
        }
    }

    @Override
    public boolean stop(UUID instanceId) {
        requireMainThread();
        return manager.stop(instanceId, EndReason.STOPPED);
    }

    @Override
    public int stopAll(Entity caster) {
        requireMainThread();
        return manager.stopByKey(caster.getUniqueId().toString(), EndReason.STOPPED);
    }

    @Override
    public int stopAll() {
        requireMainThread();
        return manager.stopAll(EndReason.STOPPED);
    }

    @Override
    public Collection<FxHandle> running() {
        return manager.running().stream().<FxHandle>map(Handle::new).toList();
    }

    static Player playerOrNull(String name) {
        return Bukkit.getPlayerExact(name);
    }
}
