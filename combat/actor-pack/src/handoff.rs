//! 角色交接（handoff）：一份 actor-pack 清单 → 一个可单独搬走的目录，同时给导演层和原版 Paper 用。
//!
//! - `director/`：`visuals.json`（`archetype: "model"` 绑定，可在基础 visuals 上替换，保留技能表现）、
//!   `models/`（与服务端骨架同源的 bbmodel 原文件）、`deps/`（基础 visuals 引用的模型/编排，已改写为相对路径）、
//!   `stage.json` / `replay.json` / `shots/`（可选，原样拷贝并记哈希）。
//! - `server/plugins/StudioCombat/actor-pack/`、`pack/`、`client/resourcepacks/`：由 [`bundle::build`] 生成的 Paper 角色包；
//!   合并 rune_crystal 时，`server/plugins/StudioFxPlayer/effects/` 下给出改绑到合并包哈希的 fxp 副本（不改默认包）。
//! - `handoff.json`（`studio.actor.handoff` v1）：哈希、依赖、覆盖、预算、导演/服务端对照与不支持项，全部可机查；
//!   `README.md`：安装与出片命令（相对本目录）。
//!
//! 对照默认不宣称一致：每一项都带 `level`（`same-data` / `differs` / `director-only` / `server-only` /
//! `approximate`），客户端像素未验证（`verifiedInClient: false`）。逐帧对照见 `tests/handoff.rs`（真实导演层）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use studio_model::{LoopMode, Model};

use crate::bundle::{self, BuildOptions, Built};
use crate::compile::{ClipMode, Compiled, ACTIONS};
use crate::manifest::ActorEntry;
use crate::pack;

pub const HANDOFF_FORMAT: &str = "studio.actor.handoff";
pub const VISUALS_FORMAT: &str = "studio.director.visuals";
/// 导演层通用挂点（`combat/director/src/actors/mod.rs` 的 `ANCHORS`）。
pub const DIRECTOR_ANCHORS: [&str; 7] = ["hand_r", "hand_l", "head", "eye", "chest", "feet", "overhead"];
/// 导演层常量（同上文件）：消散淡出、无 spawn 动画时的出生缩放、基础层交叉淡化缺省。
const DIRECTOR_VANISH_TICKS: u32 = 18;
const DIRECTOR_SPAWN_GROW_TICKS: u32 = 8;
const DIRECTOR_BLEND_TICKS: u32 = 4;
/// 导演层把这些扩展名的字符串当作文件；其余像路径的字符串只报告不拷贝。
const PATH_EXTS: [&str; 7] = [".bbmodel", ".json", ".png", ".ogg", ".wav", ".mcmeta", ".zip"];

pub struct HandoffOptions {
    pub manifest: PathBuf,
    pub out: PathBuf,
    pub base_visuals: Option<PathBuf>,
    pub stage: Option<PathBuf>,
    pub replay: Option<PathBuf>,
    pub merge: Option<PathBuf>,
    pub fx_playbacks: Vec<PathBuf>,
    pub shots: Vec<PathBuf>,
    pub preview: bool,
}

/// 可机查的问题清单：`severity` ∈ error/warning/info，`side` ∈ server/director/both/input。
#[derive(Default)]
struct Issues(Vec<Value>);

impl Issues {
    fn push(&mut self, severity: &str, code: &str, side: &str, subject: impl Into<String>, detail: impl Into<String>) {
        self.0.push(json!({ "severity": severity, "code": code, "side": side, "subject": subject.into(), "detail": detail.into() }));
    }
    fn errors(&self) -> usize {
        self.0.iter().filter(|v| v["severity"] == "error").count()
    }
}

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
}

fn pretty(v: &Value) -> Vec<u8> {
    studio_delivery::pack::pretty(v)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 规范 JSON（键排序、紧凑）的 sha256：映射/动作表的可比哈希。
pub fn canonical_sha256(v: &Value) -> String {
    fn sort(v: &Value) -> Value {
        match v {
            Value::Object(o) => {
                let mut keys: Vec<&String> = o.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|k| (k.clone(), sort(&o[k]))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(sort).collect()),
            x => x.clone(),
        }
    }
    pack::sha256_hex(serde_json::to_string(&sort(v)).unwrap().as_bytes())
}

fn looks_like_path(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    !s.contains(' ') && PATH_EXTS.iter().any(|e| l.ends_with(e)) && (s.contains('/') || s.len() > 5)
}

/// 服务端（Paper `ActorPack.resolve`）：先 model 精确匹配（忽略大小写），再 role。
fn server_resolve(entries: &[ActorEntry], model: &str, role: &str) -> Option<(usize, &'static str)> {
    let (m, r) = (model.to_lowercase(), role.to_lowercase());
    if !m.is_empty() {
        if let Some(i) = entries.iter().position(|e| e.models.iter().any(|x| x.to_lowercase() == m)) {
            return Some((i, "model"));
        }
    }
    if !r.is_empty() {
        if let Some(i) = entries.iter().position(|e| e.roles.iter().any(|x| x.to_lowercase() == r)) {
            return Some((i, "role"));
        }
    }
    None
}

/// 导演层（`VisualsDoc::look_for`）：byId → byModel（区分大小写）→ byRole → byTeam → default。
fn director_resolve(vis: &Value, id: &str, model: &str, role: &str, team: &str) -> String {
    let a = &vis["actors"];
    if a["byId"].get(id).is_some() {
        return format!("actors.byId.{id}");
    }
    if !model.is_empty() && a["byModel"].get(model).is_some() {
        return format!("actors.byModel.{model}");
    }
    if a["byRole"].get(role).is_some() {
        return format!("actors.byRole.{role}");
    }
    if a["byTeam"].get(team).is_some() {
        return format!("actors.byTeam.{team}");
    }
    "actors.default".into()
}

fn anim_name(c: &Compiled, key: &str) -> Option<String> {
    c.plan.clip(key).map(|cl| c.plan.model.animations[cl.anim].name.clone())
}

/// 服务端动作表：action → {anim, mode, frames}。
fn server_actions(c: &Compiled) -> Value {
    let mut m = Map::new();
    for (a, key) in &c.plan.actions {
        let cl = c.plan.clip(key).expect("clip");
        m.insert(a.clone(), json!({ "anim": c.plan.model.animations[cl.anim].name, "mode": cl.mode.name(), "frames": cl.frames }));
    }
    Value::Object(m)
}

fn check_director_field(k: &str, v: &Value) -> bool {
    let strs = |v: &Value| v.as_object().is_some_and(|o| o.values().all(Value::is_string));
    match k {
        "tagColor" => v.as_array().is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_number)),
        "events" | "locators" => strs(v),
        "phases" => v.as_object().is_some_and(|o| o.values().all(Value::is_object)),
        "stride" | "blendTicks" | "eventWeight" => v.is_number(),
        "fpHide" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        "fallback" => v.is_string(),
        _ => false,
    }
}

/// 一个包内角色的导演层绑定。`prev` 是基础 visuals 里被替换的同 model id 绑定（只取其非模型外观做回退）。
fn director_binding(e: &ActorEntry, c: &Compiled, model_rel: &str, prev: Option<&Value>, issues: &mut Issues) -> Value {
    let mut actions = Map::new();
    for (a, key) in &c.plan.actions {
        if let Some(n) = anim_name(c, key) {
            actions.insert(a.clone(), json!(n));
        }
    }
    let mut rig = Map::new();
    rig.insert("actions".into(), Value::Object(actions));
    let mut events = e.director.get("events").and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(dead) = c.plan.actions.get("dead").and_then(|k| anim_name(c, k)) {
        match events.get("death").and_then(Value::as_str) {
            Some(d) if d != dead => issues.push("warning", "death_anim_differs", "both", &e.id, format!("director.events.death = `{d}`，服务端 dead 片段为 `{dead}`")),
            Some(_) => {}
            None => {
                events.insert("death".into(), json!(dead));
            }
        }
    }
    rig.insert("events".into(), Value::Object(events));
    rig.insert("facing".into(), json!(if e.forward_neg_z { 180 } else { 0 }));
    for k in ["phases", "locators", "stride", "blendTicks", "eventWeight", "fpHide", "fallback"] {
        if let Some(v) = e.director.get(k) {
            rig.insert(k.into(), v.clone());
        }
    }
    let mut look = Map::new();
    look.insert("archetype".into(), json!("model"));
    look.insert("model".into(), json!(model_rel));
    look.insert("scale".into(), json!(e.scale));
    look.insert("hover".into(), json!(0));
    // 回退外观：基础绑定里的非模型外观（模型载入失败时才画）；模型/sidecar/rig 不残留。
    let fallback = prev.and_then(|p| if p["archetype"] == "model" { p.get("fallback").cloned() } else { Some(p.clone()) });
    let tag = e.director.get("tagColor").cloned().or_else(|| prev.and_then(|p| p.get("tagColor").cloned())).or_else(|| fallback.as_ref().and_then(|f| f.get("tagColor").cloned()));
    if let Some(t) = tag {
        look.insert("tagColor".into(), t);
    }
    if let Some(mut f) = fallback.filter(|f| f.is_object()) {
        for k in ["model", "sidecar", "rig", "fallback", "modelAnimation"] {
            f.as_object_mut().unwrap().remove(k);
        }
        if f["archetype"] == "model" || f.get("archetype").is_none() {
            f["archetype"] = json!("humanoid");
        }
        look.insert("fallback".into(), f);
    }
    look.insert("rig".into(), Value::Object(rig));
    Value::Object(look)
}

