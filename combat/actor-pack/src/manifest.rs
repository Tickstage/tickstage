//! 角色包清单 `studio.actorpack` v1（见 docs/actor-pack.md §2）。

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::compile::{ActionSpec, ClipMode, ACTIONS};

pub const FORMAT: &str = "studio.actorpack";

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_parts_per_actor: usize,
    pub max_entities_per_session: usize,
    pub update_every_ticks: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_parts_per_actor: 24, max_entities_per_session: 240, update_every_ticks: 2 }
    }
}

#[derive(Debug, Clone)]
pub struct ActorEntry {
    pub id: String,
    pub bbmodel: PathBuf,
    pub forward_neg_z: bool,
    pub scale: f32,
    pub models: Vec<String>,
    pub roles: Vec<String>,
    pub actions: Vec<ActionSpec>,
    /// 交接用的导演层附加绑定（`studio-actor-pack handoff` 才读；`build` 忽略）。键见 [`DIRECTOR_KEYS`]。
    pub director: serde_json::Map<String, Value>,
}

/// `actors[].director` 允许的键：原样并入导演层 `rig`（`tagColor` 进 look）。
/// `actions` 不在其中：动作映射只有一份（清单 `actions`），两端由同一份数据生成。
pub const DIRECTOR_KEYS: [&str; 9] = ["tagColor", "events", "phases", "locators", "stride", "blendTicks", "eventWeight", "fpHide", "fallback"];

#[derive(Debug, Clone)]
pub struct Manifest {
    pub namespace: String,
    pub description: String,
    pub limits: Limits,
    pub actors: Vec<ActorEntry>,
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn known(o: &serde_json::Map<String, Value>, keys: &[&str], at: &str, errs: &mut Vec<String>) {
    for k in o.keys() {
        if !keys.contains(&k.as_str()) && !k.starts_with("x-") && k != "note" {
            errs.push(format!("unknown_field: {at}{k}"));
        }
    }
}

fn str_list(v: Option<&Value>, at: &str, errs: &mut Vec<String>) -> Vec<String> {
    match v {
        None => vec![],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| {
                let s = x.as_str().map(str::to_string);
                if s.is_none() {
                    errs.push(format!("bad_type: {at} 只能含字符串"));
                }
                s
            })
            .collect(),
        Some(_) => {
            errs.push(format!("bad_type: {at} 必须是字符串数组"));
            vec![]
        }
    }
}

