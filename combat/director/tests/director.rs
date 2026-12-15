//! 导演层回归测试：回放规范化 / 插值 / 配对 / 时间映射 / 可寻址机位 / 多机位 / 事件同步 / 确定性 / 通用性。
//!
//! GPU 相关用例在没有可用适配器时跳过（打印 SKIP），其余用例是纯 CPU。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_director::replay::{self, Replay, ReplayIndex};
use studio_director::scene::Prepared;
use studio_director::session::{self, Job, Renderer};
use studio_director::shot::{self, ShotDoc, SpeedSeg, TimeMap};
use studio_director::{fixture, math, stage, visual};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ex(p: &str) -> PathBuf {
    root().join(p)
}

fn fixture_replay() -> Replay {
    let st = stage::load_file(&ex("examples/director/stage.crystal_hollow.json")).unwrap();
    fixture::crystal_colossus(&st)
}

fn prepared(replay: &Path, visuals: &str, stage_path: &str) -> Prepared {
    studio_director::prepare(replay, &ex(visuals), &ex(stage_path)).unwrap()
}

fn fixture_prepared() -> Prepared {
    let st = stage::load_file(&ex("examples/director/stage.crystal_hollow.json")).unwrap();
    let ix = ReplayIndex::build(fixture::crystal_colossus(&st));
    let vis_path = ex("examples/director/visuals.crystal.json");
    let vis = visual::load_str(&std::fs::read_to_string(&vis_path).unwrap()).unwrap();
    Prepared::new(ix, vis, vis_path.parent().unwrap().to_path_buf(), st)
}

fn real(name: &str) -> Option<PathBuf> {
    let p = ex(&format!("examples/combat/{name}.replay.json"));
    if p.exists() {
        Some(p)
    } else {
        eprintln!("SKIP：缺少 {}", p.display());
        None
    }
}

fn shot_doc(v: Value) -> ShotDoc {
    shot::load_str(&v.to_string()).unwrap()
}

fn mini(frames: Value, events: Value, extra: Value) -> ReplayIndex {
    let mut v = json!({
        "format": "studio.replay", "version": 1, "id": "mini", "tickRate": 20, "durationTicks": 40,
        "actors": [{"id": "a", "team": "t", "role": "r", "name": "A"}, {"id": "b", "team": "u", "role": "r", "name": "B"}],
        "frames": frames, "events": events,
    });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    replay::load_str(&v.to_string()).unwrap()
}

fn st(id: &str, x: f64, yaw: f64, alive: bool) -> Value {
    json!({"id": id, "pos": [x, 0, 0], "yaw": yaw, "hp": 10, "maxHp": 10, "action": "idle", "alive": alive})
}

// ------------------------------------------------------------------ 回放层

#[test]
fn out_of_order_and_duplicate_input_normalizes_to_same_canonical_json() {
    let r = fixture_replay();
    let base = ReplayIndex::build(r.clone()).canonical_json();

    let mut shuffled = r.clone();
    // 帧：倒序 + 重复若干帧（同 tick 合并后应与原样一致）。
    shuffled.frames.reverse();
    let dups: Vec<_> = shuffled.frames.iter().step_by(37).cloned().collect();
    shuffled.frames.extend(dups);
    // 事件：按 tick 分组后倒序拼接（同 tick 内保持原相对顺序，稳定排序应还原）。
    let mut groups: BTreeMap<i64, Vec<replay::Event>> = BTreeMap::new();
    for e in shuffled.events.drain(..) {
        groups.entry((e.tick * 1000.0) as i64).or_default().push(e);
    }
    for (_, g) in groups.into_iter().rev() {
        shuffled.events.extend(g);
    }
    let ix = ReplayIndex::build(shuffled);
    assert_eq!(ix.canonical_json(), base, "乱序/重复输入规范化后必须与有序输入逐字节一致");
    assert!(ix.diags.0.iter().any(|d| d.code == "frames.unsorted"));
    assert!(ix.diags.0.iter().any(|d| d.code == "frame.dup"));
}

