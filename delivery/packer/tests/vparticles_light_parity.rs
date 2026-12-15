//! 按 1.21.11 字节码校正的粒子光照、首帧抖动与颜色过渡：
//! - `FlyTowardsPositionParticle`（enchant）/`PortalParticle.getLightColor`：`f = age/lifetime`（整数年龄、
//!   不含 partialTick），`f⁴·15·16` 加到打包值的高半（`j >> 16 & 255`，天空光），上限 240；
//!   `FlameParticle`/`GlowParticle` 才是加到低半（方块光），且用 `(age+pt)/lifetime`。
//! - `RisingParticle` 构造器只把 `(U−U)·0.05` 写进 x/y/z，不改 xo 与包围盒；
//!   `FlameParticle.move` 平移包围盒后 `setLocationFromBoundingbox`，抖动在第一次 tick 后消失。
//! - `DustColorTransitionParticle.extract` 每帧 `lerpColors((age+pt)/(lifetime+1))`。
#![cfg(feature = "preview")]

use serde_json::json;
use studio_delivery::mclight::{LightEnv, LightTable};
use studio_delivery::vparticles::{spawn_event, Light, ParticleSim, SimOptions};

fn white() -> LightTable {
    LightTable([[[1.0; 3]; 16]; 16])
}

/// 每格 = (方块光, 天空光) 编码，便于从输出颜色反推等级。
fn probe() -> LightTable {
    let mut t = [[[0.0; 3]; 16]; 16];
    for (b, row) in t.iter_mut().enumerate() {
        for (s, c) in row.iter_mut().enumerate() {
            *c = [b as f32 / 15.0, s as f32 / 15.0, 1.0];
        }
    }
    LightTable(t)
}

fn levels_at(sim: &ParticleSim, t: f64, sky: u8) -> (u8, u8) {
    let c = sim.quads(t, &probe(), sky, |_| 1)[0].color;
    let base = sim.tracks[0].rgba[0];
    ((c[0] / base[0] * 15.0).round() as u8, (c[1] / base[1] * 15.0).round() as u8)
}

fn single(kind: &str) -> ParticleSim {
    let ev = json!({"tick": 0, "particle": kind, "position": [0, 1, 0], "count": 1, "spread": [0, 0, 0], "speed": 1.0});
    ParticleSim::new(&[ev])
}

#[test]
fn enchant_and_portal_raise_sky_light_by_integer_age() {
    for kind in ["minecraft:enchant", "minecraft:portal"] {
        let sim = single(kind);
        let tr = &sim.tracks[0];
        assert_eq!(tr.light, Light::SkyAgeQuartic, "{kind}");
        let life = tr.lifetime as f64;
        let want = |age: f64| ((age.floor() / life).powi(4) * 240.0) as u32 / 16;
        // portal 的 getQuadSize 在 age = lifetime 时为 0（不绘制），enchant 尺寸不变、可测到 age = lifetime
        let last = if kind == "minecraft:enchant" { life + 0.5 } else { life - 0.3 };
        for t in [0.0, life * 0.5, life * 0.8 + 0.7, life - 0.3, last] {
            let (block, sky) = levels_at(&sim, t, 0);
            assert_eq!(block, 0, "{kind} t={t}：方块光不应抬升");
            assert_eq!(sky as u32, want(t).min(15), "{kind} t={t}");
        }
        // 同一整数年龄内 partialTick 不影响
        let a = (life * 0.9).floor();
        assert_eq!(levels_at(&sim, a + 0.05, 0), levels_at(&sim, a + 0.95, 0), "{kind}");
        // 露天（天空光 15）与世界光照完全相同
        for t in [0.0, life * 0.5, life - 0.3] {
            assert_eq!(levels_at(&sim, t, 15), (0, 15), "{kind} t={t}");
        }
    }
}

#[test]
fn outdoor_night_enchant_is_not_brightened_by_age() {
    let night = LightEnv::overworld(18000, 0.5).table();
    let sim = single("minecraft:enchant");
    let tr = &sim.tracks[0];
    let c0 = sim.quads(0.0, &night, 15, |_| 1)[0].color;
    let c1 = sim.quads(tr.lifetime as f64, &night, 15, |_| 1)[0].color;
    for k in 0..3 {
        assert!((c0[k] - c1[k]).abs() < 1e-6, "夜间露天 enchant 晚期不应变亮：{c0:?} vs {c1:?}");
    }
}

