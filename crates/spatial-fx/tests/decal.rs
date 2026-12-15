mod common;

use common::{assert_valid, decal, world_points};
use serde_json::json;
use studio_spatial_fx::decal::{analytic_area, decal_events, DecalEventKind};
use studio_spatial_fx::{
    build_decal_meshes, decal_state, ColumnGround, DecalPhase, FlatGround, FnGround, FxMesh,
    Ground, GroundConfig, MeshLayer, PlaneGround, Vec3,
};

fn layer(ms: &[FxMesh], l: MeshLayer) -> Option<&FxMesh> {
    ms.iter().find(|m| m.layer == l)
}

fn shapes() -> Vec<serde_json::Value> {
    vec![
        json!({"kind": "circle", "radius": 3.0}),
        json!({"kind": "ring", "innerRadius": 1.5, "outerRadius": 3.2}),
        json!({"kind": "sector", "radius": 4.0, "innerRadius": 0.5, "angleDeg": 100}),
        json!({"kind": "sector", "radius": 3.5, "angleDeg": 35}),
        json!({"kind": "sector", "radius": 3.0, "angleDeg": 300}),
        json!({"kind": "rect", "width": 2.0, "length": 6.0}),
        json!({"kind": "rect", "width": 1.2, "length": 9.0, "anchor": "start"}),
    ]
}

/// 关掉所有粒子仍有完整形状：底色层投影面积 = 解析面积，进度满时进度层也是完整形状，轮廓层非空。
#[test]
fn every_shape_is_a_complete_surface_on_flat_ground() {
    let g = FlatGround { y: 0.0 };
    for (i, s) in shapes().into_iter().enumerate() {
        for yaw in [0.0, 37.0] {
            let cfg =
                decal(json!({ "shape": s.clone(), "yawDeg": yaw, "position": [0.3, 0, -0.7] }));
            let (ms, stats) = build_decal_meshes(&cfg, 25.0, &g, 1.0);
            assert_valid(&ms);
            assert_eq!(
                stats.dropped_void + stats.dropped_range + stats.dropped_cliff,
                0
            );
            let want = analytic_area(&cfg.shape);
            let fill = layer(&ms, MeshLayer::DecalFill)
                .expect("fill")
                .projected_area_xz();
            let prog = layer(&ms, MeshLayer::DecalProgress)
                .expect("progress")
                .projected_area_xz();
            let outline = layer(&ms, MeshLayer::DecalOutline)
                .expect("outline")
                .projected_area_xz();
            assert!(
                (fill - want).abs() / want < 0.01,
                "shape {i} yaw {yaw}: fill {fill} vs {want}"
            );
            assert!(
                (prog - want).abs() / want < 0.01,
                "shape {i}: progress {prog} vs {want}"
            );
            assert!(
                outline > 0.0 && outline < fill,
                "shape {i}: outline {outline}"
            );
            // 所有面都贴地、朝上。
            for m in &ms {
                for (p, v) in world_points(m).iter().zip(&m.vertices) {
                    assert!(p.y > 0.0 && p.y < 0.05, "lifted just above ground");
                    assert!(v.normal[1] > 0.99);
                }
            }
        }
    }
}

#[test]
fn outline_band_area_matches_analytic() {
    let g = FlatGround { y: 0.0 };
    let w = 0.2;
    let circle =
        decal(json!({"shape": {"kind": "circle", "radius": 3.0}, "style": {"outlineWidth": w}}));
    let (ms, _) = build_decal_meshes(&circle, 25.0, &g, 1.0);
    let a = layer(&ms, MeshLayer::DecalOutline)
        .unwrap()
        .projected_area_xz();
    let want = std::f64::consts::PI * (9.0 - (3.0 - w) * (3.0 - w));
    assert!((a - want).abs() / want < 0.01, "{a} vs {want}");

    let rect = decal(
        json!({"shape": {"kind": "rect", "width": 2.0, "length": 5.0}, "style": {"outlineWidth": w}}),
    );
    let (ms, _) = build_decal_meshes(&rect, 25.0, &g, 1.0);
    let a = layer(&ms, MeshLayer::DecalOutline)
        .unwrap()
        .projected_area_xz();
    let want = 2.0 * 5.0 - (2.0 - 2.0 * w) * (5.0 - 2.0 * w);
    assert!((a - want).abs() < 1e-6, "{a} vs {want}");
}

