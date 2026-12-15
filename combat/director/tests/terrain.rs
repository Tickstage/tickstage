//! 回放真实地形：解析与核对、舞台盒体、GPU 地形缓存、镜头避墙 / 识别遮挡、旧平地兼容。
//! 只依赖回放里的数据（障碍 id、演员表），不写死场景或角色名。

use std::path::PathBuf;

use serde_json::{json, Value};
use studio_director::camera::{Cam, GRID, NEAR_CLEAR};
use studio_director::diag::{Diags, Level};
use studio_director::fx::FxOut;
use studio_director::math::{self, V3};
use studio_director::render::{ExtFrame, Frame};
use studio_director::replay::{self, terrain::{point_aabb_dist, Terrain}};
use studio_director::scene::{FrameOpts, Gpu, Prepared};
use studio_director::session::Job;
use studio_director::stage::{self, Stage};
use studio_director::{shot, visual};

fn ex(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
}

const REPLAY: &str = "examples/combat/terrain/pillar-gate.replay.json";
const VISUALS: &str = "examples/director/terrain/visuals.pillar_gate.json";
const STAGE: &str = "examples/director/terrain/stage.pillar_gate.json";

fn replay_json() -> Value {
    serde_json::from_str(&std::fs::read_to_string(ex(REPLAY)).unwrap()).unwrap()
}

fn prepared_from(rj: &Value) -> Prepared {
    let ix = replay::load_str(&rj.to_string()).unwrap();
    let vis = visual::load_str(&std::fs::read_to_string(ex(VISUALS)).unwrap()).unwrap();
    let st = stage::load_file(&ex(STAGE)).unwrap();
    Prepared::new(ix, vis, ex("examples/director/terrain"), st)
}

fn warnings(d: &Diags) -> Vec<String> {
    d.0.iter().filter(|x| x.level != Level::Info).map(|x| format!("{} {}", x.code, x.message)).collect()
}

fn codes(d: &Diags) -> Vec<String> {
    d.0.iter().map(|x| x.code.clone()).collect()
}

fn shot_doc(camera: Value) -> shot::ShotDoc {
    let v = json!({"format": "studio.director.shot", "version": 1, "output": {"width": 640, "height": 360, "fps": 30}, "hud": false, "camera": camera});
    shot::load_str(&v.to_string()).unwrap()
}

fn inside_box(p: V3, min: V3, max: V3, pad: f32) -> bool {
    (0..3).all(|k| p[k] > min[k] - pad && p[k] < max[k] + pad)
}

/// 开局就在场、并非召唤物的演员（按回放演员表，不认名字）。
fn principals(p: &Prepared) -> Vec<String> {
    let ix = &p.ix;
    ix.actors().iter().enumerate().filter(|(i, a)| ix.first_tick(*i).is_some_and(|t| t <= 1.0) && a.role != "summon").map(|(_, a)| a.id.clone()).collect()
}

// ------------------------------------------------------------------ 解析、核对、舞台盒体

