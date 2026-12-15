//! 模型演员：资产可复现、载入与绑定、纯函数姿态、挂点、多实例、回退与 GPU 出图。
//!
//! 重新生成示例资产：`STUDIO_ACTORS_WRITE=1 cargo test --release --test actors assets_are_reproducible`

use std::path::{Path, PathBuf};

use studio_director::actors::catalog;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn ex(p: &str) -> PathBuf {
    root().join(p)
}

#[test]
fn assets_are_reproducible() {
    let dir = ex("examples/director/actors");
    let write = std::env::var("STUDIO_ACTORS_WRITE").is_ok();
    for g in catalog::all() {
        let again = catalog::all().into_iter().find(|x| x.stem == g.stem).unwrap();
        assert_eq!(g.bbmodel, again.bbmodel, "{} 生成不确定", g.stem);
        let bb = dir.join(format!("{}.bbmodel", g.stem));
        let sc = dir.join(format!("{}.fx.json", g.stem));
        if write {
            std::fs::write(&bb, &g.bbmodel).unwrap();
            std::fs::write(&sc, &g.sidecar).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&bb).unwrap(), g.bbmodel, "{} 与生成器不一致（STUDIO_ACTORS_WRITE=1 重新生成）", bb.display());
        assert_eq!(std::fs::read_to_string(&sc).unwrap(), g.sidecar, "{} 与生成器不一致", sc.display());
    }
}

// ------------------------------------------------------------------ 载入与绑定

use std::sync::Arc;

use serde_json::{json, Value};
use studio_director::actors::Ctx;
use studio_director::diag::Level;
use studio_director::replay::{self, ReplayIndex};
use studio_director::scene::Prepared;
use studio_director::session::{Job, Renderer};
use studio_director::{shot, stage, visual};

const PRISM_ACTORS: &str = "examples/director/actors/visuals.prism_choir.actors.json";
const BRAMBLE_ACTORS: &str = "examples/director/actors/visuals.bramble_gate.actors.json";

fn real(name: &str) -> Option<PathBuf> {
    let p = ex(&format!("examples/combat/{name}.replay.json"));
    if p.exists() {
        Some(p)
    } else {
        eprintln!("SKIP：缺少 {}", p.display());
        None
    }
}

fn prism() -> Option<Prepared> {
    let r = real("prism-choir")?;
    Some(studio_director::prepare(&r, &ex(PRISM_ACTORS), &ex("examples/director/stage.prism_choir.json")).unwrap())
}

/// 用自定义 visuals（JSON 值）准备；资产相对 examples/director/actors/ 解析。
fn with_visuals(ix: ReplayIndex, vis: &Value, stage_file: &str) -> Prepared {
    let vis = visual::load_str(&vis.to_string()).unwrap();
    let st = stage::load_file(&ex(stage_file)).unwrap();
    Prepared::new(ix, vis, ex("examples/director/actors"), st)
}

fn actor(p: &Prepared, id: &str) -> usize {
    p.ix.actor(id).unwrap_or_else(|| panic!("缺少演员 {id}"))
}

fn actor_warnings(p: &Prepared) -> Vec<String> {
    p.diags.0.iter().filter(|d| d.code.starts_with("actor.") && d.level != Level::Info).map(|d| format!("{} {}: {}", d.code, d.path, d.message)).collect()
}

/// 某演员在 t 的姿态指纹（骨骼世界矩阵 + 挂点 + 层），用于纯函数比较。
fn fingerprint(p: &Prepared, a: usize, t: f64, fp: bool) -> Option<String> {
    let m = p.models[a].as_ref()?;
    let d = p.drive(a, t)?;
    let cx = Ctx { ix: &p.ix, vis: &p.vis };
    let f = m.frame(&cx, a, t, &d, fp, &|tt| p.drive(a, tt));
    let bones: Vec<String> = f.pose.bones.iter().map(|b| format!("{:?}{}", b.world.cols, b.visible)).collect();
    Some(format!("{}|{:?}|{:?}|{}|{}", f.base, f.layers, f.anchors, f.presence, bones.join(";")))
}

