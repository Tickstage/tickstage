package studio.combat.ai;

import studio.combat.model.Encounter;
import studio.combat.model.Vec3;
import studio.combat.sim.ActorView;
import studio.combat.sim.Decision;
import studio.combat.sim.DecisionContext;
import studio.combat.sim.DecisionPolicy;
import studio.combat.sim.PathResult;
import studio.combat.sim.TelegraphView;
import studio.combat.sim.WorldView;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Data-driven brain: (1) leave hostile telegraphs it has noticed, (2) first legal priority rule from
 * {@code brain.rules}, approaching if that rule is only out of range, (3) hold a distance band around its focus.
 * Uses only {@link WorldView} and the context RNG, so it is an example of what an external policy can do.
 * One instance per actor (it remembers per-telegraph reaction jitter).
 */
public final class StandardPolicy implements DecisionPolicy {
    private static final double[] DODGE_DIST = {1.5, 2.5, 3.5, 5, 6.5, 8, 10, 12.5, 15};
    private final Map<Long, Integer> noticeDelay = new HashMap<>();

    @Override
    public Decision decide(DecisionContext ctx) {
        Decision d = choose(ctx);
        if (d instanceof Decision.Move m && ctx.world().check(ctx.self().id(), d) != null)
            return new Decision.Hold(m.face(), "cannot move now (" + ctx.world().check(ctx.self().id(), d).code() + "), wanted: " + m.reason());
        return d;
    }

    private Decision choose(DecisionContext ctx) {
        ActorView me = ctx.self();
        WorldView w = ctx.world();
        Encounter.BrainDef b = me.def().brain();
        TelegraphView danger = b.dodge() ? danger(ctx, me.pos()) : null;
        ActorView focus = focus(me, w);
        String faceId = focus == null ? null : focus.id();

        if (me.castAbility() != null) {
            if (danger != null && "windup".equals(me.castStage()) && me.castInterruptible()
                    && danger.resolveTick() < me.castStageEndTick())
                return new Decision.Stop("abort " + me.castAbility() + ": standing in " + danger.ability() + " telegraph #" + danger.id());
            if (danger != null && "charge".equals(me.castStage()) && w.check(me.id(), new Decision.Release("")) == null)
                return new Decision.Release("release early: " + danger.ability() + " telegraph #" + danger.id() + " incoming");
            return new Decision.Hold(faceId, "channeling " + me.castAbility());
        }

        if (danger != null) {
            Vec3 safe = safePoint(ctx, focus);
            if (safe != null)
                return new Decision.Move(safe, faceId, "dodge " + danger.ability() + " telegraph #" + danger.id() + " (resolves in "
                        + (danger.resolveTick() - ctx.tick()) + " ticks)");
        }

        List<Encounter.RuleDef> rules = b.rules();
        for (int k = 0; k < rules.size(); k++) {
            Encounter.RuleDef r = rules.get(k);
            Encounter.AbilityDef ab = w.encounter().abilities().get(r.ability());
            if (ab == null || !me.abilities().contains(ab.id())) continue;
            Target t = resolve(r.target(), me, focus, w, ctx);
            if (t == null) continue;
            if (!holds(r.when(), me, t.actor, w, ctx)) continue;
            Decision d = switch (ab.target()) {
                case "self" -> new Decision.Cast(ab.id(), me.id(), null, why(r, k, me));
                case "none" -> new Decision.Cast(ab.id(), null, null, why(r, k, null));
                case "point" -> new Decision.Cast(ab.id(), null, t.point != null ? t.point : t.actor.pos(), why(r, k, t.actor));
                default -> new Decision.Cast(ab.id(), t.actor == null ? null : t.actor.id(), null, why(r, k, t.actor));
            };
            WorldView.Rejection rej = w.check(me.id(), d);
            if (rej == null) return d;
            if (rej.code().equals("no_line_of_sight")) {
                Vec3 spot = vantage(ctx, me, t, ab);
                if (spot != null)
                    return new Decision.Move(spot, t.actor == null ? faceId : t.actor.id(),
                            "flank for sight: " + ab.id() + (r.note() != null ? " (" + r.note() + ")" : ""));
            }
            if (rej.code().equals("out_of_range")) {
                Vec3 at = t.actor != null ? t.actor.pos() : t.point;
                double want = Math.max(0.5, ab.range() - 0.6) + (t.actor != null ? t.actor.radius() : 0);
                Vec3 dest = towardWithin(me.pos(), at, want);
                if (!unsafe(ctx, dest, me))
                    return new Decision.Move(w.clampToArena(dest, me.radius()), t.actor == null ? faceId : t.actor.id(),
                            "approach for " + ab.id() + (r.note() != null ? " (" + r.note() + ")" : ""));
            }
        }
        return position(ctx, me, focus, b);
    }

