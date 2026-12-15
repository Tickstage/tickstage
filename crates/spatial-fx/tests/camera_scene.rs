mod common;

use common::{assert_valid, decal, scene_path, SCENES};
use serde_json::json;
use studio_spatial_fx::camera::sample_camera_effects;
use studio_spatial_fx::{
    CameraEffectConfig, CameraLimits, FlatGround, FxErrorCode, FxEventKind, FxScene, FxTimeline,
    Ground, Vec3, ViewContext,
};

fn effect(v: serde_json::Value) -> CameraEffectConfig {
    let c: CameraEffectConfig = serde_json::from_value(v).unwrap();
    c.validate("fx").unwrap();
    c
}

fn shake(id: &str, observer: &str, amp: f64) -> CameraEffectConfig {
    effect(
        json!({"id": id, "observer": observer, "startTick": 10, "seed": 5,
        "effect": {"kind": "shake", "durationTicks": 20, "amplitude": amp, "rotationDeg": 2.0, "frequencyHz": 10}}),
    )
}

#[test]
fn camera_effects_only_touch_their_observer() {
    let fx = vec![
        shake("s", "alice", 0.3),
        effect(
            json!({"id": "f", "observer": "alice", "startTick": 10, "effect": {"kind": "flash", "alpha": 0.7, "releaseTicks": 5}}),
        ),
        effect(
            json!({"id": "p", "observer": "alice", "startTick": 10, "effect": {"kind": "fovPunch", "deltaDeg": 8, "releaseTicks": 6}}),
        ),
        effect(
            json!({"id": "v", "observer": "alice", "startTick": 10, "effect": {"kind": "vignette", "intensity": 0.6, "releaseTicks": 6}}),
        ),
    ];
    let lim = CameraLimits::default();
    for t in [10.5, 12.0, 15.0] {
        let (c, o) = sample_camera_effects(&fx, "alice", None, t, &lim);
        assert!(!c.is_identity() && !o.is_identity(), "t {t}");
        let (c, o) = sample_camera_effects(&fx, "bob", None, t, &lim);
        assert!(c.is_identity() && o.is_identity(), "bob untouched at {t}");
    }
    // 结束后严格归零。
    for t in [9.999, 30.0, 31.0, 1e6, f64::NAN] {
        let (c, o) = sample_camera_effects(&fx, "alice", None, t, &lim);
        assert!(c.is_identity() && o.is_identity(), "t {t}: {c:?} {o:?}");
    }
}

#[test]
fn shake_is_continuous_deterministic_and_capped() {
    let lim = CameraLimits::default();
    let one = vec![shake("a", "p", 0.3)];
    let mut prev = None;
    let mut t = 10.0;
    while t < 30.0 {
        let (c, _) = sample_camera_effects(&one, "p", None, t, &lim);
        if let Some(p) = prev {
            let p: [f64; 3] = p;
            let d: f64 = (0..3).map(|i| (c.translation[i] - p[i]).abs()).sum();
            // 值噪声导数有界：amp × 2 × 1.5 × (2·Hz/20) × dt × 3 轴 ≈ 0.027（dt = 0.01）。
            assert!(d < 0.03, "jump at {t}: {d}");
        }
        prev = Some(c.translation);
        // 纯函数：再求一次完全相同。
        assert_eq!(c, sample_camera_effects(&one, "p", None, t, &lim).0);
        t += 0.01;
    }
    // 十个震动叠加也不超过上限。
    let many: Vec<_> = (0..10).map(|i| shake(&format!("s{i}"), "p", 4.0)).collect();
    for k in 0..200 {
        let (c, _) = sample_camera_effects(&many, "p", None, 10.0 + k as f64 * 0.1, &lim);
        let l = Vec3::from_array(c.translation).length();
        assert!(l <= lim.max_translation + 1e-12, "{l}");
        assert!(c
            .rotation_deg
            .iter()
            .all(|r| r.abs() <= lim.max_rotation_deg + 1e-12));
    }
    let fov: Vec<_> = (0..10)
        .map(|i| effect(json!({"id": format!("p{i}"), "observer": "p", "startTick": 0, "effect": {"kind": "fovPunch", "deltaDeg": 20, "holdTicks": 5, "releaseTicks": 5}})))
        .collect();
    let (c, _) = sample_camera_effects(&fov, "p", None, 3.0, &lim);
    assert_eq!(c.fov_delta_deg, lim.max_fov_delta_deg);
}

