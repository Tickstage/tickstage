package studio.combat.paper.engine;

import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.UUID;
import java.util.function.Predicate;

/** 伤害记在命中时的玩家名下，换人接管不会继承贡献。相同贡献按首次命中顺序裁决。 */
public final class LootLedger {
    private final long seed;
    private final Map<String, Map<UUID, Double>> contributions = new HashMap<>();
    private final Set<String> granted = new HashSet<>();

    public LootLedger(long seed) { this.seed = seed; }

    public void hit(String mob, UUID player, double damage) {
        if (damage > 0 && !granted.contains(mob))
            contributions.computeIfAbsent(mob, k -> new LinkedHashMap<>()).merge(player, damage, Double::sum);
    }

    public Map<UUID, DropTable.Reward> death(String mob, DropTable table, UUID killer, Predicate<UUID> joined) {
        Map<UUID, DropTable.Reward> rewards = new LinkedHashMap<>();
        if (!granted.add(mob)) return rewards;
        Map<UUID, Double> hits = contributions.remove(mob);
        if (hits == null) return rewards;
        SplittableRandom rng = new SplittableRandom(seed ^ ((long) mob.hashCode() << 32));
        double total = hits.values().stream().mapToDouble(Double::doubleValue).sum();
        UUID top = null;
        for (var hit : hits.entrySet()) {
            if (!joined.test(hit.getKey())) continue;
            if (top == null || hit.getValue() > hits.get(top)) top = hit.getKey();
            if (table.attribution().equals("all_contributors") && hit.getValue() >= total * table.minDamageRatio())
                rewards.put(hit.getKey(), table.roll(rng));
        }
        if (table.attribution().equals("killer") && hits.containsKey(killer) && joined.test(killer))
            rewards.put(killer, table.roll(rng));
        if (table.attribution().equals("top_damage") && top != null) rewards.put(top, table.roll(rng));
        return rewards;
    }
}