    private static String why(Encounter.RuleDef r, int k, ActorView t) {
        String base = r.note() != null ? r.note() : "rule " + k;
        return base + (t != null ? " -> " + t.id() + " hp " + Math.round(t.hpFrac() * 100) + "%" : "");
    }

    private record Target(ActorView actor, Vec3 point) {}

    // ------------------------------------------------------------------ perception

    private TelegraphView danger(DecisionContext ctx, Vec3 p) {
        ActorView me = ctx.self();
        Encounter.BrainDef b = me.def().brain();
        TelegraphView worst = null;
        for (TelegraphView t : ctx.world().telegraphs()) {
            if (!t.hostileTo(me.team()) || t.caster().equals(me.id())) continue;
            int delay = noticeDelay.computeIfAbsent(t.id(), id -> b.reactionTicks() + (b.reactionJitterTicks() > 0 ? ctx.rng().nextInt(b.reactionJitterTicks() + 1) : 0));
            if (ctx.tick() - t.startTick() < delay) continue;
            if (!ctx.world().telegraphHits(t, p, me.radius() + 0.3)) continue;
            if (worst == null || t.resolveTick() < worst.resolveTick()) worst = t;
        }
        if (noticeDelay.size() > 256) noticeDelay.keySet().removeIf(id -> ctx.world().telegraphs().stream().noneMatch(t -> t.id() == id));
        return worst;
    }

    private static boolean unsafe(DecisionContext ctx, Vec3 p, ActorView me) {
        for (TelegraphView t : ctx.world().telegraphs())
            if (t.hostileTo(me.team()) && !t.caster().equals(me.id()) && ctx.world().telegraphHits(t, p, me.radius() + 0.6)) return true;
        return false;
    }

    private static Vec3 safePoint(DecisionContext ctx, ActorView focus) {
        ActorView me = ctx.self();
        Encounter.BrainDef b = me.def().brain();
        WorldView w = ctx.world();
        double ideal = (b.rangeMin() + b.rangeMax()) / 2;
        Vec3 best = null;
        double bestScore = Double.MAX_VALUE;
        for (double d : DODGE_DIST) {
            for (int k = 0; k < 16; k++) {
                Vec3 p = w.clampToArena(me.pos().add(Vec3.forward(k * 22.5).mul(d)), me.radius());
                if (unsafe(ctx, p, me)) continue;
                double score = me.pos().distXZ(p);
                if (w.hasTerrain()) {
                    double walk = walkLength(w, me, p);
                    if (walk < 0) continue;
                    score = walk;
                }
                if (focus != null) score += 0.35 * Math.abs(p.distXZ(focus.pos()) - focus.radius() - ideal);
                if (score < bestScore - 1e-9) { bestScore = score; best = p; }
            }
            if (best != null && d >= 3.5) break;
        }
        return best;
    }

    private static ActorView focus(ActorView me, WorldView w) {
        String forced = me.forcedFocus();
        if (forced != null) {
            ActorView f = w.actor(forced);
            if (f != null && f.targetable() && !f.team().equals(me.team())) return f;
        }
        List<ActorView> enemies = enemies(me, w);
        if (enemies.isEmpty()) return null;
        String mode = me.def().brain().focus();
        if (mode.equals("threat")) {
            for (Map.Entry<String, Double> e : w.threat(me.id()).entrySet()) {
                ActorView a = w.actor(e.getKey());
                if (a != null && a.targetable() && !a.team().equals(me.team()) && e.getValue() > 0) return a;
            }
            mode = "nearest";
        }
        ActorView best = null;
        for (ActorView a : enemies) {
            if (best == null) { best = a; continue; }
            double da = me.pos().distXZ(a.pos()), db = me.pos().distXZ(best.pos());
            boolean better = switch (mode) {
                case "lowestHp" -> a.hpFrac() < best.hpFrac() - 1e-9;
                case "farthest" -> da > db + 1e-9;
                default -> da < db - 1e-9;
            };
            if (better) best = a;
        }
        return best;
    }

    private static List<ActorView> enemies(ActorView me, WorldView w) {
        List<ActorView> l = new ArrayList<>();
        for (ActorView a : w.actors()) if (a.targetable() && !a.team().equals(me.team())) l.add(a);
        return l;
    }

    private static List<ActorView> allies(ActorView me, WorldView w, boolean includeSelf) {
        List<ActorView> l = new ArrayList<>();
        for (ActorView a : w.actors())
            if (a.targetable() && a.team().equals(me.team()) && (includeSelf || !a.id().equals(me.id()))) l.add(a);
        return l;
    }