#[test]
fn cancel_and_distance_falloff() {
    let lim = CameraLimits::default();
    let mut s = shake("a", "p", 0.3);
    s.cancel_tick = Some(14.0);
    s.cancel_release_ticks = 2.0;
    assert_eq!(s.end_tick(), 16.0);
    assert!(s.weight(15.0, None) > 0.0);
    assert_eq!(s.weight(16.0, None), 0.0);
    assert!(sample_camera_effects([&s], "p", None, 16.0, &lim)
        .0
        .is_identity());

    let far = effect(
        json!({"id": "x", "observer": "p", "startTick": 0, "source": [0, 0, 0], "falloffRadius": 10,
        "effect": {"kind": "flash", "alpha": 1.0, "holdTicks": 10, "releaseTicks": 1}}),
    );
    assert!(far.weight(5.0, Some(Vec3::new(2.0, 0.0, 0.0))) > 0.7);
    assert_eq!(far.weight(5.0, Some(Vec3::new(12.0, 0.0, 0.0))), 0.0);
}

#[test]
fn flash_composition_is_order_independent() {
    let lim = CameraLimits::default();
    let a = effect(
        json!({"id": "a", "observer": "p", "startTick": 0, "effect": {"kind": "flash", "color": [1, 0, 0], "alpha": 0.5, "holdTicks": 9, "releaseTicks": 1}}),
    );
    let b = effect(
        json!({"id": "b", "observer": "p", "startTick": 1, "effect": {"kind": "flash", "color": [0, 0, 1], "alpha": 0.5, "holdTicks": 9, "releaseTicks": 1}}),
    );
    let (_, o1) = sample_camera_effects([&a, &b], "p", None, 5.0, &lim);
    let (_, o2) = sample_camera_effects([&b, &a], "p", None, 5.0, &lim);
    assert_eq!(o1, o2);
    assert!((o1.flash[3] - 0.75).abs() < 1e-12);
}

// ---------------------------------------------------------------------------
// 场景 / 时间轴
// ---------------------------------------------------------------------------