#[test]
fn replay_terrain_reaches_stage_without_warnings() {
    let rj = replay_json();
    let p = prepared_from(&rj);
    let t = p.ix.terrain.as_ref().expect("回放 terrain 应被解析");
    let obstacles = rj["terrain"]["obstacles"].as_array().unwrap();
    assert_eq!(t.obstacles.len(), obstacles.len());
    assert!(warnings(&p.ix.diags).is_empty(), "回放核对：{:?}", warnings(&p.ix.diags));
    assert!(warnings(&p.diags).is_empty(), "整体诊断：{:?}", warnings(&p.diags));
    // 每个障碍（含 active=false 的门楣类装饰）都按真实坐标进舞台。
    assert_eq!(p.stage.boxes.len(), obstacles.len());
    for o in obstacles {
        let id = o["id"].as_str().unwrap();
        let b = p.stage.boxes.iter().find(|b| b.id == id).unwrap_or_else(|| panic!("{id} 未进舞台"));
        let v = |k: &str, i: usize| o[k][i].as_f64().unwrap() as f32;
        assert_eq!(b.min, [v("min", 0), v("min", 1), v("min", 2)]);
        assert_eq!(b.max, [v("max", 0), v("max", 1), v("max", 2)]);
        assert_eq!(b.active, o["active"].as_bool().unwrap_or(true));
        if let Some(m) = o["material"].as_str() {
            assert_eq!(Some(b.material), stage::terrain_material(m), "{id} 材质 {m}");
        }
    }
    assert!(p.stage.boxes.iter().any(|b| !b.active), "示例应含不挡行走、但要画出来的障碍");
    // 旧平地舞台完全不受影响。
    let plain = stage::load_file(&ex(STAGE)).unwrap();
    assert!(plain.boxes.is_empty() && plain.terrain_key.is_none());
    assert_eq!(plain.render_key(), plain.doc.id);
    assert_ne!(p.stage.render_key(), plain.render_key());
}

#[test]
fn mismatched_terrain_is_reported_not_silently_drawn() {
    let base = replay_json();
    let obstacle_ids: Vec<String> = base["terrain"]["obstacles"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap().to_string()).collect();
    let with = |f: &dyn Fn(&mut Value)| {
        let mut v = base.clone();
        f(&mut v);
        let ix = replay::load_str(&v.to_string()).unwrap();
        codes(&ix.diags)
    };
    let first_event = |v: &mut Value, key: &str| -> usize { v["events"].as_array().unwrap().iter().position(|e| e.get(key).is_some()).unwrap_or_else(|| panic!("示例里没有带 {key} 的事件")) };

    // 事件引用不存在的障碍（含投射物撞墙 cancel）。
    let c = with(&|v| {
        let i = first_event(v, "blocked");
        v["events"][i]["blocked"] = json!("no_such_wall");
        let tick = v["events"][i]["tick"].clone();
        v["events"].as_array_mut().unwrap().push(json!({"tick": tick, "type": "cancel", "reason": "obstructed", "pos": [0.0, 64.0, 0.0], "obstacle": "missing_wall"}));
    });
    assert_eq!(c.iter().filter(|x| *x == "terrain.unknownObstacle").count(), 2, "{c:?}");
    // 截停点离墙很远。
    let c = with(&|v| {
        let i = first_event(v, "blocked");
        let other = obstacle_ids.iter().find(|id| Some(id.as_str()) != v["events"][i]["blocked"].as_str()).unwrap().clone();
        v["events"][i]["blocked"] = json!(other);
    });
    assert!(c.contains(&"terrain.blockedMismatch".to_string()) || c.contains(&"terrain.unknownObstacle".to_string()), "{c:?}");
    // 掩护结果反转。
    let c = with(&|v| {
        let i = v["events"].as_array().unwrap().iter().position(|e| e["covered"].as_array().is_some_and(|a| !a.is_empty())).unwrap();
        let e = &mut v["events"][i];
        let (cov, hits) = (e["covered"].clone(), e["hits"].clone());
        e["covered"] = hits;
        e["hits"] = cov;
    });
    assert!(c.contains(&"terrain.coverMismatch".to_string()), "{c:?}");
    // 整体平移障碍：演员会落进墙里 / 截停点对不上。
    let c = with(&|v| {
        for o in v["terrain"]["obstacles"].as_array_mut().unwrap() {
            for k in ["min", "max"] {
                o[k][2] = json!(o[k][2].as_f64().unwrap() + 3.0);
            }
        }
    });
    assert!(c.iter().any(|x| x == "terrain.actorInside" || x == "terrain.blockedMismatch"), "{c:?}");
    // 丢了 terrain 但事件还带掩体字段。
    let c = with(&|v| {
        v.as_object_mut().unwrap().remove("terrain");
    });
    assert!(c.contains(&"terrain.missing".to_string()), "{c:?}");
}

