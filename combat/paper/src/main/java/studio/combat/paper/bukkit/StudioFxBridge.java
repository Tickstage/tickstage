package studio.combat.paper.bukkit;

import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.World;
import org.bukkit.entity.TextDisplay;
import org.bukkit.plugin.Plugin;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.fx.player.api.FxException;
import studio.fx.player.api.FxHandle;
import studio.fx.player.api.StudioFxApi;
import studio.fx.player.runtime.PlayOptions;

import java.util.Set;

/**
 * 唯一引用 StudioFxPlayer 类型的类。只由 {@link FxSinks} 在确认插件已启用后通过反射加载，
 * 因此 StudioFxPlayer 缺失时本类永远不会被解析，插件不会出现 NoClassDefFoundError。
 */
public final class StudioFxBridge implements FxSink {
    private final Plugin fxPlugin;
    private final StudioFxApi api;
    private final int apiVersion;

    public StudioFxBridge(Plugin ignoredOwner) throws ReflectiveOperationException {
        this(Bukkit.getPluginManager().getPlugin("StudioFxPlayer"), Bukkit.getServicesManager().load(StudioFxApi.class));
    }

    StudioFxBridge(Plugin fxPlugin, StudioFxApi api) throws ReflectiveOperationException {
        if (api == null) throw new IllegalStateException("StudioFxApi 服务未注册");
        this.fxPlugin = fxPlugin;
        this.api = api;
        // 读运行时的常量值，而不是编译期内联的值
        this.apiVersion = StudioFxApi.class.getField("API_VERSION").getInt(null);
        if (apiVersion != 1) throw new IllegalStateException("StudioFxApi API_VERSION=" + apiVersion + "，本插件只支持 1");
    }

    @Override
    public boolean available() {
        return fxPlugin == null || fxPlugin.isEnabled();
    }

    @Override
    public String status() {
        String v = fxPlugin == null ? "?" : fxPlugin.getPluginMeta().getVersion();
        return "StudioFxPlayer " + v + " API v" + apiVersion + (available() ? "" : "（已禁用）") + "，已加载特效 " + effectIds();
    }

    @Override
    public Set<String> effectIds() {
        return available() ? api.effectIds() : Set.of();
    }

    @Override
    public Handle play(FxMap.Entry entry, String world, Pose pose, String tag) throws PlayException {
        return start(entry.effect(), world, pose, entry.timeoutTicks(), tag, entry.followYaw(), entry.bone() != null || entry.followsActor());
    }

    @Override
    public Handle playAt(String effectId, String world, double x, double y, double z, float yaw, Integer timeoutTicks, String tag) throws PlayException {
        return start(effectId, world, new Pose(x, y, z, yaw), timeoutTicks, tag, null, false);
    }

    private Handle start(String effectId, String world, Pose pose, Integer timeoutTicks, String tag, Boolean followYaw,
                         boolean attached) throws PlayException {
        World w = Bukkit.getWorld(world);
        if (w == null) throw new PlayException("INVALID_ANCHOR", "world " + world + " not loaded");
        PlayOptions opt = PlayOptions.DEFAULT.withStopOnCasterDeath(false).withTag(tag).withFollowYaw(followYaw);
        if (timeoutTicks != null) opt = opt.withTimeoutTicks(timeoutTicks);
        Location at = new Location(w, pose.x(), pose.y(), pose.z(), pose.yaw(), 0);
        TextDisplay anchor = attached ? w.spawn(at, TextDisplay.class, d -> {
            d.setPersistent(false);
            d.addScoreboardTag(DisplayStage.TAG);
            d.addScoreboardTag(tag);
        }) : null;
        boolean started = false;
        try {
            FxHandle h = anchor == null ? api.playAt(effectId, at, opt) : api.play(effectId, anchor, opt);
            started = true;
            return new Handle() {
                private boolean closed;

                private void close() {
                    if (!closed && anchor != null) anchor.remove();
                    closed = true;
                }

                @Override public boolean running() {
                    if (closed) return false;
                    try {
                        if (h.isRunning()) return true;
                    } catch (RuntimeException ignored) {
                        // 播放器卸载时句柄会失效，锚点仍归本插件管理。
                    }
                    close();
                    return false;
                }

                @Override public void move(Pose p) {
                    if (!closed && anchor != null) anchor.teleport(new Location(w, p.x(), p.y(), p.z(), p.yaw(), 0));
                }

                @Override public void stop() {
                    if (closed) return;
                    try { h.stop(); }
                    finally { close(); }
                }
            };
        } catch (FxException e) {
            throw new PlayException(e.code().name(), e.getMessage());
        } finally {
            if (!started && anchor != null) anchor.remove();
        }
    }
}
