package studio.combat.ai.utility;

import java.util.ArrayList;
import java.util.List;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.api.SelfState;
import studio.combat.ai.api.SkillView;

/**
 * 内置事实。全部只读观察；拿不到的量返回 NaN（考量按 missing 处理，条件判为失败）。
 * 完整清单见 docs/agent-ai.md「事实」一节。
 */
public final class Facts {
    private Facts() {}

    public static final List<String> NAMES = List.of(
            "self.hpRatio", "self.missingHpRatio", "self.inDanger", "self.dangerUrgency", "self.casting",
            "self.nearestEnemyDist", "self.enemiesNear", "self.threatened", "self.hasDuty", "self.ownSummons", "self.extra.<key>",
            "self.duty.<duty>", "self.status.<status>", "self.phaseTicks", "time.tick", "time.seconds", "time.perceivedTick", "skill.ready", "skill.cooldownRatio", "skill.power", "skill.range", "skill.castTicks",
            "target.hpRatio", "target.missingHpRatio", "target.maxHp", "target.distance", "target.edgeDistance",
            "target.radius", "target.distanceOverRange", "target.status.<status>", "target.ownSummon",
            "target.visible", "target.ageTicks", "target.isBoss", "target.isAdd", "target.role.<role>",
            "target.targetingSelf", "target.targetingAlly", "target.casting", "target.threat", "target.inDanger",
            "target.clusterSize", "target.isFocus", "target.supporters", "target.losFromSelf", "target.selfExtra.<prefix>",
            "allies.count", "allies.lowHpCount", "allies.minHpRatio", "allies.avgHpRatio", "allies.nearbyLowHp",
            "allies.underAttack", "enemies.count", "enemies.visibleCount", "enemies.addsCount", "hazards.count",
            "board.claims.<prefix>");