#[test]
fn models_load_without_warnings_and_share_assets() {
    for (name, vis, stage_file, expect) in [
        ("prism-choir", PRISM_ACTORS, "examples/director/stage.prism_choir.json", vec![("colossus", "knell_reliquary"), ("warden", "kiln_tender"), ("binder.lumen_sprite.1", "lumen_moth")]),
        ("bramble-gate", BRAMBLE_ACTORS, "examples/director/stage.bramble_gate.json", vec![("bramble_heart", "knell_reliquary"), ("thornwarden", "kiln_tender"), ("ash_moth_a", "lumen_moth")]),
    ] {
        let Some(r) = real(name) else { continue };
        let p = studio_director::prepare(&r, &ex(vis), &ex(stage_file)).unwrap();
        assert!(actor_warnings(&p).is_empty(), "{name}：{:#?}", actor_warnings(&p));
        assert!(!p.diags.0.iter().any(|d| d.code == "actor.anim.fallback"), "{name}：动作应全部有片段");
        assert_eq!(p.assets.len(), 3, "{name}：三个资产各载入一次");
        for (id, stem) in expect {
            let m = p.models[actor(&p, id)].as_ref().unwrap_or_else(|| panic!("{name}/{id} 未绑定模型"));
            assert!(m.asset.model_path.ends_with(&format!("{stem}.bbmodel")));
            assert_eq!(m.asset.model_sha256.len(), 64);
            assert!(m.asset.sidecar_sha256.is_some(), "材质 sidecar 应载入");
        }
        // 同模型多实例共享同一份资产。
        let users: Vec<&Arc<_>> = p.models.iter().flatten().filter(|m| m.asset.model_path.ends_with("lumen_moth.bbmodel")).map(|m| &m.asset).collect();
        assert!(users.len() >= 2 && users.iter().all(|a| Arc::ptr_eq(a, users[0])), "{name}：飞蛾实例应共享资产");
        let rows = p.actor_assets_json();
        assert_eq!(rows.as_array().unwrap().len(), 3);
        assert!(rows.as_array().unwrap().iter().all(|r| r["modelSha256"].as_str().map(str::len) == Some(64)), "{rows}");
    }
}

#[test]
fn actor_bindings_only_replace_actor_looks() {
    for (orig, new) in [("examples/director/visuals.prism_choir.json", PRISM_ACTORS), ("examples/director/visuals.bramble_gate.json", BRAMBLE_ACTORS)] {
        let a: Value = serde_json::from_str(&std::fs::read_to_string(ex(orig)).unwrap()).unwrap();
        let b: Value = serde_json::from_str(&std::fs::read_to_string(ex(new)).unwrap()).unwrap();
        for k in a.as_object().unwrap().keys().filter(|k| *k != "actors" && *k != "note") {
            assert_eq!(a[k], b[k], "{new}.{k} 应与原绑定一致（技能映射沿用）");
        }
        for (key, look) in b["actors"]["byModel"].as_object().unwrap() {
            if look["archetype"] == "model" {
                match a["actors"]["byModel"].get(key) {
                    Some(o) => assert_eq!(&look["fallback"], o, "{key} 的回退外观应为原外观"),
                    None => assert!(look["fallback"]["archetype"].as_str().is_some_and(|x| x != "model"), "{key} 应带内建回退外观"),
                }
            } else {
                assert_eq!(Some(look), a["actors"]["byModel"].get(key), "{key} 未换模型时不应改动");
            }
        }
    }
}

// ------------------------------------------------------------------ 纯函数、挂点、多实例

#[test]
fn pose_is_a_pure_function_of_tick_and_camera_independent() {
    let Some(p) = prism() else { return };
    let ids = ["colossus", "warden", "binder.lumen_sprite.1", "binder.lumen_sprite.2"];
    let dur = p.ix.duration();
    let ticks: Vec<f64> = (0..48).map(|i| (i as f64 * 33.37) % dur).collect();
    let seq: Vec<Vec<Option<String>>> = ticks.iter().map(|&t| ids.iter().map(|id| fingerprint(&p, actor(&p, id), t, false)).collect()).collect();
    // 乱序 + 重复取样（模拟拖动时间轴、换机位重渲）。
    let mut order: Vec<usize> = (0..ticks.len()).collect();
    let mut s = 0x9e37_79b9_u64;
    for i in (1..order.len()).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        order.swap(i, (s % (i as u64 + 1)) as usize);
    }
    for &i in order.iter().chain(order.iter().rev().take(10)) {
        for (j, id) in ids.iter().enumerate() {
            assert_eq!(fingerprint(&p, actor(&p, id), ticks[i], false), seq[i][j], "{id} @ {} 取样顺序影响结果", ticks[i]);
        }
    }
    // 第一人称只隐藏骨骼，不改动画层与挂点。
    let w = actor(&p, "warden");
    let t = 420.0;
    let (a, b) = (fingerprint(&p, w, t, false).unwrap(), fingerprint(&p, w, t, true).unwrap());
    assert_ne!(a, b);
    assert_eq!(a.split('|').take(4).collect::<Vec<_>>(), b.split('|').take(4).collect::<Vec<_>>());
}