#[test]
fn progress_fill_tracks_charge() {
    let g = FlatGround { y: 0.0 };
    let cases = [
        (
            json!({"kind": "circle", "radius": 2.0}),
            "radial",
            std::f64::consts::PI * 1.0,
        ),
        (
            json!({"kind": "circle", "radius": 2.0}),
            "sweep",
            std::f64::consts::PI * 2.0,
        ),
        (
            json!({"kind": "rect", "width": 2.0, "length": 4.0, "anchor": "start"}),
            "length",
            4.0,
        ),
    ];
    for (shape, mode, half_area) in cases {
        let cfg = decal(json!({"shape": shape, "style": {"progressMode": mode}}));
        let (ms, _) = build_decal_meshes(&cfg, 10.0, &g, 1.0); // charge 20 → 50%
        let a = layer(&ms, MeshLayer::DecalProgress)
            .unwrap()
            .projected_area_xz();
        // 圆弧以弦逼近：面积误差上限 ≈ 周长 × 弦高容差。
        let chord_loss = 2.0 * std::f64::consts::PI * 2.0 * cfg.projection.chord_tolerance;
        assert!(
            (a - half_area).abs() <= chord_loss,
            "{mode}: {a} vs {half_area}"
        );
        let (ms0, _) = build_decal_meshes(&cfg, 0.0, &g, 1.0);
        assert!(
            layer(&ms0, MeshLayer::DecalProgress).is_none(),
            "no progress at t=spawn"
        );
    }
}

fn step_ground() -> ColumnGround {
    // x >= 0 的列抬高 1.5 格；z ∈ [2,3) 再抬到 2.5（L 形台阶）。
    let g = GroundConfig::Blocks {
        base: Some(0.0),
        regions: vec![
            studio_spatial_fx::ground::GroundRegion {
                min: [0.0, -10.0],
                max: [10.0, 10.0],
                top: Some(1.5),
            },
            studio_spatial_fx::ground::GroundRegion {
                min: [-10.0, 2.0],
                max: [10.0, 3.0],
                top: Some(2.5),
            },
        ],
    };
    match g {
        GroundConfig::Blocks { base, regions } => ColumnGround { base, regions },
        _ => unreachable!(),
    }
}

/// 台阶：每个顶面三角形只落在一列上，且重心和边中点都在该列顶面 + 抬升处，没有跨高差的斜面。
#[test]
fn no_triangle_bridges_a_step() {
    let g = step_ground();
    for shape in shapes() {
        let cfg = decal(
            json!({"shape": shape, "position": [-0.4, 0, 0.6], "yawDeg": 20,
            "projection": {"stepWalls": "all"}}),
        );
        let (ms, stats) = build_decal_meshes(&cfg, 25.0, &g, 1.0);
        assert_valid(&ms);
        assert!(stats.step_walls > 0, "walls generated at the step");
        let lifts = [0.015, 0.019, 0.023];
        for m in &ms {
            let lift = lifts[match m.layer {
                MeshLayer::DecalFill => 0,
                MeshLayer::DecalProgress => 1,
                _ => 2,
            }];
            for t in m.indices.chunks_exact(3) {
                let p: Vec<Vec3> = t.iter().map(|&i| m.pos(i)).collect();
                let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or(Vec3::Y);
                let c = (p[0] + p[1] + p[2]) / 3.0;
                if n.y.abs() > 0.5 {
                    let h = g.height_at(c.x, c.z).unwrap();
                    let col = (c.x.floor(), c.z.floor());
                    for q in p.iter().chain(
                        [
                            (p[0] + p[1]) / 2.0,
                            (p[1] + p[2]) / 2.0,
                            (p[2] + p[0]) / 2.0,
                            c,
                        ]
                        .iter(),
                    ) {
                        assert!(
                            (q.y - (h + lift)).abs() < 1e-3,
                            "top surface off ground: {q:?} vs h {h}"
                        );
                        assert!(
                            q.x >= col.0 - 1e-6 && q.x <= col.0 + 1.0 + 1e-6,
                            "triangle spans columns"
                        );
                        assert!(
                            q.z >= col.1 - 1e-6 && q.z <= col.1 + 1.0 + 1e-6,
                            "triangle spans columns"
                        );
                    }
                } else {
                    // 竖直台阶墙：法线水平、底在低列顶、顶在高列顶。
                    assert!(n.y.abs() < 1e-6);
                    let ys: Vec<f64> = p.iter().map(|q| q.y - lift).collect();
                    for y in ys {
                        assert!(
                            [0.0, 1.5, 2.5].iter().any(|h| (y - h).abs() < 1e-3),
                            "wall height {y}"
                        );
                    }
                }
            }
        }
        // 墙在 XZ 上没有面积，所以顶面的投影面积仍等于完整形状。
        let fill = layer(&ms, MeshLayer::DecalFill)
            .unwrap()
            .projected_area_xz();
        let want = analytic_area(&cfg.shape);
        assert!((fill - want).abs() / want < 0.01, "fill {fill} vs {want}");
    }
}

