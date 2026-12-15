package studio.fx.player.api;

import java.util.Collection;
import java.util.Optional;
import java.util.Set;
import java.util.UUID;
import org.bukkit.Location;
import org.bukkit.entity.Entity;
import studio.fx.player.runtime.PlayOptions;

/**
 * 供其他插件调用的播放 API。获取方式：
 * <pre>{@code
 * StudioFxApi fx = Bukkit.getServicesManager().load(StudioFxApi.class);
 * FxHandle h = fx.play("rune_crystal", player, PlayOptions.DEFAULT);
 * }</pre>
 * 所有方法必须在服务器主线程调用，否则抛出 {@link IllegalStateException}。
 */
public interface StudioFxApi {
    /** API 契约版本；不兼容变更时递增。 */
    int API_VERSION = 1;

    Set<String> effectIds();

    Optional<EffectInfo> effect(String effectId);

    /** 以实体为锚点播放（锚点模式 fixed 的特效会固定在实体当前位置）。 */
    FxHandle play(String effectId, Entity caster, PlayOptions options) throws FxException;

    /** 在固定世界坐标播放（location 的 yaw 用作朝向）。 */
    FxHandle playAt(String effectId, Location origin, PlayOptions options) throws FxException;

    boolean stop(UUID instanceId);

    int stopAll(Entity caster);

    int stopAll();

    Collection<FxHandle> running();

    /** 已加载特效的只读信息。 */
    record EffectInfo(String id, String version, String namespace, int durationTicks, int timeoutTicks,
                      Set<String> itemModels, java.util.List<String> omitted, java.util.List<String> approximated,
                      String resourcePackSha1) {}
}
