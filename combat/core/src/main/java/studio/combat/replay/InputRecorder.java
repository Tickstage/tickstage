package studio.combat.replay;

import studio.combat.model.Vec3;
import studio.combat.sim.CombatListener;
import studio.combat.sim.Decision;
import studio.combat.sim.Input;
import studio.combat.sim.Pose;
import studio.combat.sim.Simulation;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Records the inputs and poses a host fed into a live {@link Simulation}, in processing order and at full double
 * precision, as a {@code studio.encounter} {@code inputs} array. Appending it to the same encounter (CLI {@code --inputs},
 * or {@code EncounterLoader.check(json, sets, inputsJson)}) with the same seed and built-in policies replays the session
 * with the same digest. Inputs that already came from the encounter are skipped; late inputs never applied and are not recorded.
 * Actor inputs and poses that the encounter format cannot express (unknown actor or ability, missing or non-finite numbers)
 * are left out and counted in {@link #skipped()}: the simulation refuses them without any state change, so the digest is unaffected.
 */
public final class InputRecorder implements CombatListener {
    private final Simulation sim;
    private final List<Object> entries = new ArrayList<>();
    private int skipped;

    public InputRecorder(Simulation sim) {
        this.sim = sim;
        sim.addListener(this);
    }

    @Override
    public void onInput(Input in, boolean fromEncounter) {
        if (fromEncounter) return;
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("tick", in.tick());
        if (in.damage() != null) {
            if (!known(in.actor()) || !known(in.damage().target()) || !Double.isFinite(in.damage().amount())) { skipped++; return; }
            m.put("kind", "external_damage");
            m.put("actor", in.actor());
            m.put("target", in.damage().target());
            m.put("amount", in.damage().amount());
            put(m, "note", in.note());
        } else if (in.director() != null) {
            Input.Director d = in.director();
            m.put("kind", "director");
            m.put("op", d.op());
            put(m, "actor", d.actor());
            put(m, "phase", d.phase());
            put(m, "template", d.template());
            put(m, "pos", vec(d.pos()));
            put(m, "team", d.team());
            put(m, "control", d.control());
            put(m, "fx", d.fx());
            put(m, "note", in.note());
        } else {
            Decision dec = in.decision();
            if (!expressible(in.actor(), dec)) { skipped++; return; }
            m.put("kind", dec.kind());
            put(m, "actor", in.actor());
            switch (dec) {
                case Decision.Cast c -> { put(m, "ability", c.ability()); put(m, "target", c.target()); put(m, "point", vec(c.point())); }
                case Decision.Move mv -> { put(m, "point", vec(mv.point())); put(m, "face", mv.face()); }
                case Decision.Hold h -> put(m, "face", h.face());
                default -> {}
            }
            put(m, "note", dec.reason());
        }
        entries.add(m);
    }

    @Override
    public void onPose(Pose p, boolean fromEncounter) {
        if (fromEncounter) return;
        if (!known(p.actor()) || !finite(p.pos()) || !Double.isFinite(p.yaw())) { skipped++; return; }
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("tick", p.tick());
        m.put("kind", "pose");
        m.put("actor", p.actor());
        m.put("point", vec(p.pos()));
        m.put("yaw", p.yaw());
        entries.add(m);
    }

    /** The recorded inputs so far (a copy), ready for {@code JsonWriter}. */
    public List<Object> toJson() { return new ArrayList<>(entries); }

    public int size() { return entries.size(); }

    /** Inputs and poses left out because the encounter format cannot express them (all were refused at runtime). */
    public int skipped() { return skipped; }

    private boolean known(String actor) { return actor != null && sim.actor(actor) != null; }

    private static boolean finite(Vec3 p) {
        return p != null && Double.isFinite(p.x()) && Double.isFinite(p.y()) && Double.isFinite(p.z());
    }

    private boolean expressible(String actor, Decision d) {
        if (!known(actor) || d == null) return false;
        return switch (d) {
            case Decision.Cast c -> {
                var ab = c.ability() == null ? null : sim.encounter().abilities().get(c.ability());
                yield ab != null && (c.point() == null || finite(c.point())) && (c.target() == null || known(c.target()))
                        && (!ab.target().equals("point") || c.point() != null)
                        && (!(ab.target().equals("enemy") || ab.target().equals("ally")) || c.target() != null);
            }
            case Decision.Move mv -> finite(mv.point());
            default -> true;
        };
    }

    private static void put(Map<String, Object> m, String k, Object v) { if (v != null) m.put(k, v); }

    private static List<Double> vec(Vec3 p) { return p == null ? null : List.of(p.x(), p.y(), p.z()); }
}
