package studio.fx.player.format;

import java.util.List;
import java.util.Map;
import java.util.Set;

public record Playback(
    String id,
    String version,
    String namespace,
    String minecraft,
    int resourcePackFormat,
    String packSha1,
    String packSha256,
    int durationTicks,
    int timeoutTicks,
    boolean anchorFixed,
    boolean followYaw,
    Set<String> models,
    List<EntitySpec> entities,
    List<String> omitted,
    List<String> approximated,
    Map<Integer, List<Op>> timeline,
    int opCount
) {
    public record EntitySpec(String id, String billboard, Integer brightness, double viewRange) {}

    public String key() {
        return id + "@" + version;
    }
}
