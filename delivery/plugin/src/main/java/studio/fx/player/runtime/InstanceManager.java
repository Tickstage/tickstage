package studio.fx.player.runtime;

import java.util.ArrayList;
import java.util.Collection;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;
import java.util.function.Consumer;
import java.util.function.LongSupplier;
import java.util.logging.Logger;
import studio.fx.player.format.Playback;

/**
 * 管理全部运行中的实例。按开始顺序逐个推进；在回调中再次 play()/stop() 是安全的
 * （遍历的是快照，新实例立即执行第 0 tick，从下一个服务器 tick 起参与推进）。
 */
public final class InstanceManager {
    public static final class LimitException extends Exception {
        public LimitException(String msg) {
            super(msg);
        }
    }

    private final FxBackend backend;
    private final Logger log;
    private final Map<UUID, EffectInstance> running = new LinkedHashMap<>();
    private final Consumer<EffectInstance> onEnd;
    /** 服务器 tick 时钟：同一服务器 tick 内创建的实例不会被 tickAll 再推进一次。 */
    private final LongSupplier clock;
    private final Map<UUID, Long> createdAt = new LinkedHashMap<>();
    private int maxInstances;
    private int maxPerCaster;

    public InstanceManager(FxBackend backend, Logger log, int maxInstances, int maxPerCaster, LongSupplier clock,
                           Consumer<EffectInstance> onEnd) {
        this.backend = backend;
        this.clock = clock;
        this.log = log;
        this.onEnd = onEnd;
        setLimits(maxInstances, maxPerCaster);
    }

    public void setLimits(int maxInstances, int maxPerCaster) {
        this.maxInstances = Math.max(1, maxInstances);
        this.maxPerCaster = Math.max(1, maxPerCaster);
    }

    /**
     * 开始播放：立即执行第 0 tick。锚点当前无效时抛出 IllegalArgumentException。
     * 第 0 tick 若出错，返回的实例已处于 ENDED(ERROR)。
     */
    public EffectInstance play(Playback playback, Anchor anchor, PlayOptions options) throws LimitException {
        Objects.requireNonNull(playback);
        AnchorPose pose = anchor.pose();
        if (pose == null) {
            throw new IllegalArgumentException("锚点当前无效");
        }
        if (running.size() >= maxInstances) {
            throw new LimitException("同时运行的特效已达上限 " + maxInstances);
        }
        if (anchor.key() != null && countByKey(anchor.key()) >= maxPerCaster) {
            throw new LimitException("该施法者同时运行的特效已达上限 " + maxPerCaster);
        }
        EffectInstance inst = new EffectInstance(playback, anchor, options, backend, log, this::finished, pose);
        running.put(inst.id(), inst);
        createdAt.put(inst.id(), clock.getAsLong());
        inst.tick();
        return inst;
    }

    private void finished(EffectInstance inst) {
        running.remove(inst.id());
        createdAt.remove(inst.id());
        onEnd.accept(inst);
    }

    /** 每个服务器 tick 调用一次。 */
    public void tickAll() {
        long now = clock.getAsLong();
        for (EffectInstance inst : new ArrayList<>(running.values())) {
            Long born = createdAt.get(inst.id());
            if (born != null && born == now) {
                continue;
            }
            inst.tick();
        }
    }

    public boolean stop(UUID id, EndReason reason) {
        EffectInstance inst = running.get(id);
        return inst != null && inst.end(reason, null);
    }

    public int stopByKey(String key, EndReason reason) {
        int n = 0;
        for (EffectInstance inst : new ArrayList<>(running.values())) {
            if (key.equals(inst.anchor().key()) && inst.end(reason, null)) {
                n++;
            }
        }
        return n;
    }

    /** 仅停止设置了 stopOnCasterDeath 的实例。 */
    public int stopOnDeath(String key) {
        int n = 0;
        for (EffectInstance inst : new ArrayList<>(running.values())) {
            if (key.equals(inst.anchor().key()) && inst.options().stopOnCasterDeath() && inst.end(EndReason.CASTER_GONE, "施法者死亡")) {
                n++;
            }
        }
        return n;
    }

    public int stopAll(EndReason reason) {
        int n = 0;
        for (EffectInstance inst : new ArrayList<>(running.values())) {
            if (inst.end(reason, null)) {
                n++;
            }
        }
        return n;
    }

    public int countByKey(String key) {
        int n = 0;
        for (EffectInstance inst : running.values()) {
            if (key.equals(inst.anchor().key())) {
                n++;
            }
        }
        return n;
    }

    public EffectInstance get(UUID id) {
        return running.get(id);
    }

    public Collection<EffectInstance> running() {
        return List.copyOf(running.values());
    }

    public int size() {
        return running.size();
    }
}