#[test]
fn stage_reports_floating_and_hairline_gaps() {
    let st = stage::load_file(&ex(STAGE)).unwrap();
    let y = st.doc.base_y as f64;
    let v = json!({"model": "xz-boxes", "floor": y, "layerHeight": 2, "obstacles": [
        {"id": "a", "min": [0, y, 0], "max": [2, y + 3.0, 1], "blocks": ["move", "sight"]},
        {"id": "b", "min": [2.1, y, 0], "max": [4, y + 3.0, 1], "blocks": ["move", "sight"]},
        {"id": "sky", "min": [8, y + 5.0, 0], "max": [9, y + 6.0, 1], "active": false},
        {"id": "far", "min": [400, y, 400], "max": [401, y + 2.0, 401], "blocks": ["move", "sight"]}]});
    let mut d = Diags::default();
    let t = Terrain::parse(&v, &mut d).unwrap();
    let mut st = st;
    st.apply_terrain(&t, &mut d);
    let c = codes(&d);
    for code in ["terrain.gap", "terrain.floating", "terrain.outOfStage"] {
        assert!(c.iter().any(|x| x == code), "缺 {code}：{c:?}");
    }
    // 错位的盒体照画，不静默丢弃。
    assert_eq!(st.boxes.len(), 4);
}

// ------------------------------------------------------------------ 镜头遮挡与避墙

#[test]
fn camera_occlusion_sees_thin_walls_lintels_and_grazing_lines() {
    let mut st = stage::load_file(&ex(STAGE)).unwrap();
    let y = st.doc.base_y as f64;
    let v = json!({"model": "xz-boxes", "floor": y, "layerHeight": 2, "obstacles": [
        {"id": "thin", "min": [-3, y, 0.0], "max": [3, y + 3.0, 0.05], "blocks": ["move", "sight"]},
        {"id": "lintel", "min": [-3, y + 3.0, 6.0], "max": [3, y + 4.0, 6.5], "active": false}]});
    let mut d = Diags::default();
    let t = Terrain::parse(&v, &mut d).unwrap();
    st.apply_terrain(&t, &mut d);
    let y = y as f32;
    // 0.05 厚的墙也挡住镜头。
    assert!(st.occluded([0.0, y + 1.5, -5.0], [0.0, y + 1.5, 5.0], 0.5).is_some());
    // 擦着墙边外 0.02 格经过：不挡。
    assert!(st.occluded([3.02, y + 1.5, -5.0], [3.02, y + 1.5, 5.0], 0.5).is_none());
    // 斜穿墙角：挡。
    assert!(st.occluded([-6.0, y + 1.0, -2.0], [2.0, y + 1.0, 3.0], 0.5).is_some());
    // 不挡行走的门楣照样挡镜头（画出来的东西都要参与取景遮挡）；但玩法视线不受影响。
    assert!(st.occluded([0.0, y + 3.5, 2.0], [0.0, y + 3.5, 10.0], 0.5).is_some());
    assert!(t.sight_blocker([0.0, 2.0], [0.0, 10.0]).is_none());
    // 从门洞下方穿过：不挡。
    assert!(st.occluded([0.0, y + 1.5, 2.0], [0.0, y + 1.5, 10.0], 0.5).is_none());
}

