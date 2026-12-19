package studio.fx.player.api;

import java.util.Collection;
import java.util.Optional;
import java.util.Set;
import java.util.UUID;
import org.bukkit.Location;
import org.bukkit.entity.Entity;
import studio.fx.player.runtime.PlayOptions;

public interface StudioFxApi {
    int API_VERSION = 1;

    Set<String> effectIds();

    Optional<EffectInfo> effect(String effectId);

    FxHandle play(String effectId, Entity caster, PlayOptions options) throws FxException;

    FxHandle playAt(String effectId, Location origin, PlayOptions options) throws FxException;

    boolean stop(UUID instanceId);

    int stopAll(Entity caster);

    int stopAll();

    Collection<FxHandle> running();

    record EffectInfo(String id, String version, String namespace, int durationTicks, int timeoutTicks,
                      Set<String> itemModels, java.util.List<String> omitted, java.util.List<String> approximated,
                      String resourcePackSha1) {}
}
