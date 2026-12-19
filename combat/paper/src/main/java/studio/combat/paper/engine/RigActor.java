package studio.combat.paper.engine;

import java.util.Arrays;

public final class RigActor {

    public interface Parts {
        void transform(int part, float[] m12, int interpTicks);

        void hidden(boolean hidden);

        void glow(int rgb);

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
    public long movesSkipped() { return movesSkipped; }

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

    public void invalidate() {
        primed = false;
        force = true;
        glow = Integer.MIN_VALUE;
        mx = Double.NaN;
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
