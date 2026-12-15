package studio.fx.player.format;

import java.util.Map;
import java.util.TreeMap;

/** 第一阶段支持的原版粒子白名单及其数据类型（与打包器 particles.rs 一致）。 */
public enum ParticleKind {
    NONE, DUST, DUST_TRANSITION, COLOR;

    public static final Map<String, ParticleKind> WHITELIST;

    static {
        Map<String, ParticleKind> m = new TreeMap<>();
        for (String n : new String[] {
            "cherry_leaves", "cloud", "crit", "electric_spark", "enchant", "enchanted_hit", "end_rod", "firework",
            "flame", "glow", "glow_squid_ink", "gust", "happy_villager", "ominous_spawning", "portal", "reverse_portal",
            "scrape", "sculk_soul", "small_flame", "small_gust", "snowflake", "sonic_boom", "soul", "soul_fire_flame",
            "squid_ink", "totem_of_undying", "trial_spawner_detection", "wax_off", "wax_on", "white_ash", "witch"}) {
            m.put("minecraft:" + n, NONE);
        }
        m.put("minecraft:dust", DUST);
        m.put("minecraft:dust_color_transition", DUST_TRANSITION);
        m.put("minecraft:entity_effect", COLOR);
        m.put("minecraft:flash", COLOR);
        WHITELIST = Map.copyOf(m);
    }

    public boolean needsColor() { return this != NONE; }
    public boolean needsToColor() { return this == DUST_TRANSITION; }
    public boolean needsSize() { return this == DUST || this == DUST_TRANSITION; }
}