fn load(name: &str) -> FxScene {
    FxScene::from_json(&std::fs::read_to_string(scene_path(name)).unwrap())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn sample_scenes_parse_roundtrip_and_produce_valid_meshes() {
    for name in SCENES {
        let scene = load(name);
        let again = FxScene::from_json(&serde_json::to_string(&scene).unwrap()).unwrap();
        assert_eq!(scene, again, "{name} round-trip");
        let tl = FxTimeline::from_scene(&scene).unwrap();
        let ground: Box<dyn Ground + Send + Sync> = scene.ground.as_ref().unwrap().build();
        let mut nonempty = 0;
        let mut t = -2.0;
        while t <= scene.duration_ticks + 2.0 {
            for o in &scene.observers {
                let f = tl.evaluate(
                    t,
                    &ViewContext {
                        observer_id: &o.id,
                        eye: Some(Vec3::from_array(o.eye)),
                    },
                    ground.as_ref(),
                );
                assert_valid(&f.meshes);
                assert!(f
                    .diagnostics
                    .iter()
                    .all(|d| d.code != "decal_dropped_budget"));
                for w in f.meshes.windows(2) {
                    assert!(w[0].hints.sort_order <= w[1].hints.sort_order);
                }
                if !f.meshes.is_empty() {
                    nonempty += 1;
                }
            }
            t += 0.5;
        }
        assert!(nonempty > 10, "{name} shows something");
    }
}

/// 退场无残留：所有实例结束后，每位观察者的输出为空且镜头严格恒等。
#[test]
fn scenes_end_with_no_residue() {
    for name in SCENES {
        let scene = load(name);
        let tl = FxTimeline::from_scene(&scene).unwrap();
        let ground = scene.ground.as_ref().unwrap().build();
        let quiet = tl.quiet_after();
        for t in [quiet, quiet + 0.001, quiet + 500.0] {
            for o in &scene.observers {
                let f = tl.evaluate(
                    t,
                    &ViewContext {
                        observer_id: &o.id,
                        eye: Some(Vec3::from_array(o.eye)),
                    },
                    ground.as_ref(),
                );
                assert!(
                    f.is_empty(),
                    "{name} residue at {t}: {} meshes",
                    f.meshes.len()
                );
                assert_eq!(f.vertex_count, 0);
            }
        }
        // 每个贴花都有到期事件，每个拖尾都有消失事件。
        let ev = tl.events_between(-1.0, quiet + 1.0);
        for d in &scene.decals {
            let expected = if d.cancel_tick.is_some_and(|c| c <= d.spawn_tick) {
                0
            } else {
                1
            };
            assert_eq!(
                ev.iter()
                    .filter(|e| e.source_id == d.id && e.kind == FxEventKind::DecalExpired)
                    .count(),
                expected
            );
        }
        for r in &scene.ribbons {
            assert_eq!(
                ev.iter()
                    .filter(|e| e.source_id == r.id && e.kind == FxEventKind::RibbonExpired)
                    .count(),
                1
            );
        }
    }
}

/// 事件按 (from, to] 切片：任意步长切分时间都恰好得到同一组事件，向后跳不产生事件。
#[test]
fn events_are_exactly_once_for_any_step_size() {
    let scene = load("astrolabe");
    let tl = FxTimeline::from_scene(&scene).unwrap();
    let all = tl.events_between(-1.0, 1000.0);
    assert!(all
        .iter()
        .any(|e| e.kind == FxEventKind::DecalChargeComplete
            && e.source_id == "orbit-ring"
            && e.tick == 40.0));
    assert!(all
        .iter()
        .any(|e| e.kind == FxEventKind::DecalCancelled && e.source_id == "pole-star"));
    assert!(!all
        .iter()
        .any(|e| e.kind == FxEventKind::DecalChargeComplete && e.source_id == "pole-star"));
    for step in [1.0f64, 0.37, 7.0, 0.05, 50.0] {
        let mut got = Vec::new();
        let mut t: f64 = -1.0;
        while t < 1000.0 {
            let next = (t + step).min(1000.0);
            got.extend(tl.events_between(t, next));
            t = next;
        }
        assert_eq!(got, all, "step {step}");
    }
    assert!(tl.events_between(50.0, 20.0).is_empty());
    assert!(tl.events_between(20.0, 20.0).is_empty());
}

#[test]
fn runtime_cancel_and_record_api() {
    let mut tl = FxTimeline::new();
    tl.add_decal(decal(
        json!({"id": "warn", "shape": {"kind": "circle", "radius": 2}}),
    ))
    .unwrap();
    assert_eq!(
        tl.add_decal(decal(
            json!({"id": "warn", "shape": {"kind": "circle", "radius": 2}})
        ))
        .unwrap_err()
        .code,
        FxErrorCode::DuplicateId
    );
    tl.cancel_decal("warn", 12.0).unwrap();
    tl.cancel_decal("warn", 15.0).unwrap(); // 以最早为准
    assert_eq!(tl.decals()[0].cancel_tick, Some(12.0));
    assert_eq!(
        tl.cancel_decal("nope", 1.0).unwrap_err().code,
        FxErrorCode::UnknownReference
    );
    assert_eq!(
        tl.cancel_decal("warn", f64::NAN).unwrap_err().code,
        FxErrorCode::NotFinite
    );

    let r: studio_spatial_fx::RibbonConfig = serde_json::from_value(json!({
        "id": "blade", "motion": {"kind": "keyframes"}, "style": {"lifetimeTicks": 5}
    }))
    .unwrap();
    tl.add_ribbon(r).unwrap();
    for k in 0..10 {
        let a = Vec3::new(k as f64 * 0.5, 1.0, 0.0);
        tl.record_anchor("blade", k as f64, a, a + Vec3::new(0.0, 1.0, 0.0))
            .unwrap();
    }
    assert_eq!(
        tl.record_anchor(
            "blade",
            11.0,
            Vec3::new(f64::INFINITY, 0.0, 0.0),
            Vec3::ZERO
        )
        .unwrap_err()
        .code,
        FxErrorCode::NotFinite
    );
    tl.mark_ribbon_break("blade", 6.0).unwrap();
    let g = FlatGround { y: 0.0 };
    let view = ViewContext {
        observer_id: "any",
        eye: None,
    };
    let f = tl.evaluate(8.0, &view, &g);
    assert_valid(&f.meshes);
    assert!(f.meshes.iter().any(|m| m.source_id == "blade"));
    tl.stop_ribbon("blade", 8.0).unwrap();
    assert!(tl
        .evaluate(13.0, &view, &g)
        .meshes
        .iter()
        .all(|m| m.source_id != "blade"));
    assert!(tl.evaluate(f64::NAN, &view, &g).is_empty());

    let q = tl.quiet_after();
    tl.prune_before(q + 1.0);
    assert!(tl.decals().is_empty() && tl.ribbon_configs().count() == 0);
}

#[test]
fn visibility_is_per_observer() {
    let scene = load("echo-array");
    let tl = FxTimeline::from_scene(&scene).unwrap();
    let g = scene.ground.as_ref().unwrap().build();
    let at = |who: &str| {
        tl.evaluate(
            20.0,
            &ViewContext {
                observer_id: who,
                eye: None,
            },
            g.as_ref(),
        )
    };
    let caster = at("caster");
    let other = at("bystander");
    assert!(caster.meshes.iter().any(|m| m.source_id == "echo-node"));
    assert!(!other.meshes.iter().any(|m| m.source_id == "echo-node"));
    let c = tl.evaluate(
        29.0,
        &ViewContext {
            observer_id: "caster",
            eye: None,
        },
        g.as_ref(),
    );
    let b = tl.evaluate(
        29.0,
        &ViewContext {
            observer_id: "bystander",
            eye: None,
        },
        g.as_ref(),
    );
    assert!(c.overlay.flash[3] > 0.0 && !c.camera.is_identity());
    assert!(b.overlay.is_identity() && b.camera.is_identity());
}

#[test]
fn frame_budget_coarsens_then_drops_whole_decals() {
    let mut tl = FxTimeline::new();
    tl.budget.max_vertices = 60_000;
    for i in 0..40 {
        tl.add_decal(decal(json!({"id": format!("d{i}"), "position": [i as f64 * 3.0, 0, 0],
            "shape": {"kind": "circle", "radius": 12.0}, "projection": {"maxEdge": 0.1, "chordTolerance": 0.002}})))
            .unwrap();
    }
    let g = FlatGround { y: 0.0 };
    let f = tl.evaluate(
        25.0,
        &ViewContext {
            observer_id: "p",
            eye: None,
        },
        &g,
    );
    assert!(f.vertex_count <= 60_000, "{}", f.vertex_count);
    assert!(f.decal_quality > 1.0);
    assert!(f
        .diagnostics
        .iter()
        .any(|d| d.code == "decal_quality_reduced"));
    assert_valid(&f.meshes);
    // 保留下来的每个贴花都是完整形状（不截断）。
    let want = std::f64::consts::PI * 144.0;
    for m in f
        .meshes
        .iter()
        .filter(|m| m.layer == studio_spatial_fx::MeshLayer::DecalFill)
    {
        let a = m.projected_area_xz();
        assert!((a - want).abs() / want < 0.05, "{}: {a}", m.source_id);
    }
}

#[test]
fn malformed_input_is_rejected_with_codes() {
    let base = std::fs::read_to_string(scene_path("astrolabe")).unwrap();
    let edit = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&base).unwrap();
        f(&mut v);
        FxScene::from_json(&v.to_string()).unwrap_err()
    };
    type Edit = Box<dyn Fn(&mut serde_json::Value)>;
    let cases: Vec<(FxErrorCode, Edit)> = vec![
        (
            FxErrorCode::UnsupportedVersion,
            Box::new(|v| v["version"] = json!(2)),
        ),
        (
            FxErrorCode::UnsupportedVersion,
            Box::new(|v| v["version"] = json!("1")),
        ),
        (
            FxErrorCode::UnsupportedFormat,
            Box::new(|v| v["format"] = json!("other")),
        ),
        (
            FxErrorCode::InvalidJson,
            Box::new(|v| v["decals"][0]["shape"]["radiuss"] = json!(1)),
        ),
        (
            FxErrorCode::InvalidJson,
            Box::new(|v| v["surprise"] = json!(true)),
        ),
        (
            FxErrorCode::OutOfRange,
            Box::new(|v| v["decals"][3]["shape"]["radius"] = json!(-1)),
        ),
        (
            FxErrorCode::OutOfRange,
            Box::new(|v| v["decals"][3]["shape"]["radius"] = json!(1e9)),
        ),
        (
            FxErrorCode::InvalidOrder,
            Box::new(|v| v["decals"][0]["shape"]["innerRadius"] = json!(9)),
        ),
        (
            FxErrorCode::OutOfRange,
            Box::new(|v| v["decals"][0]["style"]["fillColor"] = json!([1, 1, 1, 2])),
        ),
        (
            FxErrorCode::OutOfRange,
            Box::new(|v| v["decals"][2]["style"]["progressMode"] = json!("sweep")),
        ),
        (
            FxErrorCode::Degenerate,
            Box::new(|v| v["decals"][3]["style"]["outlineWidth"] = json!(5)),
        ),
        (
            FxErrorCode::DuplicateId,
            Box::new(|v| v["decals"][1]["id"] = json!("orbit-ring")),
        ),
        (
            FxErrorCode::UnknownReference,
            Box::new(|v| v["cameraEffects"][0]["observer"] = json!("ghost")),
        ),
        (
            FxErrorCode::OutOfRange,
            Box::new(|v| v["decals"][0]["projection"] = json!({"maxEdge": 0})),
        ),
        (
            FxErrorCode::OutOfRange,
            Box::new(|v| v["cameraEffects"][2]["effect"]["amplitude"] = json!(99)),
        ),
        (
            FxErrorCode::Degenerate,
            Box::new(|v| v["decals"][0]["timing"] = json!({"chargeTicks": 0, "fadeOutTicks": 0})),
        ),
        (
            FxErrorCode::OutOfRange,
            Box::new(|v| v["ground"]["regions"][0]["top"] = json!(1e7)),
        ),
        (
            FxErrorCode::Degenerate,
            Box::new(|v| v["observers"][0]["target"] = v["observers"][0]["eye"].clone()),
        ),
    ];
    for (i, (code, f)) in cases.iter().enumerate() {
        let e = edit(f.as_ref());
        assert_eq!(e.code, *code, "case {i}: {e}");
    }
    assert_eq!(
        FxScene::from_json("{nope").unwrap_err().code,
        FxErrorCode::InvalidJson
    );

    let rb = std::fs::read_to_string(scene_path("light-ribbon")).unwrap();
    let edit_r = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&rb).unwrap();
        f(&mut v);
        FxScene::from_json(&v.to_string()).unwrap_err().code
    };
    assert_eq!(
        edit_r(&|v| v["ribbons"][0]["style"]["samplesPerTick"] = json!(0)),
        FxErrorCode::OutOfRange
    );
    assert_eq!(
        edit_r(&|v| v["ribbons"][0]["style"]["lifetimeTicks"] = json!(0)),
        FxErrorCode::OutOfRange
    );
    assert_eq!(
        edit_r(&|v| v["ribbons"][0]["style"]["maxSubdivisions"] = json!(100000)),
        FxErrorCode::OutOfRange
    );
    assert_eq!(
        edit_r(&|v| v["ribbons"][1]["motion"]["keys"][3]["tick"] = json!(5)),
        FxErrorCode::InvalidOrder
    );
    assert_eq!(
        edit_r(&|v| v["ribbons"][0]["motion"]["axis"] = json!([0, 0, 0])),
        FxErrorCode::Degenerate
    );
    assert_eq!(
        edit_r(&|v| v["ribbons"][0]["motion"]["endTick"] = json!(1)),
        FxErrorCode::InvalidOrder
    );
    assert_eq!(
        edit_r(&|v| v["ribbons"][0]["style"]["gradient"] = json!([])),
        FxErrorCode::OutOfRange
    );

    // Rust API 直接构造的 NaN。
    let mut d = decal(json!({"shape": {"kind": "circle", "radius": 2}}));
    d.shape = studio_spatial_fx::DecalShape::Circle { radius: f64::NAN };
    assert_eq!(d.validate("d").unwrap_err().code, FxErrorCode::NotFinite);
    d.shape = studio_spatial_fx::DecalShape::Circle { radius: 2.0 };
    d.position = [0.0, f64::INFINITY, 0.0];
    assert_eq!(d.validate("d").unwrap_err().code, FxErrorCode::NotFinite);
    let mut tl = FxTimeline::new();
    assert_eq!(tl.add_decal(d).unwrap_err().code, FxErrorCode::NotFinite);
}

