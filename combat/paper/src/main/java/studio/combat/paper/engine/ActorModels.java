package studio.combat.paper.engine;

import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.function.Consumer;

public final class ActorModels {

    public interface Spawned extends RigActor.Parts {
        boolean valid();

        void remove();

        int live();

        void plate(double x, double y, double z, float yaw, String label);
    }

    public interface Factory {
        Spawned spawn(ActorRig rig, float[][] initial, ActorFrame f, int interpTicks);
    }

    private static final class Model {
        RigActor actor;
        Spawned out;
        int respawns;
        boolean gone;
        double px = Double.NaN, py, pz;
        float pyaw;
        String plabel;

        int size() { return actor.rig().parts().size() + 1; }
    }

    private final ActorPack pack;
    private final Factory factory;
    private final Consumer<String> warn;
    private final String sessionId;
    private final ActorPerf perf;
    private final Map<String, Model> models = new LinkedHashMap<>();
    private final Set<String> noted = new HashSet<>();
    private int budgetUsed, createdThisTick, lost;
    private long created, platesSkipped, retiredMovesSkipped, retiredTransforms;
    private boolean disposed;

    public ActorModels(ActorPack pack, Factory factory, Consumer<String> warn, String sessionId) {
        this(pack, factory, warn, sessionId, null);
    }

    public ActorModels(ActorPack pack, Factory factory, Consumer<String> warn, String sessionId, ActorPerf perf) {
        this.pack = pack;
        this.factory = factory;
        this.warn = warn;
        this.sessionId = sessionId;
        this.perf = perf;
    }

    private long now() { return perf == null ? 0 : System.nanoTime(); }

    private long mark(ActorPerf.Phase p, long start) { return perf == null ? 0 : perf.add(p, start); }

    public void beginTick() { createdThisTick = 0; }

    public FxSink.Pose bone(String id, String bone) {
        Model m = models.get(id);
        return m == null || m.gone ? null : m.actor.bone(bone);
    }

    public boolean has(String id) { return models.containsKey(id); }

    public boolean spawn(String id, ActorLook look, ActorFrame f) {
        if (disposed) return false;
        long t0 = now();
        ActorPack.Entry e = pack.resolve(look.model(), look.role());
        if (e == null) {
            mark(ActorPerf.Phase.BIND, t0);
            if (noted.add("unmapped:" + look.model() + "|" + look.role()))
                warn.accept("[" + sessionId + "] [actor-pack] 角色 " + id + "（model " + look.model() + ", role " + look.role() + "）没有映射，使用方块外观");
            return false;
        }
        int need = e.rig().parts().size() + 1;
        if (budgetUsed + need > pack.maxEntitiesPerSession()) {
            mark(ActorPerf.Phase.BIND, t0);
            if (noted.add("budget:" + id))
                warn.accept("[" + sessionId + "] [actor-pack] 角色 " + id + " 需要 " + need + " 个实体，超过本局预算 " + pack.maxEntitiesPerSession()
                        + "（已用 " + budgetUsed + "），使用方块外观");
            return false;
        }
        Model m = new Model();
        m.actor = new RigActor(e.rig(), pack.updateEveryTicks());
        long t1 = mark(ActorPerf.Phase.BIND, t0);
        build(m, f, true);
        budgetUsed += need;
        models.put(id, m);
        long t2 = now();
        apply(m, f);
        long t3 = mark(ActorPerf.Phase.FIRST_APPLY, t2);
        if (perf != null) perf.spawned(id, t3 - t0, m.size(), true);
        return true;
    }

    private void build(Model m, ActorFrame f, boolean timed) {
        long t0 = timed ? now() : 0;
        float[][] init = m.actor.initial(f);
        long t1 = timed ? mark(ActorPerf.Phase.DECIDE, t0) : 0;
        m.out = factory.spawn(m.actor.rig(), init, f, pack.updateEveryTicks());
        if (timed) mark(ActorPerf.Phase.ENTITY_INIT, t1);
        m.px = Double.NaN;
        m.plabel = null;
        created += m.size();
        createdThisTick += m.size();
    }

    private void apply(Model m, ActorFrame f) {
        m.actor.update(f, m.out);
        double h = m.actor.rig().restHeight();
        double x = f.x(), y = f.y() + h + 0.4 - (f.alive() ? 0 : h * 0.6), z = f.z();
        float yaw = f.yaw();
        String label = f.label();
        if (x == m.px && y == m.py && z == m.pz && yaw == m.pyaw && label.equals(m.plabel)) {
            platesSkipped++;
            return;
        }
        m.out.plate(x, y, z, yaw, label);
        m.px = x;
        m.py = y;
        m.pz = z;
        m.pyaw = yaw;
        m.plabel = label;
    }

    public boolean update(String id, ActorFrame f) {
        Model m = models.get(id);
        if (m == null) return false;
        if (disposed || m.gone) return true;
        if (!m.out.valid()) {
            long t0 = now();
            m.out.remove();
            if (m.respawns++ >= 1) {
                m.gone = true;
                lost++;
                warn.accept("[" + sessionId + "] 角色 " + id + " 的骨架实体再次失效，停止补建（status 中计入 lostVisuals）");
                return true;
            }
            build(m, f, false);
            m.actor.invalidate();
            mark(ActorPerf.Phase.RESPAWN, t0);
        }
        long t1 = now();
        apply(m, f);
        mark(ActorPerf.Phase.APPLY, t1);
        return true;
    }

    public boolean remove(String id) {
        Model m = models.remove(id);
        if (m == null) return false;
        m.out.remove();
        retire(m);
        budgetUsed -= m.size();
        return true;
    }

    public void dispose() {
        if (disposed) return;
        disposed = true;
        for (Model m : models.values()) {
            m.out.remove();
            retire(m);
        }
        models.clear();
        budgetUsed = 0;
    }

    public int live() {
        int n = 0;
        for (Model m : models.values()) if (!m.gone) n += m.out.live();
        return n;
    }

    public int actors() { return models.size(); }
    public int budgetUsed() { return budgetUsed; }
    public long created() { return created; }
    public int createdThisTick() { return createdThisTick; }
    public int lost() { return lost; }

    public String action(String id) {
        Model m = models.get(id);
        return m == null ? null : m.actor.action();
    }

    private void retire(Model m) {
        retiredMovesSkipped += m.actor.movesSkipped();
        retiredTransforms += m.actor.transformsSent();
    }

    public long transformsSent() {
        long n = retiredTransforms;
        for (Model m : models.values()) n += m.actor.transformsSent();
        return n;
    }

    public long movesSkipped() {
        long n = retiredMovesSkipped;
        for (Model m : models.values()) n += m.actor.movesSkipped();
        return n;
    }

    public long platesSkipped() { return platesSkipped; }
}