#[test]
fn interpolation_midpoint_yaw_wrap_and_no_lerp_across_death_or_teleport() {
    let frames = json!([
        {"tick": 0, "actors": [st("a", 0.0, 350.0, true), st("b", 0.0, 0.0, true)]},
        {"tick": 10, "actors": [st("a", 10.0, 10.0, true), st("b", 0.0, 0.0, true)]},
        {"tick": 11, "actors": [st("a", 10.5, 10.0, false), st("b", 0.0, 0.0, true)]},
        {"tick": 20, "actors": [st("a", 10.5, 10.0, false), st("b", 0.0, 0.0, true)]},
        {"tick": 21, "actors": [st("a", 10.5, 10.0, false), st("b", 30.0, 0.0, true)]},
    ]);
    let ix = mini(frames, json!([]), json!({"yawConvention": "studio"}));
    let a = ix.actor("a").unwrap();
    let b = ix.actor("b").unwrap();
    let s = ix.sample(a, 5.0).unwrap();
    assert!((s.pos[0] - 5.0).abs() < 1e-4, "中点插值：{:?}", s.pos);
    assert!(math::wrap_deg(s.yaw).abs() < 1e-3, "350° → 10° 走最短弧，中点应为 0°，实际 {}", s.yaw);
    // 存活切换：10 → 11 之间不插值，保持死亡前的姿态。
    let s = ix.sample(a, 10.5).unwrap();
    assert!((s.pos[0] - 10.0).abs() < 1e-4 && s.alive);
    // 瞬移（30 格/tick）不插值。
    let s = ix.sample(b, 20.5).unwrap();
    assert!(s.pos[0].abs() < 1e-4, "瞬移不应插值：{:?}", s.pos);
    // 首帧之前不在场。
    assert!(!ix.sample(a, -1.0).unwrap().present);
}

#[test]
fn minecraft_yaw_is_the_contract_default() {
    let frames = json!([{"tick": 0, "actors": [st("a", 0.0, 90.0, true), st("b", 0.0, 0.0, true)]}]);
    let ix = mini(frames, json!([]), json!({}));
    assert_eq!(ix.yaw_convention(), "minecraft");
    let s = ix.sample(ix.actor("a").unwrap(), 0.0).unwrap();
    let f = math::yaw_forward(s.yaw);
    // 合同：Minecraft yaw 90 朝 −X。
    assert!((f[0] + 1.0).abs() < 1e-4 && f[2].abs() < 1e-4, "forward = {f:?}");
    let ix = mini(json!([{"tick": 0, "actors": [st("a", 0.0, 90.0, true)]}]), json!([]), json!({"yawConvention": "studio"}));
    let f = math::yaw_forward(ix.sample(ix.actor("a").unwrap(), 0.0).unwrap().yaw);
    assert!((f[0] - 1.0).abs() < 1e-4);
}

