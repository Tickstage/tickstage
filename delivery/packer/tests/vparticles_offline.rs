//! 独立离线测试。粒子形态取自自有程序，检查生命周期和运动性质，不依赖游戏文件。
#![cfg(feature = "preview")]

use serde_json::json;
use std::collections::HashSet;
use studio_delivery::{
    mclight::LightTable,
    particles::PARTICLES,
    vparticles::{original_sprites, ParticleSim, SimOptions},
};
use studio_render::Image;

fn cover(img: &Image) -> usize {
    img.data.chunks_exact(4).filter(|px| px[3] > 0).count()
}

fn white() -> LightTable {
    LightTable([[[1.0; 3]; 16]; 16])
}

fn directed(kind: &str, velocity: [f64; 3]) -> ParticleSim {
    ParticleSim::with_options(
        &[json!({"tick": 2, "particle": kind, "position": [0,1,0], "count": 0, "speed": 1, "spread": velocity})],
        &SimOptions {
            ground: Some(0.0),
            seed: 0,
        },
    )
}

#[test]
fn whitelist_has_deterministic_sprites_without_external_assets() {
    for &(kind, _) in PARTICLES {
        let frames = original_sprites(kind);
        assert!(!frames.is_empty(), "{kind}");
        assert_eq!(frames, original_sprites(&format!("minecraft:{kind}")));
        for image in &frames {
            assert_eq!(image.width, image.height);
            let pixels = (image.width * image.height) as usize;
            assert_eq!(image.data.len(), pixels * 4);
            assert!((1..pixels).contains(&cover(image)), "{kind}");
        }
    }
    assert!(original_sprites("custom:glow").is_empty());
    let glyphs = original_sprites("enchant");
    assert_eq!(glyphs.iter().map(|im| &im.data).collect::<HashSet<_>>().len(), 26);
}

#[test]
fn animated_sprites_shrink_with_age_and_fixed_sprites_do_not_change() {
    for kind in [
        "dust",
        "dust_color_transition",
        "snowflake",
        "end_rod",
        "totem_of_undying",
        "firework",
    ] {
        let frames = original_sprites(kind);
        let areas: Vec<_> = frames.iter().map(cover).collect();
        assert_eq!(areas.len(), 8);
        assert!(areas.windows(2).all(|pair| pair[1] <= pair[0]), "{kind} {areas:?}");
        assert!(areas[7] * 4 < areas[0], "{kind} {areas:?}");
        let sim = directed(kind, [0.0; 3]);
        let tr = &sim.tracks[0];
        for age in 1..=tr.lifetime {
            let qs = sim.render_quads(2.5 + f64::from(age), &white(), 15, |_| 8);
            assert_eq!(qs[0].sprite_index, Some(age * 7 / tr.lifetime));
        }
    }
    let sim = directed("enchant", [0.25, 0.5, 0.0]);
    let index = |t| sim.render_quads(t, &white(), 15, |_| 26)[0].sprite_index;
    assert_eq!(index(2.5), index(30.5));
}

#[test]
fn flash_halo_contracts_as_alpha_falls_and_is_symmetric() {
    let sim = ParticleSim::new(&[json!({"particle":"flash","count":0,"color":[0.5,1.0,0.1]})]);
    let frames = original_sprites("flash");
    assert!(sim.render_quads(1.0, &white(), 15, |_| 1).is_empty());
    let mut previous = usize::MAX;
    for t in [0.0, 2.0, 3.0, 4.0] {
        let quad = sim.render_quads(t, &white(), 15, |_| frames.len() as u32)[0];
        assert_eq!(quad.color[0], 128.0 / 255.0);
        let image = &frames[quad.sprite_index.unwrap() as usize];
        assert!(cover(image) < previous);
        previous = cover(image);
        let px = image.data.chunks_exact(4);
        assert!(px.clone().eq(px.rev()));
        // 一帧的边缘允许离散到相邻一档，不能留下几乎全透明的外圈。
        assert!(image
            .data
            .chunks_exact(4)
            .filter(|p| p[3] > 0)
            .all(|p| f32::from(p[3]) / 255.0 * quad.color[3] >= 0.08));
    }
}

#[test]
fn color_is_packed_before_the_lightmap_is_applied() {
    let sim = directed("snowflake", [0.0; 3]);
    let light = LightTable([[[0.25, 0.5, 0.75]; 16]; 16]);
    let c = sim.render_quads(2.0, &light, 15, |_| 8)[0].color;
    assert_eq!(c, [235.0 / 255.0 * 0.25, 245.0 / 255.0 * 0.5, 254.0 / 255.0 * 0.75, 1.0]);
    assert_eq!(sim.quads(2.0, &white(), 15, |_| 8)[0].color, [0.923, 0.964, 0.999, 1.0]);
}