/// 所有机位都不进墙、不进方块；同一镜头内相邻帧的相对位移有上界（不跳）。
#[test]
fn moving_cameras_stay_out_of_walls_and_do_not_jump() {
    let p = prepared_from(&replay_json());
    let mut cams = vec![json!({"mode": "auto"})];
    for a in principals(&p) {
        cams.push(json!({"mode": "third_person", "actor": a}));
        cams.push(json!({"mode": "follow", "actor": a}));
        cams.push(json!({"mode": "orbit", "actor": a, "distance": 9, "height": 6, "orbitSpeed": 22}));
    }
    assert!(cams.len() >= 7, "演员太少：{cams:?}");
    let dur = p.ix.duration();
    let frame = p.ix.tick_rate() / 30.0;
    for c in cams {
        let job = Job::plan(&p, shot_doc(c.clone()));
        // 跳变 = 速度突变（二阶差分）；另外限制相对步长。快速但连续的运动不算跳。
        let mut hist: Vec<(Cam, usize)> = Vec::new();
        let (mut worst_acc, mut worst_step) = ((0.0f32, 0.0f64), (0.0f32, 0.0f64));
        for i in 0..=(dur / frame) as usize {
            let t = i as f64 * frame;
            let cam = job.path.at(t);
            let (si, _) = job.path.shot_at(t).unwrap();
            // 出片帧（可能落在网格样本之间）至少不进盒体；网格样本另外核对近裁面余量。
            for b in &p.stage.boxes {
                assert!(!inside_box(cam.eye, b.min, b.max, 0.0), "{c} t={t}：机位 {:?} 落进 {}", cam.eye, b.id);
            }
            let e = cam.eye;
            assert!(!p.stage.solid(e[0].floor() as i32, e[1].floor() as i32, e[2].floor() as i32), "{c} t={t}：机位 {e:?} 落进方块");
            if hist.last().is_some_and(|h| h.1 != si) {
                hist.clear();
            }
            hist.push((cam, si));
            let n = hist.len();
            if n >= 2 {
                // 远景推拉每帧走得多也不显眼：按到注视点的距离（至少 3 格）归一。
                let step = math::dist(hist[n - 2].0.eye, e) / math::dist(e, cam.target).max(3.0);
                if step > worst_step.0 {
                    worst_step = (step, t);
                }
            }
            if n >= 3 {
                let (a, b) = (hist[n - 3].0.eye, hist[n - 2].0.eye);
                let acc = math::len(math::add(math::sub(e, math::mul(b, 2.0)), a)) / math::dist(e, cam.target).max(1.0);
                if acc > worst_acc.0 {
                    worst_acc = (acc, t);
                }
            }
        }
        assert!(worst_acc.0 < 0.15, "{c}：t={} 机位突跳（相对二阶差分 {:.3}）", worst_acc.1, worst_acc.0);
        assert!(worst_step.0 < 0.25, "{c}：t={} 单帧相对位移 {:.3}", worst_step.1, worst_step.0);
        for k in 0..=(dur / GRID) as usize {
            let t = k as f64 * GRID;
            let eye = job.path.at(t).eye;
            for b in &p.stage.boxes {
                let d = point_aabb_dist(eye, b.min, b.max);
                assert!(d >= NEAR_CLEAR - 0.01, "{c} t={t}：机位 {eye:?} 离 {} 只有 {d:.3}", b.id);
            }
        }
    }
}

#[test]
fn fixed_camera_is_honoured_and_its_occlusion_is_detected() {
    let p = prepared_from(&replay_json());
    // 取最长的挡视线墙，机位在一侧、注视点在另一侧（几何由回放数据推出）。
    let t = p.ix.terrain.as_ref().unwrap();
    let wall = t.obstacles.iter().filter(|o| o.active && o.blocks_sight).max_by(|a, b| (a.max[0] - a.min[0]).total_cmp(&(b.max[0] - b.min[0]))).unwrap();
    let mid = |k: usize| ((wall.min[k] + wall.max[k]) / 2.0) as f32;
    let y = t.floor as f32 + 1.2;
    let (eye, target) = ([mid(0), y, mid(2) - 6.0], [mid(0), y, mid(2) + 6.0]);
    let job = Job::plan(&p, shot_doc(json!({"mode": "fixed", "eye": eye, "target": target, "fov": 60})));
    for tick in [0.0, 300.0, 900.0] {
        let cam = job.path.at(tick);
        assert!(math::dist(cam.eye, eye) < 1e-3, "固定机位不应被挪动：{:?}", cam.eye);
    }
    assert!(p.stage.occluded(eye, target, 0.5).is_some(), "墙后的注视点应被识别为遮挡");
}