#[test]
fn outline_walls_default_only_on_outline() {
    let g = step_ground();
    let cfg = decal(json!({"shape": {"kind": "circle", "radius": 2.5}}));
    let (ms, _) = build_decal_meshes(&cfg, 25.0, &g, 1.0);
    let has_wall = |m: &FxMesh| m.vertices.iter().any(|v| v.normal[1].abs() < 1e-6);
    assert!(has_wall(layer(&ms, MeshLayer::DecalOutline).unwrap()));
    assert!(!has_wall(layer(&ms, MeshLayer::DecalFill).unwrap()));
}

/// 连续起伏地形：按高度误差自适应细分，三角形内部（重心、边中点）也贴着地面。
#[test]
fn drapes_over_curved_slope_within_tolerance() {
    let g = FnGround {
        f: |x: f64, z: f64| Some(0.6 * (x * 0.9).sin() + 0.4 * (z * 1.3).cos() + 0.25 * x),
        column: None,
    };
    let cfg = decal(
        json!({"shape": {"kind": "circle", "radius": 4.0}, "projection": {"maxEdge": 0.6, "maxRise": 10, "maxDrop": 10}}),
    );
    let (ms, stats) = build_decal_meshes(&cfg, 25.0, &g, 1.0);
    assert_valid(&ms);
    assert_eq!(stats.dropped_cliff, 0);
    let fill = layer(&ms, MeshLayer::DecalFill).unwrap();
    let tol = cfg.projection.height_tolerance + 1e-3;
    for t in fill.indices.chunks_exact(3) {
        let p: Vec<Vec3> = t.iter().map(|&i| fill.pos(i)).collect();
        let c = (p[0] + p[1] + p[2]) / 3.0;
        for q in [
            c,
            (p[0] + p[1]) / 2.0,
            (p[1] + p[2]) / 2.0,
            (p[2] + p[0]) / 2.0,
        ] {
            let h = g.height_at(q.x, q.z).unwrap() + cfg.projection.surface_offset;
            assert!(
                (q.y - h).abs() <= tol,
                "floating {:.4} vs ground {:.4}",
                q.y,
                h
            );
        }
    }
    let want = analytic_area(&cfg.shape);
    assert!((fill.projected_area_xz() - want).abs() / want < 0.01);

    let plane = PlaneGround {
        y0: 1.0,
        slope_x: 0.5,
        slope_z: -0.3,
    };
    let (ms, _) = build_decal_meshes(&cfg, 25.0, &plane, 1.0);
    for m in &ms {
        for p in world_points(m) {
            let h = plane.height_at(p.x, p.z).unwrap();
            assert!(p.y - h > 0.0 && p.y - h < 0.03);
        }
    }
}

#[test]
fn void_and_out_of_range_surfaces_are_clipped() {
    // x >= 1 为虚空，x <= -2 为 12 格深的坑。
    let g = FnGround {
        f: |x: f64, _z: f64| {
            if x >= 1.0 {
                None
            } else if x < -2.0 {
                Some(-12.0)
            } else {
                Some(0.0)
            }
        },
        column: Some(1.0),
    };
    let cfg = decal(json!({"shape": {"kind": "circle", "radius": 3.0}}));
    let (ms, stats) = build_decal_meshes(&cfg, 25.0, &g, 1.0);
    assert_valid(&ms);
    assert!(stats.dropped_void > 0 && stats.dropped_range > 0);
    for m in &ms {
        for p in world_points(m) {
            assert!(p.x <= 1.0 + 1e-5, "nothing over the void");
            assert!(p.x >= -2.0 - 1e-5, "nothing projected into the deep pit");
            assert!(p.y > -0.01);
        }
    }
    // NaN 地面按虚空处理，不 panic。
    let nan = FnGround {
        f: |_x: f64, _z: f64| Some(f64::NAN),
        column: Some(1.0),
    };
    let (ms, _) = build_decal_meshes(&cfg, 25.0, &nan, 1.0);
    assert!(ms.is_empty());
}

