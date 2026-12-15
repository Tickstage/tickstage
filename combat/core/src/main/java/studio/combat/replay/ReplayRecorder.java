package studio.combat.replay;

import studio.combat.model.Encounter;
import studio.combat.model.Vec3;
import studio.combat.sim.ActorView;
import studio.combat.sim.CloseReport;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.Outcome;
import studio.combat.sim.Simulation;
import studio.combat.sim.WorldView;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Builds a {@code studio.replay} v1 document from a running {@link Simulation}. */
public final class ReplayRecorder implements CombatListener {
    private final Simulation sim;
    private final int checkpointEvery;
    private final List<Object> frames = new ArrayList<>();
    private final List<Object> events = new ArrayList<>();
    private final List<Object> checkpoints = new ArrayList<>();

    public ReplayRecorder(Simulation sim, int checkpointEvery) {
        this.sim = sim;
        this.checkpointEvery = checkpointEvery;
        sim.addListener(this);
    }

    public static double r4(double v) { return Math.round(v * 10000) / 10000.0; }
    public static double r2(double v) { return Math.round(v * 100) / 100.0; }
    private static List<Double> vec(Vec3 p) { return List.of(r4(p.x()), r4(p.y()), r4(p.z())); }

    @Override
    public void onEvent(CombatEvent e) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("tick", e.tick());
        m.put("type", e.type());
        if (e.actor() != null) m.put("actor", e.actor());
        if (e.target() != null) m.put("target", e.target());
        if (e.ability() != null) m.put("ability", e.ability());
        if (e.pos() != null) m.put("pos", vec(e.pos()));
        for (Map.Entry<String, Object> d : e.data().entrySet()) {
            Object v = d.getValue();
            if (v instanceof double[] arr) v = List.of(r4(arr[0]), r4(arr[1]), r4(arr[2]));
            m.put(d.getKey(), v);
        }
        events.add(m);
    }

    @Override
    public void onTickEnd(int tick, WorldView w) {
        List<Object> as = new ArrayList<>();
        for (ActorView a : w.actors()) {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("id", a.id());
            m.put("pos", vec(a.pos()));
            m.put("yaw", r2(a.yaw()));
            m.put("hp", r2(a.hp()));
            m.put("maxHp", r2(a.maxHp()));
            m.put("action", a.action());
            m.put("actionTick", sim.actionTick(a));
            String anim = sim.actionAnim(a), ab = sim.actionAbility(a);
            if (anim != null) m.put("anim", anim);
            if (ab != null) m.put("ability", ab);
            Double pr = sim.actionProgress(a);
            if (pr != null && a.alive()) m.put("progress", r2(pr));
            m.put("alive", a.alive());
            if (a.shield() > 0) m.put("shield", r2(a.shield()));
            if (a.phase() != null) m.put("phase", a.phase());
            String f = sim.focusOf(a);
            if (f != null && a.alive()) m.put("target", f);
            if (!a.resources().isEmpty()) {
                Map<String, Object> r = new LinkedHashMap<>();
                for (Map.Entry<String, Double> e : a.resources().entrySet()) r.put(e.getKey(), r2(e.getValue()));
                m.put("res", r);
            }
            if (!a.statuses().isEmpty()) m.put("statuses", a.statuses());
            as.add(m);
        }
        Map<String, Object> fr = new LinkedHashMap<>();
        fr.put("tick", tick);
        fr.put("actors", as);
        frames.add(fr);
        if (checkpointEvery > 0 && (tick % checkpointEvery == 0 || sim.finished())) {
            Map<String, Object> c = new LinkedHashMap<>();
            c.put("tick", tick);
            c.put("digest", sim.digest());
            checkpoints.add(c);
        }
    }

    /** A close inside a step discards that uncommitted tick; drop the events it already delivered so frames and events agree. */
    @Override
    public void onClose(CloseReport r) {
        if (!r.midTick()) return;
        events.removeIf(o -> ((Number) ((Map<?, ?>) o).get("tick")).intValue() >= r.tick());
    }

    /**
     * Equivalent terrain description: every declared obstacle (also those off the layer, flagged {@code active:false}) so a
     * renderer or host can rebuild the same walls; collision and sight only ever use the active ones.
     */
    private static Map<String, Object> terrain(Encounter enc) {
        double floor = enc.arena().center().y();
        Map<String, Object> t = new LinkedHashMap<>();
        t.put("model", "xz-boxes");
        t.put("floor", floor);
        t.put("layerHeight", Encounter.Terrain.LAYER_HEIGHT);
        t.put("pathBudget", enc.terrain().pathBudget());
        List<Object> obs = new ArrayList<>();
        for (Encounter.Obstacle o : enc.terrain().obstacles()) {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("id", o.id());
            if (!o.name().equals(o.id())) m.put("name", o.name());
            m.put("min", vec(o.min()));
            m.put("max", vec(o.max()));
            List<String> blocks = new ArrayList<>();
            if (o.blocksMove()) blocks.add("move");
            if (o.blocksSight()) blocks.add("sight");
            m.put("blocks", blocks);
            m.put("active", o.onLayer(floor));
            if (o.material() != null) m.put("material", o.material());
            obs.add(m);
        }
        t.put("obstacles", obs);
        return t;
    }

    /** Assemble the document; call after the run finished (or was closed). */
    public Map<String, Object> toJson() {
        Encounter enc = sim.encounter();
        Outcome o = sim.outcome();
        Map<String, Object> r = new LinkedHashMap<>();
        r.put("format", ReplaySchema.FORMAT);
        r.put("version", ReplaySchema.VERSION);
        r.put("id", enc.id());
        r.put("name", enc.name());
        r.put("seed", sim.seed());
        r.put("tickRate", 20);
        r.put("durationTicks", frames.size());
        Map<String, Object> conv = new LinkedHashMap<>();
        conv.put("units", "blocks; Y up; positions are feet (ground contact) points");
        conv.put("yaw", "Minecraft yaw in degrees, range (-180,180]: 0 faces +Z, 90 faces -X, -90 faces +X; forward = (-sin(yaw), 0, cos(yaw))");
        conv.put("frames", "frames[i] is the state after tick i was processed; every event with tick t is already applied in frame t");
        Map<String, Object> prec = new LinkedHashMap<>();
        prec.put("pos", 0.0001);
        prec.put("yaw", 0.01);
        prec.put("hp", 0.01);
        conv.put("precision", prec);
        r.put("conventions", conv);
        Map<String, Object> ar = new LinkedHashMap<>();
        ar.put("shape", enc.arena().shape());
        ar.put("center", vec(enc.arena().center()));
        if (enc.arena().circle()) ar.put("radius", enc.arena().radius());
        else { ar.put("width", enc.arena().width()); ar.put("depth", enc.arena().depth()); }
        r.put("arena", ar);
        if (enc.terrain() != null) r.put("terrain", terrain(enc));
        List<Object> actors = new ArrayList<>();
        for (ActorView a : sim.allActors()) {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("id", a.id());
            m.put("team", a.team());
            m.put("role", a.role());
            m.put("name", a.name());
            if (a.def().model() != null) m.put("model", a.def().model());
            m.put("radius", a.radius());
            m.put("maxHp", a.maxHp());
            m.put("spawnTick", a.spawnTick());
            if (a.removedTick() >= 0) m.put("removedTick", a.removedTick());
            if (a.owner() != null) m.put("owner", a.owner());
            if (a.template() != null) m.put("template", a.template());
            actors.add(m);
        }
        r.put("actors", actors);
        r.put("frames", frames);
        r.put("events", events);
        r.put("checkpoints", checkpoints);
        if (o != null) r.put("summary", Reports.outcome(o));
        return r;
    }
}
