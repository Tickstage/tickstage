package studio.fx.player.api;

import java.util.UUID;
import studio.fx.player.runtime.EndReason;

public interface FxHandle {
    UUID id();

    String effectId();

    boolean isRunning();

    EndReason endReason();

    void stop();
}
