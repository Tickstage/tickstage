package studio.fx.player.runtime;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Consumer;
import java.util.logging.Level;
import java.util.logging.Logger;
import studio.fx.player.format.Op;
import studio.fx.player.format.Playback;
import studio.fx.player.format.Transform;

/**
 * 一次播放。每个实例拥有独立的实体句柄与状态，只读共享 {@link Playback}，因此重复播放互不污染。
 *
 * <p>每个服务器 tick 调用一次 {@link #tick()}，顺序固定为：
 * <ol>
 *   <li>超时检查（age &gt; timeout → TIMEOUT）</li>
 *   <li>锚点检查（失效 → CASTER_GONE；换世界 → WORLD_CHANGED）</li>
 *   <li>实体存活检查（任一被外部移除 → ENTITY_LOST）</li>
 *   <li>跟随：锚点移动/转向时移动已有实体</li>
 *   <li>执行本 tick 指令：spawn → model → transform → particle → sound → despawn</li>
 *   <li>推进；执行完 durationTicks 那一 tick 后 COMPLETED（untilStopped 则进入保持）</li>
 * </ol>
 * 任何一步抛出异常都会以 ERROR 结束并清理全部实体。
 */
public final class EffectInstance {
    public enum Phase { PLAYING, HOLDING, ENDED }

    private static final class EntityState {
        final FxBackend.Handle handle;
        Transform from;
        Transform to;
        int start;
        int duration;

        EntityState(FxBackend.Handle handle, Transform t) {
            this.handle = handle;
            this.from = t;
            this.to = t;
        }

        /** 服务器侧估算的当前平移（与客户端线性插值一致），用于挂在实体上的粒子/声音。 */
        double[] translationAt(int tick) {
            if (duration <= 0 || tick >= start + duration) {
                return to.translation();
            }
            double u = Math.max(0, Math.min(1, (tick - start) / (double) duration));
            return Transform.lerpTranslation(from, to, u);
        }

        /** 新插值从当前估算值开始（与客户端“从当前显示值过渡”一致）。 */
        void retarget(int tick, Transform target, int d) {
            double[] cur = translationAt(tick);
            this.from = new Transform(cur, to.rotation(), to.scale());
            this.to = target;
            this.start = tick;
            this.duration = d;
        }
    }

    private final UUID id = UUID.randomUUID();
    private final Playback playback;
    private final Anchor anchor;
    private final PlayOptions options;
    private final FxBackend backend;
    private final Logger log;
    private final Consumer<EffectInstance> onEnd;
    private final boolean followYaw;
    private final int timeout;
    private final Map<String, EntityState> live = new LinkedHashMap<>();
    private final String world;
    private AnchorPose lastPose;
    private int tick;
    private int age;
    private Phase phase = Phase.PLAYING;
    private EndReason endReason;
    private String endDetail;

    EffectInstance(Playback playback, Anchor anchor, PlayOptions options, FxBackend backend, Logger log,
                   Consumer<EffectInstance> onEnd, AnchorPose initial) {
        this.playback = playback;
        this.anchor = anchor;
        this.options = options;
        this.backend = backend;
        this.log = log;
        this.onEnd = onEnd;
        this.followYaw = options.followYaw() != null ? options.followYaw() : playback.followYaw();
        this.timeout = options.timeoutTicks() != null ? options.timeoutTicks() : playback.timeoutTicks();
        this.lastPose = initial;
        this.world = initial.world();
    }

    public UUID id() { return id; }
    public Playback playback() { return playback; }
    public PlayOptions options() { return options; }
    public Anchor anchor() { return anchor; }
    public Phase phase() { return phase; }
    public boolean running() { return phase != Phase.ENDED; }
    public EndReason endReason() { return endReason; }
    public String endDetail() { return endDetail; }
    /** 下一次 {@link #tick()} 将执行的播放 tick。 */
    public int playbackTick() { return tick; }
    public int age() { return age; }
    public int liveEntityCount() { return live.size(); }