#[test]
fn timeline_phases_and_events() {
    let cfg = decal(
        json!({"shape": {"kind": "circle", "radius": 1.0}, "spawnTick": 10,
        "timing": {"fadeInTicks": 4, "chargeTicks": 20, "holdTicks": 10, "pulsePeriodTicks": 4, "pulseStrength": 0.8, "fadeOutTicks": 6}}),
    );
    assert_eq!(decal_state(&cfg, 9.99).phase, DecalPhase::Pending);
    assert_eq!(decal_state(&cfg, 10.0).phase, DecalPhase::Charging);
    assert!((decal_state(&cfg, 20.0).progress - 0.5).abs() < 1e-12);
    assert!(
        (decal_state(&cfg, 12.0).alpha - 0.5).abs() < 1e-12,
        "fade in"
    );
    assert_eq!(decal_state(&cfg, 30.0).phase, DecalPhase::Holding);
    assert!(
        decal_state(&cfg, 32.0).pulse > 0.7,
        "pulse peaks mid period"
    );
    assert_eq!(decal_state(&cfg, 40.0).phase, DecalPhase::FadingOut);
    assert!((decal_state(&cfg, 43.0).alpha - 0.5).abs() < 1e-12);
    assert_eq!(decal_state(&cfg, 46.0).phase, DecalPhase::Expired);
    assert_eq!(decal_state(&cfg, f64::NAN).phase, DecalPhase::Pending);
    let ev = decal_events(&cfg);
    assert_eq!(
        ev,
        vec![
            (10.0, DecalEventKind::Spawned),
            (30.0, DecalEventKind::ChargeComplete),
            (46.0, DecalEventKind::Expired)
        ]
    );
    let g = FlatGround { y: 0.0 };
    assert!(
        build_decal_meshes(&cfg, 46.0, &g, 1.0).0.is_empty(),
        "no residue after expiry"
    );
    assert!(build_decal_meshes(&cfg, 1e9, &g, 1.0).0.is_empty());
    assert!(build_decal_meshes(&cfg, f64::INFINITY, &g, 1.0)
        .0
        .is_empty());

    // 保持脉冲让轮廓明暗变化。
    let a1 = build_decal_meshes(&cfg, 30.0, &g, 1.0).0;
    let a2 = build_decal_meshes(&cfg, 32.0, &g, 1.0).0;
    let oc = |ms: &[FxMesh]| layer(ms, MeshLayer::DecalOutline).unwrap().vertices[0].color;
    assert_ne!(oc(&a1), oc(&a2));
}

#[test]
fn cancel_interrupts_charge_and_leaves_nothing() {
    let g = FlatGround { y: 0.0 };
    let mut cfg = decal(
        json!({"shape": {"kind": "ring", "innerRadius": 1, "outerRadius": 2},
        "style": {"cancelColor": [0.5, 0.5, 0.5]},
        "timing": {"fadeInTicks": 0, "chargeTicks": 20, "holdTicks": 10, "fadeOutTicks": 5, "cancelFadeTicks": 4}}),
    );
    cfg.cancel_tick = Some(8.0);
    let ev = decal_events(&cfg);
    assert!(
        !ev.iter().any(|e| e.1 == DecalEventKind::ChargeComplete),
        "no charge complete when interrupted"
    );
    assert!(ev.contains(&(8.0, DecalEventKind::Cancelled)));
    assert!(ev.contains(&(12.0, DecalEventKind::Expired)));
    let s = decal_state(&cfg, 9.0);
    assert_eq!(s.phase, DecalPhase::Cancelled);
    assert!(
        (s.progress - 0.4).abs() < 1e-12,
        "progress frozen at cancel"
    );
    let (ms, _) = build_decal_meshes(&cfg, 9.0, &g, 1.0);
    assert_valid(&ms);
    let c = layer(&ms, MeshLayer::DecalOutline).unwrap().vertices[0].color;
    assert_eq!([c[0], c[1], c[2]], [0.5, 0.5, 0.5]);
    assert!(build_decal_meshes(&cfg, 12.0, &g, 1.0).0.is_empty());
    assert!(build_decal_meshes(&cfg, 500.0, &g, 1.0).0.is_empty());

    // 打断在出生前：完全不出现、无事件。
    cfg.cancel_tick = Some(0.0);
    assert!(decal_events(&cfg).is_empty());
    for t in [0.0, 5.0, 25.0] {
        assert!(build_decal_meshes(&cfg, t, &g, 1.0).0.is_empty());
    }
    // 渐隐阶段的打断被忽略（已经在退场）。
    cfg.cancel_tick = Some(32.0);
    assert_eq!(decal_events(&cfg).last().unwrap().0, 35.0);
}