struct Deps<'a> {
    base: &'a Path,
    dir: &'a Path,
    copied: BTreeMap<String, Value>,
    by_src: BTreeMap<PathBuf, String>,
}

impl Deps<'_> {
    /// 拷贝一个被引用的文件到 `director/deps/`，返回新的相对路径。
    fn adopt(&mut self, rel: &str, kind: &str, at: &str, issues: &mut Issues) -> Option<String> {
        let src = self.base.join(rel);
        if let Some(n) = self.by_src.get(&src) {
            return Some(n.clone());
        }
        let bytes = match fs::read(&src) {
            Ok(b) => b,
            Err(e) => {
                issues.push("error", "missing_dependency", "director", at, format!("引用 `{rel}` 读不到（{e}）"));
                return None;
            }
        };
        let sha = pack::sha256_hex(&bytes);
        let parts: Vec<String> = Path::new(rel)
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        let mut new_rel = format!("deps/{}", parts.join("/"));
        if self.copied.get(&new_rel).is_some_and(|v| v["sha256"] != sha) {
            new_rel = format!("deps/{}/{}", &sha[..8], parts.join("/"));
        }
        if let Err(e) = write(&self.dir.join(&new_rel), &bytes) {
            issues.push("error", "write_failed", "director", at, e);
            return None;
        }
        if rel.contains("assets/minecraft") || rel.contains(".minecraft") {
            issues.push("error", "vanilla_asset_reference", "director", at, format!("`{rel}` 指向原版素材，不打包"));
        }
        let mut info = json!({ "path": new_rel, "ref": rel, "kind": kind, "sha256": sha, "size": bytes.len(), "usedBy": [at] });
        if rel.ends_with(".bbmodel") {
            match Model::from_bbmodel_str(&String::from_utf8_lossy(&bytes)) {
                Ok(m) => {
                    let ext: Vec<String> = m.textures.iter().filter(|t| t.rgba.is_none()).map(|t| t.name.clone()).collect();
                    if !ext.is_empty() {
                        issues.push("warning", "dependency_texture_not_embedded", "director", at, format!("`{rel}` 的贴图未嵌入：{}", ext.join(", ")));
                    }
                    info["animations"] = json!(m.animations.iter().map(|a| a.name.clone()).collect::<Vec<_>>());
                }
                Err(e) => issues.push("error", "dependency_unreadable", "director", at, format!("`{rel}`：{}", e.message)),
            }
        }
        self.by_src.insert(src, new_rel.clone());
        self.copied.insert(new_rel.clone(), info);
        Some(new_rel)
    }

    fn note_use(&mut self, new_rel: &str, at: &str) {
        if let Some(v) = self.copied.get_mut(new_rel) {
            let used = v["usedBy"].as_array_mut().unwrap();
            if !used.iter().any(|x| x == at) {
                used.push(json!(at));
            }
        }
    }

    fn look(&mut self, look: &mut Value, at: &str, issues: &mut Issues) {
        for k in ["model", "sidecar"] {
            if let Some(rel) = look.get(k).and_then(Value::as_str).map(str::to_string) {
                if let Some(n) = self.adopt(&rel, k, &format!("{at}.{k}"), issues) {
                    self.note_use(&n, &format!("{at}.{k}"));
                    look[k] = json!(n);
                }
            }
        }
        if let Some(f) = look.get_mut("fallback") {
            self.look(f, &format!("{at}.fallback"), issues);
        }
    }

    fn prims(&mut self, list: &mut Value, at: &str, issues: &mut Issues) {
        let Some(arr) = list.as_array_mut() else { return };
        for (i, p) in arr.iter_mut().enumerate() {
            let kind = p.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(rel) = p.get("path").and_then(Value::as_str).map(str::to_string) {
                let at = format!("{at}[{i}].path");
                if let Some(n) = self.adopt(&rel, &kind, &at, issues) {
                    self.note_use(&n, &at);
                    p["path"] = json!(n);
                }
            }
        }
    }
}

/// 找出整份文档里像路径、但没被识别为依赖的字符串（只报告）。
fn stray_paths(v: &Value, at: &str, known: &BTreeSet<String>, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(o) => o.iter().for_each(|(k, x)| stray_paths(x, &format!("{at}.{k}"), known, out)),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| stray_paths(x, &format!("{at}[{i}]"), known, out)),
        Value::String(s) if looks_like_path(s) && !known.contains(s) => out.push((at.to_string(), s.clone())),
        _ => {}
    }
}

/// 回放里一个角色的静态信息。
struct ReplayActor {
    id: String,
    model: String,
    role: String,
    team: String,
}

