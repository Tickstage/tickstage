use serde_json::{json, Value};
use std::path::PathBuf;
use studio_core::sim::spawn_count;
use studio_core::{load_scene_file, parse_scene_value, FrameClock, IssueCode, Scene, Simulation};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/core")
}

fn load(name: &str) -> Scene {
    load_scene_file(fixtures().join(name))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .scene
}

fn scene_from(v: Value) -> Scene {
    parse_scene_value(&v)
        .unwrap_or_else(|e| panic!("{e}"))
        .scene
}

fn one_emitter(emitter: Value, duration: u32) -> Scene {
    scene_from(json!({
        "version": 1, "id": "t", "seed": 7, "durationTicks": duration,
        "camera": {"eye": [0, 5, 10], "target": [0, 0, 0], "fov": 60},
        "environment": {"sky": [0.5, 0.6, 0.9], "ground": [0.2, 0.3, 0.2]},
        "blocks": [], "emitters": [emitter]
    }))
}

#[test]
fn valid_fixtures_parse_without_warnings() {
    for name in ["minimal.json", "showcase.json"] {
        let p = load_scene_file(fixtures().join(name)).unwrap();
        assert!(p.warnings.is_empty(), "{name}: {:?}", p.warnings);
    }
}

#[test]
fn invalid_fixtures_report_expected_codes_and_paths() {
    let dir = fixtures().join("invalid");
    let expected: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
    let pairs = |v: &Value| -> Vec<(String, String)> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (
                    i["code"].as_str().unwrap().to_string(),
                    i["path"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let as_pairs = |issues: &[studio_core::Issue]| -> Vec<(String, String)> {
        issues
            .iter()
            .map(|i| (i.code.as_str().to_string(), i.path.clone()))
            .collect()
    };
    let cases = expected.as_object().unwrap();
    assert!(cases.len() >= 12);
    for (file, exp) in cases {
        let result = load_scene_file(dir.join(file));
        let (errors, warnings) = match &result {
            Ok(p) => (Vec::new(), as_pairs(&p.warnings)),
            Err(e) => (as_pairs(&e.errors), as_pairs(&e.warnings)),
        };
        assert_eq!(
            result.is_ok(),
            exp["valid"].as_bool().unwrap(),
            "{file}: {errors:?}"
        );
        for want in pairs(&exp["errors"]) {
            assert!(
                errors.contains(&want),
                "{file}: missing {want:?} in {errors:?}"
            );
        }
        for want in pairs(&exp["warnings"]) {
            assert!(
                warnings.contains(&want),
                "{file}: missing warning {want:?} in {warnings:?}"
            );
        }
    }
}

#[test]
fn golden_state_hashes() {
    let golden: Value =
        serde_json::from_str(&std::fs::read_to_string(fixtures().join("golden.json")).unwrap())
            .unwrap();
    for (name, ticks) in golden["scenes"].as_object().unwrap() {
        let mut sim = Simulation::new(load(name));
        let mut ticks: Vec<(u32, &Value)> = ticks
            .as_object()
            .unwrap()
            .iter()
            .map(|(t, v)| (t.parse().unwrap(), v))
            .collect();
        ticks.sort_by_key(|(t, _)| *t);
        for (t, want) in ticks {
            sim.seek(t).unwrap();
            assert_eq!(
                sim.particles().len() as u64,
                want["particles"].as_u64().unwrap(),
                "{name}@{t}"
            );
            assert_eq!(
                format!("{:016x}", sim.state_hash()),
                want["hash"].as_str().unwrap(),
                "{name}@{t}"
            );
        }
    }
}

#[test]
fn step_seek_and_rewind_are_bit_identical() {
    let scene = load("showcase.json");
    let mut stepped = Simulation::new(scene.clone());
    let mut hashes = vec![stepped.state_hash()];
    while stepped.step() {
        hashes.push(stepped.state_hash());
    }
    let mut seeker = Simulation::new(scene);
    for &t in &[120u32, 37, 160, 0, 99] {
        seeker.seek(t).unwrap();
        assert_eq!(seeker.state_hash(), hashes[t as usize], "seek {t}");
    }
    assert!(seeker.seek(161).is_err());
}

#[test]
fn seed_controls_randomness() {
    let scene = load("showcase.json");
    let run = |seed: u64| {
        let mut s = scene.clone();
        s.seed = seed;
        let mut sim = Simulation::new(s);
        sim.seek(100).unwrap();
        sim.state_hash()
    };
    assert_eq!(run(5), run(5));
    assert_ne!(run(5), run(6));
}

#[test]
fn emitter_with_id_is_stable_under_reordering() {
    let mut scene = load("showcase.json");
    let mut sim = Simulation::new(scene.clone());
    let frame_a = sim.frame_at(60.0).unwrap();
    let ring_a: Vec<_> = frame_a
        .particles
        .iter()
        .filter(|p| p.emitter == 0)
        .map(|p| p.position)
        .collect();
    scene.emitters.reverse();
    let last = scene.emitters.len() as u16 - 1;
    let mut sim = Simulation::new(scene);
    let frame_b = sim.frame_at(60.0).unwrap();
    let ring_b: Vec<_> = frame_b
        .particles
        .iter()
        .filter(|p| p.emitter == last)
        .map(|p| p.position)
        .collect();
    assert!(!ring_a.is_empty());
    assert_eq!(ring_a, ring_b);
}

#[test]
fn frame_rates_agree_at_shared_timestamps() {
    let scene = load("showcase.json");
    let c30 = FrameClock::new(30, scene.duration_ticks).unwrap();
    let c60 = FrameClock::new(60, scene.duration_ticks).unwrap();
    let mut a = Simulation::new(scene.clone());
    let mut b = Simulation::new(scene);
    for i in [0u32, 1, 7, 100, 239, 240] {
        let fa = a.frame_for(&c30, i).unwrap();
        let fb = b.frame_for(&c60, 2 * i).unwrap();
        assert_eq!(fa, fb, "30fps frame {i}");
    }
    assert_eq!(c30.frame_count(), 241);
    assert!(a.frame_for(&c30, 241).is_err());
}

#[test]
fn integer_frame_matches_state_and_interpolates_between() {
    let scene = one_emitter(
        json!({"kind": "ring", "start": 0, "end": 1, "position": [0, 5, 0], "color": [1, 1, 1],
               "count": 4, "radius": 1, "speed": 0.2, "lifetime": 10, "size": 0.1, "gravity": 0,
               "drag": 0, "collide": false}),
        20,
    );
    let mut sim = Simulation::new(scene);
    sim.seek(3).unwrap();
    let state: Vec<[f32; 3]> = sim.particles().iter().map(|p| p.pos.to_f32()).collect();
    let f3 = sim.frame_at(3.0).unwrap();
    assert_eq!(
        f3.particles.iter().map(|p| p.position).collect::<Vec<_>>(),
        state
    );
    // speed 0.2 radial from radius 1: horizontal distance is 1 + 0.2·t
    let f = sim.frame_at(3.5).unwrap();
    for p in &f.particles {
        let r = (p.position[0].powi(2) + p.position[2].powi(2)).sqrt();
        assert!(
            (r - 1.7).abs() < 1e-5 && p.position[1] == 5.0,
            "{:?}",
            p.position
        );
    }
    // lifetime 10: visible on ticks 0..=9 only
    assert_eq!(sim.frame_at(9.9).unwrap().particles.len(), 4);
    assert_eq!(sim.frame_at(10.0).unwrap().particles.len(), 0);
}

#[test]
fn end_is_exclusive_and_fractional_counts_accumulate() {
    let scene = one_emitter(
        json!({"kind": "burst", "start": 5, "end": 15, "position": [0, 5, 0], "color": [1, 1, 1],
               "count": 0.35, "radius": 0, "speed": 0, "lifetime": 100, "size": 0.1, "gravity": 0}),
        40,
    );
    let e = &scene.emitters[0];
    assert_eq!(spawn_count(e, 4), 0);
    assert_eq!(spawn_count(e, 15), 0);
    let total: u32 = (0..40).map(|t| spawn_count(e, t)).sum();
    assert_eq!(total, 3); // floor(10 * 0.35)
    let mut sim = Simulation::new(scene);
    sim.seek(14).unwrap();
    let at14 = sim.particles().len();
    sim.seek(15).unwrap();
    assert_eq!(sim.particles().len(), at14);
    assert_eq!(at14, 3);
}

#[test]
fn gravity_and_drag_follow_documented_step() {
    let scene = one_emitter(
        json!({"kind": "burst", "start": 0, "end": 1, "position": [0, 50, 0], "color": [1, 1, 1],
               "count": 1, "radius": 0, "speed": 0, "lifetime": 200, "size": 0.1,
               "gravity": 0.04, "drag": 0.02, "collide": false}),
        100,
    );
    let mut sim = Simulation::new(scene);
    let (mut y, mut vy) = (50.0f64, 0.0f64);
    for _ in 0..30 {
        sim.step();
        vy -= 0.04;
        y += vy;
        vy *= 0.98;
    }
    assert_eq!(sim.particles()[0].pos.y, y);
}

#[test]
fn particles_rest_on_ground_and_blocks() {
    let mut v = json!({
        "version": 1, "id": "c", "seed": 3, "durationTicks": 120,
        "camera": {"eye": [0, 5, 10], "target": [0, 0, 0], "fov": 60},
        "environment": {"sky": [0.5, 0.6, 0.9], "ground": [0.2, 0.3, 0.2], "groundY": 0},
        "blocks": [{"position": [0, 1, 0], "size": [3, 2, 3], "color": [1, 1, 1]}],
        "emitters": [{"kind": "burst", "start": 0, "end": 20, "position": [0, 6, 0], "color": [1, 1, 1],
                      "count": 20, "radius": 3, "speed": 0.3, "lifetime": 110, "size": 0.1,
                      "gravity": 0.05, "bounce": 0.3}]
    });
    let mut sim = Simulation::new(scene_from(v.clone()));
    sim.seek(110).unwrap();
    let mut on_block = 0;
    for p in sim.particles() {
        assert!(p.pos.y >= 0.0, "below ground: {:?}", p.pos);
        let inside = p.pos.x.abs() < 1.5 && p.pos.z.abs() < 1.5 && p.pos.y < 2.0;
        assert!(!inside, "inside block: {:?}", p.pos);
        if p.pos.x.abs() < 1.5 && p.pos.z.abs() < 1.5 && p.pos.y == 2.0 {
            on_block += 1;
        }
    }
    assert!(on_block > 0);
    v["emitters"][0]["collide"] = json!(false);
    let mut sim = Simulation::new(scene_from(v));
    sim.seek(110).unwrap();
    assert!(sim.particles().iter().any(|p| p.pos.y < 0.0));
}

#[test]
fn attached_trail_follows_display_and_axis_rotates() {
    let scene = scene_from(json!({
        "version": 1, "id": "a", "seed": 1, "durationTicks": 40,
        "camera": {"eye": [0, 5, 10], "target": [0, 0, 0], "fov": 60},
        "environment": {"sky": [0.5, 0.6, 0.9], "ground": [0.2, 0.3, 0.2]},
        "blocks": [],
        "displays": [{"id": "d", "color": [1, 0, 0], "size": [1, 2, 1], "keyframes": [
            {"tick": 0, "translation": [0, 5, 0], "rotation": [0, 0, 0], "scale": [2, 2, 2]},
            {"tick": 20, "translation": [10, 5, 0], "rotation": [0, 0, 90], "scale": [2, 2, 2]}]}],
        "emitters": [
            {"kind": "trail", "start": 0, "end": 40, "attach": "d", "position": [0, 1, 0],
             "color": [1, 1, 1], "count": 1, "radius": 0, "speed": 0, "lifetime": 2, "size": 0.1,
             "gravity": 0, "collide": false},
            {"kind": "ring", "start": 30, "end": 31, "attach": "d", "position": [0, 0, 0],
             "color": [1, 1, 1], "count": 8, "radius": 1, "speed": 0, "lifetime": 5, "size": 0.1,
             "gravity": 0, "collide": false}]
    }));
    let mut sim = Simulation::new(scene);
    let f = sim.frame_at(10.0).unwrap();
    // local [0,1,0] scaled by 2, rotated 45° about Z, plus translation [5,5,0]
    let p = f
        .particles
        .iter()
        .find(|p| p.emitter == 0 && p.age == 0.0)
        .unwrap()
        .position;
    let h = 2.0f32 * std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        (p[0] - (5.0 - h)).abs() < 1e-5 && (p[1] - (5.0 + h)).abs() < 1e-5,
        "{p:?}"
    );
    let d = &f.displays[0];
    assert!(
        (d.model[5] - 2.0 * 2.0 * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5,
        "{:?}",
        d.model
    );
    // at tick 30 rotation is 90° about Z: the ring plane normal is -X, so all ring points share x
    let f = sim.frame_at(30.0).unwrap();
    let ring: Vec<_> = f.particles.iter().filter(|p| p.emitter == 1).collect();
    assert_eq!(ring.len(), 8);
    assert!(ring.iter().all(|p| (p.position[0] - 10.0).abs() < 1e-5));
}

#[test]
fn camera_keyframes_and_frame_json_shape() {
    let mut sim = Simulation::new(load("showcase.json"));
    let f = sim.frame_at_seconds(4.0).unwrap();
    assert_eq!(f.tick, 80.0);
    let json = serde_json::to_value(&f).unwrap();
    for key in [
        "tick",
        "seconds",
        "stateTick",
        "camera",
        "environment",
        "displays",
        "particles",
    ] {
        assert!(json.get(key).is_some(), "missing {key}");
    }
    assert_eq!(json["camera"]["fov"].as_f64().unwrap(), 52.5);
    assert!(json["environment"].get("groundY").is_some());
    assert!(json["displays"][0].get("model").is_some());
    assert!(sim.frame_at(-0.1).is_err());
    assert!(sim.frame_at(160.01).is_err());
}

#[test]
fn spawned_count_never_exceeds_peak_estimate() {
    let scene = load("showcase.json");
    let estimate = scene.peak_particle_estimate();
    let mut sim = Simulation::new(scene);
    let mut peak = 0;
    loop {
        peak = peak.max(sim.particles().len());
        if !sim.step() {
            break;
        }
    }
    assert!(
        peak as f64 <= estimate + 8.0,
        "peak {peak} estimate {estimate}"
    );
}

#[test]
fn rejects_unsupported_version_cleanly() {
    let err = parse_scene_value(&json!({"version": 3})).unwrap_err();
    assert_eq!(err.errors.len(), 1);
    assert!(err.has_code(IssueCode::UnsupportedVersion));
}

#[test]
fn ring_basis_convention_and_spin_direction() {
    // axis +Y: θ=0 → +X, θ=90° → −Z (right-handed about +Y)
    let scene = one_emitter(
        json!({"kind": "ring", "start": 0, "end": 2, "position": [0, 5, 0], "color": [1, 1, 1],
               "count": 4, "radius": 2, "speed": 0, "lifetime": 5, "size": 0.1, "gravity": 0,
               "collide": false, "spin": 5}),
        10,
    );
    let mut sim = Simulation::new(scene);
    let f = sim.frame_at(0.0).unwrap();
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
    assert!(
        close(f.particles[0].position, [2.0, 5.0, 0.0]),
        "{:?}",
        f.particles[0].position
    );
    assert!(
        close(f.particles[1].position, [0.0, 5.0, -2.0]),
        "{:?}",
        f.particles[1].position
    );
    // spin 5 turns/s = 90° per tick: tick 1's first particle sits at θ=90°
    let f = sim.frame_at(1.0).unwrap();
    let first_new = f.particles.iter().find(|p| p.age == 0.0).unwrap();
    assert!(
        close(first_new.position, [0.0, 5.0, -2.0]),
        "{:?}",
        first_new.position
    );
}

#[test]
fn attached_ring_phase_follows_display_rotation_continuously() {
    let scene = scene_from(json!({
        "version": 1, "id": "r", "seed": 1, "durationTicks": 40,
        "camera": {"eye": [0, 5, 10], "target": [0, 0, 0], "fov": 60},
        "environment": {"sky": [0.5, 0.6, 0.9], "ground": [0.2, 0.3, 0.2]},
        "blocks": [],
        "displays": [{"id": "d", "color": [1, 0, 0], "keyframes": [
            {"tick": 0, "translation": [0, 5, 0], "rotation": [0, 0, 0]},
            {"tick": 36, "translation": [0, 5, 0], "rotation": [0, 0, 180]}]}],
        "emitters": [{"kind": "ring", "start": 0, "end": 37, "attach": "d", "position": [0, 0, 0],
            "color": [1, 1, 1], "count": 1, "radius": 1, "speed": 0, "lifetime": 1, "size": 0.1,
            "gravity": 0, "collide": false}]
    }));
    let mut sim = Simulation::new(scene);
    for t in 0..=36u32 {
        let f = sim.frame_at(f64::from(t)).unwrap();
        let p = f.particles[0].position;
        // local θ=0 point (1,0,0) rotated by t·5° about Z
        let a = (f64::from(t) * 5.0).to_radians();
        let want = [a.cos() as f32, 5.0 + a.sin() as f32, 0.0];
        assert!(
            p.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-5),
            "t={t} {p:?} vs {want:?}"
        );
    }
}

#[test]
fn collision_work_is_bounded() {
    let blocks: Vec<Value> = (0..1000)
        .map(|i| json!({"position": [i as f64 * 0.01, 10, 0], "size": [20, 20, 20], "color": [1, 1, 1]}))
        .collect();
    let mut v = json!({
        "version": 1, "id": "w", "seed": 1, "durationTicks": 200,
        "camera": {"eye": [0, 5, 10], "target": [0, 0, 0], "fov": 60},
        "environment": {"sky": [0.5, 0.6, 0.9], "ground": [0.2, 0.3, 0.2]},
        "blocks": blocks,
        "emitters": [{"kind": "burst", "start": 0, "end": 200, "position": [0, 30, 0], "color": [1, 1, 1],
            "count": 900, "radius": 1, "speed": 0.1, "lifetime": 200, "size": 0.1, "gravity": 0.01}]
    });
    let err = parse_scene_value(&v).unwrap_err();
    assert!(
        err.errors
            .iter()
            .any(|e| e.code == IssueCode::LimitExceeded && e.path == "blocks"),
        "{err}"
    );
    v["emitters"][0]["collide"] = json!(false);
    assert!(parse_scene_value(&v).is_ok());
}
