package studio.combat.paper.engine;

import java.util.Arrays;

/**
 * 一个使用角色包骨架的角色：把 {@link ActorFrame} 的动作映射成片段、按动作开始的 tick 计本地时间，
 * 只把发生变化的部件矩阵交给 {@link Parts}。实体的创建、补建与回收由 Stage 负责，本类不接触 Bukkit。
 *
 * <p>帧选取：loop 取模；hold 停在末帧；once 播完回静止姿态；progress 按施法进度（没有进度时按 hold）。
 * 同一动作持续时片段不重启；动作变化（含死亡）时从 0 开始。矩阵每 {@code step} tick 至多发送一次，
 * 插值时长等于 {@code step}，动作切换时立即发送，由客户端插值完成过渡。
 */
public final class RigActor {

    /** 一组部件实体的输出端（Bukkit 层用 ItemDisplay 实现，测试用记录替身）。 */
    public interface Parts {
        /** 部件矩阵（3×4 行主序）；{@code interpTicks} 为客户端插值时长。 */
        void transform(int part, float[] m12, int interpTicks);

        /** 接管时隐藏全部部件（名牌不归这里管）。 */
        void hidden(boolean hidden);

        /** 发光描边颜色，-1 为关闭。 */
        void glow(int rgb);

        /** 移动到角色脚底、转向 yaw。与上一次（或生成时）完全相同的位置不会再调用；实现自行跳过容差内的变化。 */
        void move(double x, double y, double z, float yaw);
    }

    private final ActorRig rig;
    private final int step;
    private final float[][] want, sent;
    private String action;
    private int actionStart, lastSend = Integer.MIN_VALUE / 2;
    private boolean hidden, force = true, primed;
    private int glow = Integer.MIN_VALUE;
    private long transformsSent, movesSkipped;
    /** 上一次交给 {@link Parts#move} 的位置（生成时即实体所在位置）；完全相同则不再下发。 */
    private double mx = Double.NaN, my, mz;
    private float myaw;

    public RigActor(ActorRig rig, int step) {
        this.rig = rig;
        this.step = Math.max(1, step);
        int n = rig.parts().size();
        want = new float[n][12];
        sent = new float[n][12];
    }

    public ActorRig rig() { return rig; }
    public String action() { return action; }
    public long transformsSent() { return transformsSent; }
    /** 因位置与上次完全相同而省掉的 {@link Parts#move} 次数。 */
    public long movesSkipped() { return movesSkipped; }

    /** 生成实体时的初始矩阵（不插值）。 */
    public float[][] initial(ActorFrame f) {
        select(f);
        compute(f);
        for (int p = 0; p < want.length; p++) System.arraycopy(want[p], 0, sent[p], 0, 12);
        primed = true;
        force = false;
        lastSend = f.tick();
        moved(f);
        return want;
    }

    /** 与显示实体使用同一帧。烘焙矩阵含 ItemDisplay 的 180° 补偿，骨骼朝向要去掉它。 */
    public FxSink.Pose bone(String name) {
        int part = rig.partIndex(name);
        if (!primed || part < 0) return null;
        float[] m = sent[part];
        double yaw = Math.toRadians(myaw), c = Math.cos(yaw), s = Math.sin(yaw);
        double local = Math.hypot(m[2], m[10]) < 1e-8 ? 0 : Math.atan2(m[2], -m[10]);
        return new FxSink.Pose(mx + c * m[3] - s * m[11], my + m[7], mz + s * m[3] + c * m[11],
                (float) (myaw + Math.toDegrees(local)));
    }

    private void moved(ActorFrame f) {
        mx = f.x();
        my = f.y();
        mz = f.z();
        myaw = f.yaw();
    }

    /** 部件实体重建后调用：下一次 {@link #update} 全量重发。 */
    public void invalidate() {
        primed = false;
        force = true;
        glow = Integer.MIN_VALUE;
        mx = Double.NaN;
        // 新实体默认可见：若仍处于接管隐藏，下一次 update 会重新隐藏。
        hidden = false;
    }

    public void update(ActorFrame f, Parts out) {
        if (f.x() == mx && f.y() == my && f.z() == mz && f.yaw() == myaw) movesSkipped++;
        else {
            out.move(f.x(), f.y(), f.z(), f.yaw());
            moved(f);
        }
        boolean changed = select(f);
        boolean hide = f.bodyHidden();
        if (hide != hidden) {
            hidden = hide;
            out.hidden(hide);
            if (!hide) force = true;
        }
        int g = f.alive() ? f.glowRgb() : -1;
        if (g != glow) {
            glow = g;
            out.glow(g);
        }
        if (hidden) return;
        if (!changed && !force && f.tick() - lastSend < step) return;
        compute(f);
        boolean all = force || !primed;
        for (int p = 0; p < want.length; p++) {
            if (!all && Arrays.equals(want[p], sent[p])) continue;
            System.arraycopy(want[p], 0, sent[p], 0, 12);
            out.transform(p, sent[p], primed ? step : 0);
            transformsSent++;
        }
        primed = true;
        force = false;
        lastSend = f.tick();
    }

    /** 当前帧所有部件的目标矩阵（测试与参考对照用）。 */
    public float[][] pose(ActorFrame f) {
        select(f);
        compute(f);
        return want;
    }

    private boolean select(ActorFrame f) {
        String a = f.alive() ? f.action() : "dead";
        if (a.equals(action)) return false;
        action = a;
        actionStart = f.tick();
        return true;
    }

    private void compute(ActorFrame f) {
        ActorRig.Clip c = rig.clipFor(action);
        int frame = c == null ? -1 : c.frameAt(f.tick() - actionStart, f.progress());
        rig.sample(c, frame, want);
    }
}
