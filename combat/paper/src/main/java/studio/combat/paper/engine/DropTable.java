package studio.combat.paper.engine;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;

public record DropTable(String id, String attribution, double minDamageRatio, boolean ground,
                        Range xp, Range rolls, List<Entry> entries) {
    public record Range(int min, int max) {
        int roll(SplittableRandom rng) { return rng.nextInt(min, max + 1); }
    }
    public record Item(String material, Range amount, String name, List<String> lore, String model,
                       Integer customModelData, Map<String, Integer> enchantments) {}
    public record Entry(boolean weighted, double value, Item item) {}
    public record Stack(Item item, int amount) {}
    public record Reward(boolean ground, List<Stack> items, int xp) {}

    private static Range range(BundleJson obj, String key, int fallback, int min, int max) {
        if (!obj.fields().containsKey(key) && fallback >= min) return new Range(fallback, fallback);
        if (key.equals("amount") && obj.get(key) instanceof Long) {
            int n = obj.integer(key, -1, min, max);
            return new Range(n, n);
        }
        BundleJson r = obj.child(key);
        int lo = r.integer("min", -1, min, max);
        return new Range(lo, r.integer("max", -1, lo, max));
    }

    static DropTable parse(BundleJson obj) {
        List<Entry> entries = new ArrayList<>();
        for (Object value : obj.array("entries")) {
            BundleJson e = BundleJson.object(obj.path() + ".entries[" + entries.size() + "]", value);
            boolean weighted = e.choice("mode", null, "chance", "weighted").equals("weighted");
            double score = weighted ? e.number("weight", Double.NaN, Double.MIN_VALUE, Double.MAX_VALUE)
                    : e.number("chance", Double.NaN, 0, 1);
            BundleJson item = e.child("item"), enchants = item.optional("enchantments");
            Map<String, Integer> levels = new LinkedHashMap<>();
            for (String key : enchants.fields().keySet()) levels.put(key, enchants.integer(key, -1, 1, 255));
            entries.add(new Entry(weighted, score, new Item(item.text("material"), range(item, "amount", -1, 1, 4096),
                    item.string("name", null), item.strings("lore"), item.string("itemModel", null),
                    item.get("customModelData") == null ? null : item.integer("customModelData", -1, 0, Integer.MAX_VALUE),
                    Map.copyOf(levels))));
        }
        if (!Double.isFinite(entries.stream().filter(Entry::weighted).mapToDouble(Entry::value).sum())) throw obj.bad("entries.weight");
        return new DropTable(obj.text("id"), obj.choice("attribution", null, "killer", "top_damage", "all_contributors"),
                obj.number("minDamageRatio", 0, 0, 1), obj.choice("delivery", "inventory", "inventory", "ground").equals("ground"),
                range(obj, "xp", 0, 0, Integer.MAX_VALUE - 1), range(obj, "rolls", 1, 0, 1024), List.copyOf(entries));
    }

    Reward roll(SplittableRandom rng) {
        List<Stack> items = new ArrayList<>();
        List<Entry> pool = new ArrayList<>();
        double total = 0;
        for (Entry e : entries) {
            if (e.weighted) {
                total += e.value;
                pool.add(e);
            } else if (rng.nextDouble() < e.value) items.add(new Stack(e.item, e.item.amount.roll(rng)));
        }
        if (!pool.isEmpty()) for (int i = rolls.roll(rng); i > 0; i--) {
            double pick = rng.nextDouble(total);
            for (Entry e : pool) {
                if ((pick -= e.value) < 0 || e == pool.getLast()) {
                    items.add(new Stack(e.item, e.item.amount.roll(rng)));
                    break;
                }
            }
        }
        return new Reward(ground, List.copyOf(items), xp.roll(rng));
    }
}