/// 解析清单；`base` 为清单所在目录（bbmodel 路径相对它）。错误全部收集后一起返回。
pub fn parse(text: &str, base: &Path) -> Result<Manifest, Vec<String>> {
    let mut errs = Vec::new();
    let v: Value = serde_json::from_str(text).map_err(|e| vec![format!("json_syntax: {e}")])?;
    let Some(o) = v.as_object() else { return Err(vec!["bad_type: 根必须是对象".into()]) };
    known(o, &["format", "version", "namespace", "description", "limits", "actors"], "", &mut errs);
    if o.get("format").and_then(Value::as_str) != Some(FORMAT) {
        errs.push(format!("bad_format: format 必须是 `{FORMAT}`"));
    }
    if o.get("version").and_then(Value::as_u64) != Some(1) {
        errs.push("bad_version: version 必须是 1".into());
    }
    let namespace = o.get("namespace").and_then(Value::as_str).unwrap_or("studioactor").to_string();
    if !is_ident(&namespace) || namespace == "minecraft" {
        errs.push(format!("bad_namespace: `{namespace}`（小写字母/数字/下划线，且不能是 minecraft）"));
    }
    let description = o.get("description").and_then(Value::as_str).unwrap_or("studio actor pack").to_string();
    let mut limits = Limits::default();
    if let Some(l) = o.get("limits") {
        match l.as_object() {
            Some(lo) => {
                known(lo, &["maxPartsPerActor", "maxEntitiesPerSession", "updateEveryTicks"], "limits.", &mut errs);
                let mut int = |k: &str, min: u64, max: u64| -> Option<u64> {
                    let x = lo.get(k)?;
                    match x.as_u64().filter(|n| (min..=max).contains(n)) {
                        Some(n) => Some(n),
                        None => {
                            errs.push(format!("bad_value: limits.{k} 须为 {min}..={max} 的整数"));
                            None
                        }
                    }
                };
                if let Some(n) = int("maxPartsPerActor", 1, 64) {
                    limits.max_parts_per_actor = n as usize;
                }
                if let Some(n) = int("maxEntitiesPerSession", 8, 2048) {
                    limits.max_entities_per_session = n as usize;
                }
                if let Some(n) = int("updateEveryTicks", 1, 10) {
                    limits.update_every_ticks = n as u32;
                }
            }
            None => errs.push("bad_type: limits 必须是对象".into()),
        }
    }
    let mut actors = Vec::new();
    match o.get("actors").and_then(Value::as_array) {
        None => errs.push("missing: actors 数组".into()),
        Some(list) => {
            for (i, a) in list.iter().enumerate() {
                let at = format!("actors[{i}].");
                let Some(ao) = a.as_object() else {
                    errs.push(format!("bad_type: {at} 必须是对象"));
                    continue;
                };
                known(ao, &["id", "bbmodel", "forward", "scale", "match", "actions", "director"], &at, &mut errs);
                let id = ao.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                if !is_ident(&id) {
                    errs.push(format!("bad_id: {at}id `{id}`"));
                }
                if actors.iter().any(|x: &ActorEntry| x.id == id) {
                    errs.push(format!("duplicate_id: {at}id `{id}`"));
                }
                let bbmodel = match ao.get("bbmodel").and_then(Value::as_str) {
                    Some(p) => base.join(p),
                    None => {
                        errs.push(format!("missing: {at}bbmodel"));
                        PathBuf::new()
                    }
                };
                let forward_neg_z = match ao.get("forward").and_then(Value::as_str).unwrap_or("+z") {
                    "+z" => false,
                    "-z" => true,
                    f => {
                        errs.push(format!("bad_enum: {at}forward `{f}`（+z / -z）"));
                        false
                    }
                };
                let scale = ao.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
                if !(0.05..=8.0).contains(&scale) {
                    errs.push(format!("bad_value: {at}scale 须在 0.05..=8"));
                }
                let (mut models, mut roles) = (vec![], vec![]);
                if let Some(m) = ao.get("match") {
                    match m.as_object() {
                        Some(mo) => {
                            known(mo, &["models", "roles"], &format!("{at}match."), &mut errs);
                            models = str_list(mo.get("models"), &format!("{at}match.models"), &mut errs);
                            roles = str_list(mo.get("roles"), &format!("{at}match.roles"), &mut errs);
                        }
                        None => errs.push(format!("bad_type: {at}match 必须是对象")),
                    }
                }
                if models.is_empty() && roles.is_empty() {
                    errs.push(format!("missing: {at}match 至少要有一个 models 或 roles"));
                }
                let mut actions = Vec::new();
                if let Some(acts) = ao.get("actions") {
                    match acts.as_object() {
                        Some(m) => {
                            for (k, v) in m {
                                if !ACTIONS.contains(&k.as_str()) {
                                    errs.push(format!("bad_enum: {at}actions.{k}（可用：{}）", ACTIONS.join(", ")));
                                    continue;
                                }
                                let (anim, mode) = match v {
                                    Value::String(s) => (s.clone(), None),
                                    Value::Object(vo) => {
                                        known(vo, &["anim", "mode"], &format!("{at}actions.{k}."), &mut errs);
                                        let mode = match vo.get("mode").and_then(Value::as_str) {
                                            None => None,
                                            Some(s) => match ClipMode::parse(s) {
                                                Some(m) => Some(m),
                                                None => {
                                                    errs.push(format!("bad_enum: {at}actions.{k}.mode `{s}`（loop/once/hold/progress）"));
                                                    None
                                                }
                                            },
                                        };
                                        (vo.get("anim").and_then(Value::as_str).unwrap_or("").to_string(), mode)
                                    }
                                    _ => {
                                        errs.push(format!("bad_type: {at}actions.{k}"));
                                        continue;
                                    }
                                };
                                actions.push(ActionSpec { action: k.clone(), anim, mode });
                            }
                        }
                        None => errs.push(format!("bad_type: {at}actions 必须是对象")),
                    }
                }
                let mut director = serde_json::Map::new();
                if let Some(d) = ao.get("director") {
                    match d.as_object() {
                        Some(dobj) => {
                            known(dobj, &DIRECTOR_KEYS, &format!("{at}director."), &mut errs);
                            director = dobj.iter().filter(|(k, _)| DIRECTOR_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
                        }
                        None => errs.push(format!("bad_type: {at}director 必须是对象")),
                    }
                }
                actors.push(ActorEntry { id, bbmodel, forward_neg_z, scale: scale as f32, models, roles, actions, director });
            }
        }
    }
    if errs.is_empty() {
        Ok(Manifest { namespace, description, limits, actors })
    } else {
        Err(errs)
    }
}
