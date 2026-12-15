package studio.combat.ai.sim;

import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.json.J;

/** 单个单位的行为统计，用于实验对比与角色差异断言。 */
public final class Stats {
    public double damageDealt;
    public double healingDone;
    public double shieldingDone;
    public double damageTaken;
    public int hazardHits;
    public int hazardDodges;
    public int taunts;
    public int summons;
    public int decisions;
    public int ticksAlive;
    public int ticksMoving;
    public int ticksCasting;
    public int ticksNearBoss;
    public double distToBossSum;
    public int distSamples;
    public long reactionDelaySum;
    public int deathTick = -1;
    public final Map<String, Integer> casts = new TreeMap<>();
    public final Map<String, Integer> options = new TreeMap<>();
    public final Map<String, Integer> rejectedIntents = new TreeMap<>();

    static void inc(Map<String, Integer> m, String k) { m.merge(k, 1, Integer::sum); }

    public double avgDistToBoss() { return distSamples == 0 ? 0 : distToBossSum / distSamples; }

    public Map<String, Object> toJson() {
        return J.map("damageDealt", damageDealt, "healingDone", healingDone, "shieldingDone", shieldingDone,
                "damageTaken", damageTaken, "hazardHits", hazardHits, "hazardDodges", hazardDodges, "taunts", taunts,
                "summons", summons, "decisions", decisions, "ticksAlive", ticksAlive, "ticksMoving", ticksMoving,
                "ticksCasting", ticksCasting, "ticksNearBoss", ticksNearBoss, "avgDistToBoss", avgDistToBoss(),
                "avgReactionDelay", decisions == 0 ? 0 : (double) reactionDelaySum / decisions,
                "deathTick", deathTick, "casts", casts, "options", options, "rejectedIntents", rejectedIntents);
    }
}