#[test]
fn quality_coarsening_keeps_shape_complete() {
    let g = FlatGround { y: 0.0 };
    let cfg =
        decal(json!({"shape": {"kind": "sector", "radius": 8, "innerRadius": 1, "angleDeg": 120}}));
    let want = analytic_area(&cfg.shape);
    let mut prev = usize::MAX;
    for q in [1.0, 2.0, 4.0, 8.0, 16.0] {
        let (ms, _) = build_decal_meshes(&cfg, 25.0, &g, q);
        assert_valid(&ms);
        let n: usize = ms.iter().map(|m| m.vertices.len()).sum();
        assert!(n <= prev, "coarser = fewer vertices");
        prev = n;
        let fill = layer(&ms, MeshLayer::DecalFill)
            .unwrap()
            .projected_area_xz();
        assert!((fill - want).abs() / want < 0.05, "q {q}: {fill} vs {want}");
    }
}

/// 台阶墙只在形状确实跨过列边界处生成：形状边恰好落在列线上、或对侧高出投影范围时都不长墙。
#[test]
fn step_walls_never_climb_outside_the_shape() {
    let lift_max = 0.03;
    // A：宽 2 的长条，边界正好在 x = 1，x ≥ 1 的列高 2。
    let wall = FnGround {
        f: |x: f64, _z: f64| Some(if x >= 1.0 { 2.0 } else { 0.0 }),
        column: Some(1.0),
    };
    let strip = decal(
        json!({"shape": {"kind": "rect", "width": 2.0, "length": 6.0}, "projection": {"stepWalls": "all"}}),
    );
    let (ms, stats) = build_decal_meshes(&strip, 25.0, &wall, 1.0);
    assert_valid(&ms);
    assert_eq!(stats.step_walls, 0);
    for m in &ms {
        assert!(
            world_points(m).iter().all(|p| p.y < lift_max),
            "{:?} climbed the wall",
            m.layer
        );
    }
    // B：对侧高 10，超出 maxRise = 3：顶面被裁，墙也不能半截悬着。
    let cliff = FnGround {
        f: |x: f64, _z: f64| Some(if x >= 1.0 { 10.0 } else { 0.0 }),
        column: Some(1.0),
    };
    let circle = decal(
        json!({"shape": {"kind": "circle", "radius": 2.0}, "projection": {"stepWalls": "all"}}),
    );
    let (ms, stats) = build_decal_meshes(&circle, 25.0, &cliff, 1.0);
    assert_valid(&ms);
    assert_eq!(stats.step_walls, 0);
    assert!(stats.dropped_range > 0);
    for m in &ms {
        assert!(world_points(m)
            .iter()
            .all(|p| p.y < lift_max && p.x <= 1.0 + 1e-9));
    }
    // 对照：同一个圆跨过 1 格台阶时墙存在，并且墙只占形状跨过台阶的那一段。
    let step = FnGround {
        f: |x: f64, _z: f64| Some(if x >= 1.0 { 1.0 } else { 0.0 }),
        column: Some(1.0),
    };
    let (ms, stats) = build_decal_meshes(&circle, 25.0, &step, 1.0);
    assert!(stats.step_walls > 0);
    for m in &ms {
        for p in world_points(m) {
            assert!(
                p.x * p.x + p.z * p.z <= 4.0 + 1e-6,
                "wall stays inside the footprint"
            );
        }
    }
}

/// 极大世界坐标（接近 ±3000 万格）：顶点相对整数原点存储，网格仍完整、合法、不跨台阶。
#[test]
fn far_from_origin_keeps_precision() {
    for base in [
        [20000.3f64, 70.0, -15000.7],
        [29_999_000.5, 64.0, -29_999_000.25],
    ] {
        let (bx, by) = (base[0], base[1]);
        let g = FnGround {
            f: move |x: f64, _z: f64| Some(if x >= bx.floor() + 1.0 { by + 1.0 } else { by }),
            column: Some(1.0),
        };
        for shape in shapes() {
            let cfg = decal(json!({"shape": shape, "position": base, "yawDeg": 23}));
            let (ms, _) = build_decal_meshes(&cfg, 25.0, &g, 1.0);
            assert_valid(&ms);
            let fill = layer(&ms, MeshLayer::DecalFill).unwrap();
            let want = analytic_area(&cfg.shape);
            assert!(
                (fill.projected_area_xz() - want).abs() / want < 0.01,
                "{base:?}"
            );
            for t in fill.indices.chunks_exact(3) {
                let p: Vec<Vec3> = t.iter().map(|&i| fill.pos(i)).collect();
                let c = (p[0] + p[1] + p[2]) / 3.0;
                let h = g.height_at(c.x, c.z).unwrap() + cfg.projection.surface_offset;
                assert!(
                    p.iter().all(|q| (q.y - h).abs() < 1e-3),
                    "far triangle off its column top"
                );
            }
            assert!(fill.origin[0] == base[0].floor() && fill.origin[2] == base[2].floor());
        }
    }
}
