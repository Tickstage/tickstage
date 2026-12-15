//! 逐帧对照：同一交接目录，一边用真实导演层（studio-director：Prepared + ActorModel::frame）解析
//! `director/visuals.json`，一边按 Paper `RigActor` 语义读 `server/.../rigs/*.rig.json`，在回放的每一帧比较
//! 「播哪段动画」「片段内第几帧」以及只有一端可见的帧。被 `tests/handoff.rs` 与 `examples/handoff_parity.rs` 共用。

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Map, Value};
use studio_director::actors::Ctx;
use studio_director::diag::Level;
use studio_model::LoopMode;

pub const PARITY_FORMAT: &str = "studio.actor.handoff.parity";

struct Clip {
    anim: String,
    mode: String,
    frames: i64,
}

struct Rig {
    id: String,
    models: Vec<String>,
    roles: Vec<String>,
    clips: BTreeMap<String, Clip>,
    actions: BTreeMap<String, String>,
}

fn read(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
}

fn rigs(dir: &Path) -> Vec<Rig> {
    let sd = dir.join("server/plugins/StudioCombat/actor-pack");
    let idx = read(&sd.join("actors.json"));
    let lower = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_lowercase).collect() };
    idx["actors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            let rig = read(&sd.join(a["rig"].as_str().unwrap()));
            let clips = rig["clips"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, c)| (k.clone(), Clip { anim: c["anim"].as_str().unwrap().into(), mode: c["mode"].as_str().unwrap().into(), frames: c["frames"].as_i64().unwrap() }))
                .collect();
            let actions = rig["actions"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())).collect();
            Rig { id: a["id"].as_str().unwrap().into(), models: lower(&a["models"]), roles: lower(&a["roles"]), clips, actions }
        })
        .collect()
}

/// Paper `ActorRig.Clip.frameAt`。
fn frame_at(c: &Clip, local: i64, progress: f64) -> i64 {
    let last = c.frames - 1;
    match c.mode.as_str() {
        "loop" => local.rem_euclid(c.frames),
        "hold" => local.clamp(0, last),
        "once" => {
            if local < c.frames {
                local.max(0)
            } else {
                -1
            }
        }
        _ => {
            if progress >= 0.0 {
                (progress.min(1.0) * last as f64).round() as i64
            } else {
                local.clamp(0, last)
            }
        }
    }
}

#[derive(Default)]
struct Acc {
    frames: u64,
    anim_same: u64,
    frame_exact: u64,
    frame_within2: u64,
    delta_sum: f64,
    delta_max: f64,
    blend: u64,
    dominant_same: u64,
    pairs: BTreeMap<String, u64>,
}

impl Acc {
    fn json(&self) -> Value {
        let compared = self.anim_same.max(1) as f64;
        json!({
            "frames": self.frames,
            "animSame": self.anim_same,
            "animSameRate": if self.frames == 0 { 0.0 } else { (self.anim_same as f64 / self.frames as f64 * 1e4).round() / 1e4 },
            "frameExact": self.frame_exact,
            "frameWithin2": self.frame_within2,
            "meanFrameDelta": (self.delta_sum / compared * 100.0).round() / 100.0,
            "maxFrameDelta": (self.delta_max * 100.0).round() / 100.0,
            "directorBlendFrames": self.blend,
            "visibleAnimSame": self.dominant_same,
            "pairs": self.pairs,
        })
    }
}

#[derive(Default)]
struct Geo {
    n: u64,
    scale_min: f64,
    scale_max: f64,
    facing_n: u64,
    facing_sum: f64,
    facing_max: f64,
    facing_backwards: u64,
}

