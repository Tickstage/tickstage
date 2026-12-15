//! 视点附近特效碎片保护：碎片按真实视点与投影大小渐隐，远处输出不变，与技能名 / 颜色 / 观察者模式无关。
//!
//! 全部用合成回放（不依赖 out/ 下的验收产物）。GPU 用例在没有可用适配器时跳过（打印 SKIP）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_director::fx::{near_fade, part_radius, FxCtx, FxOut, NEAR_FADE_END, NEAR_FADE_START};
use studio_director::geom::{Blend, Part, Unit};
use studio_director::math::{self, V3};
use studio_director::replay;
use studio_director::scene::Prepared;
use studio_director::session::{self, Job, Renderer};
use studio_director::{shot, stage, visual};

fn ex(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
}

const STAGE: &str = "examples/director/stage.crystal_hollow.json";

/// a 站在原点、b 在 +x 3 格；`events` 由用例给出。
fn scene(events: Value, vis: Value) -> Prepared {
    let st = stage::load_file(&ex(STAGE)).unwrap();
    let at = |x: f32| json!([x, st.ground_y(x, 0.0), 0.0]);
    let fr = |t: f64| {
        json!({"tick": t, "actors": [
            {"id": "a", "pos": at(0.0), "yaw": 90, "hp": 10, "maxHp": 10, "action": "idle", "alive": true},
            {"id": "b", "pos": at(3.0), "yaw": -90, "hp": 10, "maxHp": 10, "action": "idle", "alive": true},
        ]})
    };
    let r = json!({
        "format": replay::FORMAT, "version": 1, "id": "near-fx", "tickRate": 20, "durationTicks": 60,
        "actors": [{"id": "a", "team": "t", "role": "r", "name": "A"}, {"id": "b", "team": "u", "role": "r", "name": "B"}],
        "frames": [fr(0.0), fr(60.0)], "events": events,
    });
    let ix = replay::load_str(&r.to_string()).unwrap();
    let mut vis = vis;
    vis["format"] = json!(visual::FORMAT);
    vis["version"] = json!(1);
    let vis = visual::load_str(&vis.to_string()).unwrap();
    Prepared::new(ix, vis, ex("examples/director"), st)
}

fn burst(ability: &str, color: [f32; 4], shake: bool) -> Prepared {
    let mut prims = vec![json!({"kind": "burst", "anchor": "targetFeet", "radius": 2.4, "shards": 12, "shardSize": 0.4, "duration": 20, "color": color, "color2": color})];
    if shake {
        prims.push(json!({"kind": "shake", "amplitude": 0.3, "duration": 12}));
    }
    scene(json!([{"tick": 10, "type": "hit", "actor": "b", "target": "a", "ability": ability, "amount": 1}]), json!({"abilities": {ability: {"hit": prims}}}))
}

fn render(p: &Prepared, t: f64, eye: V3) -> FxOut {
    let anchors = HashMap::new();
    let c = FxCtx { t, index: &p.ix, anchors: &anchors, stage: &p.stage, eye, cam_right: [1.0, 0.0, 0.0], cam_up: [0.0, 1.0, 0.0], particles: true, visuals: &p.vis };
    let mut out = FxOut::default();
    p.fx.render(&c, &mut out);
    out
}

fn is_fragment(u: Unit) -> bool {
    matches!(u, Unit::Bipyramid | Unit::Octa | Unit::Cube)
}

fn fingerprint(o: &FxOut) -> String {
    let parts: Vec<String> = o.parts.iter().map(|p| format!("{:?}{:?}{:?}{:?}{}", p.unit, p.blend, p.color, p.m.cols, p.emissive)).collect();
    let particles: Vec<String> = o.particles.iter().map(|q| format!("{:?}{}{:?}", q.position, q.size, q.color)).collect();
    format!("{}|{}|{:?}|{}", parts.join(";"), particles.join(";"), o.active, o.shake)
}

