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