#[test]
fn anchors_follow_locators_and_facing() {
    let Some(p) = prism() else { return };
    let cx = Ctx { ix: &p.ix, vis: &p.vis };
    for id in ["colossus", "warden", "binder.lumen_sprite.1"] {
        let a = actor(&p, id);
        let m = p.models[a].as_ref().unwrap();
        let mut checked = 0;
        for t in (0..p.ix.duration() as usize).step_by(40).map(|t| t as f64) {
            let Some(d) = p.drive(a, t) else { continue };
            if d.death_age.is_some() || d.vanish_age.is_some() {
                continue;
            }
            let f = m.frame(&cx, a, t, &d, false, &|tt| p.drive(a, tt));
            for (name, got) in [("hand_r", f.anchors.hand_r), ("hand_l", f.anchors.hand_l), ("head", f.anchors.head), ("chest", f.anchors.chest)] {
                let li = m.anchor_locator(name).unwrap_or_else(|| panic!("{id} 缺少 {name} locator"));
                let want = f.pose.locator(&m.asset.model, li).position;
                let err = (0..3).map(|k| (want[k] - got[k]).abs()).fold(0.0, f32::max);
                assert!(err < 1e-4, "{id}@{t} {name} 应取自 locator：{got:?} vs {want:?}");
            }
            let yf = studio_director::math::yaw_forward(d.yaw);
            let dot = f.anchors.forward[0] * yf[0] + f.anchors.forward[2] * yf[2];
            assert!(dot > 0.9, "{id}@{t} forward 与偏航不一致：{dot}");
            // 右手在角色右侧（right = (-fwd.z, 0, fwd.x)）。
            let rel = [f.anchors.hand_r[0] - f.anchors.hand_l[0], f.anchors.hand_r[2] - f.anchors.hand_l[2]];
            if id != "binder.lumen_sprite.1" {
                assert!(rel[0] * -yf[2] + rel[1] * yf[0] > 0.0, "{id}@{t} 左右手颠倒");
            }
            checked += 1;
        }
        assert!(checked > 5, "{id} 采样过少");
    }
}

#[test]
fn instances_keep_independent_state() {
    let Some(p) = prism() else { return };
    let sprites: Vec<usize> = (1..=6).filter_map(|i| p.ix.actor(&format!("binder.lumen_sprite.{i}"))).collect();
    assert!(sprites.len() >= 3);
    let mut differing = 0;
    let mut seen_bases = std::collections::BTreeSet::new();
    for t in (0..p.ix.duration() as usize).step_by(10).map(|t| t as f64) {
        let fps: Vec<(usize, String)> = sprites.iter().filter_map(|&a| fingerprint(&p, a, t, false).map(|f| (a, f))).collect();
        for (_, f) in &fps {
            seen_bases.insert(f.split('|').next().unwrap().to_string());
        }
        if fps.len() >= 2 && fps.windows(2).any(|w| w[0].1.split('|').nth(1) != w[1].1.split('|').nth(1)) {
            differing += 1;
        }
    }
    assert!(differing > 10, "实例的动画层应各自独立（不同出生/动作时刻）：{differing}");
    assert!(seen_bases.len() >= 2, "实例应出现不同基础动作：{seen_bases:?}");
}