    /** 推进一个服务器 tick。已结束的实例调用无副作用。 */
    public void tick() {
        if (phase == Phase.ENDED) {
            return;
        }
        try {
            if (age > timeout) {
                end(EndReason.TIMEOUT, "超过 " + timeout + " tick");
                return;
            }
            AnchorPose pose = anchor.pose();
            if (pose == null) {
                end(anchor.goneReason(), "锚点失效");
                return;
            }
            if (!pose.world().equals(world)) {
                end(EndReason.WORLD_CHANGED, world + " → " + pose.world());
                return;
            }
            for (Map.Entry<String, EntityState> e : live.entrySet()) {
                if (!backend.isAlive(e.getValue().handle)) {
                    end(EndReason.ENTITY_LOST, "实体 " + e.getKey() + " 被外部移除");
                    return;
                }
            }
            if (anchor.moves() && !pose.samePlace(lastPose, followYaw)) {
                for (EntityState s : live.values()) {
                    backend.moveTo(s.handle, pose, followYaw);
                }
            }
            lastPose = pose;
            if (phase == Phase.PLAYING) {
                List<Op> ops = playback.timeline().get(tick);
                if (ops != null) {
                    for (Op op : ops) {
                        execute(op, pose);
                    }
                }
                if (tick >= playback.durationTicks()) {
                    if (options.untilStopped()) {
                        phase = Phase.HOLDING;
                    } else {
                        age++;
                        end(EndReason.COMPLETED, null);
                        return;
                    }
                } else {
                    tick++;
                }
            }
            age++;
        } catch (RuntimeException ex) {
            log.log(Level.SEVERE, "特效 " + playback.key() + " 实例 " + id + " 在 tick " + tick + " 出错，已清理", ex);
            end(EndReason.ERROR, String.valueOf(ex));
        }
    }

    private void execute(Op op, AnchorPose pose) {
        switch (op) {
            case Op.Spawn s -> {
                Playback.EntitySpec spec = spec(s.entity());
                FxBackend.Handle h = backend.spawn(this, spec, s.model(), s.transform(), pose, followYaw);
                live.put(s.entity(), new EntityState(h, s.transform()));
            }
            case Op.Model m -> backend.setModel(state(m.entity()).handle, m.model());
            case Op.TransformTo t -> {
                EntityState st = state(t.entity());
                st.retarget(tick, t.transform(), t.duration());
                backend.setTransform(st.handle, t.transform(), t.duration());
            }
            case Op.Particle p -> backend.particle(pose, p, world(pose, p.entity(), p.offset()));
            case Op.Sound s -> backend.sound(pose, s, world(pose, s.entity(), s.offset()));
            case Op.Despawn d -> {
                EntityState st = live.remove(d.entity());
                if (st != null) {
                    backend.remove(st.handle);
                }
            }
        }
    }

    private double[] world(AnchorPose pose, String entity, double[] offset) {
        double lx = offset[0], ly = offset[1], lz = offset[2];
        if (entity != null) {
            double[] t = state(entity).translationAt(tick);
            lx += t[0];
            ly += t[1];
            lz += t[2];
        }
        return pose.toWorld(lx, ly, lz, followYaw);
    }

    private EntityState state(String entity) {
        EntityState s = live.get(entity);
        if (s == null) {
            // 播放文件已校验生命周期，这里出现说明实体在本实例外被替换/移除
            throw new IllegalStateException("实体 " + entity + " 不存在于实例 " + id);
        }
        return s;
    }

    private Playback.EntitySpec spec(String entity) {
        for (Playback.EntitySpec e : playback.entities()) {
            if (e.id().equals(entity)) {
                return e;
            }
        }
        throw new IllegalStateException("未声明的实体 " + entity);
    }

    /** 结束并清理。幂等：重复调用只有第一次生效。 */
    public boolean end(EndReason reason, String detail) {
        if (phase == Phase.ENDED) {
            return false;
        }
        phase = Phase.ENDED;
        endReason = reason;
        endDetail = detail;
        List<EntityState> toRemove = new ArrayList<>(live.values());
        live.clear();
        for (EntityState s : toRemove) {
            try {
                backend.remove(s.handle);
            } catch (RuntimeException ex) {
                log.log(Level.WARNING, "移除实体失败（继续清理其余实体）", ex);
            }
        }
        try {
            onEnd.accept(this);
        } catch (RuntimeException ex) {
            log.log(Level.WARNING, "结束回调出错", ex);
        }
        return true;
    }
}