#[test]
fn flame_and_glow_still_raise_block_light_continuously() {
    assert_eq!(Light::AgeLinear.levels(0, 15, 5.5, 10.0), (8, 15));
    assert_eq!(Light::AgeLinear.levels(0, 15, 5.0, 10.0), (7, 15));
    assert_eq!(Light::Full.levels(0, 0, 0.0, 10.0), (15, 15));
    assert_eq!(Light::World.levels(3, 9, 5.0, 10.0), (3, 9));
}

#[test]
fn flame_jitter_only_on_first_frame() {
    let origin = [0.25, 1.5, -0.75];
    let ev = json!({"tick": 0, "particle": "minecraft:flame", "position": origin, "count": 0, "spread": [0, 0.02, 0], "speed": 1.0});
    let tr = &spawn_event(&ev, 1, &SimOptions::default())[0];
    let prev = tr.first_prev.expect("flame 首帧 xo 为未抖动位置");
    assert_eq!(prev, origin);
    let jit: Vec<f64> = (0..3).map(|k| tr.pos[0][k] - origin[k]).collect();
    assert!(jit.iter().all(|d| d.abs() <= 0.05) && jit.iter().any(|d| d.abs() > 1e-9), "{jit:?}");
    // 第一次 move 从包围盒（未抖动位置）出发：pos[1] = 原点 + v0，pos[2] = pos[1] + 0.96·v0（无重力、不碰撞）
    for k in 0..3 {
        let v0 = tr.pos[1][k] - origin[k];
        let v1 = tr.pos[2][k] - tr.pos[1][k];
        assert!((v1 - 0.96 * v0).abs() < 1e-9, "k={k} v0={v0} v1={v1}");
    }
    // 渲染：age 0 从 xo（未抖动）插到 x（抖动），之后 age 1 从抖动位置插到复位后位置
    let sim = ParticleSim::new(&[ev]);
    let p = |t: f64| sim.quads(t, &white(), 15, |_| 1)[0].position;
    for k in 0..3 {
        assert!((p(0.0)[k] as f64 - origin[k]).abs() < 1e-5);
        assert!((p(1.0)[k] as f64 - tr.pos[0][k]).abs() < 1e-5);
        assert!((p(2.0)[k] as f64 - tr.pos[1][k]).abs() < 1e-5);
    }
}

#[test]
fn non_rising_particles_keep_xo_equal_to_spawn() {
    for kind in ["minecraft:dust", "minecraft:end_rod", "minecraft:snowflake", "minecraft:enchant", "minecraft:glow"] {
        let ev = json!({"tick": 0, "particle": kind, "position": [0, 1, 0], "count": 1, "spread": [0.1, 0.1, 0.1], "speed": 0.1, "color": [1, 0, 0]});
        assert!(spawn_event(&ev, 3, &SimOptions::default()).iter().all(|t| t.first_prev.is_none()), "{kind}");
    }
}

#[test]
fn dust_color_transition_interpolates_continuously() {
    let ev = json!({"tick": 0, "particle": "minecraft:dust_color_transition", "position": [0, 0, 0], "count": 1, "spread": [0, 0, 0],
        "speed": 0, "color": [1, 0, 0], "toColor": [0, 0, 1], "size": 1.0});
    let sim = ParticleSim::new(&[ev]);
    let tr = &sim.tracks[0];
    let (from, to) = tr.color_lerp.expect("颜色过渡粒子带起止色");
    let life = tr.lifetime as f64;
    // age 0 时 dust 的 getQuadSize 为 0（不绘制），从 0.5 起取
    for t in [0.5, 1.25, life * 0.5 + 0.3, life + 0.9] {
        let c = sim.quads(t, &white(), 15, |_| 1)[0].color;
        let f = t / (life + 1.0);
        for k in 0..3 {
            let want = from[k] + (to[k] - from[k]) * f;
            assert!((c[k] as f64 - want).abs() < 1e-5, "t={t} k={k}: {} vs {want}", c[k]);
        }
    }
    // 整数 tick 与逐 tick 表一致
    for a in [1usize, 3, tr.lifetime as usize] {
        let c = sim.quads(a as f64, &white(), 15, |_| 1)[0].color;
        for k in 0..3 {
            assert!((c[k] - tr.rgba[a][k]).abs() < 1e-5);
        }
    }
}
