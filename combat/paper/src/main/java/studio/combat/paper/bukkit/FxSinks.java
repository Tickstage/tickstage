package studio.combat.paper.bukkit;

import org.bukkit.Bukkit;
import org.bukkit.plugin.Plugin;
import studio.combat.paper.engine.FxSink;

import java.lang.reflect.InvocationTargetException;

/** 能力探测：StudioFxPlayer 已启用且 API 兼容时返回桥接，否则返回带原因的降级实现。 */
final class FxSinks {
    private FxSinks() {}

    static final String BRIDGE = "studio.combat.paper.bukkit.StudioFxBridge";

    static FxSink create(Plugin owner, boolean enabled) {
        if (!enabled) return FxSink.absent("config fx.enabled=false，使用内置粒子");
        Plugin fx = Bukkit.getPluginManager().getPlugin("StudioFxPlayer");
        if (fx == null) return FxSink.absent("未安装 StudioFxPlayer，使用内置粒子");
        if (!fx.isEnabled()) return FxSink.absent("StudioFxPlayer 未启用，使用内置粒子");
        try {
            Class<?> c = Class.forName(BRIDGE, true, owner.getClass().getClassLoader());
            return (FxSink) c.getConstructor(Plugin.class).newInstance(owner);
        } catch (InvocationTargetException e) {
            return FxSink.absent("StudioFxPlayer 接入失败：" + e.getCause());
        } catch (ReflectiveOperationException | LinkageError | RuntimeException e) {
            return FxSink.absent("StudioFxPlayer API 不兼容：" + e);
        }
    }
}