#[test]
fn boss_phase_and_death_drive_model_layers() {
    let Some(p) = prism() else { return };
    let a = actor(&p, "colossus");
    let layers = |t: f64| fingerprint(&p, a, t, false).unwrap().split('|').nth(1).unwrap().to_string();
    let early = layers(200.0);
    assert!(early.contains("aura_calm") && !early.contains("aura_wrath"), "{early}");
    let phase_tick = p.ix.events().iter().find(|e| e.kind == "phase" && e.actor.as_deref() == Some("colossus")).map(|e| e.tick).expect("回放应有换阶段");
    let late = layers(phase_tick + 40.0);
    assert!(late.contains("aura_wrath") && late.contains("bloom_open"), "{late}");
    // 死亡：回放最后一帧倒下，片尾继续播 dead 并停在末帧。
    let dt = p.ix.death_tick(a, p.ix.duration() + 60.0).expect("colossus 应在回放中死亡");
    for t in [dt + 1.0, dt + 30.0] {
        let d = p.drive(a, t).expect("片尾仍有驱动");
        let cx = Ctx { ix: &p.ix, vis: &p.vis };
        let f = p.models[a].as_ref().unwrap().frame(&cx, a, t, &d, false, &|tt| p.drive(a, tt));
        assert_eq!(f.base, "death", "t={t} 应播放 dead：{:?}", f.layers);
        assert!(f.layers.iter().any(|(n, _, _)| n == "dead"));
    }
    // 打断 → stagger（打断事件的 actor 是被打断者）。
    let it = p.ix.events().iter().find(|e| e.kind == "interrupt" && e.actor.as_deref() == Some("colossus")).expect("应有打断").tick;
    assert!(layers(it + 2.0).contains("stagger"), "{}", layers(it + 2.0));
    // 受击 → flinch（守卫绑定 target:hit）。
    let w = actor(&p, "warden");
    let ht = p.ix.events().iter().find(|e| e.kind == "hit" && e.target.as_deref() == Some("warden") && e.tick > 30.0).expect("守卫应受击").tick;
    let wl = fingerprint(&p, w, ht + 1.0, false).unwrap();
    assert!(wl.split('|').nth(1).unwrap().contains("flinch"), "{wl}");
}

#[test]
fn camera_proxy_matches_model_extent() {
    let Some(p) = prism() else { return };
    let w = p.world();
    let cx = Ctx { ix: &p.ix, vis: &p.vis };
    for id in ["colossus", "warden", "binder.lumen_sprite.1"] {
        let a = actor(&p, id);
        let m = p.models[a].as_ref().unwrap();
        // 取景代理对应常态（idle/walk）轮廓；施法时的瞬时外扩不计。
        let (t, d, f) = (300..900)
            .step_by(7)
            .filter_map(|t| {
                let t = t as f64;
                let d = p.drive(a, t)?;
                let f = m.frame(&cx, a, t, &d, false, &|tt| p.drive(a, tt));
                let steady = f.layers.iter().all(|(n, _, w)| ["idle", "walk", "aura_calm", "aura_wrath", "bloom_open"].contains(&n.as_str()) && *w == 1.0);
                (steady && (f.base == "clip:idle" || f.base == "clip:walk")).then_some((t, d, f))
            })
            .next()
            .unwrap_or_else(|| panic!("{id} 找不到常态帧"));
        let g = f.pose.geometry(&m.asset.model);
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in g.batches.iter().flat_map(|b| &b.vertices) {
            for k in 0..3 {
                lo[k] = lo[k].min(v.position[k]);
                hi[k] = hi[k].max(v.position[k]);
            }
        }
        let center = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let half = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
        let proxy = studio_director::rig::build(&w.looks[a], &d).anchors;
        let off = ((proxy.center[0] - center[0]).powi(2) + (proxy.center[1] - center[1]).powi(2) + (proxy.center[2] - center[2]).powi(2)).sqrt();
        assert!(off < 0.35 * half.max(0.5), "{id}@{t} 取景中心偏离模型 {off:.2}（半径 {half:.2}）");
        let k = proxy.radius / half;
        assert!((0.6..1.6).contains(&k), "{id}@{t} 取景半径比 {k:.2}");
    }
}

#[test]
fn gpu_seek_and_camera_history_do_not_change_pixels() {
    let Some(p) = prism() else { return };
    let mk = |eye: [f32; 3]| Job::plan(&p, shot_fixed(eye, [0.0, 65.0, 0.0]));
    let main = mk([6.0, 70.0, -12.0]);
    let other = mk([-14.0, 74.0, 10.0]);
    // 二阶段：光环（加色）、花瓣、多只灯蛾（半透明）同屏。
    let t = 612.5;
    let mut r1 = match Renderer::new(&p, 320, 180) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("SKIP：没有可用 GPU 适配器（{e}）");
            return;
        }
    };
    r1.render(&main, t, true, true).unwrap();
    let h1 = studio_director::session::sha256_hex(&r1.img.data);
    drop(r1);
    let mut r2 = Renderer::new(&p, 320, 180).unwrap();
    for (job, tt) in [(&other, 1400.0), (&main, 90.0), (&other, 613.0), (&main, 1599.0), (&other, 20.0)] {
        r2.render(job, tt, true, true).unwrap();
    }
    r2.render(&main, t, true, true).unwrap();
    assert_eq!(h1, studio_director::session::sha256_hex(&r2.img.data), "跳转历史与机位历史不应影响同一 tick 的画面");
}