impl Geo {
    fn json(&self, server_scale: Option<f64>) -> Value {
        let r = |x: f64| (x * 1e4).round() / 1e4;
        json!({
            "note": "导演世界坐标中 eye−head 向量（同骨骼 locator）对比模型静止姿态的本地向量；只取存活、非出生/淡出的帧。facing 偏差 = 实测方向与「回放 yaw 下 Paper forward:+z 应朝向」的夹角，含头部动画带来的摆动",
            "frames": self.n,
            "scaleMeasured": [r(self.scale_min), r(self.scale_max)],
            "scaleServer": server_scale,
            "facingFrames": self.facing_n,
            "facingMeanDeg": if self.facing_n == 0 { 0.0 } else { r(self.facing_sum / self.facing_n as f64) },
            "facingMaxDeg": r(self.facing_max),
            "facingBackwardsFrames": self.facing_backwards,
        })
    }
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm3(a: [f32; 3]) -> f32 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// 对照一个交接目录（需含 director/replay.json、director/stage.json）。
pub fn replay_parity(dir: &Path) -> Value {
    compare(dir, "visuals.json")
}

pub fn compare(dir: &Path, visuals: &str) -> Value {
    let p = studio_director::prepare(&dir.join("director/replay.json"), &dir.join("director").join(visuals), &dir.join("director/stage.json")).expect("导演层载入交接目录");
    let replay = read(&dir.join("director/replay.json"));
    let rigs = rigs(dir);
    let cx = Ctx { ix: &p.ix, vis: &p.vis };
    let mut actors_out: BTreeMap<String, Value> = BTreeMap::new();
    let mut per_action: BTreeMap<(String, String), Acc> = BTreeMap::new();
    let mut uncovered = Vec::new();
    let mut director_only: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut look_src: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut model_loaded: BTreeMap<String, bool> = BTreeMap::new();
    let mut locators: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut instances: BTreeMap<String, u64> = BTreeMap::new();
    let mut geo: BTreeMap<String, Geo> = BTreeMap::new();
    let report = read(&dir.join("handoff.json"));
    for ra in replay["actors"].as_array().unwrap() {
        let id = ra["id"].as_str().unwrap();
        let (model, role) = (ra["model"].as_str().unwrap_or("").to_lowercase(), ra["role"].as_str().unwrap_or("").to_lowercase());
        let rig = rigs.iter().find(|r| r.models.contains(&model)).or_else(|| rigs.iter().find(|r| r.roles.contains(&role)));
        let Some(rig) = rig else {
            uncovered.push(json!({ "actor": id, "model": ra["model"] }));
            continue;
        };
        *instances.entry(rig.id.clone()).or_default() += 1;
        let a = p.ix.actor(id).expect("导演层回放索引里有该角色");
        let src = p.look_src[a].clone();
        let e = look_src.entry(rig.id.clone()).or_default();
        if !e.contains(&src) {
            e.push(src);
        }
        let Some(m) = p.models[a].as_ref() else {
            model_loaded.insert(rig.id.clone(), false);
            continue;
        };
        model_loaded.entry(rig.id.clone()).or_insert(true);
        if !locators.contains_key(&rig.id) {
            let got = ["hand_r", "hand_l", "head", "eye", "chest", "feet", "overhead"].iter().filter(|n| m.anchor_locator(n).is_some()).map(|s| s.to_string()).collect();
            locators.insert(rig.id.clone(), got);
        }
        let model = &m.asset.model;
        // 正面/比例实测：eye−head（同一骨骼上的两个 locator）在静止姿态的本地向量 vs 导演世界坐标里的向量。
        let rest = model.sample(&studio_model::Playback::default(), 0.0, studio_model::Mat4::IDENTITY);
        let eh = m.anchor_locator("eye").zip(m.anchor_locator("head")).map(|(e, h)| sub3(rest.locator(model, e).position, rest.locator(model, h).position));
        let mut cur: Option<String> = None;
        let mut start = 0i64;
        let mut last_present = None;
        let mut first_present = None;
        for f in replay["frames"].as_array().unwrap() {
            let tick = f["tick"].as_i64().unwrap();
            let Some(st) = f["actors"].as_array().unwrap().iter().find(|x| x["id"] == id) else { continue };
            first_present.get_or_insert(tick);
            last_present = Some(tick);
            let alive = st["alive"] != false;
            let act = if alive { st["action"].as_str().unwrap_or("idle").to_string() } else { "dead".to_string() };
            if cur.as_deref() != Some(act.as_str()) {
                cur = Some(act.clone());
                start = tick;
            }
            let key = rig.actions.get(&act).or_else(|| rig.actions.get("idle"));
            let clip = key.and_then(|k| rig.clips.get(k));
            let progress = st["progress"].as_f64().unwrap_or(-1.0);
            let sframe = clip.map(|c| frame_at(c, tick - start, progress)).unwrap_or(-1);
            let s_anim = clip.map(|c| c.anim.clone()).unwrap_or_else(|| "rest".into());

            let t = tick as f64;
            let Some(d) = p.drive(a, t) else {
                director_only.entry(rig.id.clone()).or_default().entry("serverOnlyFrames".into()).and_modify(|n| *n += 1).or_insert(1);
                continue;
            };
            let fr = m.frame(&cx, a, t, &d, false, &|tt| p.drive(a, tt));
            let steady = alive && d.vanish_age.is_none() && d.death_age.is_none() && d.spawn_age.map_or(true, |s| s >= 8.0) && fr.base != "spawn" && fr.presence > 0.999;
            if let (Some(local), true, Some(yaw)) = (eh, steady, st["yaw"].as_f64()) {
                let world = sub3(fr.anchors.eye, fr.anchors.head);
                let (lh, wh) = ((local[0].hypot(local[2])), (world[0].hypot(world[2])));
                let g = geo.entry(rig.id.clone()).or_default();
                g.n += 1;
                let ratio = (norm3(world) / norm3(local).max(1e-6)) as f64;
                g.scale_min = if g.n == 1 { ratio } else { g.scale_min.min(ratio) };
                g.scale_max = g.scale_max.max(ratio);
                if lh > 1e-4 && wh > 1e-4 {
                    // 回放约定：Minecraft yaw，forward = (-sin, 0, cos)；Paper 按 forward:+z 把模型 +Z 放在该方向。
                    let r = yaw.to_radians();
                    let want = (-r.sin(), r.cos());
                    let got = ((world[0] / wh) as f64, (world[2] / wh) as f64);
                    let local_dir = ((local[0] / lh) as f64, (local[2] / lh) as f64);
                    // 期望的世界方向 = 本地方向按 yaw 旋转（本地 +Z → want）。
                    let exp = (local_dir.1 * want.0 + local_dir.0 * want.1, local_dir.1 * want.1 - local_dir.0 * want.0);
                    let deg = (got.0 * exp.1 - got.1 * exp.0).atan2(got.0 * exp.0 + got.1 * exp.1).to_degrees().abs();
                    g.facing_n += 1;
                    g.facing_sum += deg;
                    g.facing_max = g.facing_max.max(deg);
                    if deg > 90.0 {
                        g.facing_backwards += 1;
                    }
                }
            }
            // 基础层：交叉淡化时 layers = [上一状态(1-w), 目标(w)]，权重和为 1；否则第一层就是基础层，其后是阶段/事件叠加层。
            let blending = fr.layers.len() >= 2 && (fr.layers[0].2 + fr.layers[1].2 - 1.0).abs() < 1e-3 && fr.layers[1].2 < 1.0 - 1e-6;
            let base = if fr.base == "rest" || fr.layers.is_empty() {
                None
            } else if blending {
                Some((fr.layers[1].clone(), true))
            } else {
                Some((fr.layers[0].clone(), false))
            };
            let dominant = if blending && fr.layers[1].2 < 0.5 { fr.layers[0].0.clone() } else { base.as_ref().map(|b| b.0 .0.clone()).unwrap_or_else(|| "rest".into()) };
            let d_anim = base.as_ref().map(|b| b.0 .0.clone()).unwrap_or_else(|| "rest".into());
            let acc = per_action.entry((rig.id.clone(), act.clone())).or_default();
            acc.frames += 1;
            *acc.pairs.entry(format!("{s_anim}→{d_anim}")).or_default() += 1;
            if blending {
                acc.blend += 1;
            }
            if dominant == s_anim {
                acc.dominant_same += 1;
            }
            if s_anim == d_anim {
                acc.anim_same += 1;
                if let (Some(c), Some(((_, dstart, _), _))) = (clip, &base) {
                    let local = t - dstart;
                    let ai = model.animation_index(&d_anim).unwrap();
                    let dl = if model.animations[ai].loop_mode == LoopMode::Loop { local.rem_euclid(c.frames as f64) } else { local.clamp(0.0, (c.frames - 1) as f64) };
                    let mut delta = (dl - sframe as f64).abs();
                    if c.mode == "loop" {
                        delta = delta.min(c.frames as f64 - delta);
                    }
                    acc.delta_sum += delta;
                    acc.delta_max = acc.delta_max.max(delta);
                    if delta < 0.5 {
                        acc.frame_exact += 1;
                    }
                    if delta <= 2.0 {
                        acc.frame_within2 += 1;
                    }
                }
            }
            if fr.base == "spawn" {
                *director_only.entry(rig.id.clone()).or_default().entry("spawnAnimFrames".into()).or_default() += 1;
            }
        }
        // 服务端离场（removedTick）后导演层还在画（淡出）的帧；回放结束不算离场。
        if let Some(last) = last_present.filter(|_| ra.get("removedTick").is_some()) {
            for t in (last + 1)..(last + 40) {
                let Some(d) = p.drive(a, t as f64) else { break };
                let fr = m.frame(&cx, a, t as f64, &d, false, &|tt| p.drive(a, tt));
                if fr.presence > 0.01 {
                    *director_only.entry(rig.id.clone()).or_default().entry("afterServerRemovalFrames".into()).or_default() += 1;
                }
            }
        }
        // 服务端出现前导演层已在画的帧（一般为 0）。
        if let Some(first) = first_present {
            for t in (first - 20).max(0)..first {
                if p.drive(a, t as f64).is_some() {
                    *director_only.entry(rig.id.clone()).or_default().entry("beforeServerSpawnFrames".into()).or_default() += 1;
                }
            }
        }
    }
    for (rid, acts) in rigs.iter().map(|r| (r.id.clone(), per_action.iter().filter(|((id, _), _)| *id == r.id).collect::<Vec<_>>())) {
        if acts.is_empty() && !instances.contains_key(&rid) {
            continue;
        }
        let total: u64 = acts.iter().map(|(_, a)| a.frames).sum();
        let same: u64 = acts.iter().map(|(_, a)| a.anim_same).sum();
        let exact: u64 = acts.iter().map(|(_, a)| a.frame_exact).sum();
        let visible: u64 = acts.iter().map(|(_, a)| a.dominant_same).sum();
        let by_action: Map<String, Value> = acts.iter().map(|((_, act), a)| (act.clone(), a.json())).collect();
        actors_out.insert(
            rid.clone(),
            json!({
                "instances": instances.get(&rid).copied().unwrap_or(0),
                "directorLook": look_src.get(&rid),
                "directorModelLoaded": model_loaded.get(&rid).copied().unwrap_or(false),
                "directorLocators": locators.get(&rid),
                "geometry": geo.get(&rid).map(|g| g.json(report["parity"][&rid]["scale"]["server"].as_f64())),
                "frames": total,
                "animSameRate": if total == 0 { 0.0 } else { (same as f64 / total as f64 * 1e4).round() / 1e4 },
                "visibleAnimSameRate": if total == 0 { 0.0 } else { (visible as f64 / total as f64 * 1e4).round() / 1e4 },
                "frameExactRate": if same == 0 { 0.0 } else { (exact as f64 / same as f64 * 1e4).round() / 1e4 },
                "directorOnly": director_only.get(&rid),
                "byAction": by_action,
            }),
        );
    }
    let diags: Vec<Value> = p
        .diags
        .0
        .iter()
        .filter(|d| d.code.starts_with("actor."))
        .map(|d| json!({ "level": format!("{:?}", d.level).to_lowercase(), "code": d.code, "path": d.path, "message": d.message }))
        .collect();
    let count = |code: &str| p.diags.0.iter().filter(|d| d.code == code).count();
    json!({
        "format": PARITY_FORMAT,
        "visuals": visuals,
        "version": 1,
        "note": "真实导演层（studio-director Prepared/ActorModel::frame）对 Paper RigActor 语义（rigs/*.rig.json + 回放帧 action/alive/progress）。animSame = 导演基础层的目标动画与 Paper 片段是同一 bbmodel 动画；visibleAnimSame = 交叉淡化时取权重 ≥ 0.5 的一层（画面上占主导的动画）；frameDelta = 同一动画时片段内帧号差（tick）。不涉及客户端像素。",
        "directorWarnings": p.diags.0.iter().filter(|d| d.code.starts_with("actor.") && d.level != Level::Info).count(),
        "directorCounts": {
            "actor.locator.derived": count("actor.locator.derived"),
            "actor.locator.missing": count("actor.locator.missing"),
            "actor.anim.missing": count("actor.anim.missing"),
            "actor.model.fallback": count("actor.model.fallback"),
            "actor.anim.fallback": count("actor.anim.fallback"),
        },
        "directorDiagnostics": diags,
        "uncoveredActors": uncovered,
        "actors": actors_out,
    })
}
