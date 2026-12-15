package studio.combat.ai.utility;

import java.util.SplittableRandom;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.SkillView;
import studio.combat.ai.geom.Pathfinder;
import studio.combat.ai.geom.Vec3;

/**
 * 候选的求值上下文：观察 + 档案 + 选项 + 目标。所有事实与检查都只从这里读取。
 */
public final class EvalContext {
    private final Observation obs;
    private final AgentProfile profile;
    private final OptionSpec option;
    private final PerceivedActor target;
    private final Navigator nav;
    private final Registry registry;
    private final SplittableRandom random;

    public EvalContext(Observation obs, AgentProfile profile, OptionSpec option, PerceivedActor target, Navigator nav,
                       Registry registry, SplittableRandom random) {
        this.obs = obs;
        this.profile = profile;
        this.option = option;
        this.target = target;
        this.nav = nav;
        this.registry = registry;
        this.random = random;
    }

    public Observation obs() { return obs; }
    public AgentProfile profile() { return profile; }
    public OptionSpec option() { return option; }
    public PerceivedActor target() { return target; }
    public Navigator nav() { return nav; }
    public Registry registry() { return registry; }
    public SplittableRandom random() { return random; }

    public SkillView skill() {
        return option.skillId() == null ? null : obs.self().skill(option.skillId());
    }

    public double fact(String name) {
        var custom = registry.fact(name);
        if (custom != null) return custom.applyAsDouble(this);
        return Facts.resolve(name, this);
    }

    /** 模板展开：{target} {self} {skill}。 */
    public String expand(String tpl) {
        return tpl.replace("{target}", target == null ? "none" : target.id())
                .replace("{self}", obs.self().id())
                .replace("{skill}", option.skillId() == null ? "none" : option.skillId());
    }

    /** 有效射程：action.range 数值，或 "skill:<id>"，或选项技能射程。 */
    public double effectiveRange() {
        Object r = option.action().get("range");
        if (r instanceof Number n) return n.doubleValue();
        if (r instanceof String s && s.startsWith("skill:")) {
            SkillView sv = obs.self().skill(s.substring(6));
            return sv == null ? Double.NaN : sv.range();
        }
        SkillView sv = skill();
        return sv == null ? Double.NaN : sv.range();
    }

    /**
     * 射程判定用的距离：对单位施放（enemy/ally）量到目标体表（与 core 的 edge 距离一致），对地点施放量到中心。
     * 目标体型未知（radius = 0）时两者相同。
     */
    public double reachDistance() {
        if (target == null) return Double.NaN;
        SkillView sv = rangeSkill();
        boolean ground = sv != null && "ground".equals(sv.targetType());
        return ground ? obs.self().pos().flatDist(target.pos()) : target.edgeDistFrom(obs.self().pos());
    }

    /** 决定射程的技能：action.range 写成 "skill:&lt;id&gt;" 时取该技能，否则取选项本身的技能。 */
    public SkillView rangeSkill() {
        Object r = option.action().get("range");
        if (r instanceof String s && s.startsWith("skill:")) return obs.self().skill(s.substring(6));
        return skill();
    }

    public Vec3 targetPos() { return target == null ? obs.self().pos() : target.pos(); }

    public Condition.Check checkSkillReady() {
        SkillView s = skill();
        if (s == null) return Condition.Check.fail("unknown_skill", option.skillId());
        return s.ready() ? Condition.Check.OK : Condition.Check.fail("cooldown", s.id() + " " + s.cooldownRemaining() + "t");
    }

    public Condition.Check checkInRange() {
        double r = effectiveRange();
        if (Double.isNaN(r) || target == null) return Condition.Check.OK;
        double d = reachDistance();
        return d <= r ? Condition.Check.OK : Condition.Check.fail("out_of_range", String.format("%.1f > %.1f", d, r));
    }

    /** 体表距离换算成中心距离时要加上的量（对地点施放、或目标体型未知时为 0）。 */
    public double reachPad() {
        if (target == null) return 0;
        SkillView sv = rangeSkill();
        return sv != null && "ground".equals(sv.targetType()) ? 0 : target.radius();
    }

    public Condition.Check checkLineOfSight() {
        if (target == null) return Condition.Check.OK;
        return obs.map().lineOfSight(obs.self().pos(), target.pos()) ? Condition.Check.OK
                : Condition.Check.fail("no_line_of_sight", target.id());
    }

    public Condition.Check checkReachable() {
        if (target == null) return Condition.Check.OK;
        double r = effectiveRange();
        Pathfinder.Result res = nav.approach(target.pos(), (Double.isNaN(r) ? 1.5 : r) + reachPad(), false);
        if (res.ok()) return Condition.Check.OK;
        return Condition.Check.fail(Navigator.failReason(res), target.id());
    }
}