// ------------------------------------------------------------------ 回退与诊断

fn mini_replay(n: usize, model: &str) -> ReplayIndex {
    let actors: Vec<Value> = (0..n).map(|i| json!({"id": format!("m{i}"), "team": "t", "role": "summon", "name": "M", "model": model})).collect();
    let frames: Vec<Value> = [0, 20, 40]
        .iter()
        .map(|&t| {
            let st: Vec<Value> = (0..n)
                .map(|i| {
                    let (x, z) = ((i % 8) as f64 * 1.6 - 5.6, (i / 8) as f64 * 1.6 - 2.0);
                    json!({"id": format!("m{i}"), "pos": [x, 64, z + t as f64 * 0.02], "yaw": 180, "hp": 10, "maxHp": 10, "action": if t == 20 { "cast" } else { "idle" }, "alive": true})
                })
                .collect();
            json!({"tick": t, "actors": st})
        })
        .collect();
    let v = json!({"format": "studio.replay", "version": 1, "id": "mini", "tickRate": 20, "durationTicks": 40, "actors": actors, "frames": frames, "events": []});
    replay::load_str(&v.to_string()).unwrap()
}

fn prism_visuals() -> Value {
    serde_json::from_str(&std::fs::read_to_string(ex(PRISM_ACTORS)).unwrap()).unwrap()
}

#[test]
fn missing_model_falls_back_with_diagnostic() {
    let mut vis = prism_visuals();
    vis["actors"]["byModel"]["studio:lumen_sprite"]["model"] = json!("does_not_exist.bbmodel");
    let p = with_visuals(mini_replay(2, "studio:lumen_sprite"), &vis, "examples/director/stage.prism_choir.json");
    assert!(p.models.iter().all(Option::is_none));
    assert!(p.diags.0.iter().any(|d| d.code == "actor.model.fallback" && d.level == Level::Warn), "{:?}", p.diags.0);
    assert_eq!(p.looks[0].archetype, "wisp", "应改画回退外观");

    // 没有 fallback 时退到默认人形，仍可渲染。
    vis["actors"]["byModel"]["studio:lumen_sprite"].as_object_mut().unwrap().remove("fallback");
    let p = with_visuals(mini_replay(1, "studio:lumen_sprite"), &vis, "examples/director/stage.prism_choir.json");
    assert_eq!(p.looks[0].archetype, "humanoid");
}

#[test]
fn missing_animation_and_locator_are_reported() {
    let mut vis = prism_visuals();
    let look = &mut vis["actors"]["byModel"]["studio:lumen_sprite"];
    look["rig"]["actions"] = json!({"cast": "no_such_clip"});
    look["rig"]["locators"] = json!({"hand_r": "no_such_locator"});
    let p = with_visuals(mini_replay(1, "studio:lumen_sprite"), &vis, "examples/director/stage.prism_choir.json");
    let codes: Vec<&str> = p.diags.0.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"actor.anim.missing"), "{codes:?}");
    assert!(codes.contains(&"actor.locator.missing"), "{codes:?}");
    // 映射落空后按回退链播放，并汇总报告用到的回退。
    let m = p.models[0].as_ref().expect("模型本身可用");
    assert!(m.anchor_locator("hand_r").is_none());
    let fp = fingerprint(&p, 0, 20.0, false).unwrap();
    assert!(!fp.starts_with("rest"), "{fp}");

    // 绑到缺少多种片段的模型：每个落空的动作都列在 actor.anim.fallback 里。
    let mut vis = prism_visuals();
    vis["actors"]["byModel"]["studio:prism_colossus"]["model"] = json!("lumen_moth.bbmodel");
    vis["actors"]["byModel"]["studio:prism_colossus"]["sidecar"] = json!("lumen_moth.fx.json");
    if let Some(r) = real("prism-choir") {
        let ix = replay::load_file(&r).unwrap();
        let p = with_visuals(ix, &vis, "examples/director/stage.prism_choir.json");
        let fb: Vec<&str> = p.diags.0.iter().filter(|d| d.code == "actor.anim.fallback").map(|d| d.message.as_str()).collect();
        assert!(fb.iter().any(|m| m.contains("colossus")), "{fb:?}");
        assert!(p.diags.0.iter().any(|d| d.code == "actor.anim.missing"), "rig 里的 stagger/dead 等应报缺失");
    }
}

