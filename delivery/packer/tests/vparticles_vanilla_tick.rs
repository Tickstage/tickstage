//! 粒子可见区间与插值相位按 1.21.11 字节码：
//! `Particle.tick` 先 `xo = x` 再 `if (age++ >= lifetime) remove()`（年龄 0..=lifetime 都渲染）；
//! `SingleQuadParticle.extractRotatedQuad` 用 `Mth.lerp(partialTick, xo, x)`；
//! `ParticleEngine.tick` 先 tick 已有粒子，再把 `particlesToAdd` 入组（新粒子入组时 age = 0、xo = x）。
#![cfg(feature = "preview")]

use serde_json::json;
use studio_delivery::mclight::LightTable;
use studio_delivery::vparticles::{spawn_event, ParticleSim, SimOptions};

fn white() -> LightTable {
    LightTable([[[1.0; 3]; 16]; 16])
}

#[test]
fn visible_for_lifetime_plus_one_ticks() {
    let ev = json!({"tick": 10, "particle": "minecraft:end_rod", "position": [0, 2, 0], "count": 0, "spread": [0, 0, 0], "speed": 0});
    let sim = ParticleSim::new(&[ev]);
    let life = sim.tracks[0].lifetime as f64;
    assert_eq!(sim.end_tick(), 10.0 + life + 1.0);
    assert_eq!(sim.quads(10.0 + life + 0.5, &white(), 15, |_| 0).len(), 1, "年龄 = lifetime 的那一 tick 仍渲染");
    assert!(sim.quads(10.0 + life + 1.0, &white(), 15, |_| 0).is_empty());
    assert!(sim.quads(9.99, &white(), 15, |_| 0).is_empty());
}

/// `FireworkParticles.OverlayParticle.getQuadSize` = 7.1·sin((age+pt−1)·π/4)，没有钳制：
/// 刚生成时尺寸为负（≈ −5.0，按绝对值绘制），age+pt = 1 时为 0，age+pt = 3 时最大。
#[test]
fn flash_is_drawn_at_spawn_with_negative_quad_size() {
    let ev = json!({"tick": 0, "particle": "minecraft:flash", "position": [0, 1, 0], "count": 0, "spread": [0, 0, 0], "speed": 0});
    let sim = ParticleSim::new(&[ev]);
    let size = |t: f64| sim.quads(t, &white(), 15, |_| 1).first().map_or(0.0, |q| q.size as f64);
    let half = |a: f64| 7.1 * ((a - 1.0) * 0.25 * std::f64::consts::PI).sin().abs();
    assert!((size(0.0) - 2.0 * half(0.0)).abs() < 1e-3 && size(0.0) > 9.0, "{}", size(0.0));
    assert!(size(0.99) < 0.2);
    assert!((size(3.0) - 14.2).abs() < 1e-3);
    assert!(size(0.0) < size(3.0));
}

#[test]
fn rendered_position_is_lerp_of_previous_and_current_tick() {
    let ev = json!({"tick": 0, "particle": "minecraft:snowflake", "position": [0, 3, 0], "count": 1, "spread": [0, 0, 0], "speed": 0.2});
    let tr = &spawn_event(&ev, 1, &SimOptions::default())[0];
    let sim = ParticleSim::new(&[ev]);
    let y = |t: f64| sim.quads(t, &white(), 15, |_| 0)[0].position[1] as f64;
    // 入组后的第一个 tick 内静止在生成点
    assert!((y(0.0) - tr.pos[0][1]).abs() < 1e-5);
    assert!((y(0.7) - tr.pos[0][1]).abs() < 1e-5);
    // 第 a 个 tick 之后在 pos[a-1] 与 pos[a] 之间插值
    for a in [1usize, 2, 5] {
        let want = tr.pos[a - 1][1] + (tr.pos[a][1] - tr.pos[a - 1][1]) * 0.25;
        assert!((y(a as f64 + 0.25) - want).abs() < 1e-4, "a={a}: {} vs {want}", y(a as f64 + 0.25));
    }
    let l = tr.lifetime as usize;
    assert!((y(l as f64 + 0.5) - (tr.pos[l - 1][1] + tr.pos[l][1]) / 2.0).abs() < 1e-4);
}
