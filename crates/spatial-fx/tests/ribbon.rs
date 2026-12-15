mod common;

use common::{assert_valid, ribbon};
use serde_json::json;
use studio_spatial_fx::ribbon::Interpolation;
use studio_spatial_fx::{build_ribbon_mesh, AnchorPair, AnchorSource, FxMesh, KeyTrack, Vec3};

fn sweep(deg_per_tick: f64, max_seg: f64) -> studio_spatial_fx::RibbonConfig {
    ribbon(json!({
        "id": "sweep",
        "motion": {"kind": "orbit", "center": [0, 1, 0], "startTick": 0, "endTick": 40,
                   "degPerTick": deg_per_tick, "radiusA": 1.0, "radiusB": 3.0},
        "style": {"lifetimeTicks": 6, "samplesPerTick": 2, "maxSegmentLength": max_seg, "maxSubdivisions": 64,
                  "widthStart": 1.0, "widthEnd": 1.0}
    }))
}

fn build(cfg: &studio_spatial_fx::RibbonConfig, src: &dyn AnchorSource, t: f64) -> Option<FxMesh> {
    build_ribbon_mesh(cfg, src, t, Some(Vec3::new(0.0, 8.0, 8.0)), 4096).0
}

/// 两挂点组成连续宽带：面积 ≈ 圆环扇区面积。快速挥动（每 tick 120°）也沿真实圆弧细分，不出折线。
#[test]
fn fast_two_anchor_sweep_follows_true_arc() {
    let cfg = sweep(120.0, 0.2);
    let src = cfg.build_source();
    let m = build(&cfg, src.as_ref(), 20.0).expect("mesh");
    assert_valid(std::slice::from_ref(&m));
    // 每个顶点都在真实圆上（半径 1 或 3），而不是弦上。
    for i in 0..m.vertices.len() as u32 {
        let p = m.pos(i);
        let r = (p.x.powi(2) + p.z.powi(2)).sqrt();
        assert!(
            (r - 1.0).abs() < 1e-4 || (r - 3.0).abs() < 1e-4,
            "vertex off arc: r = {r}"
        );
    }
    // 外缘（奇数下标 = b 挂点）相邻点间距不超过 maxSegmentLength（细分生效）。
    for i in (1..m.vertices.len() as u32 - 2).step_by(2) {
        let d = m.pos(i).distance(m.pos(i + 2));
        assert!(d <= 0.2 * 1.02, "segment {d}");
    }
    // 6 tick × 120° = 720°：两圈环带，面积 = 2 × π(9 - 1)，扣除弦误差。
    let want = 2.0 * std::f64::consts::PI * 8.0;
    let area = m.projected_area_xz();
    assert!((area - want).abs() / want < 0.01, "{area} vs {want}");
}

/// 网格只依赖 t：任意顺序、任意跳帧、向后跳都与全新求值逐字节一致。
#[test]
fn any_seek_order_gives_identical_mesh() {
    let cfg = sweep(75.0, 0.25);
    let src = cfg.build_source();
    let fresh = |t: f64| build(&cfg, cfg.build_source().as_ref(), t);
    let mut seq = Vec::new();
    for t in [50.0, 20.0, 50.0, 3.7, 20.0, 19.95, 21.3, 0.0, 39.99] {
        seq.push((t, build(&cfg, src.as_ref(), t)));
    }
    for (t, m) in seq {
        assert_eq!(m, fresh(t), "t = {t}");
    }
    // 渲染帧率无关：每帧 1/60 秒逐帧推进 vs 直接跳到同一时刻。
    let mut last = None;
    let mut t = 0.0;
    while t < 12.0 {
        last = build(&cfg, src.as_ref(), t);
        t += 20.0 / 60.0;
    }
    assert_eq!(last, fresh(t - 20.0 / 60.0));
}