/// 不变式：不透明碎片的投影角尺寸不超过渐隐起点；任何碎片 / 粒子在角尺寸 ≥ 终点时已完全淡出。
fn assert_guarded(o: &FxOut, eye: V3, what: &str) {
    for p in o.parts.iter().filter(|p| is_fragment(p.unit)) {
        let ang = part_radius(p) / math::dist(eye, p.center()).max(1e-4);
        if p.blend == Blend::Opaque {
            assert!(ang <= NEAR_FADE_START + 1e-4, "{what}：不透明碎片贴近视点（角尺寸 {ang:.3}）");
        }
        if ang >= NEAR_FADE_END {
            assert!(p.color[3] <= 0.004, "{what}：角尺寸 {ang:.3} 的碎片仍可见（alpha {}）", p.color[3]);
        }
    }
    for q in &o.particles {
        if q.size * 0.5 / math::dist(eye, q.position).max(1e-4) >= NEAR_FADE_END {
            assert!(q.color[3] <= 1e-6, "{what}：贴近视点的粒子未淡出");
        }
    }
}

fn shards(o: &FxOut) -> Vec<Part> {
    o.parts.iter().filter(|p| p.unit == Unit::Bipyramid).copied().collect()
}

#[test]
fn near_fade_curve_is_monotonic_and_exact_at_ends() {
    let e = [0.0; 3];
    assert_eq!(near_fade(e, [0.0, 0.0, 10.0], 10.0 * NEAR_FADE_START), 1.0);
    assert_eq!(near_fade(e, [0.0, 0.0, 10.0], 0.1), 1.0);
    assert_eq!(near_fade(e, [0.0, 0.0, 1.0], NEAR_FADE_END), 0.0);
    assert_eq!(near_fade(e, [0.0, 0.0, 0.0], 0.2), 0.0, "视点在碎片内部");
    let mut last = 1.0;
    for i in 0..=100 {
        let d = 0.05 + i as f32 * 0.05;
        let v = near_fade(e, [0.0, 0.0, d], 0.5);
        assert!((0.0..=1.0).contains(&v));
        assert!(v >= last - 1e-6 || i == 0, "越远越可见");
        last = v;
    }
}

#[test]
fn part_radius_is_spin_invariant_and_not_long_axis() {
    let base = Part::new(Unit::Bipyramid, studio_director::geom::trs([1.0, 2.0, 3.0], [0.0; 3], [0.2, 0.48, 0.2]), [1.0; 3]);
    let r0 = part_radius(&base);
    assert!((r0 - (0.2f32 * 0.48).sqrt()).abs() < 1e-5);
    for k in 0..24 {
        let a = k as f32 * 17.0;
        let p = Part::new(Unit::Bipyramid, studio_director::geom::trs([1.0, 2.0, 3.0], [a, a * 1.7, a * 0.3], [0.2, 0.48, 0.2]), [1.0; 3]);
        assert!((part_radius(&p) - r0).abs() < 1e-4, "自转不改变半径");
    }
}

#[test]
fn far_viewpoints_leave_burst_untouched() {
    let p = burst("strike_a", [0.55, 0.9, 1.0, 1.0], true);
    for t in [11.0, 14.0, 18.0, 24.0] {
        let a = render(&p, t, [0.0, 40.0, 60.0]);
        let b = render(&p, t, [-50.0, 30.0, 10.0]);
        let sa = shards(&a);
        assert_eq!(sa.len(), 12, "t={t} 远处 12 块晶片全部保留");
        assert!(sa.iter().all(|s| s.blend == Blend::Opaque && s.color[3] == 1.0 && s.emissive == 0.8), "远处晶片保持原材质");
        // 两个远视点只差在与视点有关的量（震动衰减、条带朝向）；碎片部件逐字节相同。
        let fa: Vec<String> = a.parts.iter().map(|x| format!("{:?}{:?}{:?}", x.blend, x.color, x.m.cols)).collect();
        let fb: Vec<String> = b.parts.iter().map(|x| format!("{:?}{:?}{:?}", x.blend, x.color, x.m.cols)).collect();
        assert_eq!(fa, fb, "t={t}");
        assert_eq!(a.particles.iter().map(|q| q.color).collect::<Vec<_>>(), b.particles.iter().map(|q| q.color).collect::<Vec<_>>());
    }
}

