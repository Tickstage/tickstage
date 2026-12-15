package studio.fx.player.format;

import java.util.List;
import java.util.Map;
import java.util.Set;

/** 已校验、不可变的播放文件 studio-fx-playback v1。多个实例共享同一对象，运行期不修改。 */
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
    /** tick → 该 tick 的指令（已按执行顺序排列）。 */
    Map<Integer, List<Op>> timeline,
    int opCount
) {
    public record EntitySpec(String id, String billboard, Integer brightness, double viewRange) {}

    public String key() {
        return id + "@" + version;
    }
}