/// 网格采样点对齐绝对时间：同一个历史采样时刻在不同帧里的世界位置不变（带子不游动）。
#[test]
fn grid_samples_are_pinned_in_world() {
    let cfg = ribbon(json!({
        "id": "pin", "mode": "twoAnchor",
        "motion": {"kind": "orbit", "center": [0, 0, 0], "startTick": 0, "endTick": 100, "degPerTick": 10, "radiusA": 1, "radiusB": 2},
        "style": {"lifetimeTicks": 10, "samplesPerTick": 2, "maxSegmentLength": 50, "uvMode": "world", "uvTicksPerRepeat": 1000, "widthEnd": 1.0}
    }));
    let src = cfg.build_source();
    let a = build(&cfg, src.as_ref(), 30.3).unwrap();
    let b = build(&cfg, src.as_ref(), 33.8).unwrap();
    // 时刻 28.0 的采样在两帧中都存在（world uv 的 v = 28/1000）。
    let find = |m: &FxMesh| {
        (0..m.vertices.len() as u32)
            .find(|&i| (m.vertices[i as usize].uv[1] - 0.028).abs() < 1e-7)
            .map(|i| m.pos(i))
    };
    assert_eq!(
        find(&a).expect("sample 28 in a"),
        find(&b).expect("sample 28 in b")
    );
}

#[test]
fn lifetime_tail_and_stop_leave_no_residue() {
    let mut cfg = sweep(30.0, 0.25);
    cfg.stop_tick = Some(15.0);
    let src = cfg.build_source();
    assert!(
        build(&cfg, src.as_ref(), -1.0).is_none(),
        "nothing before start"
    );
    assert!(build(&cfg, src.as_ref(), 20.9).is_some(), "still fading");
    assert!(
        build(&cfg, src.as_ref(), 21.0).is_none(),
        "gone at stop + lifetime"
    );
    assert!(build(&cfg, src.as_ref(), 1e7).is_none());
    assert_eq!(cfg.end_tick(src.as_ref()), Some(21.0));
    // 停止后头部不再前进：t=17 时最新采样就是 t=15 的位置。
    let m = build(&cfg, src.as_ref(), 17.0).unwrap();
    let head = m
        .vertices
        .iter()
        .map(|v| v.uv[1])
        .fold(f32::INFINITY, f32::min);
    assert!(
        (head - 2.0 / 6.0).abs() < 1e-6,
        "head age = (17-15)/6, got {head}"
    );
    // 尾部精确裁在 t - lifetime：最老点的归一化年龄 = 1。
    let m = build(&cfg, src.as_ref(), 12.3).unwrap();
    let tail = m.vertices.iter().map(|v| v.uv[1]).fold(0.0f32, f32::max);
    assert!((tail - 1.0).abs() < 1e-6);
}

fn comet(extra_break: bool) -> studio_spatial_fx::RibbonConfig {
    ribbon(json!({
        "id": "comet", "mode": "billboard",
        "motion": {"kind": "keyframes", "keys": [
            {"tick": 0, "a": [0, 1, 0]}, {"tick": 2, "a": [1, 1.5, 0]}, {"tick": 4, "a": [2, 1, 0]},
            {"tick": 6, "a": [9, 1, 0], "break": extra_break}, {"tick": 8, "a": [10, 1.5, 0]}, {"tick": 10, "a": [11, 1, 0]}
        ]},
        "style": {"lifetimeTicks": 20, "samplesPerTick": 4, "width": 0.4, "widthEnd": 1.0, "breakSpeed": 0, "maxSegmentLength": 0.3}
    }))
}

fn max_edge(m: &FxMesh) -> f64 {
    m.indices
        .chunks_exact(3)
        .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
        .map(|(a, b)| m.pos(a).distance(m.pos(b)))
        .fold(0.0, f64::max)
}

/// 断开：断点两侧没有任何跨接三角形。
#[test]
fn break_splits_strip_without_bridging() {
    let cfg = comet(true);
    let src = cfg.build_source();
    let (m, stats) = build_ribbon_mesh(
        &cfg,
        src.as_ref(),
        10.0,
        Some(Vec3::new(5.0, 3.0, 10.0)),
        4096,
    );
    let m = m.unwrap();
    assert_valid(std::slice::from_ref(&m));
    assert_eq!(stats.runs, 2);
    assert!(
        max_edge(&m) < 1.0,
        "no triangle spans the 7-block gap: {}",
        max_edge(&m)
    );
    // 断开区间内采样为空。
    assert!(src.sample(5.0).is_none());
    assert!(src.sample(4.0).is_some() && src.sample(6.0).is_some());

    // 没有显式断点时，用速度阈值同样能切断瞬移。
    let mut cfg2 = comet(false);
    cfg2.style.break_speed = 2.0;
    let src2 = cfg2.build_source();
    let (m2, stats2) = build_ribbon_mesh(
        &cfg2,
        src2.as_ref(),
        10.0,
        Some(Vec3::new(5.0, 3.0, 10.0)),
        4096,
    );
    assert!(stats2.speed_breaks >= 1 && stats2.runs >= 2);
    assert!(max_edge(&m2.unwrap()) < 1.5);
}