#[test]
fn shard_flying_through_the_eye_fades_but_event_and_shake_stay() {
    let p = burst("strike_a", [0.55, 0.9, 1.0, 1.0], true);
    let mut hit = 0;
    // shake 持续 10..22，burst 持续 10..30。
    for t in [12.0, 14.0, 16.667, 19.0, 21.5] {
        let far = render(&p, t, [0.0, 40.0, 60.0]);
        for s in shards(&far) {
            // 视点放在晶片中心附近：未保护时该晶片会糊满画面。
            let eye = math::add(s.center(), [0.02, 0.03, -0.05]);
            assert!(part_radius(&s) / math::dist(eye, s.center()) > NEAR_FADE_END);
            let near = render(&p, t, eye);
            assert_guarded(&near, eye, &format!("t={t}"));
            assert!(!near.parts.iter().any(|q| q.unit == Unit::Bipyramid && q.blend == Blend::Opaque && math::dist(q.center(), s.center()) < 1e-4), "t={t} 贴脸晶片仍不透明");
            assert_eq!(near.active, far.active, "事件实例仍然活跃（事件同步不受影响）");
            assert!(near.shake > 0.0 && near.shake >= far.shake, "镜头震动保留");
            // 地面冲击环与中心闪光（非碎片）照常输出。
            assert!(near.add.mesh.indices.len() == far.add.mesh.indices.len());
            hit += 1;
        }
    }
    assert!(hit >= 40);
}

#[test]
fn same_frame_rerender_is_identical() {
    let p = burst("strike_a", [0.55, 0.9, 1.0, 1.0], true);
    let s = shards(&render(&p, 16.667, [0.0, 40.0, 60.0]))[3];
    let eye = math::add(s.center(), [0.1, 0.05, 0.0]);
    let a = fingerprint(&render(&p, 16.667, eye));
    let _ = render(&p, 30.0, eye);
    let _ = render(&p, 12.0, [5.0, 5.0, 5.0]);
    assert_eq!(a, fingerprint(&render(&p, 16.667, eye)), "同一帧（含乱序跳转后）重渲染一致");
}

#[test]
fn guard_ignores_ability_name_and_color() {
    let a = burst("strike_a", [0.55, 0.9, 1.0, 1.0], false);
    let b = burst("zz_renamed_9", [1.0, 0.0, 0.0, 1.0], false);
    for t in [12.0, 16.667, 21.0] {
        for s in shards(&render(&a, t, [0.0, 40.0, 60.0])) {
            let eye = math::add(s.center(), [0.3, 0.1, 0.0]);
            let alphas = |p: &Prepared| format!("{:?}", render(p, t, eye).parts.iter().map(|q| (q.unit, q.blend, q.color[3], q.m.cols)).collect::<Vec<_>>());
            assert_eq!(alphas(&a), alphas(&b), "t={t} 改名改色后渐隐完全一致");
        }
    }
}

#[test]
fn other_fragment_kinds_are_guarded() {
    let red = [1.0, 0.0, 0.0, 1.0];
    let cases = [
        (
            "shatter（自身被打断）",
            scene(json!([{"tick": 10, "type": "interrupt", "actor": "a", "ability": "x", "reason": "interrupted"}]), json!({"defaults": {"interrupt.interrupted": [{"kind": "shatter", "anchor": "actorChest", "radius": 2.6, "shardSize": 0.4, "color": red, "color2": red}]}})),
            vec![11.0, 14.0, 18.0],
        ),
        (
            "bubble 破碎",
            scene(
                json!([{"tick": 4, "type": "shield", "actor": "a", "target": "a", "ability": "w", "op": "gain"}, {"tick": 20, "type": "shield", "actor": "b", "target": "a", "ability": "w", "op": "break"}]),
                json!({"abilities": {"w": {"shield.gain": [{"kind": "bubble", "radius": 0.6, "color": red, "color2": red}]}}}),
            ),
            vec![21.0, 24.0, 27.0],
        ),
        (
            "projectile 晶片",
            scene(
                json!([{"tick": 10, "type": "release", "actor": "b", "target": "a", "ability": "m"}, {"tick": 18, "type": "hit", "actor": "b", "target": "a", "ability": "m", "amount": 1}]),
                json!({"abilities": {"m": {"release": [{"kind": "projectile", "style": "shard", "from": "actorHand", "to": "targetChest", "size": 1.0, "color": red, "color2": red}]}}}),
            ),
            vec![11.0, 13.0, 15.0, 17.0],
        ),
    ];
    for (name, p, ticks) in cases {
        let mut checked = 0;
        for t in ticks {
            let far = render(&p, t, [0.0, 60.0, 80.0]);
            let frags: Vec<Part> = far.parts.iter().filter(|q| is_fragment(q.unit) && q.blend == Blend::Opaque).copied().collect();
            for f in &frags {
                for off in [[0.0, 0.0, -0.04], [0.15, 0.1, 0.0], [0.0, 0.35, 0.3]] {
                    let eye = math::add(f.center(), off);
                    let near = render(&p, t, eye);
                    assert_guarded(&near, eye, &format!("{name} t={t}"));
                    assert_eq!(near.active, far.active, "{name}：实例仍然活跃");
                    checked += 1;
                }
            }
        }
        assert!(checked > 0, "{name}：没有采到碎片");
    }
}

