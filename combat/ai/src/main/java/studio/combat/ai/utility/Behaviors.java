package studio.combat.ai.utility;

import java.util.List;
import java.util.Map;
import studio.combat.ai.api.Intent;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.api.SkillView;
import studio.combat.ai.geom.Pathfinder;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;
import studio.combat.ai.json.JsonException;

/**
 * 内置行为：cast（施放）、move（approach / keepRange / escape / away / follow）、idle。
 * 这些只是「自己这边能判断的」可行性检查；规则层仍会独立裁决。
 */
public final class Behaviors {
    private Behaviors() {}

    public static void registerBuiltins(Registry r) {
        r.behavior("cast", CastBehavior::new);
        r.behavior("move", MoveBehavior::new);
        r.behavior("idle", p -> ctx -> Behavior.Plan.ok(new Intent.Idle(J.str(p, "reason", "idle"))));
    }

    public static final class CastBehavior implements Behavior {
        private final String skillId;

        CastBehavior(Map<String, Object> p) {
            this.skillId = J.str(p, "skill");
        }

        @Override
        public Plan plan(EvalContext ctx) {
            SkillView s = ctx.obs().self().skill(skillId);
            if (s == null) return Plan.fail("unknown_skill", skillId);
            if (!s.ready()) return Plan.fail("cooldown", s.cooldownRemaining() + "t");
            if (ctx.obs().self().casting()) return Plan.fail("busy", ctx.obs().self().castingSkill());
            PerceivedActor t = ctx.target();
            Vec3 me = ctx.obs().self().pos();
            if (ctx.profile().castSafetyCheck() && s.castTicks() > 0) {
                PerceivedHazard h = ctx.nav().dangerAt(me, s.castTicks() + 2);
                if (h != null) return Plan.fail("would_be_hit_while_casting", h.id() + " in " + h.ticksLeft(ctx.obs().tick()) + "t");
            }
            switch (s.targetType()) {
                case "self" -> { return Plan.ok(new Intent.Cast(skillId, null, null)); }
                case "enemy", "ally", "ground" -> {
                    if (t == null) return Plan.fail("no_target", s.targetType());
                    if (!t.alive()) return Plan.fail("target_dead", t.id());
                    if ("enemy".equals(s.targetType()) && !t.visible()) return Plan.fail("target_not_visible", t.id());
                    double d = "ground".equals(s.targetType()) ? me.flatDist(t.pos()) : t.edgeDistFrom(me);
                    if (d > s.range()) return Plan.fail("out_of_range", String.format("%.1f > %.1f", d, s.range()));
                    if (s.requiresLos() && !ctx.obs().map().lineOfSight(me, t.pos())) return Plan.fail("no_line_of_sight", t.id());
                    if ("ground".equals(s.targetType())) return Plan.ok(new Intent.Cast(skillId, null, t.pos()));
                    return Plan.ok(new Intent.Cast(skillId, t.id(), null));
                }
                default -> { return Plan.fail("bad_target_type", s.targetType()); }
            }
        }

        @Override
        public String describe(EvalContext ctx) { return "cast:" + skillId; }
    }

    public static final class MoveBehavior implements Behavior {
        private final String mode;
        private final Map<String, Object> p;

        MoveBehavior(Map<String, Object> p) {
            this.mode = J.str(p, "mode");
            this.p = p;
            if (!List.of("approach", "keepRange", "escape", "away", "follow").contains(mode)) {
                throw new JsonException("unknown move mode '" + mode + "'");
            }
        }

        @Override
        public Plan plan(EvalContext ctx) {
            Navigator nav = ctx.nav();
            PerceivedActor t = ctx.target();
            boolean los = J.bool(p, "lineOfSight", false);
            Pathfinder.Result r;
            switch (mode) {
                case "escape" -> {
                    if (nav.dangerAt(ctx.obs().self().pos(), ctx.profile().nav().hazardLookaheadTicks()) == null) {
                        return Plan.fail("not_in_danger", null);
                    }
                    r = nav.escape();
                }
                case "approach", "follow" -> {
                    if (t == null) return Plan.fail("no_target", mode);
                    double range = ctx.effectiveRange();
                    if (Double.isNaN(range)) range = 1.5;
                    range *= J.num(p, "rangeFactor", 0.9);
                    r = nav.approach(t.pos(), Math.max(0.8, range) + ctx.reachPad(), los);
                }
                case "keepRange" -> {
                    if (t == null) return Plan.fail("no_target", mode);
                    double max = ctx.effectiveRange();
                    if (Double.isNaN(max)) max = J.num(p, "max", 8);
                    max = J.num(p, "max", max);
                    double min = J.num(p, "min", max * 0.6);
                    r = nav.keepRange(t.pos(), min, max, los);
                }
                case "away" -> {
                    if (t == null) return Plan.fail("no_target", mode);
                    r = nav.away(t.pos(), J.num(p, "distance", 6));
                }
                default -> throw new IllegalStateException(mode);
            }
            if (!r.ok() || r.status() == Pathfinder.Status.ALREADY_THERE) {
                String reason = Navigator.failReason(r);
                // 目标处在已知危险区里时，「找不到路」的真正原因是没有安全落脚点
                if (r.status() == Pathfinder.Status.UNREACHABLE && t != null
                        && nav.dangerAt(t.pos(), ctx.profile().nav().hazardLookaheadTicks()) != null) {
                    reason = "no_safe_position";
                }
                return Plan.fail(reason, t == null ? null : t.id());
            }
            return Plan.ok(new Intent.MoveTo(r.waypoints(), ctx.option().id()));
        }

        @Override
        public String describe(EvalContext ctx) { return "move:" + mode; }
    }
}
