package studio.combat.model;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Compact, AI-readable overview of a compiled encounter: who, what each ability does, phases, and unused content. */
public final class Describe {
    private Describe() {}

    public static Map<String, Object> of(Encounter e) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("id", e.id());
        m.put("name", e.name());
        m.put("seed", e.seed());
        m.put("maxTicks", e.maxTicks());
        m.put("maxSeconds", e.maxTicks() / 20.0);
        m.put("decisionIntervalTicks", e.decisionIntervalTicks());
        Encounter.Arena ar = e.arena();
        m.put("arena", ar.circle() ? "circle r=" + n(ar.radius()) + " at " + v(ar.center()) : "rect " + n(ar.width()) + "x" + n(ar.depth()) + " at " + v(ar.center()));
        Map<String, List<String>> teams = new LinkedHashMap<>();
        for (Encounter.ActorDef a : e.actors()) teams.computeIfAbsent(a.team(), k -> new ArrayList<>()).add(a.id());
        if (e.terrain() != null) {
            List<String> obs = new ArrayList<>();
            for (Encounter.Obstacle o : e.terrain().obstacles())
                obs.add(o.id() + " box x " + n(o.min().x()) + ".." + n(o.max().x()) + " z " + n(o.min().z()) + ".." + n(o.max().z())
                        + " h " + n(o.top(ar.center().y())) + " blocks " + (o.blocksMove() ? o.blocksSight() ? "move+sight" : "move" : "sight")
                        + (o.onLayer(ar.center().y()) ? "" : " (off layer, ignored)"));
            m.put("terrain", obs);
        }
        m.put("teams", teams);
        Set<String> usedAb = new LinkedHashSet<>(), usedSt = new LinkedHashSet<>(), usedTp = new LinkedHashSet<>();
        List<Object> actors = new ArrayList<>();
        List<Encounter.ActorDef> all = new ArrayList<>(e.actors());
        all.addAll(e.templates().values());
        for (Encounter.ActorDef a : all) {
            Map<String, Object> x = new LinkedHashMap<>();
            x.put("id", a.id());
            if (a.template()) x.put("template", true);
            x.put("team", a.team());
            x.put("role", a.role());
            x.put("hp", a.hp());
            if (!a.resources().isEmpty()) {
                Map<String, Object> r = new LinkedHashMap<>();
                a.resources().forEach((k, rd) -> r.put(k, n(rd.start()) + "/" + n(rd.max()) + " +" + n(rd.regenPerSecond()) + "/s"));
                x.put("resources", r);
            }
            x.put("moveSpeed", a.moveSpeed());
            x.put("control", a.control());
            x.put("abilities", a.abilities());
            usedAb.addAll(a.abilities());
            if (!a.phases().isEmpty()) {
                List<Object> ph = new ArrayList<>();
                for (Encounter.PhaseDef p : a.phases()) {
                    String s = p.id() + (p.hpBelow() != null ? " when hp<" + n(p.hpBelow() * 100) + "%" : " (start)")
                            + (p.transitionTicks() > 0 ? ", transition " + p.transitionTicks() + "t" : "")
                            + (p.abilities() != null ? ", abilities " + p.abilities() : "")
                            + (p.onEnter().isEmpty() ? "" : ", onEnter " + effects(p.onEnter(), usedSt, usedTp));
                    if (p.abilities() != null) usedAb.addAll(p.abilities());
                    ph.add(s);
                }
                x.put("phases", ph);
            }
            Encounter.BrainDef b = a.brain();
            List<Object> rules = new ArrayList<>();
            for (Encounter.RuleDef r : b.rules()) rules.add(r.ability() + " -> " + r.target() + cond(r.when()) + (r.note() != null ? "  # " + r.note() : ""));
            Map<String, Object> br = new LinkedHashMap<>();
            br.put("policy", b.policy());
            br.put("focus", b.focus());
            br.put("band", n(b.rangeMin()) + ".." + n(b.rangeMax()));
            br.put("dodge", b.dodge() ? "react " + b.reactionTicks() + "+0.." + b.reactionJitterTicks() + "t" : "off");
            br.put("rules", rules);
            x.put("brain", br);
            actors.add(x);
        }
        m.put("actors", actors);
        Map<String, Object> abil = new LinkedHashMap<>();
        for (Encounter.AbilityDef a : e.abilities().values()) {
            StringBuilder s = new StringBuilder();
            s.append(a.target());
            if (a.range() > 0) s.append(" r=").append(n(a.range()));
            if (a.windupTicks() > 0) s.append(", windup ").append(a.windupTicks()).append("t").append(a.interruptible() ? "" : " (uninterruptible)");
            if (a.charge() != null) s.append(", charge ").append(a.charge().minTicks()).append("..").append(a.charge().maxTicks()).append("t x").append(n(a.charge().maxScale()));
            if (a.recoveryTicks() > 0) s.append(", recovery ").append(a.recoveryTicks()).append("t");
            if (a.cooldownTicks() > 0) s.append(", cd ").append(a.cooldownTicks()).append("t");
            if (!a.cost().isEmpty()) s.append(", cost ").append(a.cost());
            if (a.requiresSight()) s.append(", needs sight");
            s.append(" => ").append(effects(a.effects(), usedSt, usedTp));
            abil.put(a.id(), s.toString());
        }
        m.put("abilities", abil);
        Map<String, Object> st = new LinkedHashMap<>();
        for (Encounter.StatusDef s : e.statuses().values()) {
            String d = s.durationTicks() + "t" + (s.maxStacks() > 1 ? " x" + s.maxStacks() : "") + (s.flags().isEmpty() ? "" : " " + s.flags())
                    + (s.modifiers().equals(Encounter.Modifiers.NONE) ? "" : " " + s.modifiers())
                    + (s.onTick().isEmpty() ? "" : " every " + s.tickEveryTicks() + "t: " + effects(s.onTick(), usedSt, usedTp));
            st.put(s.id(), d);
        }
        m.put("statuses", st);
        Map<String, Integer> inputs = new LinkedHashMap<>();
        for (Encounter.InputDef i : e.inputs()) inputs.merge(i.kind().equals("director") ? "director:" + i.op() : i.kind(), 1, Integer::sum);
        m.put("inputs", inputs);
        for (Encounter.InputDef i : e.inputs()) { if (i.ability() != null) usedAb.add(i.ability()); if (i.template() != null) usedTp.add(i.template()); }
        List<String> unused = new ArrayList<>();
        for (String a : e.abilities().keySet()) if (!usedAb.contains(a)) unused.add("ability " + a);
        for (String s : e.statuses().keySet()) if (!usedSt.contains(s)) unused.add("status " + s);
        for (String t : e.templates().keySet()) if (!usedTp.contains(t)) unused.add("template " + t);
        m.put("unused", unused);
        return m;
    }

    private static String cond(Encounter.Condition c) {
        if (c == null || c == Encounter.Condition.ALWAYS) return "";
        List<String> l = new ArrayList<>();
        if (c.selfHpBelow() != null) l.add("selfHp<" + n(c.selfHpBelow()));
        if (c.selfHpAbove() != null) l.add("selfHp>" + n(c.selfHpAbove()));
        if (c.targetHpBelow() != null) l.add("targetHp<" + n(c.targetHpBelow()));
        if (c.targetHpAbove() != null) l.add("targetHp>" + n(c.targetHpAbove()));
        if (c.targetCasting() != null) l.add("targetCasting=" + c.targetCasting());
        if (c.targetLacksStatus() != null) l.add("target!" + c.targetLacksStatus());
        if (c.selfLacksStatus() != null) l.add("self!" + c.selfLacksStatus());
        if (c.selfHasStatus() != null) l.add("self+" + c.selfHasStatus());
        if (c.alliesBelow() != null) l.add(n(c.alliesBelow()[1]) + " allies<" + n(c.alliesBelow()[0]));
        if (c.enemiesNear() != null) l.add(n(c.enemiesNear()[1]) + " enemies within " + n(c.enemiesNear()[0]));
        if (c.phase() != null) l.add("phase=" + c.phase());
        if (c.summonsBelow() != null) l.add("summons<" + c.summonsBelow());
        if (c.resourceAbove() != null) l.add("res>" + c.resourceAbove());
        if (c.chance() != null) l.add("chance " + n(c.chance()));
        if (c.afterTick() != null) l.add("t>=" + c.afterTick());
        return " when " + String.join(" & ", l);
    }

    public static String effects(List<Effect> es, Set<String> st, Set<String> tp) {
        List<String> parts = new ArrayList<>();
        for (Effect e : es) parts.add(effect(e, st, tp));
        return String.join("; ", parts);
    }

    private static String on(boolean c) { return c ? " on caster" : ""; }

    private static String effect(Effect e, Set<String> st, Set<String> tp) {
        return switch (e) {
            case Effect.Damage d -> "damage " + n(d.amount()) + (d.variance() > 0 ? "±" + n(d.variance() * 100) + "%" : "") + on(d.onCaster());
            case Effect.Heal h -> "heal " + n(h.amount()) + (h.variance() > 0 ? "±" + n(h.variance() * 100) + "%" : "") + on(h.onCaster());
            case Effect.Shield s -> "shield " + n(s.amount()) + " for " + s.durationTicks() + "t" + on(s.onCaster());
            case Effect.ApplyStatus s -> { st.add(s.status()); yield "status " + s.status() + (s.stacks() > 1 ? " x" + s.stacks() : "") + on(s.onCaster()); }
            case Effect.Cleanse c -> { st.add(c.status()); yield "cleanse " + c.status() + on(c.onCaster()); }
            case Effect.Area a -> "area(" + a.shape() + shape(a) + " @" + a.at() + (a.warnTicks() > 0 ? " warn " + a.warnTicks() + "t" : "") + " " + a.affects()
                    + (a.maxTargets() != null ? " max " + a.maxTargets() : "") + (a.cover() ? " cover" : "") + ") { " + effects(a.effects(), st, tp) + " }";
            case Effect.Delay d -> "after " + d.ticks() + "t { " + effects(d.effects(), st, tp) + " }";
            case Effect.Repeat r -> r.count() + "x every " + r.everyTicks() + "t { " + effects(r.effects(), st, tp) + " }";
            case Effect.Projectile p -> "projectile " + n(p.speed()) + "b/s" + (p.cover() ? " cover" : "") + " { " + effects(p.effects(), st, tp) + " }";
            case Effect.Spawn s -> { tp.add(s.template()); yield "spawn " + s.count() + "x " + s.template() + " @" + s.at(); }
            case Effect.Move mv -> (mv.caster() ? "caster" : "target") + " " + (mv.toward() ? "dash toward" : "pushed away") + " " + n(mv.distance()) + "b over " + mv.ticks() + "t";
            case Effect.Interrupt i -> "interrupt" + (i.lockoutTicks() > 0 ? " (lockout " + i.lockoutTicks() + "t)" : "");
            case Effect.Resource r -> "resource " + r.resource() + (r.amount() >= 0 ? " +" : " ") + n(r.amount()) + on(r.onCaster());
            case Effect.Threat t -> "threat +" + n(t.amount());
            case Effect.Cue c -> "cue " + (c.fx() != null ? c.fx() : "") + (c.anim() != null ? " anim " + c.anim() : "");
        };
    }

    private static String shape(Effect.Area a) {
        return switch (a.shape()) {
            case "circle" -> " r=" + n(a.radius());
            case "ring" -> " " + n(a.innerRadius()) + ".." + n(a.radius());
            case "sector" -> " r=" + n(a.radius()) + " " + n(a.angleDeg()) + "°";
            default -> " " + n(a.width()) + "x" + n(a.length());
        };
    }

    static String n(double d) { return d == Math.rint(d) ? Long.toString((long) d) : Double.toString(Math.round(d * 1000) / 1000.0); }
    private static String v(Vec3 p) { return "[" + n(p.x()) + "," + n(p.y()) + "," + n(p.z()) + "]"; }
}
