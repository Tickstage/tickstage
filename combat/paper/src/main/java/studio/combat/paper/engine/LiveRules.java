package studio.combat.paper.engine;

import studio.combat.model.Encounter;
import studio.combat.sim.CombatEvent;

import java.util.LinkedHashMap;
import java.util.Map;
import java.util.function.Function;

public record LiveRules(boolean coreDamage, boolean directHp, boolean allowVanilla, double damageScale,
                        double maxHit, boolean spectate, Map<String, Slot> slots, Map<String, DropTable> drops,
                        Map<String, Bar> bars, Map<String, Hitbox> hitboxes) {
    public record Slot(String primaryAbility) {}
    public record Bar(boolean enabled, String title, String color, String style, double range) {}
    public record Hitbox(double width, double height) {}

    static LiveRules parse(BundleJson meta, Encounter encounter) {
        BundleJson live = meta.optional("live");
        Map<String, Slot> slots = definitions(meta, "playerSlots", encounter, o -> new Slot(o.string("primaryAbility", null)));
        slots.forEach((id, slot) -> {
            var actor = encounter.actor(id);
            if (actor == null || !actor.team().equals(meta.child("playerSlots").child(id).string("team", actor.team())))
                throw meta.bad("playerSlots." + id);
            String primary = slot.primaryAbility();
            if (primary != null && !actor.abilities().contains(primary)) throw meta.bad("playerSlots." + id + ".primaryAbility");
        });
        return new LiveRules(live.choice("damageMode", "core", "core", "vanilla_armor").equals("core"),
                live.choice("hpSyncMode", "scaled", "scaled", "direct").equals("direct"),
                live.flag("allowVanillaWeaponDamage", true), live.number("vanillaDamageScale", 1, 0, Double.MAX_VALUE),
                live.number("maxVanillaHitDamage", 80, Double.MIN_VALUE, Double.MAX_VALUE),
                live.choice("deathPolicy", "death", "death", "spectate").equals("spectate"), slots,
                definitions(meta, "mobDrops", encounter, DropTable::parse),
                definitions(meta, "bossBars", encounter, b -> new Bar(b.flag("enabled", true), b.string("title", null),
                        b.choice("color", "PURPLE", "PINK","BLUE","RED","GREEN","YELLOW","PURPLE","WHITE"),
                        b.choice("style", "SOLID", "SOLID","SEGMENTED_6","SEGMENTED_10","SEGMENTED_12","SEGMENTED_20"),
                        b.number("range", 48, Double.MIN_VALUE, Double.MAX_VALUE))),
                definitions(meta, "mobHitboxes", encounter, b ->
                        b.choice("mode", "explicit", "auto", "explicit").equals("auto") ? null : new Hitbox(
                                b.number("width", Double.NaN, Double.MIN_NORMAL, Float.MAX_VALUE),
                                b.number("height", Double.NaN, Double.MIN_NORMAL, Float.MAX_VALUE))));
    }

    private static <T> Map<String, T> definitions(BundleJson meta, String key, Encounter enc, Function<BundleJson, T> parse) {
        BundleJson defs = meta.optional(key);
        Map<String, T> out = new LinkedHashMap<>();
        for (String id : defs.fields().keySet()) {
            if (enc.actor(id) == null && !enc.templates().containsKey(id)) throw defs.bad(id);
            T value = parse.apply(defs.child(id));
            if (value != null) out.put(id, value);
        }
        return Map.copyOf(out);
    }

    public double scale(double vanillaMax, double actorMax) { return directHp ? 1 : vanillaMax / actorMax; }

    public double attack(double base, double cooldown) {
        double charge = Math.clamp(cooldown, 0, 1);
        return Math.clamp(base * (0.2 + 0.8 * charge * charge) * damageScale, 0, maxHit);
    }

    public static double net(CombatEvent e) {
        if (Boolean.TRUE.equals(e.data().get("immune"))) return 0;
        return Math.max(0, ((Number) e.data().get("amount")).doubleValue()
                - ((Number) e.data().getOrDefault("absorbed", 0)).doubleValue());
    }
}
