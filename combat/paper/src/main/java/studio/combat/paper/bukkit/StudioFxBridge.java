package studio.combat.paper.bukkit;

import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.World;
import org.bukkit.plugin.Plugin;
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
    public Handle playAt(String effectId, String world, double x, double y, double z, float yaw, Integer timeoutTicks, String tag) throws PlayException {
        World w = Bukkit.getWorld(world);
        if (w == null) throw new PlayException("INVALID_ANCHOR", "world " + world + " not loaded");
        PlayOptions opt = PlayOptions.DEFAULT.withStopOnCasterDeath(false).withTag(tag);
        if (timeoutTicks != null) opt = opt.withTimeoutTicks(timeoutTicks);
        try {
            FxHandle h = api.playAt(effectId, new Location(w, x, y, z, yaw, 0), opt);
            return new Handle() {
                @Override public boolean running() { return h.isRunning(); }
                @Override public void stop() { h.stop(); }
            };
        } catch (FxException e) {
            throw new PlayException(e.code().name(), e.getMessage());
        }
    }
}