fn replay_actors(r: &Value) -> Vec<ReplayActor> {
    r["actors"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|x| ReplayActor {
                    id: x["id"].as_str().unwrap_or("").into(),
                    model: x["model"].as_str().unwrap_or("").into(),
                    role: x["role"].as_str().unwrap_or("").into(),
                    team: x["team"].as_str().unwrap_or("").into(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 按 Paper `Presenter.actors` + `ActorModels.spawn/remove` 的次序逐帧模拟实体预算：
/// 先按帧内次序生成新角色（超预算则该角色永久回退方块），再回收不在场的角色。
fn budget(r: &Value, actors: &[ReplayActor], entries: &[ActorEntry], built: &Built) -> Value {
    let max = built.manifest.limits.max_entities_per_session;
    let need: Vec<usize> = built.actors.iter().map(|c| c.plan.parts.len() + 1).collect();
    let info: BTreeMap<&str, &ReplayActor> = actors.iter().map(|a| (a.id.as_str(), a)).collect();
    let mut shown: BTreeMap<String, Option<(usize, String)>> = BTreeMap::new();
    let (mut used, mut peak, mut peak_tick) = (0usize, 0usize, 0i64);
    let mut refused = Vec::new();
    let mut conc: BTreeMap<String, usize> = BTreeMap::new();
    let mut ent_peak_by_model: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut peak_actors = Vec::new();
    for f in r["frames"].as_array().into_iter().flatten() {
        let tick = f["tick"].as_i64().unwrap_or(0);
        let present: Vec<&str> = f["actors"].as_array().into_iter().flatten().filter_map(|a| a["id"].as_str()).collect();
        for id in &present {
            if shown.contains_key(*id) {
                continue;
            }
            let a = info.get(id);
            let hit = a.and_then(|a| server_resolve(entries, &a.model, &a.role));
            match hit {
                Some((ei, _)) if used + need[ei] > max => {
                    refused.push(json!({ "tick": tick, "actor": id, "need": need[ei], "used": used }));
                    shown.insert(id.to_string(), None);
                }
                Some((ei, _)) => {
                    used += need[ei];
                    shown.insert(id.to_string(), Some((need[ei], a.map(|a| a.model.clone()).unwrap_or_default())));
                }
                None => {
                    shown.insert(id.to_string(), None);
                }
            }
        }
        let mut per_model: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for id in &present {
            if let Some(Some((n, m))) = shown.get(*id) {
                let e = per_model.entry(m.clone()).or_default();
                e.0 += 1;
                e.1 += n;
            }
        }
        for (m, (k, n)) in &per_model {
            let c = conc.entry(m.clone()).or_default();
            *c = (*c).max(*k);
            let p = ent_peak_by_model.entry(m.clone()).or_default();
            if *n > p.1 {
                *p = (*k, *n);
            }
        }
        if used > peak {
            peak = used;
            peak_tick = tick;
            peak_actors = present.iter().filter(|id| matches!(shown.get(**id), Some(Some(_)))).map(|s| s.to_string()).collect();
        }
        let gone: Vec<String> = shown.keys().filter(|k| !present.contains(&k.as_str())).cloned().collect();
        for k in gone {
            if let Some(Some((n, _))) = shown.remove(&k) {
                used -= n;
            }
        }
    }
    let mut per_model = Map::new();
    let mut worst = 0usize;
    for (m, k) in &conc {
        let ei = entries.iter().position(|e| e.models.iter().any(|x| x.eq_ignore_ascii_case(m)));
        let n = ei.map(|i| need[i]).unwrap_or(0);
        worst += k * n;
        per_model.insert(m.clone(), json!({ "entitiesPerInstance": n, "maxConcurrentInstances": k, "maxConcurrentEntities": k * n }));
    }
    json!({
        "maxEntitiesPerSession": max,
        "semantics": "Paper Presenter/ActorModels：每帧先生成新角色（部件+名牌，超预算则该角色整局回退方块），再回收离场角色；同 tick 出生与离场会短暂叠加",
        "observedPeak": peak,
        "observedPeakTick": peak_tick,
        "observedPeakActors": peak_actors,
        "headroom": max as i64 - peak as i64,
        "staticWorstCase": worst,
        "staticWorstCaseNote": "各 model 的最大同时实例数 × 每实例实体数之和（假设各自峰值同时出现）；同时实例数取自本回放，不是召唤上限保证",
        "perModel": per_model,
        "refused": refused,
        "ok": refused.is_empty(),
    })
}

/// 静态对照：同一份数据在导演层与 Paper 端各自如何解释。不跑回放，只比数据与已知语义。
fn static_parity(e: &ActorEntry, c: &Compiled, binding: &Value, model_sha: &str, issues: &mut Issues) -> Value {
    let rig = &binding["rig"];
    let mut actions = Map::new();
    for a in ACTIONS {
        let server = c.plan.actions.get(a).and_then(|k| c.plan.clip(k));
        let s_anim = server.map(|cl| c.plan.model.animations[cl.anim].name.clone());
        let d_anim = if a == "dead" { rig["events"]["death"].as_str().map(str::to_string) } else { rig["actions"][a].as_str().map(str::to_string) };
        let d_mode = d_anim.as_deref().and_then(|n| c.plan.model.animation_index(n)).map(|i| if c.plan.model.animations[i].loop_mode == LoopMode::Loop { "loop" } else { "hold" });
        let (level, timing) = match (server, &d_anim) {
            (None, None) => ("same-data", "两端都未映射：Paper 回落 idle 片段，导演层走回退链（clip → rig.fallback → idle）".to_string()),
            (None, Some(_)) | (Some(_), None) => ("differs", "只有一端映射了该动作".to_string()),
            (Some(_), Some(_)) if s_anim != d_anim => ("differs", format!("动画不同：Paper `{}` / 导演 `{}`", s_anim.clone().unwrap_or_default(), d_anim.clone().unwrap_or_default())),
            (Some(cl), Some(_)) => match cl.mode {
                ClipMode::Loop => ("approximate", "同一动画；循环相位不同：Paper 从动作切换 tick 归零取模，导演层从演员首帧 tick 起算".into()),
                ClipMode::Progress => ("approximate", "同一动画；取帧不同：Paper 按施法进度 round(progress×(帧数-1))，导演层按距动作开始的时间 hold（只有施法时长恰为片段长时一致）".into()),
                ClipMode::Hold | ClipMode::Once => ("approximate", format!("同一动画、同一起点（动作开始）；导演层切换时有 {DIRECTOR_BLEND_TICKS} tick 交叉淡化，Paper 由客户端插值 updateEveryTicks；同一动作连续重启时 Paper 不重启片段")),
            },
        };
        actions.insert(
            a.into(),
            json!({
                "server": server.map(|cl| json!({ "anim": s_anim, "mode": cl.mode.name(), "frames": cl.frames })).unwrap_or(Value::Null),
                "director": d_anim.as_ref().map(|n| json!({ "anim": n, "mode": d_mode, "via": if a == "dead" { "rig.events.death" } else { "rig.actions" } })).unwrap_or(Value::Null),
                "animSame": s_anim == d_anim,
                "level": level,
                "timing": timing,
            }),
        );
        if level == "differs" {
            issues.push("warning", "action_differs", "both", format!("{}.{a}", e.id), actions[a]["timing"].as_str().unwrap_or(""));
        }
    }
    let facing = binding["rig"]["facing"].as_f64().unwrap_or(0.0);
    let server_facing = if e.forward_neg_z { 180.0 } else { 0.0 };
    let has_spawn = rig["events"].get("spawn").is_some();
    let overlays: Vec<&String> = rig["events"].as_object().map(|o| o.keys().filter(|k| *k != "death" && *k != "spawn").collect()).unwrap_or_default();
    let has_phases = rig.get("phases").is_some_and(|p| p.as_object().is_some_and(|o| !o.is_empty()));
    let emissive = c.plan.parts.iter().filter(|p| p.emissive()).count();
    let fullbright = c.plan.parts.iter().filter(|p| p.fullbright()).count();
    json!({
        "modelId": { "server": e.models.iter().map(|m| m.to_lowercase()).collect::<Vec<_>>(), "director": e.models, "level": "same-data",
                     "note": "Paper 忽略大小写匹配；导演层 byModel 区分大小写，回放 model 必须与清单拼写一致" },
        "modelData": { "server": c.rig["source"]["sha256"], "director": model_sha, "level": if c.rig["source"]["sha256"] == model_sha { "same-data" } else { "differs" } },
        "facing": { "server": format!("forward {}（编译进根矩阵，yaw 偏移 {server_facing}°）", if e.forward_neg_z { "-z" } else { "+z" }), "director": facing,
                    "level": if (facing - server_facing).abs() < 1e-6 { "same-data" } else { "differs" } },
        "scale": { "server": e.scale, "director": binding["scale"], "level": if binding["scale"].as_f64().is_some_and(|s| (s - e.scale as f64).abs() < 1e-6) { "same-data" } else { "differs" } },
        "hover": { "server": 0, "director": binding["hover"], "level": if binding["hover"].as_f64() == Some(0.0) { "same-data" } else { "differs" },
                   "note": "飞行高度烘进模型；导演 hover 必须为 0，否则两端离地高度不同" },
        "actions": actions,
        "death": { "server": "alive=false → dead 片段（hold，停末帧）", "director": format!("events.death → `{}`（hold，从死亡 tick）", rig["events"]["death"].as_str().unwrap_or("-")),
                   "level": if actions.get("dead").is_some_and(|a| a["animSame"] == true) { "approximate" } else { "differs" } },
        "despawn": { "server": "离场 tick 立即 removeActor（整组实体删除）", "director": format!("离场后 {DIRECTOR_VANISH_TICKS} tick 透明淡出"), "level": "differs" },
        "spawn": { "server": "无出生动作：直接以当前动作片段出现", "director": if has_spawn { format!("events.spawn → `{}`（只对回放首帧之后出生的实例）", rig["events"]["spawn"].as_str().unwrap_or("")) } else { format!("无 spawn 动画时 {DIRECTOR_SPAWN_GROW_TICKS} tick 缩放出现（只对回放首帧之后出生的实例）") },
                   "level": "director-only" },
        "phase": { "server": "只有回放 action=transition 期间播 transition 片段", "director": if has_phases { "rig.phases 叠加层/显隐（Paper 不支持）".to_string() } else { "未配置 rig.phases：与 Paper 一样只靠 transition 动作".to_string() },
                   "level": if has_phases { "director-only" } else { "same-data" } },
        "eventOverlays": { "director": overlays, "server": "不支持（Paper 只有 9 个动作片段；受击等用发光描边）", "level": if overlays.is_empty() { "same-data" } else { "director-only" } },
        "locators": { "server": "不导出（Paper 端不使用挂点）", "director": "见 models[].locators", "level": "director-only" },
        "glow": { "server": format!("{emissive} 个部件含 light_emission（客户端未验证），其中 {fullbright} 个整件 fullbright"), "director": "emissive 贴图按自发光材质绘制（无 bloom）", "level": "approximate" },
        "feedback": { "server": "受击/治疗/蓄力/眩晕/换阶段：按回放 glow 颜色给全部部件描边", "director": "模型层只有受击 4 tick 增亮、治疗 8 tick 偏绿染色，无描边；蓄力/眩晕/换阶段不在模型上着色", "level": "differs" },
    })
}

/// 保持 director/ 可单独搬走。直接复制交付给 Paper 的字节，编译器补充部件到源骨骼的反变换。
fn write_paper_preview(o: &HandoffOptions, built: &Built, issues: &mut Issues) -> Result<Value, String> {
    let server = o.out.join("server/plugins/StudioCombat/actor-pack");
    let paper = o.out.join("director/paper");
    let copy = |rel: &str| -> Result<String, String> {
        let src = server.join(rel);
        let bytes = fs::read(&src).map_err(|e| format!("{}: {e}", src.display()))?;
        write(&paper.join(rel), &bytes)?;
        Ok(pack::sha256_hex(&bytes))
    };
    let index_sha = copy("actors.json")?;
    let mut bindings = Map::new();
    for (e, c) in built.manifest.actors.iter().zip(&built.actors) {
        let sha = copy(&format!("rigs/{}.rig.json", e.id))?;
        let mut b = json!({
            "rigSha256": sha, "parts": c.plan.preview_parts(),
            "scale": e.scale, "facing": if e.forward_neg_z { 180 } else { 0 },
        });
        // 只有 role 的映射在影视模式下刻意不接管 byRole。同步模式也要能解析。
        if e.models.is_empty() {
            b["roleLook"] = director_binding(e, c, &format!("models/{}.bbmodel", e.id), None, issues);
        }
        bindings.insert(e.id.clone(), b);
    }
    let data = pretty(&json!({ "format": "studio.actor.preview", "version": 1, "indexSha256": index_sha, "bindings": bindings }));
    write(&paper.join("bindings.json"), &data)?;
    Ok(json!({ "directory": "paper", "bindingsSha256": pack::sha256_hex(&data), "sampling": "pose" }))
}

pub fn handoff(o: &HandoffOptions) -> Result<Value, Value> {
    let fail = |stage: &str, problems: Vec<String>| json!({ "format": HANDOFF_FORMAT, "version": 1, "ok": false, "stage": stage, "problems": problems });
    if let Ok(mut rd) = fs::read_dir(&o.out) {
        if rd.next().is_some() {
            return Err(fail("output", vec![format!("输出目录 {} 非空：交接目录必须是新目录，避免旧文件混入", o.out.display())]));
        }
    }
    let built = match bundle::build(&BuildOptions { manifest: o.manifest.clone(), out: o.out.clone(), merge: o.merge.clone(), preview: o.preview }) {
        Ok(b) => b,
        Err(r) => {
            let mut f = fail("build", vec![]);
            f["build"] = r;
            let _ = write(&o.out.join("handoff.json"), &pretty(&f));
            return Err(f);
        }
    };
    let mut issues = Issues::default();
    let entries = &built.manifest.actors;
    let ddir = o.out.join("director");

    // ---- 清单层面的约束
    for e in entries {
        for (k, v) in &e.director {
            if !check_director_field(k, v) {
                issues.push("error", "bad_director_field", "input", format!("{}.director.{k}", e.id), "类型不符（见 docs/actor-handoff.md §2）");
            }
        }
        if !e.roles.is_empty() {
            issues.push(
                "warning",
                "role_match_broad",
                "server",
                &e.id,
                format!("match.roles {:?}：Paper 会把骨架套到任何场景里同 role 的角色；导演侧不生成 byRole 绑定，两端会不一致。交接只建议用 match.models", e.roles),
            );
        }
    }
    let mut seen_models: BTreeMap<String, String> = BTreeMap::new();
    for e in entries {
        for m in &e.models {
            if let Some(other) = seen_models.insert(m.to_lowercase(), e.id.clone()) {
                issues.push("error", "model_id_claimed_twice", "both", m, format!("同一 model id 被 {other} 与 {} 同时认领", e.id));
            }
        }
    }

    // ---- 导演层模型（与服务端骨架同一份源文件）
    let mut models = Vec::new();
    let mut model_info = Map::new();
    for (e, c) in entries.iter().zip(&built.actors) {
        let bytes = fs::read(&e.bbmodel).map_err(|err| fail("director", vec![format!("{}: {err}", e.bbmodel.display())]))?;
        let sha = pack::sha256_hex(&bytes);
        let rel = format!("models/{}.bbmodel", e.id);
        write(&ddir.join(&rel), &bytes).map_err(|err| fail("write", vec![err]))?;
        let m = &c.plan.model;
        let mut locs = Map::new();
        let mut derived = Vec::new();
        for a in DIRECTOR_ANCHORS {
            let want = e.director.get("locators").and_then(|l| l.get(a)).and_then(Value::as_str).unwrap_or(a);
            match m.locator_index(want) {
                Some(i) => {
                    let l = &m.locators[i];
                    locs.insert(a.into(), json!({ "locator": want, "bone": l.bone.map(|b| m.bones[b].name.clone()), "position": l.position }));
                }
                None => {
                    derived.push(a);
                    locs.insert(a.into(), json!({ "locator": Value::Null, "derived": "导演层由静止包围盒推导" }));
                }
            }
        }
        if !derived.is_empty() {
            issues.push("warning", "director_locator_derived", "director", &e.id, format!("模型没有这些挂点，导演层由包围盒推导：{}", derived.join(", ")));
        }
        let unbound: Vec<String> = m.locators.iter().filter(|l| l.bone.is_none()).map(|l| l.name.clone()).collect();
        if !unbound.is_empty() {
            issues.push("warning", "locator_not_on_bone", "director", &e.id, format!("挂点不在骨骼下，不随动画运动：{}", unbound.join(", ")));
        }
        model_info.insert(
            e.id.clone(),
            json!({
                "source": file_name(&e.bbmodel),
                "director": format!("director/{rel}"),
                "sha256": sha,
                "serverRigSourceSha256": c.rig["source"]["sha256"],
                "parts": c.plan.parts.len(),
                "entitiesPerInstance": c.plan.parts.len() + 1,
                "animations": m.animations.iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
                "locators": locs,
                "textures": m.textures.iter().map(|t| json!({ "name": t.name, "embedded": t.rgba.is_some(), "renderMode": format!("{:?}", t.render_mode) })).collect::<Vec<_>>(),
            }),
        );
        models.push((rel, sha));
    }

    // ---- visuals：基础文档 + 替换包内 model id 的 byModel 绑定
    let (mut vis, base_dir, base_info) = match &o.base_visuals {
        Some(p) => {
            let text = fs::read_to_string(p).map_err(|e| fail("visuals", vec![format!("{}: {e}", p.display())]))?;
            let v: Value = serde_json::from_str(&text).map_err(|e| fail("visuals", vec![format!("{}: {e}", p.display())]))?;
            if v["format"] != VISUALS_FORMAT {
                return Err(fail("visuals", vec![format!("{} 不是 {VISUALS_FORMAT}", p.display())]));
            }
            let info = json!({ "file": file_name(p), "sha256": pack::sha256_hex(text.as_bytes()) });
            (v, p.parent().unwrap_or(Path::new(".")).to_path_buf(), info)
        }
        None => (json!({ "format": VISUALS_FORMAT, "version": 1 }), PathBuf::from("."), Value::Null),
    };
    // 重新交接时不可沿用基础文档里的另一份角色包。
    vis.as_object_mut().unwrap().remove("paperPreview");
    if !vis["actors"].is_object() {
        vis["actors"] = json!({});
    }
    if !vis["actors"]["byModel"].is_object() {
        vis["actors"]["byModel"] = json!({});
    }
    vis["note"] = json!(format!(
        "studio-actor-pack handoff：包内 {} 个角色的 byModel 绑定由清单生成（模型与 Paper 骨架同源）；其余内容来自基础 visuals{}。",
        entries.len(),
        if o.base_visuals.is_some() { "（技能表现、舞台调度原样保留，依赖已拷到 deps/）" } else { "（未提供）" }
    ));
    let mut replaced = Vec::new();
    let mut ours: BTreeSet<String> = BTreeSet::new();
    let mut bindings = BTreeMap::new();
    for ((e, c), (rel, sha)) in entries.iter().zip(&built.actors).zip(&models) {
        for m in &e.models {
            let by_model = vis["actors"]["byModel"].as_object_mut().unwrap();
            let variants: Vec<String> = by_model.keys().filter(|k| k.eq_ignore_ascii_case(m) && *k != m).cloned().collect();
            for k in variants {
                issues.push("warning", "case_variant_binding", "director", format!("actors.byModel.{k}"), format!("与包内 `{m}` 只差大小写；导演层区分大小写，Paper 不区分"));
            }
            let prev = by_model.remove(m);
            let b = director_binding(e, c, rel, prev.as_ref(), &mut issues);
            if let Some(p) = &prev {
                replaced.push(json!({
                    "modelId": m, "previousArchetype": p["archetype"], "previousModel": p.get("model"), "previousSidecar": p.get("sidecar"),
                    "previousSha256": canonical_sha256(p), "now": format!("director/{rel}"), "nowSha256": sha,
                    "reason": "导演层改用与 Paper 骨架同源的模型；被替换绑定的依赖不再拷贝",
                }));
            }
            vis["actors"]["byModel"][m] = b.clone();
            ours.insert(m.clone());
            bindings.insert(m.clone(), (e.id.clone(), b));
        }
    }

    // ---- 回放（可选）：byId 遮蔽、覆盖、撞名、预算
    let replay = match &o.replay {
        Some(p) => {
            let bytes = fs::read(p).map_err(|e| fail("replay", vec![format!("{}: {e}", p.display())]))?;
            let v: Value = serde_json::from_slice(&bytes).map_err(|e| fail("replay", vec![format!("{}: {e}", p.display())]))?;
            write(&ddir.join("replay.json"), &bytes).map_err(|e| fail("write", vec![e]))?;
            Some((v, json!({ "file": file_name(p), "path": "director/replay.json", "sha256": pack::sha256_hex(&bytes), "id": Value::Null })))
        }
        None => None,
    };
    let ractors = replay.as_ref().map(|(r, _)| replay_actors(r)).unwrap_or_default();
    let mut shadow = Vec::new();
    if let Some(by_id) = vis["actors"].get_mut("byId").and_then(Value::as_object_mut) {
        if replay.is_some() {
            for a in &ractors {
                if server_resolve(entries, &a.model, &a.role).is_some() && by_id.remove(&a.id).is_some() {
                    shadow.push(a.id.clone());
                    issues.push("warning", "byid_shadow_removed", "director", format!("actors.byId.{}", a.id), "byId 优先于 byModel，会让导演层画别的外观；已移除");
                }
            }
        } else {
            for k in by_id.keys() {
                issues.push("warning", "byid_unchecked", "director", format!("actors.byId.{k}"), "未提供回放，无法确认是否遮蔽包内角色（byId 优先于 byModel）");
            }
        }
    }

    // ---- 依赖：基础 visuals 里仍在用的模型/sidecar/编排，拷到 deps/ 并改写路径
    let mut deps = Deps { base: &base_dir, dir: &ddir, copied: BTreeMap::new(), by_src: BTreeMap::new() };
    for sect in ["byId", "byModel", "byRole", "byTeam"] {
        let keys: Vec<String> = vis["actors"][sect].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        for k in keys {
            if sect == "byModel" && ours.contains(&k) {
                continue;
            }
            let mut look = vis["actors"][sect][&k].take();
            deps.look(&mut look, &format!("actors.{sect}.{k}"), &mut issues);
            vis["actors"][sect][&k] = look;
        }
    }
    if vis["actors"]["default"].is_object() {
        let mut look = vis["actors"]["default"].take();
        deps.look(&mut look, "actors.default", &mut issues);
        vis["actors"]["default"] = look;
    }
    for sect in ["defaults", "fx"] {
        let keys: Vec<String> = vis[sect].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        for k in keys {
            let mut l = vis[sect][&k].take();
            deps.prims(&mut l, &format!("{sect}.{k}"), &mut issues);
            vis[sect][&k] = l;
        }
    }
    let abil: Vec<String> = vis["abilities"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    for a in abil {
        let evs: Vec<String> = vis["abilities"][&a].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        for ev in evs {
            if vis["abilities"][&a][&ev].is_array() {
                let mut l = vis["abilities"][&a][&ev].take();
                deps.prims(&mut l, &format!("abilities.{a}.{ev}"), &mut issues);
                vis["abilities"][&a][&ev] = l;
            }
        }
    }
    let known: BTreeSet<String> = deps.copied.keys().cloned().chain(models.iter().map(|(r, _)| r.clone())).collect();
    let mut stray = Vec::new();
    stray_paths(&vis, "visuals", &known, &mut stray);
    for (at, s) in &stray {
        issues.push("warning", "unrecognized_path", "director", at, format!("`{s}` 像文件路径，但不在已知的依赖字段里，未拷贝"));
    }
    write(&ddir.join("visuals.cinematic.json"), &pretty(&vis)).map_err(|e| fail("write", vec![e]))?;
    let mut sync = vis.clone();
    sync["paperPreview"] = write_paper_preview(o, &built, &mut issues).map_err(|e| fail("paperPreview", vec![e]))?;
    let vis_bytes = pretty(&sync);
    sync["paperPreview"]["sampling"] = json!("sent");
    write(&ddir.join("visuals.sent.json"), &pretty(&sync)).map_err(|e| fail("write", vec![e]))?;
    write(&ddir.join("visuals.json"), &vis_bytes).map_err(|e| fail("write", vec![e]))?;

    // ---- 舞台与镜头
    let stage_info = match &o.stage {
        Some(p) => {
            let bytes = fs::read(p).map_err(|e| fail("stage", vec![format!("{}: {e}", p.display())]))?;
            let v: Value = serde_json::from_slice(&bytes).map_err(|e| fail("stage", vec![format!("{}: {e}", p.display())]))?;
            let mut s = Vec::new();
            stray_paths(&v, "stage", &BTreeSet::new(), &mut s);
            for (at, x) in s {
                issues.push("warning", "unrecognized_path", "director", at, format!("舞台里的 `{x}` 像文件路径，未拷贝"));
            }
            write(&ddir.join("stage.json"), &bytes).map_err(|e| fail("write", vec![e]))?;
            json!({ "file": file_name(p), "path": "director/stage.json", "sha256": pack::sha256_hex(&bytes), "id": v["id"] })
        }
        None => {
            issues.push("info", "no_stage", "director", "stage", "未提供舞台：导演出片需另给 --stage");
            Value::Null
        }
    };
    let mut shots = Vec::new();
    for p in &o.shots {
        let bytes = fs::read(p).map_err(|e| fail("shot", vec![format!("{}: {e}", p.display())]))?;
        let rel = format!("director/shots/{}", file_name(p));
        write(&o.out.join(&rel), &bytes).map_err(|e| fail("write", vec![e]))?;
        shots.push(json!({ "file": file_name(p), "path": rel, "sha256": pack::sha256_hex(&bytes) }));
    }

    // ---- 资源包：命名空间与原版素材检查、客户端副本、fxp 改绑
    let mut packs = Map::new();
    let merged_hash = built.report["merge"].get("merged").map(|m| m["hash"].clone());
    let mut pack_list = vec![("actorPack", "pack/actor-pack.zip", built.report["pack"]["hash"].clone())];
    if let Some(h) = &merged_hash {
        pack_list.push(("merged", "pack/merged.zip", h.clone()));
    }
    for (name, rel, hash) in &pack_list {
        let bytes = fs::read(o.out.join(rel)).map_err(|e| fail("pack", vec![format!("{rel}: {e}")]))?;
        let files = pack::read_zip(&bytes).map_err(|e| fail("pack", vec![e]))?;
        let ns: BTreeSet<String> = files.keys().filter_map(|k| k.strip_prefix("assets/")?.split('/').next().map(str::to_string)).collect();
        let vanilla: Vec<&String> = files.keys().filter(|k| k.starts_with("assets/minecraft/")).collect();
        if !vanilla.is_empty() {
            issues.push("error", "vanilla_asset_in_pack", "server", *rel, format!("{} 个 assets/minecraft/ 条目（不得分发原版素材）", vanilla.len()));
        }
        packs.insert((*name).into(), json!({ "path": rel, "hash": hash, "entries": files.len(), "namespaces": ns, "vanillaAssets": vanilla.len() }));
    }
    let client_src = if merged_hash.is_some() { "pack/merged.zip" } else { "pack/actor-pack.zip" };
    let client_rel = "client/resourcepacks/studio-actor-handoff.zip";
    let cbytes = fs::read(o.out.join(client_src)).map_err(|e| fail("pack", vec![e.to_string()]))?;
    write(&o.out.join(client_rel), &cbytes).map_err(|e| fail("write", vec![e]))?;
    let client_hash = pack::hashes(&cbytes);

    let mut fxps = Vec::new();
    for p in &o.fx_playbacks {
        let Some(mh) = &merged_hash else {
            issues.push("error", "fxp_without_merge", "server", file_name(p), "fxp 改绑需要 --merge：Paper 服务器只能下发一个资源包");
            continue;
        };
        let text = fs::read_to_string(p).map_err(|e| fail("fxp", vec![format!("{}: {e}", p.display())]))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| fail("fxp", vec![format!("{}: {e}", p.display())]))?;
        let (old1, old256) = (v["resourcePack"]["sha1"].as_str().unwrap_or("").to_string(), v["resourcePack"]["sha256"].as_str().unwrap_or("").to_string());
        let base_hash = &built.report["merge"]["base"]["hash"];
        if base_hash["sha1"] != old1.as_str() || base_hash["sha256"] != old256.as_str() {
            issues.push("error", "fxp_base_mismatch", "server", file_name(p), format!("fxp 记录的资源包 {old1} 不是 --merge 的基础包 {}", base_hash["sha1"]));
            continue;
        }
        if text.matches(&old1).count() != 1 || text.matches(&old256).count() != 1 {
            issues.push("error", "fxp_hash_ambiguous", "server", file_name(p), "资源包哈希在文件里不止出现一次，拒绝定点替换");
            continue;
        }
        let new1 = mh["sha1"].as_str().unwrap();
        let new256 = mh["sha256"].as_str().unwrap();
        let out_text = text.replacen(&old1, new1, 1).replacen(&old256, new256, 1);
        let rel = format!("server/plugins/StudioFxPlayer/effects/{}", file_name(p));
        write(&o.out.join(&rel), out_text.as_bytes()).map_err(|e| fail("write", vec![e]))?;
        fxps.push(json!({
            "path": rel, "effect": v["effect"]["id"], "source": file_name(p), "sourceSha256": pack::sha256_hex(text.as_bytes()),
            "sha256": pack::sha256_hex(out_text.as_bytes()), "resourcePackBefore": { "sha1": old1, "sha256": old256 },
            "resourcePackAfter": { "sha1": new1, "sha256": new256 }, "changed": "只替换 resourcePack.sha1/sha256 两个值，其余字节不变",
        }));
    }
    if let Some(mh) = &merged_hash {
        let yml = format!(
            "# 合并进 plugins/StudioFxPlayer/config.yml 的 resource-pack 段（其余配置不变）。\n# 由 studio-actor-pack handoff 生成：与 client/resourcepacks/studio-actor-handoff.zip（合并包）一致。\nresource-pack:\n  sha1: \"{}\"\n  enforce-match: true\n",
            mh["sha1"].as_str().unwrap()
        );
        write(&o.out.join("server/plugins/StudioFxPlayer/config.resource-pack.yml"), yml.as_bytes()).map_err(|e| fail("write", vec![e]))?;
    }

    // ---- 回放分析
    let mut coverage = Value::Null;
    let mut budget_v = Value::Null;
    let mut collisions = Vec::new();
    if let Some((r, _)) = &replay {
        let mut by_model: BTreeMap<String, Value> = BTreeMap::new();
        for a in &ractors {
            let srv = server_resolve(entries, &a.model, &a.role);
            let dsrc = director_resolve(&vis, &a.id, &a.model, &a.role, &a.team);
            let ours_src = srv.and_then(|(ei, _)| bindings.iter().find(|(k, (id, _))| *id == entries[ei].id && dsrc == format!("actors.byModel.{k}")).map(|_| ()));
            let status = match (srv, ours_src.is_some()) {
                (Some((_, "role")), _) => "server-role-only",
                (Some(_), true) => "same-model",
                (Some(_), false) => "mismatch",
                (None, _) if dsrc.starts_with("actors.byModel.") && ours.contains(dsrc.trim_start_matches("actors.byModel.")) => "director-only",
                (None, _) => "not-covered",
            };
            let e = by_model.entry(a.model.clone()).or_insert_with(|| json!({ "instances": 0, "roles": [], "server": srv.map(|(i, how)| json!({ "entry": entries[i].id, "by": how })), "director": [], "status": status }));
            e["instances"] = json!(e["instances"].as_u64().unwrap() + 1);
            for (k, v) in [("roles", &a.role), ("director", &dsrc)] {
                if !e[k].as_array().unwrap().iter().any(|x| x == v.as_str()) {
                    e[k].as_array_mut().unwrap().push(json!(v));
                }
            }
            if e["status"] != status {
                e["status"] = json!("mixed");
            }
        }
        for (m, v) in &by_model {
            match v["status"].as_str().unwrap() {
                "same-model" => {}
                "not-covered" => issues.push("info", "model_not_covered", "both", m, "包内没有这个 model：Paper 方块外观，导演层用基础 visuals 的外观"),
                s => issues.push("warning", "coverage_mismatch", "both", m, format!("覆盖状态 {s}：两端外观来源不同（{}）", v["director"])),
            }
        }
        for e in entries {
            for m in &e.models {
                if !by_model.contains_key(m) {
                    let hint = if by_model.keys().any(|k| k.eq_ignore_ascii_case(m)) { "（回放里有只差大小写的同名 model：Paper 会认领，导演层不会）" } else { "" };
                    issues.push("info", "match_not_in_replay", "both", m, format!("{} 的 match.models 不在本回放里{hint}", e.id));
                }
            }
        }
        // 死亡与离场同 tick：Paper 下一帧就整组删除，dead 片段几乎看不到；导演层播死亡并淡出。
        let mut dead_frames: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        let death_tick: BTreeMap<&str, i64> = r["events"].as_array().into_iter().flatten().filter(|e| e["type"] == "death").filter_map(|e| Some((e["actor"].as_str()?, e["tick"].as_i64()?))).collect();
        let hidden: BTreeSet<&str> = r["actors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                let id = a["id"].as_str()?;
                (a["removedTick"].as_i64().is_some() && a["removedTick"].as_i64() == death_tick.get(id).copied()).then_some(id)
            })
            .collect();
        for a in &ractors {
            if hidden.contains(a.id.as_str()) {
                dead_frames.entry(a.model.clone()).or_default().1 += 1;
            }
        }
        for f in r["frames"].as_array().into_iter().flatten() {
            for a in f["actors"].as_array().into_iter().flatten() {
                let Some(id) = a["id"].as_str() else { continue };
                if a["alive"] == false && hidden.contains(id) {
                    let m = ractors.iter().find(|x| x.id == id).map(|x| x.model.clone()).unwrap_or_default();
                    dead_frames.entry(m).or_default().0 += 1;
                }
            }
        }
        for (m, (frames, deaths)) in &dead_frames {
            if *deaths > 0 && by_model.get(m).is_some_and(|v| v["status"] == "same-model") {
                let avg = *frames as f64 / *deaths as f64;
                if let Some(v) = by_model.get_mut(m) {
                    v["deathThenRemoved"] = json!({ "deaths": deaths, "deadFramesBeforeRemoval": frames, "avgDeadFrames": (avg * 100.0).round() / 100.0 });
                }
                if avg < 5.0 {
                    issues.push(
                        "warning",
                        "server_death_clip_hidden",
                        "both",
                        m,
                        format!("{deaths} 次死亡都在同 tick 离场：Paper 平均只保留 {avg:.2} 帧 dead 片段就删除实体；导演层播死亡动画并淡出 {DIRECTOR_VANISH_TICKS} tick"),
                    );
                }
            }
        }
        let same = by_model.values().filter(|v| v["status"] == "same-model").count();
        coverage = json!({ "replayModels": by_model.len(), "sameModelBothSides": same, "byModel": by_model, "byIdShadowsRemoved": shadow });
        budget_v = budget(r, &ractors, entries, &built);
        if budget_v["ok"] != true {
            issues.push("error", "entity_budget_exceeded", "server", "limits.maxEntitiesPerSession", format!("本回放中 {} 个角色超预算会回退方块", budget_v["refused"].as_array().map(Vec::len).unwrap_or(0)));
        } else if budget_v["staticWorstCase"].as_u64().unwrap_or(0) as usize > built.manifest.limits.max_entities_per_session {
            issues.push("warning", "entity_budget_tight", "server", "limits.maxEntitiesPerSession", format!("各 model 峰值同时出现时需要 {} 个实体", budget_v["staticWorstCase"]));
        }
        // 导演层会直接播放与回放帧 `anim` 同名的模型动画（优先于 rig.actions），Paper 只看 action。
        let mut seen: BTreeMap<(String, String, String), u64> = BTreeMap::new();
        for f in r["frames"].as_array().into_iter().flatten() {
            for a in f["actors"].as_array().into_iter().flatten() {
                let (Some(id), Some(an)) = (a["id"].as_str(), a["anim"].as_str()) else { continue };
                let Some(ra) = ractors.iter().find(|x| x.id == id) else { continue };
                let Some((ei, _)) = server_resolve(entries, &ra.model, &ra.role) else { continue };
                if built.actors[ei].plan.model.animation_index(an).is_none() {
                    continue;
                }
                let act = if a["alive"] == false { "dead" } else { a["action"].as_str().unwrap_or("idle") };
                *seen.entry((entries[ei].id.clone(), an.to_string(), act.to_string())).or_default() += 1;
            }
        }
        for ((eid, an, act), n) in seen {
            let c = &built.actors[entries.iter().position(|e| e.id == eid).unwrap()];
            let srv = c.plan.actions.get(&act).or_else(|| c.plan.actions.get("idle")).and_then(|k| anim_name(c, k)).unwrap_or_default();
            if srv != an {
                issues.push("warning", "director_anim_name_collision", "both", format!("{eid}.{act}"), format!("回放帧 anim `{an}` 与模型动画同名：导演层播 `{an}`，Paper 播 `{srv}`（{n} 帧）"));
            }
            collisions.push(json!({ "actor": eid, "replayAnim": an, "action": act, "frames": n, "director": an, "server": srv, "same": srv == an }));
        }
    }

    // ---- 对照与不支持项
    let mut parity = Map::new();
    for (e, c) in entries.iter().zip(&built.actors) {
        let Some(m) = e.models.first() else { continue };
        let (_, b) = &bindings[m];
        let sha = model_info[&e.id]["sha256"].as_str().unwrap().to_string();
        parity.insert(e.id.clone(), static_parity(e, c, b, &sha, &mut issues));
    }
    // 同一维度、同一结论的角色合并成一条，便于人读；逐角色细节在 parity 里。
    let mut agg: BTreeMap<(String, String, String), Vec<String>> = BTreeMap::new();
    for (id, p) in &parity {
        for (k, v) in p.as_object().unwrap() {
            let rows: Vec<(String, &Value)> = if k == "actions" { v.as_object().unwrap().iter().map(|(a, x)| (format!("actions.{a}"), x)).collect() } else { vec![(k.clone(), v)] };
            for (dim, x) in rows {
                let level = x["level"].as_str().unwrap_or("").to_string();
                if level == "same-data" || level.is_empty() || (dim.starts_with("actions.") && level == "differs") {
                    continue;
                }
                let note = x.get("timing").or_else(|| x.get("note")).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("Paper：{}；导演：{}", x["server"], x["director"]).replace('"', ""));
                agg.entry((dim, level, note)).or_default().push(id.clone());
            }
        }
    }
    let mut parity_summary = Vec::new();
    for ((dim, level, note), ids) in agg {
        let sev = if level == "approximate" || dim == "locators" { "info" } else { "warning" };
        issues.push(sev, &format!("parity.{level}"), "both", format!("{dim} [{}]", ids.join(", ")), note.clone());
        parity_summary.push(json!({ "dimension": dim, "level": level, "actors": ids, "note": note }));
    }
    let mut levels: BTreeMap<String, u64> = BTreeMap::new();
    for p in parity.values() {
        for (k, v) in p.as_object().unwrap() {
            if k == "actions" {
                for a in v.as_object().unwrap().values() {
                    *levels.entry(a["level"].as_str().unwrap().into()).or_default() += 1;
                }
            } else if let Some(l) = v["level"].as_str() {
                *levels.entry(l.into()).or_default() += 1;
            }
        }
    }
    for (e, c) in entries.iter().zip(&built.actors) {
        for d in c.diagnostics.iter().filter(|d| d.severity != "info" || d.code == "locators_ignored" || d.code == "effect_events_ignored") {
            issues.push(if d.severity == "error" { "error" } else if d.severity == "warning" { "warning" } else { "info" }, &format!("compile.{}", d.code), "server", format!("{}:{}", e.id, d.path), d.message.clone());
        }
    }
    issues.push("info", "client_pixels_unverified", "server", "pack", "原版客户端像素未在本环境验证（light_emission、Y 翻转、逐面 UV 方向等，见 docs/actor-pack.md §10）");

    // ---- 哈希
    let mut action_hashes = Map::new();
    let mut mapping_hashes = Map::new();
    for (e, c) in entries.iter().zip(&built.actors) {
        let sa = server_actions(c);
        let m0 = e.models.first().cloned().unwrap_or_default();
        let b = bindings.get(&m0).map(|x| x.1.clone()).unwrap_or(Value::Null);
        let da = b["rig"]["actions"].clone();
        action_hashes.insert(e.id.clone(), json!({ "server": canonical_sha256(&sa), "director": canonical_sha256(&da), "table": sa }));
        mapping_hashes.insert(
            e.id.clone(),
            json!({
                "match": canonical_sha256(&json!({ "models": e.models, "roles": e.roles })),
                "directorBinding": canonical_sha256(&b),
                "manifestActions": canonical_sha256(&json!(e.actions.iter().map(|a| json!([a.action, a.anim, a.mode.map(|m| m.name())])).collect::<Vec<_>>())),
            }),
        );
    }
    let mut files = Map::new();
    let mut stack = vec![o.out.clone()];
    while let Some(d) = stack.pop() {
        for ent in fs::read_dir(&d).map_err(|e| fail("list", vec![e.to_string()]))?.flatten() {
            let p = ent.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(&o.out) {
                let rel = rel.to_string_lossy().replace('\\', "/");
                if rel == "handoff.json" || rel == "README.md" || rel.starts_with("pack/unpacked-") {
                    continue;
                }
                let b = fs::read(&p).map_err(|e| fail("list", vec![e.to_string()]))?;
                files.insert(rel, json!({ "size": b.len(), "sha256": pack::sha256_hex(&b) }));
            }
        }
    }
    let mut files: Vec<(String, Value)> = files.into_iter().collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let ok = issues.errors() == 0;
    let report = json!({
        "format": HANDOFF_FORMAT,
        "version": 1,
        "ok": ok,
        "tool": "studio-actor-pack handoff",
        "fidelity": {
            "claim": "approximate",
            "verifiedInClient": false,
            "directorParity": "parity、coverage 与 animNameCollisions 保留影视模式的静态对照。默认同步模式以 paperPreview 为准，逐帧核验见 handoff_parity 和 paper_oracle。",
            "staticVisuals": "director/visuals.cinematic.json",
            "levels": levels,
        },
        "inputs": {
            "manifest": { "file": file_name(&o.manifest), "sha256": fs::read(&o.manifest).map(|b| pack::sha256_hex(&b)).unwrap_or_default() },
            "baseVisuals": base_info,
            "stage": stage_info,
            "replay": replay.as_ref().map(|(_, i)| i.clone()).unwrap_or(Value::Null),
            "shots": shots,
            "merge": if o.merge.is_some() { json!({ "file": o.merge.as_deref().map(file_name), "hash": built.report["merge"]["base"]["hash"] }) } else { Value::Null },
        },
        "director": {
            "visuals": { "path": "director/visuals.json", "sha256": pack::sha256_hex(&vis_bytes) },
            "paperPreview": {
                "default": "pose", "pose": "director/visuals.json", "sent": "director/visuals.sent.json", "cinematic": "director/visuals.cinematic.json",
                "index": "director/paper/actors.json", "binding": "director/paper/bindings.json",
                "selection": "Paper 按 model 优先再 role 匹配，均忽略大小写。按连续在场实例计时，动作变化归零，alive=false 用 dead，离场即消失。",
                "limits": "只还原回放输入下的目标或下发矩阵，未模拟网络、客户端插值、描边、名牌与原版光照。"
            },
            "bindings": bindings.iter().map(|(k, (id, _))| (k.clone(), json!({ "actor": id, "path": format!("actors.byModel.{k}") }))).collect::<Map<_, _>>(),
            "replacedBindings": replaced,
            "dependencies": deps.copied.values().cloned().collect::<Vec<_>>(),
        },
        "server": {
            "dir": "server/plugins/StudioCombat/actor-pack",
            "index": "server/plugins/StudioCombat/actor-pack/actors.json",
            "limits": { "maxPartsPerActor": built.manifest.limits.max_parts_per_actor, "maxEntitiesPerSession": built.manifest.limits.max_entities_per_session, "updateEveryTicks": built.manifest.limits.update_every_ticks },
            "fxPlaybacks": fxps,
        },
        "client": { "resourcePack": client_rel, "hash": client_hash, "from": client_src },
        "resourcePacks": packs,
        "models": model_info,
        "hashes": { "actions": action_hashes, "mappings": mapping_hashes },
        "coverage": coverage,
        "budget": budget_v,
        "animNameCollisions": collisions,
        "parity": parity,
        "paritySummary": parity_summary,
        "issues": issues.0,
        "issueCounts": {
            "error": issues.errors(),
            "warning": issues.0.iter().filter(|v| v["severity"] == "warning").count(),
            "info": issues.0.iter().filter(|v| v["severity"] == "info").count(),
        },
        "files": files.into_iter().collect::<Map<_, _>>(),
    });
    write(&o.out.join("handoff.json"), &pretty(&report)).map_err(|e| fail("write", vec![e]))?;
    write(&o.out.join("README.md"), readme(&report).as_bytes()).map_err(|e| fail("write", vec![e]))?;
    if ok {
        Ok(report)
    } else {
        Err(report)
    }
}

fn readme(r: &Value) -> String {
    let mut s = String::new();
    s.push_str("# 角色交接目录\n\n由 `studio-actor-pack handoff` 生成。所有路径相对本目录，不依赖仓库原路径。机查数据见 `handoff.json`。\n\n");
    s.push_str(&format!(
        "- 状态：`ok = {}`，error {} / warning {} / info {}\n- 一致性声明：`{}`；客户端像素未验证\n\n",
        r["ok"], r["issueCounts"]["error"], r["issueCounts"]["warning"], r["issueCounts"]["info"], r["fidelity"]["claim"].as_str().unwrap_or("")
    ));
    s.push_str("## Paper（隔离服，1.21.11）\n\n");
    s.push_str("1. 插件：使用带角色包表现层的 StudioCombat jar（见仓库 `docs/actor-pack.md` §8），本目录不含 jar。\n");
    s.push_str("2. 把 `server/plugins/StudioCombat/actor-pack/` 整个目录复制到 `<server>/plugins/StudioCombat/actor-pack/`。\n");
    if r["server"]["fxPlaybacks"].as_array().is_some_and(|a| !a.is_empty()) {
        s.push_str("3. StudioFxPlayer：把 `server/plugins/StudioFxPlayer/effects/*.fxp.json` 复制到 `<server>/plugins/StudioFxPlayer/effects/`，并按 `server/plugins/StudioFxPlayer/config.resource-pack.yml` 修改 `config.yml` 的 `resource-pack.sha1`。\n");
    }
    s.push_str(&format!(
        "4. 资源包：`{}`（sha1 `{}`，sha256 `{}`）。放进客户端 `resourcepacks/` 启用，或在 `server.properties` 设置 `resource-pack=<URL>` 与 `resource-pack-sha1={}`。\n",
        r["client"]["resourcePack"].as_str().unwrap_or(""),
        r["client"]["hash"]["sha1"].as_str().unwrap_or(""),
        r["client"]["hash"]["sha256"].as_str().unwrap_or(""),
        r["client"]["hash"]["sha1"].as_str().unwrap_or("")
    ));
    s.push_str("5. 开局：`/scb start t1 <world> <x> <y> <z> prism-choir`。日志应出现 `[actor-pack] 已加载 N 个角色骨架`，且包内 model 不再出现 `没有映射，使用方块外观`。\n\n");
    if let Some(b) = r["budget"].as_object() {
        s.push_str(&format!(
            "实体预算：上限 {}，本回放实测峰值 {}（tick {}），静态最坏 {}，拒绝 {} 个。\n\n",
            b["maxEntitiesPerSession"], b["observedPeak"], b["observedPeakTick"], b["staticWorstCase"], b["refused"].as_array().map(Vec::len).unwrap_or(0)
        ));
    }
    s.push_str("## 导演出片\n\n默认 `director/visuals.json` 使用交付骨架逐 tick 目标姿态。`director/visuals.sent.json` 保持最近下发的姿态，动作切换立即更新。`director/visuals.cinematic.json` 保留影视淡化、出生、退场与叠加层。三种模式都只需离线导演和目录内的素材。回放精度、客户端插值、描边、名牌和光照仍可能造成视觉差异。\n\n在本目录下执行（`D` 为 studio-director 可执行文件）：\n\n```sh\n");
    let stage = if r["inputs"]["stage"].is_null() { "<stage.json>" } else { "director/stage.json" };
    let replay = if r["inputs"]["replay"].is_null() { "<replay.json>" } else { "director/replay.json" };
    s.push_str(&format!("$D validate --replay {replay} --visuals director/visuals.json --stage {stage}\n"));
    let shots: Vec<String> = r["inputs"]["shots"].as_array().map(|a| a.iter().filter_map(|x| x["path"].as_str().map(str::to_string)).collect()).unwrap_or_default();
    let shot = shots.first().cloned().unwrap_or_else(|| "<shot.json>".into());
    s.push_str(&format!("$D render --replay {replay} --visuals director/visuals.json --stage {stage} \\\n   --shot {shot} --out director-out --name handoff\n```\n\n"));
    s.push_str("validate 的诊断里不应出现 `actor.locator.derived` / `actor.model.fallback` / `actor.anim.missing`。\n\n");
    s.push_str("## 交接提示与影视模式差异\n\n");
    for i in r["issues"].as_array().into_iter().flatten().filter(|i| i["severity"] != "info") {
        s.push_str(&format!("- [{}] `{}` {}：{}\n", i["severity"].as_str().unwrap_or(""), i["code"].as_str().unwrap_or(""), i["subject"].as_str().unwrap_or(""), i["detail"].as_str().unwrap_or("")));
    }
    s.push_str("\n## 影视模式 visuals.cinematic.json / Paper 对照汇总（静态）\n\n| 维度 | 结论 | 角色 | 说明 |\n|---|---|---|---|\n");
    for p in r["paritySummary"].as_array().into_iter().flatten() {
        let ids: Vec<&str> = p["actors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        s.push_str(&format!("| {} | {} | {} | {} |\n", p["dimension"].as_str().unwrap_or(""), p["level"].as_str().unwrap_or(""), ids.join(", "), p["note"].as_str().unwrap_or("").replace('|', "/")));
    }
    s.push_str("\n每个角色逐项对照（model id / 模型数据 / 正面 / 比例 / 悬浮 / 9 个动作 / 死亡 / 出生 / 退场 / 阶段）见 `handoff.json` 的 `parity`。\n");
    s
}