    private static Target resolve(String sel, ActorView me, ActorView focus, WorldView w, DecisionContext ctx) {
        switch (sel) {
            case "self": return new Target(me, null);
            case "selfPoint": return new Target(me, me.pos());
            case "focus": return focus == null ? null : new Target(focus, null);
            case "focusPoint": return focus == null ? null : new Target(focus, focus.pos());
            case "lowestAlly":
            case "lowestOtherAlly": {
                ActorView best = null;
                for (ActorView a : allies(me, w, sel.equals("lowestAlly")))
                    if (best == null || a.hpFrac() < best.hpFrac() - 1e-9) best = a;
                return best == null ? null : new Target(best, null);
            }
            case "castingEnemy": {
                ActorView best = null;
                for (ActorView a : enemies(me, w))
                    if (a.castInterruptible() && (best == null || me.pos().distXZ(a.pos()) < me.pos().distXZ(best.pos()) - 1e-9)) best = a;
                return best == null ? null : new Target(best, null);
            }
            case "randomEnemy":
            case "randomEnemyPoint": {
                List<ActorView> es = enemies(me, w);
                if (es.isEmpty()) return null;
                ActorView a = es.get(ctx.rng().nextInt(es.size()));
                return new Target(a, sel.endsWith("Point") ? a.pos() : null);
            }
            case "nearestEnemy":
            case "farthestEnemy":
            case "lowestEnemy": {
                ActorView best = null;
                for (ActorView a : enemies(me, w)) {
                    if (best == null) { best = a; continue; }
                    double da = me.pos().distXZ(a.pos()), db = me.pos().distXZ(best.pos());
                    boolean better = sel.equals("nearestEnemy") ? da < db - 1e-9 : sel.equals("farthestEnemy") ? da > db + 1e-9 : a.hpFrac() < best.hpFrac() - 1e-9;
                    if (better) best = a;
                }
                return best == null ? null : new Target(best, null);
            }
            default:
                if (sel.startsWith("role:")) {
                    String role = sel.substring(5);
                    for (ActorView a : allies(me, w, true)) if (a.role().equals(role)) return new Target(a, null);
                }
                return null;
        }
    }

    private static boolean holds(Encounter.Condition c, ActorView me, ActorView t, WorldView w, DecisionContext ctx) {
        if (c.selfHpBelow() != null && !(me.hpFrac() < c.selfHpBelow())) return false;
        if (c.selfHpAbove() != null && !(me.hpFrac() > c.selfHpAbove())) return false;
        if (c.targetHpBelow() != null && (t == null || !(t.hpFrac() < c.targetHpBelow()))) return false;
        if (c.targetHpAbove() != null && (t == null || !(t.hpFrac() > c.targetHpAbove()))) return false;
        if (c.targetCasting() != null && (t == null || t.castInterruptible() != c.targetCasting())) return false;
        if (c.targetLacksStatus() != null && (t == null || t.hasStatus(c.targetLacksStatus()))) return false;
        if (c.selfLacksStatus() != null && me.hasStatus(c.selfLacksStatus())) return false;
        if (c.selfHasStatus() != null && !me.hasStatus(c.selfHasStatus())) return false;
        if (c.phase() != null && !c.phase().equals(me.phase())) return false;
        if (c.afterTick() != null && ctx.tick() < c.afterTick()) return false;
        if (c.alliesBelow() != null) {
            int n = 0;
            for (ActorView a : allies(me, w, true)) if (a.hpFrac() < c.alliesBelow()[0]) n++;
            if (n < (int) c.alliesBelow()[1]) return false;
        }
        if (c.enemiesNear() != null) {
            int n = 0;
            for (ActorView a : enemies(me, w)) if (me.pos().distXZ(a.pos()) - a.radius() <= c.enemiesNear()[0]) n++;
            if (n < (int) c.enemiesNear()[1]) return false;
        }
        if (c.summonsBelow() != null) {
            int n = 0;
            for (ActorView a : w.actors()) if (me.id().equals(a.owner()) && a.alive()) n++;
            if (n >= c.summonsBelow()) return false;
        }
        if (c.resourceAbove() != null)
            for (Map.Entry<String, Double> e : c.resourceAbove().entrySet()) if (!(me.resource(e.getKey()) > e.getValue())) return false;
        if (c.chance() != null && !(ctx.rng().nextDouble() < c.chance())) return false;
        return true;
    }

    // ------------------------------------------------------------------ positioning

    private static Vec3 towardWithin(Vec3 from, Vec3 to, double within) {
        double d = from.distXZ(to);
        if (d <= within) return from;
        Vec3 dir = to.sub(from).withY(0).mul(1 / d);
        return from.add(dir.mul(d - within));
    }

