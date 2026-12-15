package studio.fx.player.api;

import org.bukkit.event.Event;
import org.bukkit.event.HandlerList;
import studio.fx.player.runtime.EndReason;

/** 实例结束（实体已全部移除）后触发。 */
public final class FxEndEvent extends Event {
    private static final HandlerList HANDLERS = new HandlerList();
    private final FxHandle handle;
    private final EndReason reason;

    public FxEndEvent(FxHandle handle, EndReason reason) {
        this.handle = handle;
        this.reason = reason;
    }

    public FxHandle getHandle() { return handle; }
    public EndReason getReason() { return reason; }

    @Override
    public HandlerList getHandlers() { return HANDLERS; }

    public static HandlerList getHandlerList() { return HANDLERS; }
}