#[test]
fn portals_grow_inward_or_shrink_outward() {
    let sim = directed("portal", [0.25, 0.0, -0.75]);
    let tr = &sim.tracks[0];
    let last = tr.lifetime as usize;
    assert_eq!(tr.pos[0], [0.0, 1.0, 0.0]);
    assert_eq!(tr.pos[last], tr.pos[0]);
    assert!(tr.pos[1][0] > 0.25 && tr.pos[1][1] > 1.9);
    assert!(tr.size.windows(2).all(|w| w[0] < w[1]));
    assert!(sim.render_quads(2.0, &white(), 15, |_| 8).is_empty());
    assert!(sim.render_quads(2.5, &white(), 15, |_| 8)[0].size > 0.0);

    let sim = directed("reverse_portal", [0.25, 0.0, -0.75]);
    let tr = &sim.tracks[0];
    assert!((60..=61).contains(&tr.lifetime));
    assert!(tr.size.windows(2).all(|w| w[0] > w[1]));
    let last = tr.lifetime as usize;
    assert!((tr.size[last] / tr.size[0] - 1.0 / 3.0).abs() < 1e-6);
    assert!((tr.pos[last][0] - (tr.lifetime as f64 + 1.0) * 0.125).abs() < 1e-6);
    assert_eq!(tr.pos[last][1], 1.0);
}

#[test]
fn critical_hits_move_and_change_color_on_their_first_tick() {
    for kind in ["crit", "enchanted_hit"] {
        let sim = directed(kind, [0.25, -4.0, 0.0]);
        let tr = &sim.tracks[0];
        let q = |t| sim.render_quads(t, &white(), 15, |_| 1);
        assert!(q(1.99).is_empty());
        assert_eq!(q(2.0)[0].position, [0.0, 1.0, 0.0]);
        assert!(q(2.5)[0].position[1] < 0.3);
        assert!(q(3.0)[0].position[1] < 0.0 && !tr.landed);
        assert_eq!(q(2.0)[0].size, tr.size[1]);
        assert_eq!(tr.rgba[1][1], tr.rgba[0][1] * 0.96);
        assert_eq!(tr.rgba[1][2], tr.rgba[0][2] * 0.9);
        let first = tr.pos[1][1] - tr.pos[0][1];
        let second = tr.pos[2][1] - tr.pos[1][1];
        assert!((second - (first * f64::from(0.7_f32) - 0.02)).abs() < 1e-9);
        assert_eq!(sim.end_tick(), 2.0 + f64::from(tr.lifetime));
        assert!(q(sim.end_tick()).is_empty());
    }
}

#[test]
fn animated_particles_have_distinct_lifetimes_damping_and_fade() {
    for (kind, min, friction, alpha) in [
        ("firework", 48, 0.91_f32, 0.99),
        ("totem_of_undying", 60, 0.6, 1.0),
        ("end_rod", 60, 0.91, 1.0),
    ] {
        let sim = directed(kind, [0.125, 0.25, 0.0]);
        let tr = &sim.tracks[0];
        assert!((min..min + 12).contains(&tr.lifetime));
        assert!((tr.pos[2][0] - tr.pos[1][0] - 0.125 * f64::from(friction)).abs() < 1e-10);
        let last = tr.lifetime as usize;
        assert_eq!(tr.rgba[last / 2][3], alpha);
        assert!(tr.rgba[last / 2 + 1][3] < alpha);
        assert!((0.48..=0.5).contains(&tr.rgba[last][3]));
        assert_eq!(tr.rgba[0][..3] == tr.rgba[last][..3], kind != "end_rod");
    }
}

#[test]
fn collision_is_limited_to_slow_physics_particles() {
    let normal = directed("firework", [0.0, -2.0, 0.0]);
    let fast = directed("firework", [0.0, -100.0, 0.0]);
    assert!(normal.tracks[0].landed);
    assert_eq!(normal.tracks[0].pos[1][1], 0.0);
    assert!(fast.tracks[0].pos[1][1] < 0.0 && !fast.tracks[0].landed);
    assert!(directed("end_rod", [0.0, -2.0, 0.0]).tracks[0].pos[1][1] < 0.0);
}