/// 单轨迹模式：带面始终朝向观察者相机，不同观察者得到不同朝向。
#[test]
fn billboard_faces_each_observer() {
    let cfg = comet(true);
    let src = cfg.build_source();
    for eye in [
        Vec3::new(5.0, 3.0, 10.0),
        Vec3::new(5.0, 12.0, 0.5),
        Vec3::new(-6.0, 1.0, -4.0),
    ] {
        let (m, _) = build_ribbon_mesh(&cfg, src.as_ref(), 10.0, Some(eye), 4096);
        let m = m.unwrap();
        for k in (0..m.vertices.len() as u32).step_by(2) {
            let pair = &m.vertices[k as usize..k as usize + 2];
            let (l, r) = (m.pos(k), m.pos(k + 1));
            let c = (l + r) * 0.5;
            let to_eye = (eye - c).normalize_or(Vec3::Y);
            let side = (r - l).normalize_or(Vec3::ZERO);
            assert!(
                side.dot(to_eye).abs() < 1e-3,
                "width axis perpendicular to view"
            );
            let n = Vec3::new(
                pair[0].normal[0] as f64,
                pair[0].normal[1] as f64,
                pair[0].normal[2] as f64,
            );
            assert!(n.dot(to_eye) > 0.999);
        }
    }
}

/// 录制轨迹：乱序、重复写入（幂等）得到同一网格；NaN 被拒。
#[test]
fn recorded_track_is_idempotent_and_order_free() {
    let cfg = ribbon(json!({
        "id": "rec", "motion": {"kind": "keyframes"},
        "style": {"lifetimeTicks": 8, "samplesPerTick": 4}
    }));
    let pair = |t: f64| AnchorPair {
        a: Vec3::new(t.cos() * 2.0, 1.0, t.sin() * 2.0),
        b: Vec3::new(t.cos() * 3.0, 1.2, t.sin() * 3.0),
    };
    let mut a = KeyTrack::new(Interpolation::CatmullRom);
    for t in 0..20 {
        a.record(t as f64, pair(t as f64));
    }
    let mut b = KeyTrack::new(Interpolation::CatmullRom);
    for t in (0..20).rev() {
        b.record(t as f64, pair(t as f64 + 100.0)); // 先写错的
    }
    for t in [
        7, 3, 19, 0, 12, 5, 1, 2, 4, 6, 8, 9, 10, 11, 13, 14, 15, 16, 17, 18,
    ] {
        b.record(t as f64, pair(t as f64)); // 覆盖
    }
    assert!(!b.record(
        20.0,
        AnchorPair {
            a: Vec3::new(f64::NAN, 0.0, 0.0),
            b: Vec3::ZERO
        }
    ));
    assert_eq!(a.len(), b.len());
    for t in [5.5, 12.25, 18.9, 19.0] {
        assert_eq!(build(&cfg, &a, t), build(&cfg, &b, t));
    }
    let m = build(&cfg, &a, 12.25).unwrap();
    assert_valid(std::slice::from_ref(&m));
    // Catmull-Rom 平滑：插值点不在关键帧折线上（偏向真实圆），且经过关键帧。
    let s = a.sample(12.5).unwrap();
    let r = (s.a.x.powi(2) + s.a.z.powi(2)).sqrt();
    let chord_mid_r = 2.0 * (0.5f64).cos();
    assert!(
        r > chord_mid_r + 0.05,
        "smoothed point bulges toward arc: {r}"
    );
    assert_eq!(a.sample(12.0).unwrap(), pair(12.0));
}

