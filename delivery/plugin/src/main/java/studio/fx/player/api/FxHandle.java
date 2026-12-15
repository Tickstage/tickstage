package studio.fx.player.api;

import java.util.UUID;
import studio.fx.player.runtime.EndReason;

/** 一次播放的句柄。 */
public interface FxHandle {
    UUID id();

    String effectId();

    boolean isRunning();

    /** 运行中返回 null。 */
    EndReason endReason();

    /** 停止（STOPPED）；已结束时无效果。 */
    void stop();
}