#[test]
fn hard_cuts_are_not_interpolated() {
    let p = prepared_from(&replay_json());
    let job = Job::plan(&p, shot_doc(json!({"mode": "auto"})));
    let shots = &job.path.shots;
    let mut checked = 0;
    for w in shots.windows(2) {
        let s = w[1].start;
        if !w[1].cut || s <= job.path.t0 + GRID {
            continue;
        }
        // 样本 k 在旧镜头、k+1 在新镜头（切点在网格上时 k+1 正好落在切点）。
        let k = ((s - job.path.t0) / GRID).ceil() - 1.0;
        let (tk, tk1) = (job.path.t0 + k * GRID, job.path.t0 + (k + 1.0) * GRID);
        let (old, new) = (job.path.at(tk), job.path.at(tk1));
        if math::dist(old.eye, new.eye) < 1.0 {
            continue;
        }
        for (tt, want) in [((tk + s) / 2.0, old), (s + 1e-6, new), ((s + tk1) / 2.0, new)] {
            if tt <= tk || tt >= tk1 {
                continue;
            }
            let c = job.path.at(tt);
            assert!(math::dist(c.eye, want.eye) < 1e-4, "切点 {s} 附近 t={tt} 出现了两个机位之间的中间画面");
        }
        checked += 1;
    }
    assert!(checked > 0, "示例自动导演应有硬切");
}

// ------------------------------------------------------------------ GPU 地形缓存

fn cubes(p: &Prepared, gpu: &mut Gpu) -> usize {
    let st: &Stage = &p.stage;
    let c = st.center();
    let cam = Cam { eye: [c[0] + 4.0, c[1] + 12.0, c[2] - 20.0], target: c, fov: 60.0 };
    let opts = FrameOpts { particles: false, fp_actor: None, hp_bars: false };
    let (mut f, mut e, mut o) = (Frame::default(), ExtFrame::default(), FxOut::default());
    p.assemble(gpu, 10.0, cam, &opts, &mut f, &mut e, &mut o);
    f.cubes.len()
}

#[test]
fn same_stage_with_different_terrain_does_not_share_gpu_cache() {
    let rj = replay_json();
    let terr = prepared_from(&rj);
    let mut flat = rj.clone();
    flat.as_object_mut().unwrap().remove("terrain");
    let flat = prepared_from(&flat);
    let mut moved = rj.clone();
    // 只保留一半障碍：同舞台同 id、不同地形。
    let obs = moved["terrain"]["obstacles"].as_array_mut().unwrap();
    obs.truncate(obs.len() / 2);
    let moved = prepared_from(&moved);
    assert_eq!(terr.stage.doc.id, flat.stage.doc.id);
    let keys = [terr.stage.render_key(), flat.stage.render_key(), moved.stage.render_key()];
    assert!(keys[0] != keys[1] && keys[0] != keys[2] && keys[1] != keys[2], "{keys:?}");

    let fresh = |p: &Prepared| -> Option<usize> {
        match Gpu::new(64, 36) {
            Ok(mut g) => Some(cubes(p, &mut g)),
            Err(e) => {
                eprintln!("SKIP：没有可用 GPU 适配器（{e}）");
                None
            }
        }
    };
    let Some(want_t) = fresh(&terr) else { return };
    let want_f = fresh(&flat).unwrap();
    let want_m = fresh(&moved).unwrap();
    assert!(want_t > want_m && want_m > want_f, "盒体应画进地形：{want_t} / {want_m} / {want_f}");
    let mut g = Gpu::new(64, 36).unwrap();
    for (p, want) in [(&terr, want_t), (&flat, want_f), (&moved, want_m), (&terr, want_t), (&flat, want_f)] {
        assert_eq!(cubes(p, &mut g), want, "同一 GPU 依次渲染同舞台不同地形时串场");
    }
}