// ------------------------------------------------------------------ GPU：资源复用与原内建回归

fn shot_fixed(eye: [f32; 3], target: [f32; 3]) -> shot::ShotDoc {
    let v = json!({"format": "studio.director.shot", "version": 1, "output": {"width": 320, "height": 180, "fps": 30}, "hud": false,
        "camera": {"mode": "fixed", "eye": eye, "target": target, "fov": 60}});
    shot::load_str(&v.to_string()).unwrap()
}

#[test]
fn gpu_textures_are_shared_across_instances() {
    let vis = prism_visuals();
    let mut rows = Vec::new();
    for n in [1usize, 8, 32] {
        let p = with_visuals(mini_replay(n, "studio:lumen_sprite"), &vis, "examples/director/stage.prism_choir.json");
        assert_eq!(p.assets.len(), 1);
        let mut r = match Renderer::new(&p, 320, 180) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("SKIP：没有可用 GPU 适配器（{e}）");
                return;
            }
        };
        let job = Job::plan(&p, shot_fixed([0.0, 70.0, -14.0], [0.0, 64.5, 0.0]));
        for t in [0.0, 10.0, 25.0] {
            r.render(&job, t, false, true).unwrap();
        }
        let s = r.gpu.actor_stats.clone();
        assert_eq!(s.last_instances, n);
        assert_eq!(s.assets_uploaded, 1, "资产只上传一次");
        rows.push((n, s));
    }
    let tex: Vec<usize> = rows.iter().map(|(_, s)| s.textures_created).collect();
    assert!(tex.iter().all(|&x| x == tex[0] && x > 0), "贴图数应与实例数无关：{tex:?}");
    // 不透明批次跨实例合并：绘制数增长远小于实例数。
    let (d1, d32) = (rows[0].1.last_draws, rows[2].1.last_draws);
    assert!(d32 < d1 * 32 / 2, "批次应合并：1 实例 {d1} 次，32 实例 {d32} 次");
    assert_eq!(rows[2].1.last_triangles, rows[0].1.last_triangles * 32);
}

#[test]
fn builtin_looks_are_untouched() {
    let Some(r) = real("prism-choir") else { return };
    let p = studio_director::prepare(&r, &ex("examples/director/visuals.prism_choir.json"), &ex("examples/director/stage.prism_choir.json")).unwrap();
    assert!(p.models.iter().all(Option::is_none) && p.assets.is_empty(), "原绑定不应载入任何模型");
    assert!(!p.diags.0.iter().any(|d| d.code.starts_with("actor.")));
}

/// QA：实例数扩展下的 GPU 资源与耗时，写入 out/director-actors-qa/instances.json。
/// `cargo test --release --test actors qa_instance_scaling -- --ignored`
#[test]
#[ignore]
fn qa_instance_scaling() {
    let vis = prism_visuals();
    let mut rows = Vec::new();
    for (model, n) in [("studio:lumen_sprite", 1usize), ("studio:lumen_sprite", 8), ("studio:lumen_sprite", 32), ("studio:lumen_sprite", 64), ("studio:block_hero_guardian", 1), ("studio:block_hero_guardian", 32), ("studio:prism_colossus", 1), ("studio:prism_colossus", 16)] {
        let p = with_visuals(mini_replay(n, model), &vis, "examples/director/stage.prism_choir.json");
        let mut r = Renderer::new(&p, 1280, 720).expect("需要 GPU");
        let job = Job::plan(&p, shot_fixed([0.0, 76.0, -26.0], [0.0, 64.5, 0.0]));
        r.render(&job, 0.0, false, true).unwrap();
        let frames = 60;
        let t0 = std::time::Instant::now();
        for i in 0..frames {
            r.render(&job, i as f64 * 40.0 / frames as f64, false, true).unwrap();
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / frames as f64;
        let s = r.gpu.actor_stats.clone();
        rows.push(json!({"model": model, "instances": n, "msPerFrame": (ms * 100.0).round() / 100.0, "stats": s, "assets": p.actor_assets_json()}));
    }
    let dir = ex("out/director-actors-qa");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("instances.json"), serde_json::to_string_pretty(&json!({"resolution": [1280, 720], "rows": rows})).unwrap()).unwrap();
}