/// 整帧求值（贴花 + 拖尾 + 镜头）与求值顺序无关：乱序跳帧与全新实例逐项相等。
#[test]
fn whole_frame_is_independent_of_evaluation_history() {
    for name in SCENES {
        let scene = load(name);
        let tl = FxTimeline::from_scene(&scene).unwrap();
        let g = scene.ground.as_ref().unwrap().build();
        let o = &scene.observers[0];
        let view = ViewContext {
            observer_id: &o.id,
            eye: Some(Vec3::from_array(o.eye)),
        };
        let order = [
            50.0, 20.0, 50.0, 3.7, 41.25, 0.0, 29.5, 29.5, 12.0, 70.0, 20.0,
        ];
        let seq: Vec<_> = order
            .iter()
            .map(|&t| tl.evaluate(t, &view, g.as_ref()))
            .collect();
        for (t, f) in order.iter().zip(seq) {
            let fresh = FxTimeline::from_scene(&scene).unwrap();
            assert_eq!(f, fresh.evaluate(*t, &view, g.as_ref()), "{name} t={t}");
        }
    }
}

#[test]
fn custom_anchor_source_and_ribbon_budget() {
    struct Spin;
    impl studio_spatial_fx::AnchorSource for Spin {
        fn sample(&self, t: f64) -> Option<studio_spatial_fx::AnchorPair> {
            let a = t * 0.4;
            Some(studio_spatial_fx::AnchorPair {
                a: Vec3::new(a.cos(), 1.0, a.sin()),
                b: Vec3::new(2.0 * a.cos(), 1.2, 2.0 * a.sin()),
            })
        }
        fn window(&self) -> Option<(f64, f64)> {
            Some((0.0, 30.0))
        }
    }
    let cfg: studio_spatial_fx::RibbonConfig = serde_json::from_value(json!({
        "id": "bone", "motion": {"kind": "keyframes"}, "style": {"lifetimeTicks": 10}
    }))
    .unwrap();
    let mut tl = FxTimeline::new();
    tl.add_ribbon_with_source(cfg.clone(), Box::new(Spin))
        .unwrap();
    let g = FlatGround { y: 0.0 };
    let view = ViewContext {
        observer_id: "p",
        eye: None,
    };
    let f = tl.evaluate(15.0, &view, &g);
    assert_valid(&f.meshes);
    assert_eq!(f.meshes.len(), 1);
    assert_eq!(tl.quiet_after(), 40.0);

    tl.budget.max_vertices = 64;
    let f = tl.evaluate(15.0, &view, &g);
    assert!(f.meshes.is_empty() && f.vertex_count <= 64);
    assert!(f
        .diagnostics
        .iter()
        .any(|d| d.code == "ribbon_dropped_budget"));
}
