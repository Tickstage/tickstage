package studio.fx.player.api;

import org.bukkit.Location;
import org.bukkit.entity.Entity;
import org.bukkit.event.Cancellable;
import org.bukkit.event.Event;
import org.bukkit.event.HandlerList;
import studio.fx.player.runtime.PlayOptions;

/** 播放开始前触发，可取消（取消后 play() 抛出 FxException.CANCELLED）。 */
public final class FxPlayEvent extends Event implements Cancellable {
    private static final HandlerList HANDLERS = new HandlerList();
    private final String effectId;
    private final Entity caster;
    private final Location origin;
    private final PlayOptions options;
    private boolean cancelled;

    public FxPlayEvent(String effectId, Entity caster, Location origin, PlayOptions options) {
        this.effectId = effectId;
        this.caster = caster;
        this.origin = origin;
        this.options = options;
    }

    public String getEffectId() { return effectId; }
    /** 固定坐标播放时为 null。 */
    public Entity getCaster() { return caster; }
    public Location getOrigin() { return origin.clone(); }
    public PlayOptions getOptions() { return options; }

    @Override
    public boolean isCancelled() { return cancelled; }

    @Override
    public void setCancelled(boolean cancel) { this.cancelled = cancel; }

    @Override
    public HandlerList getHandlers() { return HANDLERS; }

    public static HandlerList getHandlerList() { return HANDLERS; }
}