#[test]
fn instance_pairing_objects_and_unknown_events() {
    let frames = json!([{"tick": 0, "actors": [st("a", 0.0, 0.0, true), st("b", 3.0, 0.0, true)]}, {"tick": 40, "actors": [st("a", 0.0, 0.0, true), st("b", 3.0, 0.0, true)]}]);
    let events = json!([
        {"tick": 2, "type": "cast", "actor": "a", "ability": "bolt", "target": "b", "duration": 6},
        {"tick": 8, "type": "release", "actor": "a", "ability": "bolt", "target": "b"},
        {"tick": 8, "type": "telegraph", "actor": "a", "ability": "bolt", "pos": [3, 0, 0], "id": 7, "shape": "circle", "radius": 2, "duration": 12},
        {"tick": 20, "type": "area", "actor": "a", "ability": "bolt", "pos": [3, 0, 0], "id": 7, "shape": "circle", "radius": 2},
        {"tick": 10, "type": "cast", "actor": "b", "ability": "roar"},
        {"tick": 14, "type": "interrupt", "actor": "b", "ability": "roar", "reason": "interrupted"},
        {"tick": 15, "type": "telegraph", "actor": "b", "ability": "slam", "pos": [0, 0, 0], "id": 9, "duration": 20},
        {"tick": 18, "type": "cancel", "ref": 9, "kind": "telegraph", "reason": "phase"},
        {"tick": 19, "type": "projectile", "actor": "a", "ability": "bolt", "target": "b", "pos": [0, 0, 0], "id": 9, "to": [3, 0, 0], "duration": 5},
        {"tick": 21, "type": "glitter", "actor": "a"}
    ]);
    let ix = mini(frames, events, json!({}));
    let bolt = ix.instances.iter().find(|i| i.ability == "bolt").unwrap();
    assert_eq!((bolt.cast, bolt.release, bolt.interrupted), (Some(2.0), Some(8.0), false));
    let roar = ix.instances.iter().find(|i| i.ability == "roar").unwrap();
    assert!(roar.interrupted && roar.end == Some(14.0));
    // 合同对象：telegraph#7 由 area#7 结算；telegraph#9 被 cancel；投射物 id 与区域 id 分命名空间。
    let ev = ix.events();
    let tel7 = ev.iter().position(|e| e.kind == "telegraph" && e.num("id") == Some(7.0)).unwrap();
    let tel9 = ev.iter().position(|e| e.kind == "telegraph" && e.num("id") == Some(9.0)).unwrap();
    let proj9 = ev.iter().position(|e| e.kind == "projectile").unwrap();
    assert_eq!(ix.object_end[&tel7].tick, 20.0);
    assert!(!ix.object_end[&tel7].cancelled);
    assert!(ix.object_end[&tel9].cancelled && ix.object_end[&tel9].tick == 18.0);
    assert!(!ix.object_end.contains_key(&proj9));
    // 带 id 的 telegraph 不另起技能实例。
    assert_eq!(ix.instances.iter().filter(|i| i.ability == "bolt").count(), 1);
    // 未知类型保留并给出 info 诊断。
    assert!(ev.iter().any(|e| e.kind == "glitter"));
    assert!(ix.diags.0.iter().any(|d| d.code == "event.unknownType"));
}

#[test]
fn time_map_slowmo_and_event_frames() {
    let manual = [SpeedSeg { from_tick: 40.0, to_tick: 60.0, rate: 0.25 }];
    let tm = TimeMap::build(0.0, 100.0, 30, 20.0, &manual, &[]);
    // 80 tick 常速 = 4 s；20 tick 以 1/4 速 = 4 s（含渐变，允许少量误差）。
    let secs = tm.frames() as f64 / 30.0;
    assert!((7.0..9.5).contains(&secs), "总时长 {secs}s");
    assert!(tm.ticks.windows(2).all(|w| w[1] >= w[0]), "tick 序列单调");
    for &e in &[10.0, 45.0, 59.0, 99.0] {
        let f = tm.frame_of(e).unwrap();
        assert!(tm.ticks[f] >= e - 1e-9 && (f == 0 || tm.ticks[f - 1] < e), "事件 {e} 落在帧 {f}");
    }
    let slow = tm.frame_of(50.0).unwrap();
    assert!(tm.rate_at_frame(slow) < 0.3);
}

// ------------------------------------------------------------------ 导演层（无 GPU）

#[test]
fn camera_is_seekable_and_plan_is_deterministic() {
    let p = fixture_prepared();
    let full = Job::plan(&p, shot_doc(json!({"format": "studio.director.shot", "version": 1, "camera": {"mode": "auto"}})));
    let slice = Job::plan(&p, shot_doc(json!({"format": "studio.director.shot", "version": 1, "camera": {"mode": "auto"}, "range": {"fromTick": 300, "toTick": 420}, "speed": [{"fromTick": 330, "toTick": 360, "rate": 0.3}]})));
    for t in [300.0, 333.3, 359.75, 419.0] {
        let (a, b) = (full.camera_at(&p, t, 0.0), slice.camera_at(&p, t, 0.0));
        assert!(math::dist(a.eye, b.eye) < 1e-5 && math::dist(a.target, b.target) < 1e-5, "t={t}：时间片与全片机位必须一致");
    }
    let again = Job::plan(&p, shot_doc(json!({"format": "studio.director.shot", "version": 1, "camera": {"mode": "auto"}})));
    assert_eq!(serde_json::to_string(&full.path.shots).unwrap(), serde_json::to_string(&again.path.shots).unwrap());
    assert!(full.path.shots.len() >= 8, "自动导演应切出多个镜头");
}