// ------------------------------------------------------------------ GPU：真实出片

fn red_fraction(r: &Renderer) -> f32 {
    let img = &r.img;
    let (mut n, mut red) = (0u32, 0u32);
    for px in img.data.chunks_exact(4).step_by(7) {
        n += 1;
        if px[0] > 170 && px[1] < 70 && px[2] < 70 {
            red += 1;
        }
    }
    red as f32 / n.max(1) as f32
}

#[test]
fn gpu_eye_inside_shard_is_not_a_blank_or_red_frame() {
    // 纯红晶片、无震动（视点不抖），固定机位把视点放在某块晶片里。
    let p = burst("strike_a", [1.0, 0.0, 0.0, 1.0], false);
    let r = Renderer::new(&p, 320, 180);
    let mut r = match r {
        Ok(r) => r,
        Err(e) => {
            eprintln!("SKIP：没有可用 GPU 适配器（{e}）");
            return;
        }
    };
    let mut hashes = Vec::new();
    for t in [13.0, 16.667] {
        let ss = shards(&render(&p, t, [0.0, 40.0, 60.0]));
        let s = ss.iter().max_by(|a, b| a.center()[1].total_cmp(&b.center()[1])).unwrap();
        let eye = math::add(s.center(), [0.0, 0.0, -0.05]);
        let target = math::add(eye, [0.0, -0.2, 1.0]);
        let doc = shot::load_str(&json!({"format": "studio.director.shot", "version": 1, "output": {"width": 320, "height": 180, "fps": 20}, "range": {"fromTick": 0, "toTick": 40},
            "camera": {"mode": "fixed", "eye": eye, "target": target}}).to_string()).unwrap();
        let job = Job::plan(&p, doc);
        let (info, d) = r.render(&job, t, false, true).unwrap();
        assert!(math::dist(info.cam.eye, eye) < 1e-3, "固定机位视点即晶片位置");
        assert!(!d.blank, "t={t} 空帧（std {}）", d.luma_std);
        assert!(red_fraction(&r) < 0.1, "t={t} 红色晶片糊屏 {:.3}", red_fraction(&r));
        hashes.push((job, t, session::sha256_hex(&r.img.data)));
    }
    // 乱序回跳重渲染逐字节一致。
    for (job, t, h) in hashes.iter().rev() {
        r.render(job, *t, false, true).unwrap();
        assert_eq!(&session::sha256_hex(&r.img.data), h, "t={t} 重渲染不一致");
    }
}

/// 逐帧亮度标准差扫描（手动 QA 用）：NEAR_FX_REPLAY / VISUALS / STAGE / SHOT 环境变量指定输入。
#[test]
#[ignore]
fn probe_std() {
    let var = |k: &str| PathBuf::from(std::env::var(k).unwrap_or_else(|_| panic!("需要环境变量 {k}")));
    let p = studio_director::prepare(&var("NEAR_FX_REPLAY"), &var("NEAR_FX_VISUALS"), &var("NEAR_FX_STAGE")).unwrap();
    let doc = shot::load_str(&std::fs::read_to_string(var("NEAR_FX_SHOT")).unwrap()).unwrap();
    let hud = doc.hud;
    let job = Job::plan(&p, doc);
    let mut r = Renderer::new(&p, job.shot.output.width, job.shot.output.height).unwrap();
    for i in 0..job.time.frames() {
        let t = job.time.ticks[i];
        let (_, d) = r.render(&job, t, hud, true).unwrap();
        println!("frame {i} t={t:.3} std={:.4}{} sha={}", d.luma_std, if d.blank { " BLANK" } else { "" }, studio_director::session::sha256_hex(&r.img.data));
    }
}