    // ------------------------------------------------------------------ terrain (only reached when WorldView.hasTerrain())

    /** Walking distance to p (straight when nothing is in the way, else the planned route), or -1 if p cannot be stood on or reached. */
    private static double walkLength(WorldView w, ActorView me, Vec3 p) {
        if (!w.walkable(p, me.radius())) return -1;
        if (w.sweep(me.pos(), p, me.radius()).distXZ(p) < 1e-6) return me.pos().distXZ(p);
        PathResult pr = w.path(me.pos(), p, me.radius());
        return pr.ok() ? pr.length() : -1;
    }

    private static final double[] VANTAGE_FRACTION = {1.0, 0.7, 0.45};

    /**
     * Nearest reachable, safe spot (by walking distance) from which the rule's target can be seen, sampled on circles around
     * the target no farther than the current distance (sight is checked after range, so range already holds), starting on
     * the caster's side and fanning out. Null when none.
     */
    private static Vec3 vantage(DecisionContext ctx, ActorView me, Target t, Encounter.AbilityDef ab) {
        WorldView w = ctx.world();
        Vec3 at = t.actor != null ? t.actor.pos() : t.point;
        double tr = t.actor != null ? t.actor.radius() : 0;
        double cur = me.pos().distXZ(at);
        double baseYaw = at.yawTo(me.pos());
        if (Double.isNaN(baseYaw)) baseYaw = me.yaw() + 180;
        double minRad = tr + me.radius() + 0.3;
        for (double frac : VANTAGE_FRACTION) {
            double rad = Math.max(minRad, Math.min(cur, ab.range() + tr) * frac);
            Vec3 best = null;
            double bestLen = Double.MAX_VALUE;
            for (int k = 0; k < 16; k++) {
                double off = ((k + 1) / 2) * 22.5 * (k % 2 == 1 ? 1 : -1);
                Vec3 p = w.clampToArena(at.add(Vec3.forward(baseYaw + off).mul(rad)), me.radius());
                if (!(t.actor != null ? w.visibleFrom(p, at, tr) : w.lineOfSight(p, at))) continue;
                if (unsafe(ctx, p, me)) continue;
                double len = walkLength(w, me, p);
                if (len < 0 || len >= bestLen - 1e-9) continue;
                bestLen = len;
                best = p;
            }
            if (best != null) return best;
        }
        return null;
    }

    private static Decision position(DecisionContext ctx, ActorView me, ActorView focus, Encounter.BrainDef b) {
        WorldView w = ctx.world();
        if (focus == null) return new Decision.Hold(null, "no enemies");
        double dist = me.pos().distXZ(focus.pos()) - focus.radius();
        double ideal = (b.rangeMin() + b.rangeMax()) / 2;
        boolean crowded = false;
        if (b.spread() > 0)
            for (ActorView a : allies(me, w, false)) if (a.pos().distXZ(me.pos()) < b.spread()) { crowded = true; break; }
        if (dist <= b.rangeMax() + 1e-9 && dist >= b.rangeMin() - 1e-9 && !crowded)
            return new Decision.Hold(focus.id(), "in band " + b.rangeMin() + ".." + b.rangeMax() + " of " + focus.id());
        double r = focus.radius() + ideal;
        double baseYaw = focus.pos().yawTo(me.pos());
        if (Double.isNaN(baseYaw)) baseYaw = me.yaw() + 180;
        for (int k = 0; k < 13; k++) {
            double off = (k == 0 ? 0 : ((k + 1) / 2) * 18.0 * (k % 2 == 1 ? 1 : -1));
            Vec3 p = w.clampToArena(focus.pos().add(Vec3.forward(baseYaw + off).mul(r)), me.radius());
            if (unsafe(ctx, p, me)) continue;
            if (w.hasTerrain() && walkLength(w, me, p) < 0) continue;
            if (b.spread() > 0) {
                boolean near = false;
                for (ActorView a : allies(me, w, false)) if (a.pos().distXZ(p) < b.spread()) { near = true; break; }
                if (near && k < 12) continue;
            }
            if (p.distXZ(me.pos()) < 0.25) return new Decision.Hold(focus.id(), "holding near " + focus.id());
            String why = crowded && dist <= b.rangeMax() && dist >= b.rangeMin() ? "spread out from allies"
                    : dist > b.rangeMax() ? "close distance to " + focus.id() : "back off from " + focus.id();
            return new Decision.Move(p, focus.id(), why);
        }
        return new Decision.Hold(focus.id(), "no safe position");
    }
}