#[test]
fn bindings_not_hardcoded_in_rust() {
    // 绑定文件里的技能名、动画名都不应出现在 Rust 源码（夹具除外）。
    let mut names = Vec::new();
    for f in ["visuals.crystal.json", "visuals.prism_choir.json", "visuals.bramble_gate.json"] {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(ex(&format!("examples/director/{f}"))).unwrap()).unwrap();
        names.extend(v["abilities"].as_object().unwrap().keys().cloned());
        names.extend(v["anims"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default());
    }
    names.retain(|n| !matches!(n.as_str(), "slam" | "kick" | "shout" | "brace" | "lash" | "zap"));
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut bad = Vec::new();
    for entry in std::fs::read_dir(&src).unwrap().chain(std::fs::read_dir(src.join("bin")).unwrap()) {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") || path.file_name().unwrap() == "fixture.rs" {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for n in &names {
            if text.contains(&format!("\"{n}\"")) {
                bad.push(format!("{}: {n}", path.display()));
            }
        }
        // 渲染路径不依赖夹具。
        if !path.ends_with("lib.rs") && !path.ends_with("studio-director.rs") {
            assert!(!text.contains("fixture::"), "{} 引用了夹具", path.display());
        }
    }
    assert!(bad.is_empty(), "技能/动画名被写死在 Rust 里：{bad:?}");
}

#[test]
fn real_combat_replays_load_cleanly() {
    for (name, vis, stg) in [
        ("prism-choir", "examples/director/visuals.prism_choir.json", "examples/director/stage.prism_choir.json"),
        ("bramble-gate", "examples/director/visuals.bramble_gate.json", "examples/director/stage.bramble_gate.json"),
    ] {
        let Some(path) = real(name) else { continue };
        let p = prepared(&path, vis, stg);
        assert_eq!(p.ix.yaw_convention(), "minecraft");
        let bad: Vec<_> = p.diags.0.iter().filter(|d| d.level != studio_director::diag::Level::Info).map(|d| format!("{} {}", d.code, d.message)).collect();
        assert!(bad.is_empty(), "{name}：{bad:?}");
        // 每个带 id 的预警都能找到结算或取消。
        for (i, e) in p.ix.events().iter().enumerate() {
            if e.kind == "telegraph" && e.object_key().is_some() && e.tick + e.duration.unwrap_or(0.0) < p.ix.duration() - 1.0 {
                assert!(p.ix.object_end.contains_key(&i), "{name} events[{i}] 预警没有结算");
            }
        }
        // 被移除的召唤物在移除后（留出消散时间）不再出现。
        for (a, def) in p.ix.actors().iter().enumerate() {
            if let Some(rm) = def.extra.get("removedTick").and_then(Value::as_f64) {
                assert!(!p.ix.sample(a, rm + replay::GONE_LINGER + 1.0).unwrap().present, "{name} {} 移除后仍在场", def.id);
                assert!(p.ix.sample(a, rm - 1.0).unwrap().present);
            }
        }
        let job = Job::plan(&p, shot_doc(json!({"format": "studio.director.shot", "version": 1, "camera": {"mode": "auto"}, "autoSlowmo": true})));
        assert!(job.path.shots.len() >= 10, "{name} 镜头数 {}", job.path.shots.len());
    }
}

// ------------------------------------------------------------------ GPU

fn gpu_renderer<'p>(p: &'p Prepared) -> Option<Renderer<'p>> {
    match Renderer::new(p, 480, 270) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIP：没有可用 GPU 适配器（{e}）");
            None
        }
    }
}

fn small(camera: Value, extra: Value) -> ShotDoc {
    let mut v = json!({"format": "studio.director.shot", "version": 1, "output": {"width": 480, "height": 270, "fps": 30}, "camera": camera});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    shot_doc(v)
}