#[test]
fn budget_limits_points_and_stays_stable() {
    let cfg = ribbon(json!({
        "id": "long", "motion": {"kind": "orbit", "center": [0, 0, 0], "startTick": 0, "endTick": 1000, "degPerTick": 200, "radiusA": 5, "radiusB": 8},
        "style": {"lifetimeTicks": 400, "samplesPerTick": 8, "maxSegmentLength": 0.01, "maxSubdivisions": 64}
    }));
    let src = cfg.build_source();
    let (m, stats) = build_ribbon_mesh(&cfg, src.as_ref(), 500.0, None, 512);
    let m = m.unwrap();
    assert!(m.vertices.len() <= 2 * 512, "{} vertices", m.vertices.len());
    assert!(stats.decimation > 1);
    assert_valid(std::slice::from_ref(&m));
    // 稀疏倍数不随 t 抖动。
    let (_, s2) = build_ribbon_mesh(&cfg, src.as_ref(), 500.37, None, 512);
    assert_eq!(stats.decimation, s2.decimation);
}

#[test]
fn non_finite_time_or_samples_do_not_panic() {
    struct Bad;
    impl AnchorSource for Bad {
        fn sample(&self, t: f64) -> Option<AnchorPair> {
            let v = if (t * 4.0) as i64 % 3 == 0 {
                f64::NAN
            } else {
                t
            };
            Some(AnchorPair {
                a: Vec3::new(v, 0.0, 0.0),
                b: Vec3::new(v, 1.0, 0.0),
            })
        }
        fn window(&self) -> Option<(f64, f64)> {
            Some((0.0, 100.0))
        }
    }
    let cfg = sweep(10.0, 0.5);
    let (m, stats) = build_ribbon_mesh(&cfg, &Bad, 20.0, None, 4096);
    assert!(stats.invalid_samples > 0);
    if let Some(m) = m {
        assert_valid(std::slice::from_ref(&m));
    }
    for t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(
            build_ribbon_mesh(&cfg, cfg.build_source().as_ref(), t, None, 4096)
                .0
                .is_none()
        );
    }
}

/// 断点恰好落在相邻两个采样网格点上（逐 tick 录制、samplesPerTick = 1）时也必须断开。
#[test]
fn break_between_adjacent_grid_samples_is_not_bridged() {
    let mut keys = Vec::new();
    for k in 0..=10 {
        let x = if k >= 6 {
            20.0 + k as f64 * 0.3
        } else {
            k as f64 * 0.3
        };
        keys.push(json!({"tick": k, "a": [x, 1, 0], "b": [x, 2, 0], "break": k == 6}));
    }
    let cfg = ribbon(json!({
        "id": "teleport", "motion": {"kind": "keyframes", "keys": keys},
        "style": {"lifetimeTicks": 20, "samplesPerTick": 1, "breakSpeed": 0, "widthEnd": 1.0}
    }));
    let src = cfg.build_source();
    let (m, stats) = build_ribbon_mesh(&cfg, src.as_ref(), 10.0, None, 4096);
    let m = m.unwrap();
    assert_valid(std::slice::from_ref(&m));
    assert_eq!(stats.runs, 2);
    assert!(max_edge(&m) < 2.0, "bridged: {}", max_edge(&m));
}

#[test]
fn far_from_origin_ribbon_is_valid() {
    let cfg = ribbon(json!({
        "id": "far", "motion": {"kind": "orbit", "center": [29999000.5, 64, -29999000.5], "startTick": 0, "endTick": 40,
                                "degPerTick": 50, "radiusA": 0.5, "radiusB": 1.5},
        "style": {"lifetimeTicks": 6, "samplesPerTick": 4, "maxSegmentLength": 0.05, "maxSubdivisions": 64, "widthEnd": 1.0}
    }));
    let src = cfg.build_source();
    let m = build(&cfg, src.as_ref(), 20.0).unwrap();
    assert_valid(std::slice::from_ref(&m));
    let want = std::f64::consts::PI * (2.25 - 0.25) * (300.0 / 360.0);
    let area = m.projected_area_xz();
    assert!((area - want).abs() / want < 0.01, "{area} vs {want}");
}
