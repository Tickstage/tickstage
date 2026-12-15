//! 第一阶段支持的原版粒子白名单（键与数据类型来自 Paper API 1.21.11 的 `org.bukkit.Particle`）。
//! 插件加载时会用服务器实际的 `Particle#getDataType()` 再核对一次。

use crate::jsonv::Issues;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Data {
    None,
    /// `Particle.DustOptions(color, size)`
    Dust,
    /// `Particle.DustTransition(from, to, size)`
    DustTransition,
    /// `org.bukkit.Color`
    Color,
}

pub const PARTICLES: &[(&str, Data)] = &[
    ("cherry_leaves", Data::None),
    ("cloud", Data::None),
    ("crit", Data::None),
    ("dust", Data::Dust),
    ("dust_color_transition", Data::DustTransition),
    ("electric_spark", Data::None),
    ("enchant", Data::None),
    ("enchanted_hit", Data::None),
    ("end_rod", Data::None),
    ("entity_effect", Data::Color),
    ("firework", Data::None),
    ("flame", Data::None),
    ("flash", Data::Color),
    ("glow", Data::None),
    ("glow_squid_ink", Data::None),
    ("gust", Data::None),
    ("happy_villager", Data::None),
    ("ominous_spawning", Data::None),
    ("portal", Data::None),
    ("reverse_portal", Data::None),
    ("scrape", Data::None),
    ("sculk_soul", Data::None),
    ("small_flame", Data::None),
    ("small_gust", Data::None),
    ("snowflake", Data::None),
    ("sonic_boom", Data::None),
    ("soul", Data::None),
    ("soul_fire_flame", Data::None),
    ("squid_ink", Data::None),
    ("totem_of_undying", Data::None),
    ("trial_spawner_detection", Data::None),
    ("wax_off", Data::None),
    ("wax_on", Data::None),
    ("white_ash", Data::None),
    ("witch", Data::None),
];

pub const SOUND_CATEGORIES: &[&str] =
    &["master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient", "voice", "ui"];

pub fn data_of(key: &str) -> Option<Data> {
    let name = key.strip_prefix("minecraft:")?;
    PARTICLES.iter().find(|(n, _)| *n == name).map(|(_, d)| *d)
}

/// 校验粒子键与其数据字段是否匹配；缺字段或多字段都报错，不静默补齐/丢弃。
pub fn check_particle(key: &str, color: bool, to_color: bool, size: bool, p: &str, iss: &mut Issues) {
    let Some(data) = data_of(key) else {
        iss.err(
            "unsupported_particle",
            p,
            format!("`{key}` 不在第一阶段支持的原版粒子白名单中（需要方块/物品/振动等数据的粒子尚未支持）"),
        );
        return;
    };
    let (need_color, need_to, need_size) = match data {
        Data::None => (false, false, false),
        Data::Dust => (true, false, true),
        Data::DustTransition => (true, true, true),
        Data::Color => (true, false, false),
    };
    for (has, need, field) in [(color, need_color, "color"), (to_color, need_to, "toColor"), (size, need_size, "size")] {
        if need && !has {
            iss.err("missing_field", p, format!("`{key}` 需要字段 `{field}`"));
        } else if has && !need {
            iss.err("invalid_value", p, format!("`{key}` 不接受字段 `{field}`（原版会忽略它，交付不允许静默丢弃）"));
        }
    }
}