fn img_hash(r: &Renderer) -> String {
    session::sha256_hex(&r.img.data)
}

#[test]
fn gpu_multi_camera_determinism_and_no_particles() {
    let p = fixture_prepared();
    let Some(mut r) = gpu_renderer(&p) else { return };
    let t = 300.0;
    let mut hashes = Vec::new();
    for cam in [json!({"mode": "overview"}), json!({"mode": "first_person", "actor": "warden"}), json!({"mode": "third_person", "actor": "arcanist"}), json!({"mode": "auto"})] {
        let job = Job::plan(&p, small(cam.clone(), json!({})));
        let (_, d) = r.render(&job, t, true, true).unwrap();
        assert!(!d.blank, "{cam} 空帧");
        hashes.push(img_hash(&r));
    }
    let uniq: std::collections::BTreeSet<_> = hashes.iter().collect();
    assert_eq!(uniq.len(), hashes.len(), "同一 tick 的不同机位应得到不同画面");

    // 同一请求渲染两次逐字节一致（新建渲染器）。
    let job = Job::plan(&p, small(json!({"mode": "auto"}), json!({})));
    r.render(&job, 455.5, true, true).unwrap();
    let h1 = img_hash(&r);
    drop(r);
    let mut r2 = gpu_renderer(&p).unwrap();
    r2.render(&job, 455.5, true, true).unwrap();
    assert_eq!(h1, img_hash(&r2), "重渲染必须确定");

    // 关闭粒子：主体仍可见、画面非空。
    for t in [160.0, 300.0, 455.0, 620.0] {
        let (info, d) = r2.render(&job, t, false, false).unwrap();
        assert!(!d.blank && d.subjects > 0 && d.visible == d.subjects, "t={t} 无粒子时主体可见 {}/{}", d.visible, d.subjects);
        assert!(info.part_count > 50);
    }
}

#[test]
fn gpu_event_sync_under_slowmo_and_other_binding() {
    let tmp = std::env::temp_dir().join(format!("studio-director-test-{}", std::process::id()));
    let p = fixture_prepared();
    let Some(mut r) = gpu_renderer(&p) else { return };
    let shot = small(json!({"mode": "auto"}), json!({"range": {"fromTick": 140, "toTick": 260}, "speed": [{"fromTick": 180, "toTick": 210, "rate": 0.25}], "autoSlowmo": true}));
    let out = session::Output { dir: tmp.clone(), name: "sync".into(), video: false, keyframes: false, inputs: BTreeMap::new() };
    let rep = session::run(&p, shot, &out, Some(&mut r)).unwrap();
    let sync = &rep["eventSync"];
    assert!(sync["checked"].as_u64().unwrap() > 5);
    assert_eq!(sync["checked"], sync["visualActiveOnEventFrame"], "慢放下事件帧的视觉必须已激活：{sync}");
    assert_eq!(rep["visibility"]["blankFrames"], 0);
    drop(r);

    // 另一份真实回放 + 完全不同的绑定：不改 Rust 即可出片。
    if let Some(path) = real("bramble-gate") {
        let p = prepared(&path, "examples/director/visuals.bramble_gate.json", "examples/director/stage.bramble_gate.json");
        let mut r = gpu_renderer(&p).unwrap();
        let shot = small(json!({"mode": "auto"}), json!({"range": {"fromTick": 20, "toTick": 200}}));
        let out = session::Output { dir: tmp.clone(), name: "bramble".into(), video: false, keyframes: false, inputs: BTreeMap::new() };
        let rep = session::run(&p, shot, &out, Some(&mut r)).unwrap();
        assert_eq!(rep["eventSync"]["checked"], rep["eventSync"]["visualActiveOnEventFrame"]);
        assert_eq!(rep["visibility"]["blankFrames"], 0);
        assert!(rep["visibility"]["ratio"].as_f64().unwrap() > 0.9);
    }
    let _ = std::fs::remove_dir_all(tmp);
}
