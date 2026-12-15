package studio.combat.ai.utility;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import studio.combat.ai.json.J;
import studio.combat.ai.json.JsonException;

/**
 * 可组合条件。失败时给出原因码（reason）供追踪使用。
 * JSON 形式：{"all":[..]} {"any":[..]} {"not":{..}} {"fact":"x","op":"<","value":1}
 * {"skillReady":true} {"inRange":true} {"lineOfSight":true} {"targetVisible":true}
 * {"notClaimed":"heal:{target}"} {"duty":"tank"} {"notDuty":"tank"} {"knownSkill":"id"}
 * {"reachable":true} {"custom":"name"} {"afterTick":2200} {"beforeTick":120}
 */
public interface Condition {

    record Check(boolean pass, String reason, String detail) {
        public static final Check OK = new Check(true, null, null);
        public static Check fail(String reason, String detail) { return new Check(false, reason, detail); }
    }

    Check test(EvalContext ctx);

    String describe();

    static Condition fromJson(Object o, Registry reg) {
        Map<String, Object> m = J.obj(o, "condition");
        if (m.containsKey("all")) {
            List<Condition> cs = list(m.get("all"), reg);
            return named("all", ctx -> {
                for (Condition c : cs) { Check r = c.test(ctx); if (!r.pass()) return r; }
                return Check.OK;
            });
        }
        if (m.containsKey("any")) {
            List<Condition> cs = list(m.get("any"), reg);
            return named("any", ctx -> {
                Check last = Check.fail("no_alternative", "any[] empty");
                for (Condition c : cs) { Check r = c.test(ctx); if (r.pass()) return r; last = r; }
                return last;
            });
        }
        if (m.containsKey("not")) {
            Condition c = fromJson(m.get("not"), reg);
            return named("not(" + c.describe() + ")", ctx -> c.test(ctx).pass()
                    ? Check.fail("negated", c.describe()) : Check.OK);
        }
        if (m.containsKey("fact")) {
            String fact = J.str(m, "fact");
            String op = J.str(m, "op", ">");
            double v = J.num(m, "value");
            String desc = fact + " " + op + " " + v;
            return named(desc, ctx -> {
                double x = ctx.fact(fact);
                boolean pass = !Double.isNaN(x) && switch (op) {
                    case "<" -> x < v;
                    case "<=" -> x <= v;
                    case ">" -> x > v;
                    case ">=" -> x >= v;
                    case "==" -> Math.abs(x - v) < 1e-9;
                    case "!=" -> Math.abs(x - v) >= 1e-9;
                    default -> throw new JsonException("bad op " + op);
                };
                return pass ? Check.OK : Check.fail("fact_failed", desc + " (actual " + (Double.isNaN(x) ? "n/a" : String.format("%.3f", x)) + ")");
            });
        }
        if (m.containsKey("afterTick") || m.containsKey("beforeTick")) {
            // 与 core brain 的 afterTick 同义：按真实战斗 tick（决策当 tick，不是感知帧的 tick）
            boolean after = m.containsKey("afterTick");
            int at = J.integer(m, after ? "afterTick" : "beforeTick", 0);
            String desc = (after ? "time.tick >= " : "time.tick < ") + at;
            return named(desc, ctx -> {
                int now = ctx.obs().tick();
                return (after ? now >= at : now < at) ? Check.OK : Check.fail("time_gate", desc + " (now " + now + ")");
            });
        }
        if (m.containsKey("skillReady")) return named("skillReady", EvalContext::checkSkillReady);
        if (m.containsKey("inRange")) return named("inRange", EvalContext::checkInRange);
        if (m.containsKey("lineOfSight")) return named("lineOfSight", EvalContext::checkLineOfSight);
        if (m.containsKey("targetVisible")) return named("targetVisible", ctx ->
                ctx.target() == null || ctx.target().visible() ? Check.OK : Check.fail("target_not_visible",
                        "last seen tick " + ctx.target().lastSeenTick()));
        if (m.containsKey("notClaimed")) {
            String tpl = J.str(m, "notClaimed");
            return named("notClaimed " + tpl, ctx -> {
                String key = ctx.expand(tpl);
                String by = ctx.obs().board().claimedByOther(key, ctx.obs().self().id());
                return by == null ? Check.OK : Check.fail("claimed_by_teammate", key + " by " + by);
            });
        }
        if (m.containsKey("duty")) {
            String d = J.str(m, "duty");
            return named("duty " + d, ctx -> ctx.obs().self().id().equals(ctx.obs().board().holder(d))
                    ? Check.OK : Check.fail("not_my_duty", d + " held by " + ctx.obs().board().holder(d)));
        }
        if (m.containsKey("notDuty")) {
            String d = J.str(m, "notDuty");
            return named("notDuty " + d, ctx -> ctx.obs().self().id().equals(ctx.obs().board().holder(d))
                    ? Check.fail("has_duty", d) : Check.OK);
        }
        if (m.containsKey("knownSkill")) {
            String s = J.str(m, "knownSkill");
            return named("knownSkill " + s, ctx -> ctx.obs().knownEnemySkills().contains(s)
                    ? Check.OK : Check.fail("unknown_enemy_skill", s));
        }
        if (m.containsKey("reachable")) return named("reachable", EvalContext::checkReachable);
        if (m.containsKey("custom")) {
            String name = J.str(m, "custom");
            Condition c = reg.condition(name);
            if (c == null) throw new JsonException("unknown custom condition '" + name + "'");
            return c;
        }
        throw new JsonException("unknown condition " + m.keySet());
    }

    private static List<Condition> list(Object o, Registry reg) {
        List<Condition> cs = new ArrayList<>();
        for (Object x : J.arr(o, "conditions")) cs.add(fromJson(x, reg));
        return cs;
    }

    static Condition named(String desc, java.util.function.Function<EvalContext, Check> fn) {
        return new Condition() {
            public Check test(EvalContext ctx) { return fn.apply(ctx); }
            public String describe() { return desc; }
        };
    }
}