    public static double resolve(String name, EvalContext ctx) {
        Observation obs = ctx.obs();
        SelfState self = obs.self();
        PerceivedActor t = ctx.target();
        if (name.startsWith("self.extra.")) return self.extra(name.substring(11), Double.NaN);
        if (name.startsWith("self.duty.")) return self.id().equals(obs.board().holder(name.substring(10))) ? 1 : 0;
        if (name.startsWith("target.role.")) return t == null ? Double.NaN : (name.substring(12).equals(t.role()) ? 1 : 0);
        if (name.startsWith("board.claims.")) return obs.board().claimCount(name.substring(13));
        if (name.startsWith("target.selfExtra.")) return t == null ? Double.NaN : self.extra(name.substring(17) + t.id(), 0);
        // 自身状态：宿主投影了状态时（extras 里有 "statuses" 计数）才有意义，否则未知
        if (name.startsWith("self.status.")) return self.extras().containsKey("statuses")
                ? (self.extras().containsKey("status." + name.substring(12)) ? 1 : 0) : Double.NaN;
        if (name.startsWith("target.status.")) return t == null || t.statuses() == null ? Double.NaN
                : (t.statuses().contains(name.substring(14)) ? 1 : 0);
        SkillView sk = ctx.skill();
        int urgency = ctx.profile().nav().urgencyWindowTicks();
        return switch (name) {
            case "self.hpRatio" -> self.hpRatio();
            case "self.missingHpRatio" -> 1 - self.hpRatio();
            case "self.inDanger" -> ctx.nav().dangerAt(self.pos(), ctx.profile().nav().hazardLookaheadTicks()) != null ? 1 : 0;
            case "self.dangerUrgency" -> {
                PerceivedHazard h = ctx.nav().dangerAt(self.pos(), ctx.profile().nav().hazardLookaheadTicks());
                yield h == null ? 0 : Curve.clamp01(1.0 - (double) h.ticksLeft(obs.tick()) / urgency);
            }
            case "self.casting" -> self.casting() ? 1 : 0;
            case "self.nearestEnemyDist" -> {
                double best = Double.NaN;
                for (PerceivedActor e : obs.enemies()) {
                    double d = self.pos().flatDist(e.pos());
                    if (Double.isNaN(best) || d < best) best = d;
                }
                yield best;
            }
            case "self.enemiesNear" -> obs.enemies().stream().filter(e -> e.pos().flatDist(self.pos()) <= 3.5).count();
            case "self.threatened" -> obs.enemies().stream().filter(e -> self.id().equals(e.actionTarget())).count();
            case "self.ownSummons" -> obs.allies().stream().filter(a -> ownedBy(a, self.id())).count();
            case "self.phaseTicks" -> {
                double at = self.extra("phase.enteredTick", Double.NaN);
                yield Double.isNaN(at) ? Double.NaN : obs.tick() - at;
            }
            case "time.tick" -> obs.tick();
            case "time.seconds" -> obs.tps() <= 0 ? Double.NaN : (double) obs.tick() / obs.tps();
            case "time.perceivedTick" -> obs.perceivedTick();
            case "self.hasDuty" -> obs.board().dutiesOf(self.id()).isEmpty() ? 0 : 1;
            case "skill.ready" -> sk == null ? Double.NaN : (sk.ready() ? 1 : 0);
            case "skill.cooldownRatio" -> sk == null || sk.cooldownTicks() == 0 ? 0 : (double) sk.cooldownRemaining() / sk.cooldownTicks();
            case "skill.power" -> sk == null ? Double.NaN : sk.power();
            case "skill.range" -> sk == null ? Double.NaN : sk.range();
            case "skill.castTicks" -> sk == null ? Double.NaN : sk.castTicks();
            case "target.hpRatio" -> t == null ? Double.NaN : t.hpRatio();
            case "target.missingHpRatio" -> t == null ? Double.NaN : 1 - t.hpRatio();
            case "target.maxHp" -> t == null ? Double.NaN : t.maxHp();
            case "target.distance" -> t == null ? Double.NaN : self.pos().flatDist(t.pos());
            case "target.edgeDistance" -> t == null ? Double.NaN : t.edgeDistFrom(self.pos());
            case "target.radius" -> t == null ? Double.NaN : t.radius();
            case "target.ownSummon" -> t == null ? Double.NaN : (ownedBy(t, self.id()) ? 1 : 0);
            case "target.distanceOverRange" -> {
                double r = ctx.effectiveRange();
                yield t == null || Double.isNaN(r) || r <= 0 ? Double.NaN : ctx.reachDistance() / r;
            }
            case "target.visible" -> t == null ? Double.NaN : (t.visible() ? 1 : 0);
            case "target.ageTicks" -> t == null ? Double.NaN : obs.tick() - t.lastSeenTick();
            case "target.isBoss" -> t == null ? Double.NaN : ("boss".equals(t.role()) ? 1 : 0);
            case "target.isAdd" -> t == null ? Double.NaN : ("add".equals(t.role()) ? 1 : 0);
            case "target.targetingSelf" -> t == null ? Double.NaN : (self.id().equals(t.actionTarget()) ? 1 : 0);
            case "target.targetingAlly" -> {
                if (t == null || t.actionTarget() == null) yield 0;
                PerceivedActor victim = obs.actor(t.actionTarget());
                yield victim != null && victim.team().equals(self.team()) && !victim.id().equals(self.id()) ? 1 : 0;
            }
            case "target.casting" -> t == null ? Double.NaN : (t.castingSkill() != null ? 1 : 0);
            case "target.threat" -> {
                if (t == null) yield Double.NaN;
                double max = 0;
                for (var e : self.extras().entrySet()) if (e.getKey().startsWith("threat.")) max = Math.max(max, e.getValue());
                yield max <= 0 ? 0 : self.extra("threat." + t.id(), 0) / max;
            }
            case "target.inDanger" -> t == null ? Double.NaN
                    : (ctx.nav().dangerAt(t.pos(), ctx.profile().nav().hazardLookaheadTicks()) != null ? 1 : 0);
            case "target.clusterSize" -> {
                if (t == null) yield Double.NaN;
                double r = sk != null && sk.radius() > 0 ? sk.radius() : 3;
                List<PerceivedActor> group = t.team().equals(self.team()) ? alliesAndSelf(obs) : obs.enemies();
                yield group.stream().filter(a -> a.visible() && a.pos().flatDist(t.pos()) <= r).count();
            }
            case "target.isFocus" -> t == null ? Double.NaN : (t.id().equals(obs.board().focusTarget()) ? 1 : 0);
            case "target.supporters" -> t == null ? Double.NaN
                    : obs.board().claims().keySet().stream().filter(k -> k.endsWith(":" + t.id())).count();
            case "target.losFromSelf" -> t == null ? Double.NaN : (obs.map().lineOfSight(self.pos(), t.pos()) ? 1 : 0);
            case "allies.count" -> obs.allies().size();
            case "allies.lowHpCount" -> alliesAndSelf(obs).stream().filter(a -> a.hpRatio() < 0.6).count();
            case "allies.minHpRatio" -> alliesAndSelf(obs).stream().mapToDouble(PerceivedActor::hpRatio).min().orElse(1);
            case "allies.avgHpRatio" -> alliesAndSelf(obs).stream().mapToDouble(PerceivedActor::hpRatio).average().orElse(1);
            case "allies.nearbyLowHp" -> {
                double r = sk != null && sk.radius() > 0 ? sk.radius() : 5;
                yield alliesAndSelf(obs).stream().filter(a -> a.hpRatio() < 0.75 && a.pos().flatDist(self.pos()) <= r).count();
            }
            case "allies.underAttack" -> obs.enemies().stream().filter(e -> {
                PerceivedActor v = e.actionTarget() == null ? null : obs.actor(e.actionTarget());
                return v != null && v.team().equals(self.team());
            }).count();
            case "enemies.count" -> obs.enemies().size();
            case "enemies.visibleCount" -> obs.enemies().stream().filter(PerceivedActor::visible).count();
            case "enemies.addsCount" -> obs.enemies().stream().filter(e -> "add".equals(e.role())).count();
            case "hazards.count" -> obs.hazards().size();
            default -> throw new IllegalArgumentException("unknown fact '" + name + "'");
        };
    }

    /** 召唤关系：宿主给了 owner 就按 owner；否则按 ArenaSim 的 "主人#模板N" 命名约定。 */
    public static boolean ownedBy(PerceivedActor a, String selfId) {
        return a.owner() != null ? a.owner().equals(selfId) : a.id().startsWith(selfId + "#");
    }

    /** 自己（转成 PerceivedActor）+ 存活队友。 */
    public static List<PerceivedActor> alliesAndSelf(Observation obs) {
        List<PerceivedActor> out = new ArrayList<>(obs.allies());
        SelfState s = obs.self();
        out.add(new PerceivedActor(s.id(), s.team(), s.role(), s.name(), s.pos(), s.yaw(), s.hp(), s.maxHp(),
                s.casting() ? "cast:" + s.castingSkill() : "idle", null, s.alive(), true, obs.tick(), "self"));
        return out;
    }

    /** 校验一个事实名是否可识别（用于档案静态检查）。 */
    public static boolean known(String name) {
        for (String n : NAMES) {
            if (n.endsWith("<key>") || n.endsWith("<duty>") || n.endsWith("<role>") || n.endsWith("<prefix>") || n.endsWith("<status>")) {
                if (name.startsWith(n.substring(0, n.indexOf('<')))) return true;
            } else if (n.equals(name)) {
                return true;
            }
        }
        return false;
    }
}
