//! 作品音效：`--audio <配置>`（`studio-scene-audio` v1，docs/audio.md §13）。
//!
//! 1. [`load`]：严格解析配置、按配置文件目录解析音源包并做目录摘要；
//! 2. [`extract`]：从场景 `x-layers` 取全部声音来源——编舞的 sound / cue / camera 事件（带该层 `inputs`，
//!    提前释放、打断由 choreography 计划本身决定）、模型的 effects 关键帧、配置里的中立事件——按层的
//!    `startTick/timeScale/loopTicks/endTick` 换算到场景 tick，按 `offset/yawDeg/scale` 换算到世界坐标，
//!    按层的 `viewer` 过滤；每个来源事件在台账里恰好有一个结论；
//! 3. [`mix`]：把排队的事件写成 `studio-audio-cues`，调用 `audio/bin/studio-audio mix`，视频流原样复制，
//!    有声 MP4 替换作品目录的 `preview.mp4`。
//!
//! 听者始终是场景相机（关键帧按发声时刻插值），与画面一致；不使用 studio-audio 的全局 `--anchor/--viewer`。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Map, Value};
use studio_choreography::{parse_inputs, parse_timeline, Plan, Viewer};
use studio_model::prism_ward::{WardDirector, WardScript, WardTiming};
use studio_model::{Layer as AnimLayer, LoopMode, Model, Playback};

use crate::diag::{exit, Failure, Notice};
use crate::imaging::sha256_hex;
use crate::input::{Env, Prepared};
use crate::layers::{self, Common};

pub const FORMAT: &str = "studio-scene-audio";
pub const FORMAT_VERSION: u64 = 1;
/// 作品目录里的文件：配置原始字节、交给 studio-audio 的事件清单、母带、混音报告。
pub const CONFIG: &str = "audio.json";
pub const CUES: &str = "audio.cues.json";
pub const WAV: &str = "preview.wav";
pub const MIX_REPORT: &str = "preview.report.json";
/// 静音视频的临时名（混音成功后删除，`preview.mp4` 换成有声版本）。
pub const SILENT: &str = "preview.silent.mp4";

const CATEGORIES: &[&str] = &[
    "master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient",
    "voice", "ui",
];
/// studio-audio 默认会读这两个环境变量加载原版资源；只有 `--audio-vanilla` 时才放行。
const VANILLA_ENV: [&str; 2] = ["STUDIO_AUDIO_ASSETS_ROOT", "STUDIO_AUDIO_ASSET_INDEX"];
/// 模型 effects 关键帧的取样步长（层内 tick）。
const MODEL_STEP: f64 = 0.25;
const MAX_OCCURRENCES: u32 = 4096;
const EPS: f64 = 1e-9;

// ---------------------------------------------------------------- 配置

/// 尾音在什么时刻被切断（默认不切：与原版一致，已发出的声音放完）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cut {
    /// 编舞事件所在 scope 被取消（`cancel` 输入或 `op: cancel`）。
    Cancel,
    /// 层的 `endTick`。
    End,
    /// 层的下一次循环回绕（`loopTicks`）。
    Loop,
}

impl Cut {
    fn name(self) -> &'static str {
        match self {
            Cut::Cancel => "cancel",
            Cut::End => "end",
            Cut::Loop => "loop",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LayerOpt {
    pub enabled: bool,
    pub volume: f64,
    pub category: Option<String>,
    pub cut: Vec<Cut>,
}

impl Default for LayerOpt {
    fn default() -> Self {
        Self {
            enabled: true,
            volume: 1.0,
            category: None,
            cut: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct MapEntry {
    pub sound: String,
    pub volume: f64,
    pub pitch: f64,
    pub category: Option<String>,
}

#[derive(Clone, Debug)]
pub struct NeutralEvent {
    pub id: String,
    pub pointer: String,
    pub tick: f64,
    pub sound: String,
    pub volume: f64,
    pub pitch: f64,
    pub category: Option<String>,
    pub position: Option<[f64; 3]>,
    pub seed: Option<i64>,
    pub layer: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub scene_id: Option<String>,
    pub packs: Vec<String>,
    pub default_ns: String,
    pub seed: i64,
    pub category: String,
    pub volumes: BTreeMap<String, f64>,
    pub layers: BTreeMap<String, LayerOpt>,
    pub map: BTreeMap<String, MapEntry>,
    pub ignore: BTreeSet<String>,
    pub events: Vec<NeutralEvent>,
}

/// 一个音源包引用（配置 `packs[i]`）。
#[derive(Clone, Debug)]
pub struct PackRef {
    pub pointer: String,
    pub value: String,
    pub abs: PathBuf,
    pub dir: bool,
    pub sha256: String,
    pub bytes: u64,
    pub files: Option<u64>,
}

impl PackRef {
    pub fn to_value(&self, env: &Env) -> Value {
        let mut v = json!({
            "pointer": self.pointer, "ref": self.value, "path": env.display_path(&self.abs),
            "kind": if self.dir { "dir" } else { "file" }, "sha256": self.sha256, "bytes": self.bytes,
        });
        if let Some(n) = self.files {
            v["files"] = json!(n);
        }
        v
    }
}

/// 已加载、已校验的音效配置。
#[derive(Clone, Debug)]
pub struct AudioSpec {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub base: PathBuf,
    pub config: Config,
    pub packs: Vec<PackRef>,
    /// 本机原版资源仅作试听（`--audio-vanilla`）：产物不可分发，不进便携包。
    pub vanilla: bool,
    /// 配置 + 音源包摘要 + 是否用原版；作品版本冲突按它判断。
    pub inputs_sha256: String,
    /// 配置来自登记了“重放需本机原版”的便携包：不许 studio-audio 用内置合成音顶替原版声音。
    pub requires_vanilla: bool,
}

struct Errs(Vec<Value>);

impl Errs {
    fn push(&mut self, code: &str, pointer: &str, message: impl Into<String>) {
        self.0
            .push(json!({ "code": code, "pointer": pointer, "message": message.into() }));
    }
}

fn audio_fail(code: &str, message: impl Into<String>) -> Failure {
    Failure::new("audio", exit::INVALID, code, message)
}

/// `ns:path`，省略命名空间时补 `ns`；非法 id 返回 `None`。
pub fn qualify(id: &str, ns: &str) -> Option<String> {
    let (n, p) = id.split_once(':').unwrap_or((ns, id));
    let ok_ns = !n.is_empty()
        && n.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b));
    let ok_path = !p.is_empty()
        && p.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b));
    (ok_ns && ok_path).then(|| format!("{n}:{p}"))
}

fn deny(errs: &mut Errs, m: &Map<String, Value>, ptr: &str, allowed: &[&str]) {
    for k in m.keys() {
        if !allowed.contains(&k.as_str()) {
            errs.push(
                "audio_config_unknown_field",
                &format!("{ptr}/{k}"),
                format!("不认识字段 {k}（可用：{}）", allowed.join(", ")),
            );
        }
    }
}

fn num(errs: &mut Errs, m: &Map<String, Value>, k: &str, ptr: &str) -> Option<f64> {
    match m.get(k) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64().filter(|x| x.is_finite()) {
            Some(x) => Some(x),
            None => {
                errs.push("audio_config_bad_type", &format!("{ptr}/{k}"), "应为有限数");
                None
            }
        },
    }
}

fn string(errs: &mut Errs, m: &Map<String, Value>, k: &str, ptr: &str) -> Option<String> {
    match m.get(k) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            errs.push("audio_config_bad_type", &format!("{ptr}/{k}"), "应为字符串");
            None
        }
    }
}

fn category(errs: &mut Errs, m: &Map<String, Value>, ptr: &str) -> Option<String> {
    let c = string(errs, m, "category", ptr)?;
    if !CATEGORIES.contains(&c.as_str()) {
        errs.push(
            "audio_config_bad_value",
            &format!("{ptr}/category"),
            format!("category {c:?} 不在 {}", CATEGORIES.join("|")),
        );
        return None;
    }
    Some(c)
}

fn gain(errs: &mut Errs, m: &Map<String, Value>, k: &str, ptr: &str, positive: bool) -> f64 {
    let v = num(errs, m, k, ptr).unwrap_or(1.0);
    if v < 0.0 || (positive && v == 0.0) {
        errs.push(
            "audio_config_bad_value",
            &format!("{ptr}/{k}"),
            format!("{k} 必须{}", if positive { " > 0" } else { " ≥ 0" }),
        );
    }
    v
}

fn vec3(errs: &mut Errs, v: &Value, ptr: &str) -> Option<[f64; 3]> {
    let a = v
        .as_array()
        .filter(|a| a.len() == 3)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_f64)
                .filter(|x| x.is_finite())
                .collect::<Vec<_>>()
        })
        .filter(|a| a.len() == 3);
    match a {
        Some(a) => Some([a[0], a[1], a[2]]),
        None => {
            errs.push("audio_config_bad_type", ptr, "应为 [x, y, z] 或 null");
            None
        }
    }
}

const MAP_KINDS: &[&str] = &["cue", "camera", "model"];

/// 映射 / 忽略键：`[<层 id>/]<cue|camera|model>:<名字>`。
fn valid_key(k: &str) -> bool {
    let rest = match k.split_once('/') {
        Some((layer, rest)) if !layer.is_empty() && !layer.contains(':') => rest,
        _ => k,
    };
    rest.split_once(':')
        .is_some_and(|(kind, name)| MAP_KINDS.contains(&kind) && !name.is_empty())
}

fn parse_config(doc: &Value, errs: &mut Errs) -> Option<Config> {
    let Some(m) = doc.as_object() else {
        errs.push("audio_config_bad_type", "", "配置应为对象");
        return None;
    };
    deny(
        errs,
        m,
        "",
        &[
            "format",
            "formatVersion",
            "sceneId",
            "packs",
            "defaultNamespace",
            "seed",
            "category",
            "volumes",
            "layers",
            "map",
            "ignore",
            "events",
            "note",
        ],
    );
    if m.get("format") != Some(&json!(FORMAT)) {
        errs.push(
            "audio_config_format",
            "/format",
            format!("format 应为 {FORMAT:?}"),
        );
        return None;
    }
    if m.get("formatVersion").and_then(Value::as_u64) != Some(FORMAT_VERSION) {
        errs.push(
            "audio_config_version",
            "/formatVersion",
            format!(
                "只支持 formatVersion {FORMAT_VERSION}，得到 {}",
                m.get("formatVersion").unwrap_or(&Value::Null)
            ),
        );
        return None;
    }
    let _ = string(errs, m, "note", "");
    let default_ns = string(errs, m, "defaultNamespace", "").unwrap_or_else(|| "minecraft".into());
    if qualify(&format!("{default_ns}:x"), "minecraft").is_none() || default_ns.contains(':') {
        errs.push(
            "audio_config_bad_value",
            "/defaultNamespace",
            "命名空间只能含 [a-z0-9_.-]",
        );
    }
    let seed = match m.get("seed") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_i64().unwrap_or_else(|| {
            errs.push("audio_config_bad_type", "/seed", "应为整数");
            0
        }),
    };
    let base_category = category(errs, m, "").unwrap_or_else(|| "player".into());
    let packs = match m.get("packs") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Some(_) => {
            errs.push(
                "audio_config_bad_type",
                "/packs",
                "应为字符串数组（相对配置文件目录）",
            );
            Vec::new()
        }
    };
    let mut volumes = BTreeMap::new();
    if let Some(v) = m.get("volumes").filter(|v| !v.is_null()) {
        match v.as_object() {
            Some(o) => {
                for (k, x) in o {
                    match x.as_f64().filter(|x| x.is_finite() && *x >= 0.0) {
                        Some(x) if CATEGORIES.contains(&k.as_str()) => {
                            volumes.insert(k.clone(), x);
                        }
                        _ => errs.push(
                            "audio_config_bad_value",
                            &format!("/volumes/{k}"),
                            "分类须在列表内，音量为 ≥0 的数",
                        ),
                    }
                }
            }
            None => errs.push("audio_config_bad_type", "/volumes", "应为对象"),
        }
    }
    let mut layer_opts = BTreeMap::new();
    if let Some(v) = m.get("layers").filter(|v| !v.is_null()) {
        match v.as_object() {
            Some(o) => {
                for (id, lv) in o {
                    let ptr = format!("/layers/{id}");
                    let Some(lm) = lv.as_object() else {
                        errs.push("audio_config_bad_type", &ptr, "应为对象");
                        continue;
                    };
                    deny(errs, lm, &ptr, &["enabled", "volume", "category", "cut"]);
                    let enabled = match lm.get("enabled") {
                        None | Some(Value::Null) => true,
                        Some(Value::Bool(b)) => *b,
                        Some(_) => {
                            errs.push(
                                "audio_config_bad_type",
                                &format!("{ptr}/enabled"),
                                "应为 true/false",
                            );
                            true
                        }
                    };
                    let mut cut = Vec::new();
                    match lm.get("cut") {
                        None | Some(Value::Null) => {}
                        Some(Value::Array(a)) => {
                            for (i, c) in a.iter().enumerate() {
                                match c.as_str() {
                                    Some("cancel") => cut.push(Cut::Cancel),
                                    Some("end") => cut.push(Cut::End),
                                    Some("loop") => cut.push(Cut::Loop),
                                    _ => errs.push(
                                        "audio_config_bad_value",
                                        &format!("{ptr}/cut/{i}"),
                                        "cut 项只能是 cancel / end / loop",
                                    ),
                                }
                            }
                        }
                        Some(_) => {
                            errs.push("audio_config_bad_type", &format!("{ptr}/cut"), "应为数组")
                        }
                    }
                    cut.sort();
                    cut.dedup();
                    layer_opts.insert(
                        id.clone(),
                        LayerOpt {
                            enabled,
                            volume: gain(errs, lm, "volume", &ptr, false),
                            category: category(errs, lm, &ptr),
                            cut,
                        },
                    );
                }
            }
            None => errs.push(
                "audio_config_bad_type",
                "/layers",
                "应为对象（键为 x-layers 的 id）",
            ),
        }
    }
    let mut map = BTreeMap::new();
    if let Some(v) = m.get("map").filter(|v| !v.is_null()) {
        match v.as_object() {
            Some(o) => {
                for (k, mv) in o {
                    let ptr = format!("/map/{k}");
                    if !valid_key(k) {
                        errs.push(
                            "audio_config_bad_value",
                            &ptr,
                            "键应为 [<层 id>/]cue:<名> | camera:<效果> | model:<效果>",
                        );
                        continue;
                    }
                    let entry = match mv {
                        Value::String(s) => Some(MapEntry {
                            sound: s.clone(),
                            volume: 1.0,
                            pitch: 1.0,
                            category: None,
                        }),
                        Value::Object(mm) => {
                            deny(errs, mm, &ptr, &["sound", "volume", "pitch", "category"]);
                            string(errs, mm, "sound", &ptr).map(|s| MapEntry {
                                sound: s,
                                volume: gain(errs, mm, "volume", &ptr, false),
                                pitch: gain(errs, mm, "pitch", &ptr, true),
                                category: category(errs, mm, &ptr),
                            })
                        }
                        _ => None,
                    };
                    let Some(mut e) = entry else {
                        errs.push(
                            "audio_config_bad_type",
                            &ptr,
                            "应为声音 id 或 {sound, volume?, pitch?, category?}",
                        );
                        continue;
                    };
                    match qualify(&e.sound, &default_ns) {
                        Some(q) => e.sound = q,
                        None => {
                            errs.push(
                                "audio_config_bad_value",
                                &format!("{ptr}/sound"),
                                format!("声音 id {:?} 不合法", e.sound),
                            );
                            continue;
                        }
                    }
                    map.insert(k.clone(), e);
                }
            }
            None => errs.push("audio_config_bad_type", "/map", "应为对象"),
        }
    }
    let mut ignore = BTreeSet::new();
    match m.get("ignore") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            for (i, x) in a.iter().enumerate() {
                match x.as_str().filter(|s| valid_key(s)) {
                    Some(s) => {
                        if map.contains_key(s) {
                            errs.push(
                                "audio_config_conflict",
                                &format!("/ignore/{i}"),
                                format!("{s} 同时出现在 map 与 ignore 中"),
                            );
                        }
                        ignore.insert(s.to_string());
                    }
                    None => errs.push(
                        "audio_config_bad_value",
                        &format!("/ignore/{i}"),
                        "应为 [<层 id>/]cue:<名> 这类键",
                    ),
                }
            }
        }
        Some(_) => errs.push("audio_config_bad_type", "/ignore", "应为数组"),
    }
    let mut events = Vec::new();
    match m.get("events") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            let mut ids = BTreeSet::new();
            for (i, ev) in a.iter().enumerate() {
                let ptr = format!("/events/{i}");
                let Some(em) = ev.as_object() else {
                    errs.push("audio_config_bad_type", &ptr, "应为对象");
                    continue;
                };
                deny(
                    errs,
                    em,
                    &ptr,
                    &[
                        "id", "tick", "sound", "volume", "pitch", "category", "position", "seed",
                        "layer",
                    ],
                );
                let id = string(errs, em, "id", &ptr).unwrap_or_default();
                if id.is_empty()
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                {
                    errs.push(
                        "audio_config_bad_value",
                        &format!("{ptr}/id"),
                        "id 必填，只能含 [A-Za-z0-9._-]",
                    );
                } else if !ids.insert(id.clone()) {
                    errs.push(
                        "audio_config_duplicate_id",
                        &format!("{ptr}/id"),
                        format!("事件 id {id:?} 重复"),
                    );
                }
                let tick = num(errs, em, "tick", &ptr);
                if tick.is_none_or(|t| t < 0.0) {
                    errs.push(
                        "audio_config_bad_value",
                        &format!("{ptr}/tick"),
                        "tick 必填，为 ≥0 的有限数",
                    );
                }
                let sound = string(errs, em, "sound", &ptr).and_then(|s| {
                    let q = qualify(&s, &default_ns);
                    if q.is_none() {
                        errs.push(
                            "audio_config_bad_value",
                            &format!("{ptr}/sound"),
                            format!("声音 id {s:?} 不合法"),
                        );
                    }
                    q
                });
                if sound.is_none() && !em.contains_key("sound") {
                    errs.push(
                        "audio_config_missing_field",
                        &format!("{ptr}/sound"),
                        "缺少 sound",
                    );
                }
                let position = match em.get("position") {
                    None | Some(Value::Null) => None,
                    Some(v) => vec3(errs, v, &format!("{ptr}/position")),
                };
                let seed = match em.get("seed") {
                    None | Some(Value::Null) => None,
                    Some(v) => match v.as_i64() {
                        Some(s) => Some(s),
                        None => {
                            errs.push("audio_config_bad_type", &format!("{ptr}/seed"), "应为整数");
                            None
                        }
                    },
                };
                let volume = gain(errs, em, "volume", &ptr, false);
                let pitch = gain(errs, em, "pitch", &ptr, true);
                let cat = category(errs, em, &ptr);
                let layer = string(errs, em, "layer", &ptr);
                if let (Some(tick), Some(sound)) = (tick, sound) {
                    events.push(NeutralEvent {
                        id,
                        pointer: ptr,
                        tick,
                        sound,
                        volume,
                        pitch,
                        category: cat,
                        position,
                        seed,
                        layer,
                    });
                }
            }
        }
        Some(_) => errs.push("audio_config_bad_type", "/events", "应为数组"),
    }
    Some(Config {
        scene_id: string(errs, m, "sceneId", ""),
        packs,
        default_ns,
        seed,
        category: base_category,
        volumes,
        layers: layer_opts,
        map,
        ignore,
        events,
    })
}

/// 非隐藏文件逐个哈希，`rel\0sha\n` 拼接后再哈希（与分层依赖、便携包目录摘要同一口径）。符号链接拒绝。
pub fn dir_digest(root: &Path) -> Result<(String, u64, u64), String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
        let rd = std::fs::read_dir(dir).map_err(|e| format!("遍历 {}: {e}", dir.display()))?;
        for e in rd {
            let e = e.map_err(|e| e.to_string())?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = e.path();
            let ft = e.file_type().map_err(|e| e.to_string())?;
            if ft.is_symlink() {
                return Err(format!("{} 是符号链接", path.display()));
            }
            if ft.is_dir() {
                walk(root, &path, out)?;
            } else {
                let rel = path.strip_prefix(root).unwrap_or(&path);
                out.push(
                    rel.components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(root, root, &mut files)?;
    files.sort();
    let mut manifest = String::new();
    let mut bytes = 0u64;
    for rel in &files {
        let b = std::fs::read(root.join(rel)).map_err(|e| format!("读取 {rel}: {e}"))?;
        bytes += b.len() as u64;
        manifest.push_str(&format!("{rel}\0{}\n", sha256_hex(&b)));
    }
    Ok((sha256_hex(manifest.as_bytes()), bytes, files.len() as u64))
}

/// 读取并校验音效配置（`--audio`）。音源包按配置文件目录解析，必须是相对路径。
pub fn load(path: &Path, vanilla: bool) -> Result<AudioSpec, Failure> {
    let abs = path.canonicalize().map_err(|e| {
        audio_fail(
            "audio_config_missing",
            format!("音效配置 {}: {e}", path.display()),
        )
    })?;
    let bytes = std::fs::read(&abs)
        .map_err(|e| Failure::io("audio", &format!("读取 {}", abs.display()), e))?;
    let base = abs.parent().map(Path::to_path_buf).unwrap_or_default();
    let requires_vanilla = package_requires_vanilla(&base);
    let mut spec = from_bytes(bytes, abs, base, vanilla)?;
    spec.requires_vanilla = requires_vanilla;
    Ok(spec)
}

/// 配置旁的 `portable.json` 是否登记了重放需要本机原版。宁严勿宽：有 `audio` 块但 `audio.vanilla`
/// 不是“未使用”（含缺失），或 `replay.render` 含 `--audio-vanilla`，都算需要。
fn package_requires_vanilla(dir: &Path) -> bool {
    let Ok(bytes) = std::fs::read(dir.join(crate::portable::MANIFEST)) else {
        return false;
    };
    let Ok(m) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    let note = m["audio"].is_object() && m["audio"]["vanilla"].as_str() != Some("未使用");
    let flag = m["replay"]["render"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x == "--audio-vanilla"));
    note || flag
}

/// 同 [`load`]，配置字节与音源包解析基准分开给出（旧作品目录里的 `audio.json` 副本按原配置目录解析）。
pub fn from_bytes(
    bytes: Vec<u8>,
    abs: PathBuf,
    base: PathBuf,
    vanilla: bool,
) -> Result<AudioSpec, Failure> {
    let path = abs.as_path();
    let doc: Value = serde_json::from_slice(&bytes).map_err(|e| {
        audio_fail(
            "audio_config_bad_json",
            format!("{} 不是合法 JSON: {e}", path.display()),
        )
    })?;
    let mut errs = Errs(Vec::new());
    let config = parse_config(&doc, &mut errs);
    let mut packs = Vec::new();
    if let Some(c) = &config {
        for (i, rel) in c.packs.iter().enumerate() {
            let ptr = format!("/packs/{i}");
            if rel.is_empty() || Path::new(rel).is_absolute() {
                errs.push(
                    "audio_pack_path",
                    &ptr,
                    format!("音源包必须是相对配置文件目录的路径，得到 {rel:?}"),
                );
                continue;
            }
            let p = match base.join(rel).canonicalize() {
                Ok(p) => p,
                Err(e) => {
                    errs.push(
                        "audio_pack_missing",
                        &ptr,
                        format!("找不到音源包 {rel:?}: {e}"),
                    );
                    continue;
                }
            };
            let dir = p.is_dir();
            let digest = if dir {
                dir_digest(&p)
            } else {
                std::fs::read(&p)
                    .map(|b| (sha256_hex(&b), b.len() as u64, 0))
                    .map_err(|e| e.to_string())
            };
            match digest {
                Ok((sha256, n, files)) => packs.push(PackRef {
                    pointer: ptr,
                    value: rel.clone(),
                    abs: p,
                    dir,
                    sha256,
                    bytes: n,
                    files: dir.then_some(files),
                }),
                Err(e) => errs.push("audio_pack_unreadable", &ptr, e),
            }
        }
    }
    if !errs.0.is_empty() {
        let mut f = Failure::with_errors("audio", exit::INVALID, errs.0)
            .hint("音效配置见 docs/audio.md §13（studio-scene-audio v1）");
        if let Some(Value::Object(m)) = f.errors.first_mut() {
            m.insert("config".into(), json!(path));
        }
        return Err(f);
    }
    let config = config.expect("parsed without errors");
    let sha256 = sha256_hex(&bytes);
    let mut digest = format!("audio\0{FORMAT}/{FORMAT_VERSION}\0{sha256}\nvanilla\0{vanilla}\n");
    for p in &packs {
        digest.push_str(&format!("{}\0{}\n", p.pointer, p.sha256));
    }
    Ok(AudioSpec {
        path: abs,
        bytes,
        sha256,
        base,
        config,
        packs,
        vanilla,
        inputs_sha256: sha256_hex(digest.as_bytes()),
        requires_vanilla: false,
    })
}

// ---------------------------------------------------------------- 事件提取

/// 台账里的一条：一个来源事件（循环层里是它的一次出现）。
#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub source: &'static str,
    pub layer: Option<String>,
    pub key: Option<String>,
    pub local_tick: Option<f64>,
    pub tick: Option<f64>,
    pub occurrence: Option<u32>,
    pub sound: Option<String>,
    pub volume: f64,
    pub pitch: f64,
    pub category: String,
    pub position: Option<[f64; 3]>,
    pub seed: Option<i64>,
    pub stop: Option<(f64, &'static str)>,
    /// `queued`（交给 studio-audio）或最终结论：mixed / truncated / inaudible / omitted / filtered / unmapped / ignored / disabled / error。
    pub status: String,
    pub reason: Option<String>,
    pub detail: Value,
    pub mix: Option<Value>,
}

impl Entry {
    fn new(id: String, source: &'static str, layer: Option<&str>, category: &str) -> Self {
        Self {
            id,
            source,
            layer: layer.map(str::to_string),
            key: None,
            local_tick: None,
            tick: None,
            occurrence: None,
            sound: None,
            volume: 1.0,
            pitch: 1.0,
            category: category.to_string(),
            position: None,
            seed: None,
            stop: None,
            status: String::new(),
            reason: None,
            detail: Value::Null,
            mix: None,
        }
    }

    fn with_status(mut self, status: &str, reason: impl Into<String>) -> Self {
        self.status = status.into();
        self.reason = Some(reason.into());
        self
    }

    pub fn to_value(&self) -> Value {
        let mut v = json!({ "id": self.id, "source": self.source, "status": self.status });
        let o = v.as_object_mut().expect("object");
        if let Some(l) = &self.layer {
            o.insert("layer".into(), json!(l));
        }
        if let Some(k) = &self.key {
            o.insert("key".into(), json!(k));
        }
        if let Some(t) = self.local_tick {
            o.insert("localTick".into(), tick_json(t));
        }
        if let Some(t) = self.tick {
            o.insert("tick".into(), tick_json(t));
        }
        if let Some(n) = self.occurrence {
            o.insert("occurrence".into(), json!(n));
        }
        if let Some(s) = &self.sound {
            o.insert("sound".into(), json!(s));
            o.insert("volume".into(), json!(self.volume));
            o.insert("pitch".into(), json!(self.pitch));
            o.insert("category".into(), json!(self.category));
            o.insert("position".into(), json!(self.position));
        }
        if let Some((t, why)) = self.stop {
            o.insert("stopTick".into(), tick_json(t));
            o.insert("stopReason".into(), json!(why));
        }
        if let Some(r) = &self.reason {
            o.insert("reason".into(), json!(r));
        }
        if !self.detail.is_null() {
            o.insert("detail".into(), self.detail.clone());
        }
        if let Some(m) = &self.mix {
            o.insert("mix".into(), m.clone());
        }
        v
    }

    /// studio-audio-cues 里的一条。
    fn cue(&self) -> Value {
        let mut v = json!({
            "id": self.id, "tick": tick_json(self.tick.unwrap_or(0.0)), "sound": self.sound,
            "category": self.category, "volume": self.volume, "pitch": self.pitch, "position": self.position,
        });
        if let Some(s) = self.seed {
            v["seed"] = json!(s);
        }
        if let Some((t, _)) = self.stop {
            v["stopTick"] = tick_json(t);
        }
        v
    }
}

/// 整数 tick 写成 JSON 整数：studio-audio 按 `f"{tick}|{sound}"` 派生种子，`20` 与 `20.0` 会选到不同变体。
pub fn tick_json(t: f64) -> Value {
    if t.fract() == 0.0 && t.abs() < 9.0e15 {
        json!(t as i64)
    } else {
        json!(t)
    }
}

/// 层空间 → 世界：`offset + Ry(yawDeg) · (scale · p)`，与 [`Common::to_layer`] 互逆（f64，不经 f32 矩阵）。
pub fn to_world(c: &Common, p: [f64; 3]) -> [f64; 3] {
    let q = [p[0] * c.scale, p[1] * c.scale, p[2] * c.scale];
    let (s, co) = c.yaw_deg.to_radians().sin_cos();
    [
        c.offset[0] + co * q[0] + s * q[2],
        c.offset[1] + q[1],
        c.offset[2] - s * q[0] + co * q[2],
    ]
}

/// 层内 tick `local` 在场景时间轴上的全部出现：`startTick + (local + n·loopTicks) / timeScale`，
/// 落在 `[startTick, min(endTick, 场景末))`（场景末 tick 本身含在视频里）。失败给出原因。
pub fn occurrences(c: &Common, local: f64, scene_end: f64) -> Result<Vec<(u32, f64)>, String> {
    let within = |t: f64| t <= scene_end + EPS && c.end_tick.is_none_or(|e| t < e - EPS);
    match c.loop_ticks {
        Some(l) => {
            if local >= l - EPS {
                return Err(format!("层内 tick {local} ≥ loopTicks {l}，循环内到不了"));
            }
            let mut out = Vec::new();
            for n in 0..MAX_OCCURRENCES {
                let t = c.start_tick + (local + f64::from(n) * l) / c.time_scale;
                if !within(t) {
                    break;
                }
                out.push((n, t));
            }
            if out.is_empty() {
                return Err(why_outside(
                    c,
                    c.start_tick + local / c.time_scale,
                    scene_end,
                ));
            }
            Ok(out)
        }
        None => {
            let t = c.start_tick + local / c.time_scale;
            if within(t) {
                Ok(vec![(0, t)])
            } else {
                Err(why_outside(c, t, scene_end))
            }
        }
    }
}

/// 未排队的条目也给出（第一次出现的）场景 tick，便于对照画面。
fn first_tick(c: &Common, local: f64, scene_end: f64) -> Option<f64> {
    occurrences(c, local, scene_end)
        .ok()
        .and_then(|v| v.first().map(|x| x.1))
}

fn why_outside(c: &Common, t: f64, scene_end: f64) -> String {
    match c.end_tick {
        Some(e) if t >= e - EPS => format!("映射到场景 tick {t:.4}，不早于层 endTick {e}"),
        _ => format!("映射到场景 tick {t:.4}，晚于场景末 tick {scene_end}"),
    }
}

/// 提前停止时刻：按层的 `cut` 设置取最早的一个（必须晚于发声时刻）。
fn stop_for(
    c: &Common,
    opt: &LayerOpt,
    n: u32,
    t: f64,
    cancel_local: Option<f64>,
) -> Option<(f64, &'static str)> {
    let mut best: Option<(f64, &'static str)> = None;
    let mut consider = |x: f64, why: Cut| {
        if x > t + EPS && best.is_none_or(|(b, _)| x < b) {
            best = Some((x, why.name()));
        }
    };
    let cycle = c.loop_ticks.map_or(0.0, |l| f64::from(n) * l);
    for cut in &opt.cut {
        match cut {
            Cut::End => {
                if let Some(e) = c.end_tick {
                    consider(e, Cut::End);
                }
            }
            Cut::Loop => {
                if let Some(l) = c.loop_ticks {
                    consider(
                        c.start_tick + (f64::from(n) + 1.0) * l / c.time_scale,
                        Cut::Loop,
                    );
                }
            }
            Cut::Cancel => {
                if let Some(cl) = cancel_local {
                    consider(c.start_tick + (cl + cycle) / c.time_scale, Cut::Cancel);
                }
            }
        }
    }
    best
}

/// 一个 x-layers 项（`layers::load` 已校验过，这里只按同样的默认值取公共字段）。
struct LayerItem<'a> {
    common: Common,
    map: &'a Map<String, Value>,
    disabled: bool,
}

fn layer_items(raw: &Value) -> Vec<LayerItem<'_>> {
    let mut out = Vec::new();
    let Some(arr) = raw.get(layers::KEY).and_then(Value::as_array) else {
        return out;
    };
    for (i, e) in arr.iter().enumerate() {
        let Some(m) = e.as_object() else { continue };
        let kind = m.get("kind").and_then(Value::as_str).unwrap_or("");
        if !layers::KINDS.contains(&kind) {
            continue;
        }
        let num = |k: &str| m.get(k).and_then(Value::as_f64);
        let offset = m
            .get("offset")
            .and_then(Value::as_array)
            .filter(|a| a.len() == 3)
            .map(|a| [0, 1, 2].map(|j| a[j].as_f64().unwrap_or(0.0)))
            .unwrap_or([0.0; 3]);
        out.push(LayerItem {
            common: Common {
                index: i,
                id: m
                    .get("id")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("{kind}-{i}"), str::to_string),
                kind: kind.to_string(),
                path: format!("{}[{i}]", layers::KEY),
                start_tick: num("startTick").unwrap_or(0.0),
                end_tick: num("endTick"),
                time_scale: num("timeScale").unwrap_or(1.0).max(1e-6),
                loop_ticks: num("loopTicks"),
                offset,
                yaw_deg: num("yawDeg").unwrap_or(0.0),
                scale: num("scale").unwrap_or(1.0).max(1e-6),
                acknowledge: Vec::new(),
            },
            map: m,
            disabled: m.get("enabled") == Some(&Value::Bool(false)),
        });
    }
    out
}

/// 提取结果：台账、每层概况、需要作者处理的警告。
pub struct Extracted {
    pub entries: Vec<Entry>,
    pub layers: Vec<Value>,
    pub notices: Vec<Notice>,
    pub scene_end: f64,
}

struct Ctx<'a> {
    cfg: &'a Config,
    scene_end: f64,
    entries: Vec<Entry>,
    unmapped: BTreeMap<String, (String, u32)>,
}

impl Ctx<'_> {
    fn opt(&self, layer: &str) -> LayerOpt {
        self.cfg.layers.get(layer).cloned().unwrap_or_default()
    }

    /// cue / camera / model 键的映射：先找 `<层>/<键>`，再找 `<键>`。
    fn lookup(&self, layer: &str, key: &str) -> Result<Option<MapEntry>, String> {
        let scoped = format!("{layer}/{key}");
        if self.cfg.ignore.contains(&scoped) || self.cfg.ignore.contains(key) {
            return Err(format!("配置 ignore 列出 {key}"));
        }
        Ok(self
            .cfg
            .map
            .get(&scoped)
            .or_else(|| self.cfg.map.get(key))
            .cloned())
    }

    /// 已确定声音的事件：按层时间映射展开成各次出现并排队（或记为越界）。
    fn place(
        &mut self,
        mut base: Entry,
        c: Option<&Common>,
        local: f64,
        local_pos: Option<[f64; 3]>,
        cancel_local: Option<f64>,
    ) {
        base.local_tick = c.map(|_| local);
        let Some(c) = c else {
            base.position = local_pos;
            base.tick = Some(local);
            if local > self.scene_end + EPS {
                let end = self.scene_end;
                self.entries.push(
                    base.with_status("omitted", format!("tick {local} 晚于场景末 tick {end}")),
                );
            } else {
                base.status = "queued".into();
                self.entries.push(base);
            }
            return;
        };
        base.position = local_pos.map(|p| to_world(c, p));
        let opt = self.opt(&c.id);
        match occurrences(c, local, self.scene_end) {
            Err(why) => self.entries.push(base.with_status("omitted", why)),
            Ok(list) => {
                let looped = c.loop_ticks.is_some();
                for (n, t) in list {
                    let mut e = base.clone();
                    if looped {
                        e.id = format!("{}@{n}", base.id);
                        e.occurrence = Some(n);
                    }
                    e.tick = Some(t);
                    e.stop = stop_for(c, &opt, n, t, cancel_local);
                    e.status = "queued".into();
                    self.entries.push(e);
                }
            }
        }
    }

    fn unmapped(&mut self, e: Entry, layer: &str, key: &str, warn: bool) {
        if warn {
            let w = self
                .unmapped
                .entry(key.to_string())
                .or_insert((layer.to_string(), 0));
            w.1 += 1;
        }
        let why = if warn {
            format!(
                "配置 map 没有 {key}（也没有 {layer}/{key}），未混音；如确不需要声音，加入 ignore"
            )
        } else {
            format!("{key} 不是声音通道，配置 map 未映射，未混音")
        };
        self.entries.push(e.with_status("unmapped", why));
    }
}

fn read_rel(base: &Path, rel: &str) -> Result<Vec<u8>, String> {
    std::fs::read(base.join(rel)).map_err(|e| format!("读取 {rel}: {e}"))
}

fn choreo(
    ctx: &mut Ctx,
    item: &LayerItem,
    base: &Path,
    scene_opt: &LayerOpt,
) -> Result<Value, String> {
    let c = &item.common;
    let m = item.map;
    let tl = m
        .get("timeline")
        .and_then(Value::as_str)
        .ok_or("缺少 timeline")?;
    let parsed = parse_timeline(&String::from_utf8_lossy(&read_rel(base, tl)?))
        .map_err(|is| format!("timeline 无法解析（{} 条问题）", is.len()))?;
    let inputs = match m.get("inputs").and_then(Value::as_str) {
        Some(rel) => Some(
            parse_inputs(&String::from_utf8_lossy(&read_rel(base, rel)?))
                .map_err(|is| format!("inputs 无法解析（{} 条问题）", is.len()))?,
        ),
        None => None,
    };
    let plan = Plan::build(&parsed.timeline, inputs.as_ref())
        .map_err(|is| format!("计划构建失败（{} 条问题）", is.len()))?;
    let viewer_label = m
        .get("viewer")
        .and_then(Value::as_str)
        .unwrap_or("spectator");
    let viewer = Viewer::parse(viewer_label).ok_or("viewer 不合法")?;
    let cfg_cat = scene_opt
        .category
        .clone()
        .unwrap_or_else(|| ctx.cfg.category.clone());
    let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
    for e in plan
        .events
        .iter()
        .filter(|e| matches!(e.kind, "sound" | "cue" | "camera"))
    {
        *counts.entry(e.kind).or_default() += 1;
        let id = format!("{}/{}#{}", c.id, e.kind, e.seq);
        let source = match e.kind {
            "sound" => "choreography.sound",
            "cue" => "choreography.cue",
            _ => "choreography.camera",
        };
        let mut en = Entry::new(id, source, Some(&c.id), &cfg_cat);
        en.local_tick = Some(f64::from(e.tick));
        en.tick = first_tick(c, f64::from(e.tick), ctx.scene_end);
        en.detail = json!({ "scope": e.scope, "owner": e.owner, "views": e.views, "data": e.data });
        if item.disabled {
            ctx.entries
                .push(en.with_status("disabled", "该层在场景中 enabled:false，未渲染"));
            continue;
        }
        if !scene_opt.enabled {
            ctx.entries
                .push(en.with_status("disabled", "音效配置 layers 关闭了该层"));
            continue;
        }
        if !viewer.sees_event(e) {
            let tag = serde_json::to_value(viewer.tag(&e.owner)).unwrap_or(Value::Null);
            ctx.entries.push(en.with_status(
                "filtered",
                format!(
                    "层 viewer {viewer_label}（{tag}）不在事件 views {} 中",
                    json!(e.views)
                ),
            ));
            continue;
        }
        let cancel_local = plan
            .scopes
            .iter()
            .find(|s| s.id == e.scope)
            .and_then(|s| s.cancelled_at)
            .map(f64::from);
        let (sound, volume, pitch, cat) = match e.kind {
            "sound" => {
                let raw = e.data["sound"].as_str().unwrap_or_default();
                let Some(q) = qualify(raw, &ctx.cfg.default_ns) else {
                    ctx.entries
                        .push(en.with_status("error", format!("声音 id {raw:?} 不合法")));
                    continue;
                };
                (
                    q,
                    e.data["volume"].as_f64().unwrap_or(1.0),
                    e.data["pitch"].as_f64().unwrap_or(1.0),
                    None,
                )
            }
            kind => {
                let name = if kind == "cue" {
                    &e.data["name"]
                } else {
                    &e.data["effect"]
                };
                let key = format!("{kind}:{}", name.as_str().unwrap_or_default());
                en.key = Some(key.clone());
                match ctx.lookup(&c.id, &key) {
                    Err(why) => {
                        ctx.entries.push(en.with_status("ignored", why));
                        continue;
                    }
                    Ok(None) => {
                        ctx.unmapped(en, &c.id, &key, kind == "cue");
                        continue;
                    }
                    Ok(Some(mapped)) => {
                        (mapped.sound, mapped.volume, mapped.pitch, mapped.category)
                    }
                }
            }
        };
        en.sound = Some(sound);
        en.volume = volume * scene_opt.volume;
        en.pitch = pitch;
        if let Some(cat) = cat {
            en.category = cat;
        }
        // 镜头事件没有世界位置，按听者自身（非空间化）处理。
        let pos = if e.kind == "camera" { None } else { e.position };
        ctx.place(en, Some(c), f64::from(e.tick), pos, cancel_local);
    }
    Ok(json!({
        "timelineId": plan.id, "durationTicks": plan.duration_ticks, "viewer": viewer_label,
        "inputs": m.get("inputs"), "sources": counts,
        "scopes": plan.scopes.iter().skip(1).map(|s| json!({"id": s.id, "start": s.start, "cancelledAt": s.cancelled_at})).collect::<Vec<_>>(),
    }))
}

/// 模型 effects 关键帧（层空间位置、层内 tick）。
struct ModelCue {
    tick: f64,
    channel: String,
    effect: String,
    locator: String,
    position: Option<[f64; 3]>,
}

fn model_cues(
    item: &LayerItem,
    base: &Path,
    scene_end: f64,
) -> Result<(Vec<ModelCue>, &'static str), String> {
    let m = item.map;
    let rel = m.get("model").and_then(Value::as_str).ok_or("缺少 model")?;
    let model = Model::from_bbmodel_str(&String::from_utf8_lossy(&read_rel(base, rel)?))
        .map_err(|e| e.to_string())?;
    let f3 = |p: [f32; 3]| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])];
    let mut out: Vec<ModelCue> = Vec::new();
    if let Some(d) = m.get("director").and_then(Value::as_object) {
        let ev = d
            .get("events")
            .and_then(Value::as_str)
            .ok_or("director 缺少 events")?;
        let script = WardScript::parse(&String::from_utf8_lossy(&read_rel(base, ev)?))?;
        let dir = WardDirector::new(&model, script.events.clone(), WardTiming::default())?;
        let anchor = |x: f64| script.owner_position(x);
        let horizon = f64::from(script.duration_ticks);
        let mut seen = BTreeSet::new();
        let (mut prev, mut t) = (-1.0, 0.0);
        while t <= horizon + EPS {
            for cue in dir.effects_between(prev, t, &anchor) {
                let key = (
                    cue.tick.to_bits(),
                    cue.channel.clone(),
                    cue.effect.clone(),
                    cue.locator.clone(),
                );
                if seen.insert(key) {
                    out.push(ModelCue {
                        tick: cue.tick,
                        channel: cue.channel,
                        effect: cue.effect,
                        locator: cue.locator,
                        position: cue.position.map(f3),
                    });
                }
            }
            prev = t;
            t += MODEL_STEP;
        }
        return Ok((out, "director"));
    }
    let items = m
        .get("play")
        .and_then(Value::as_array)
        .ok_or("model 轨道需要 play 或 director")?;
    let mut layers_ = Vec::new();
    for it in items {
        let Some(name) = it.get("animation").and_then(Value::as_str) else {
            continue;
        };
        let Some(idx) = model.animation_index(name) else {
            continue;
        };
        let mut l = AnimLayer::new(
            idx,
            it.get("startTick").and_then(Value::as_f64).unwrap_or(0.0),
        );
        match it.get("mode").and_then(Value::as_str) {
            Some("once") => l = l.mode(LoopMode::Once),
            Some("hold") => l = l.mode(LoopMode::Hold),
            Some("loop") => l = l.mode(LoopMode::Loop),
            _ => {}
        }
        if let Some(s) = it.get("speed").and_then(Value::as_f64) {
            l = l.speed(s as f32);
        }
        if let Some(s) = it.get("stopTick").and_then(Value::as_f64) {
            l = l.stop_at(s);
        }
        layers_.push(l);
    }
    let pb = Playback {
        layers: layers_.clone(),
        life_origin_tick: 0.0,
        ..Default::default()
    };
    // 循环动画只展开到层在场景里能到达的最大层内 tick（每个事件至少记录第一次出现）。
    let c = &item.common;
    let horizon = c.loop_ticks.unwrap_or(
        ((c.end_tick.unwrap_or(scene_end).min(scene_end) - c.start_tick).max(0.0)) * c.time_scale,
    );
    for l in &layers_ {
        let anim = &model.animations[l.animation];
        let speed = f64::from(l.speed);
        if speed <= 0.0 {
            continue;
        }
        let len = f64::from(anim.length.max(0.0));
        let from = f64::from(l.from).clamp(0.0, len);
        let to =
            l.to.map_or(len, |t| f64::from(t).clamp(from, len.max(from)));
        let cycle = (to - from) + f64::from(anim.loop_delay);
        let looping = l.mode.unwrap_or(anim.loop_mode) == LoopMode::Loop && cycle > 0.0;
        for e in &anim.events {
            let tau = f64::from(e.time);
            if tau < from - EPS || tau > to + EPS {
                continue;
            }
            for n in 0..MAX_OCCURRENCES {
                let tick = l.start_tick
                    + (f64::from(anim.start_delay) + (tau - from) + f64::from(n) * cycle) * 20.0
                        / speed;
                if l.stop_tick.is_some_and(|s| tick >= s) || (n > 0 && tick > horizon + EPS) {
                    break;
                }
                let position = model.locator_index(&e.locator).map(|li| {
                    f3(model
                        .sample(&pb, tick, studio_model::Mat4::IDENTITY)
                        .locator(&model, li)
                        .position)
                });
                out.push(ModelCue {
                    tick,
                    channel: e.channel.clone(),
                    effect: e.effect.clone(),
                    locator: e.locator.clone(),
                    position,
                });
                if !looping {
                    break;
                }
            }
        }
    }
    out.sort_by(|a, b| a.tick.total_cmp(&b.tick));
    Ok((out, "play"))
}

fn model(
    ctx: &mut Ctx,
    item: &LayerItem,
    base: &Path,
    scene_opt: &LayerOpt,
) -> Result<Value, String> {
    let c = &item.common;
    let (cues, driver) = model_cues(item, base, ctx.scene_end)?;
    let cfg_cat = scene_opt
        .category
        .clone()
        .unwrap_or_else(|| ctx.cfg.category.clone());
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for (i, cue) in cues.iter().enumerate() {
        *counts.entry(cue.channel.clone()).or_default() += 1;
        let key = format!("model:{}", cue.effect);
        let mut en = Entry::new(
            format!("{}/model#{i}", c.id),
            "model.effect",
            Some(&c.id),
            &cfg_cat,
        );
        en.key = Some(key.clone());
        en.local_tick = Some(cue.tick);
        en.tick = first_tick(c, cue.tick, ctx.scene_end);
        en.detail = json!({ "channel": cue.channel, "effect": cue.effect, "locator": cue.locator });
        if item.disabled {
            ctx.entries
                .push(en.with_status("disabled", "该层在场景中 enabled:false，未渲染"));
            continue;
        }
        if !scene_opt.enabled {
            ctx.entries
                .push(en.with_status("disabled", "音效配置 layers 关闭了该层"));
            continue;
        }
        let mapped = match ctx.lookup(&c.id, &key) {
            Err(why) => {
                ctx.entries.push(en.with_status("ignored", why));
                continue;
            }
            Ok(Some(mp)) => Some((mp.sound, mp.volume, mp.pitch, mp.category)),
            // sound 通道的效果名本身就是带命名空间的声音 id 时直接用（复用真实声音事件）。
            Ok(None) if cue.channel == "sound" && cue.effect.contains(':') => {
                qualify(&cue.effect, &ctx.cfg.default_ns).map(|q| (q, 1.0, 1.0, None))
            }
            Ok(None) => None,
        };
        let Some((sound, volume, pitch, cat)) = mapped else {
            ctx.unmapped(en, &c.id, &key, cue.channel == "sound");
            continue;
        };
        en.sound = Some(sound);
        en.volume = volume * scene_opt.volume;
        en.pitch = pitch;
        if let Some(cat) = cat {
            en.category = cat;
        }
        ctx.place(en, Some(c), cue.tick, cue.position, None);
    }
    Ok(json!({ "driver": driver, "sources": counts }))
}

/// 从场景与配置提取全部声音来源，生成台账（尚未混音）。
pub fn extract(p: &Prepared, spec: &AudioSpec) -> Result<Extracted, Failure> {
    let cfg = &spec.config;
    if let Some(id) = &cfg.scene_id {
        if id != &p.scene.id {
            return Err(audio_fail(
                "audio_scene_mismatch",
                format!("音效配置绑定 sceneId {id:?}，本次场景是 {:?}", p.scene.id),
            )
            .hint("换用为该场景编写的配置，或修改配置的 sceneId"));
        }
    }
    let items = layer_items(&p.raw);
    let mut errs = Errs(Vec::new());
    for id in cfg.layers.keys() {
        if !items.iter().any(|i| &i.common.id == id) {
            errs.push(
                "audio_unknown_layer",
                &format!("/layers/{id}"),
                format!("场景 x-layers 里没有 id {id:?}"),
            );
        }
    }
    for e in &cfg.events {
        if let Some(l) = &e.layer {
            if !items.iter().any(|i| &i.common.id == l) {
                errs.push(
                    "audio_unknown_layer",
                    &format!("{}/layer", e.pointer),
                    format!("场景 x-layers 里没有 id {l:?}"),
                );
            }
        }
    }
    for k in cfg.map.keys().chain(cfg.ignore.iter()) {
        if let Some((layer, _)) = k.split_once('/').filter(|(_, r)| r.contains(':')) {
            if !items.iter().any(|i| i.common.id == layer) {
                errs.push(
                    "audio_unknown_layer",
                    &format!("/map/{k}"),
                    format!("场景 x-layers 里没有 id {layer:?}"),
                );
            }
        }
    }
    if !errs.0.is_empty() {
        return Err(Failure::with_errors("audio", exit::INVALID, errs.0));
    }
    let mut ctx = Ctx {
        cfg,
        scene_end: f64::from(p.scene.duration_ticks),
        entries: Vec::new(),
        unmapped: BTreeMap::new(),
    };
    let mut layer_reports = Vec::new();
    for item in &items {
        let c = &item.common;
        let opt = ctx.opt(&c.id);
        if item.disabled {
            layer_reports.push(json!({ "id": c.id, "kind": c.kind, "enabled": false, "skipped": "场景中 enabled:false，未渲染，不取声音" }));
            continue;
        }
        let res = match c.kind.as_str() {
            "choreography" => choreo(&mut ctx, item, &p.base_dir, &opt),
            "model" => model(&mut ctx, item, &p.base_dir, &opt),
            _ => Ok(json!({ "sources": {} })),
        };
        let stats = res.map_err(|e| {
            Failure::new(
                "audio",
                exit::INVALID,
                "audio_layer_unreadable",
                format!("{}: {e}", c.path),
            )
        })?;
        let mut v = json!({
            "id": c.id, "kind": c.kind, "startTick": c.start_tick, "timeScale": c.time_scale,
            "offset": c.offset, "yawDeg": c.yaw_deg, "scale": c.scale,
            "enabled": opt.enabled, "volume": opt.volume,
            "cut": opt.cut.iter().map(|x| x.name()).collect::<Vec<_>>(), "stats": stats,
        });
        if let Some(e) = c.end_tick {
            v["endTick"] = json!(e);
        }
        if let Some(l) = c.loop_ticks {
            v["loopTicks"] = json!(l);
        }
        layer_reports.push(v);
    }
    for ev in &cfg.events {
        let item = ev
            .layer
            .as_ref()
            .and_then(|l| items.iter().find(|i| &i.common.id == l));
        let opt = item.map(|i| ctx.opt(&i.common.id)).unwrap_or_default();
        let cat = ev
            .category
            .clone()
            .or_else(|| opt.category.clone())
            .unwrap_or_else(|| cfg.category.clone());
        let mut en = Entry::new(
            format!("config/{}", ev.id),
            "config.event",
            ev.layer.as_deref(),
            &cat,
        );
        en.sound = Some(ev.sound.clone());
        en.volume = ev.volume * opt.volume;
        en.pitch = ev.pitch;
        en.seed = ev.seed;
        en.detail = json!({ "pointer": ev.pointer });
        if item.is_some_and(|i| i.disabled) || !opt.enabled {
            ctx.entries
                .push(en.with_status("disabled", "所属层未渲染或在配置中关闭"));
            continue;
        }
        ctx.place(en, item.map(|i| &i.common), ev.tick, ev.position, None);
    }
    let mut notices = Vec::new();
    for (key, (layer, n)) in &ctx.unmapped {
        notices.push(Notice::new(
            "audio_cue_unmapped",
            &format!("audio.map.{key}"),
            format!("{n} 个 {key}（层 {layer} 等）没有映射到声音，未混音；在音效配置 map 里映射，或加入 ignore 明确不要声音"),
        ));
    }
    let dropped: Vec<&Entry> = ctx
        .entries
        .iter()
        .filter(|e| e.status == "omitted" && e.sound.is_some())
        .collect();
    if !dropped.is_empty() {
        notices.push(Notice::new(
            "audio_events_outside",
            "audio",
            format!(
                "{} 个声音事件落在层窗口或场景时长之外，未混音：{}",
                dropped.len(),
                dropped
                    .iter()
                    .map(|e| e.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
    Ok(Extracted {
        entries: ctx.entries,
        layers: layer_reports,
        notices,
        scene_end: f64::from(p.scene.duration_ticks),
    })
}

impl Extracted {
    pub fn queued(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.status == "queued")
    }

    pub fn cues_json(&self, scene_id: &str) -> Value {
        json!({
            "format": "studio-audio-cues", "formatVersion": 1, "tickRate": 20,
            "durationTicks": tick_json(self.scene_end),
            "generator": format!("studio-cli {} --audio（场景 {scene_id}）", env!("CARGO_PKG_VERSION")),
            "events": self.queued().map(Entry::cue).collect::<Vec<_>>(),
        })
    }

    /// 各结论计数。`final_` 为混音之后：此时不允许还有 `queued`；混音前（validate）`queued` 表示待混音。
    pub fn summary(&self, final_: bool) -> Value {
        let mut s = BTreeMap::new();
        for k in [
            "mixed",
            "truncated",
            "inaudible",
            "omitted",
            "filtered",
            "unmapped",
            "ignored",
            "disabled",
            "error",
            "queued",
        ] {
            s.insert(k, self.entries.iter().filter(|e| e.status == k).count());
        }
        let mut v = json!(s);
        v["sources"] = json!(self.entries.len());
        v["accounted"] = json!(self
            .entries
            .iter()
            .all(|e| !e.status.is_empty() && (!final_ || e.status != "queued")));
        v
    }
}

// ---------------------------------------------------------------- 混音

fn tool_path(env: &Env) -> PathBuf {
    std::env::var_os("STUDIO_AUDIO")
        .map(PathBuf::from)
        .unwrap_or_else(|| env.root.join("audio/bin/studio-audio"))
}

fn tool_command(env: &Env, spec: &AudioSpec) -> Result<Command, Failure> {
    let mut cmd = Command::new(tool_path(env));
    if spec.vanilla {
        if VANILLA_ENV.iter().any(|k| std::env::var_os(k).is_none()) {
            return Err(Failure::new(
                "audio",
                exit::USAGE,
                "audio_vanilla_unavailable",
                "--audio-vanilla 需要设置 STUDIO_AUDIO_ASSETS_ROOT 与 STUDIO_AUDIO_ASSET_INDEX（本机原版 assets，只读）",
            ));
        }
    } else {
        for k in VANILLA_ENV {
            cmd.env_remove(k);
        }
    }
    Ok(cmd)
}

/// 出片前的依赖检查（不碰 GPU）：`--audio-vanilla` 的环境变量、studio-audio 能否运行及其版本。
/// 这样缺工具 / 缺原版资源在渲染之前就失败，而不是白渲染一遍。返回工具版本行。
pub fn probe(env: &Env, spec: &AudioSpec) -> Result<String, Failure> {
    let out = tool_command(env, spec)?.arg("--version").output().map_err(|e| {
        Failure::new("audio", exit::RUNTIME, "audio_tool_missing", format!("无法运行 studio-audio: {e}"))
            .hint("需要 python3 与 audio/bin/studio-audio（可用 STUDIO_AUDIO 指定），以及 ffmpeg/ffprobe")
    })?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match text.strip_prefix("studio-audio ") {
        Some(v) if out.status.success() && v.starts_with("0.") => Ok(text),
        _ => Err(Failure::new(
            "audio",
            exit::RUNTIME,
            "audio_tool_version",
            format!("studio-audio --version 输出 {text:?}，需要 studio-audio 0.x（报告格式 studio-audio-report v1）"),
        )),
    }
}

fn common_args(spec: &AudioSpec) -> Vec<String> {
    let c = &spec.config;
    let mut a = vec![
        "--format".into(),
        "cues".into(),
        "--camera-from".into(),
        crate::work::SCENE.into(),
        "--start-tick".into(),
        "0".into(),
        "--seed".into(),
        c.seed.to_string(),
        "--default-namespace".into(),
        c.default_ns.clone(),
        "--allow-outside".into(),
    ];
    if spec.requires_vanilla {
        a.push("--no-builtin-synth".into());
    }
    if !c.volumes.is_empty() {
        a.push("--volume".into());
        a.push(
            c.volumes
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    for p in &spec.packs {
        a.push("--pack".into());
        a.push(p.abs.to_string_lossy().into_owned());
    }
    a
}

/// 运行 studio-audio，返回 (stdout JSON, 退出码)。
fn run_tool(mut cmd: Command, dir: &Path, args: &[String]) -> Result<(Value, i32), Failure> {
    let out = cmd.current_dir(dir).args(args).output().map_err(|e| {
        Failure::new(
            "audio",
            exit::RUNTIME,
            "audio_tool_missing",
            format!("无法运行 studio-audio: {e}"),
        )
        .hint(
            "需要 python3 与 audio/bin/studio-audio（可用 STUDIO_AUDIO 指定），以及 ffmpeg/ffprobe",
        )
    })?;
    let code = out.status.code().unwrap_or(-1);
    match serde_json::from_slice::<Value>(&out.stdout) {
        Ok(v) => Ok((v, code)),
        Err(_) => {
            let mut f = Failure::new(
                "audio",
                exit::RUNTIME,
                "audio_tool_failed",
                format!("studio-audio 退出码 {code}，没有输出 JSON"),
            );
            if let Some(Value::Object(m)) = f.errors.first_mut() {
                m.insert("stderr".into(), json!(String::from_utf8_lossy(&out.stderr)));
            }
            Err(f)
        }
    }
}

const RUNTIME_CODES: &[&str] = &[
    "tool_missing",
    "ffmpeg_failed",
    "video_unreadable",
    "internal_error",
    "verify_wav",
    "verify_tracks",
    "verify_video_reencoded",
    "verify_duration",
    "verify_alignment",
    "verify_decode",
    "internal_unaccounted",
];

fn tool_failure(rep: &Value, what: &str) -> Failure {
    let errors: Vec<Value> = rep["errors"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|mut e| {
            e["tool"] = json!("studio-audio");
            e
        })
        .collect();
    let runtime = errors.iter().any(|e| {
        e["code"]
            .as_str()
            .is_some_and(|c| RUNTIME_CODES.contains(&c))
    });
    let mut all = vec![json!({
        "code": "audio_mix_failed",
        "message": format!("{what}：studio-audio 报告 {} 个错误，作品未写入（已有的成功版本保持不变）", errors.len()),
    })];
    all.extend(errors);
    let mut f = Failure::with_errors(
        "audio",
        if runtime {
            exit::RUNTIME
        } else {
            exit::INVALID
        },
        all,
    );
    f.warnings = rep["warnings"].as_array().cloned().unwrap_or_default();
    f
}

fn vanilla_hint(f: Failure, spec: &AudioSpec) -> Failure {
    if spec.requires_vanilla && !spec.vanilla {
        f.hint("便携包登记了重放需要本机原版声音：加 --audio-vanilla 并设置 STUDIO_AUDIO_ASSETS_ROOT/INDEX，或用 --no-audio 只重放画面（此类包不用内置合成音代替）")
    } else {
        f
    }
}

/// 只做解析、选音、解码与时长核对，不写文件（`validate --audio`）。
pub fn check(p: &Prepared, spec: &AudioSpec, ex: &Extracted, env: &Env) -> Result<Value, Failure> {
    let dir = std::env::temp_dir().join(format!(
        "studio-audio-check-{}-{}",
        std::process::id(),
        p.scene.id
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| Failure::io("audio", "创建临时目录", e))?;
    let run = (|| {
        crate::work::write_json(&dir.join(CUES), &ex.cues_json(&p.scene.id))?;
        std::fs::write(dir.join(crate::work::SCENE), &p.bytes)
            .map_err(|e| Failure::io("audio", "写临时 scene.json", e))?;
        let mut args = vec!["check".to_string(), CUES.to_string()];
        args.extend(common_args(spec));
        args.extend([
            "--duration-seconds".into(),
            format!("{}", ex.scene_end / 20.0),
        ]);
        if ex.queued().next().is_none() {
            args.push("--allow-silent".into());
        }
        run_tool(tool_command(env, spec)?, &dir, &args)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    let (rep, code) = run?;
    if code != 0 {
        return Err(vanilla_hint(tool_failure(&rep, "音效检查失败"), spec));
    }
    Ok(rep)
}

/// 在（尚未换入的）作品临时目录 `dir` 里混音：`preview.mp4` 换成有声版本，写入配置副本、事件清单、母带与混音报告。
/// 返回写进 report.json 的 `audio` 段。任何失败都返回 `Failure`，由调用方丢弃整个临时目录。
pub fn mix(
    dir: &Path,
    p: &Prepared,
    spec: &AudioSpec,
    mut ex: Extracted,
    env: &Env,
) -> Result<Value, Failure> {
    let io = |what: &str, e: std::io::Error| Failure::io("audio", what, e);
    std::fs::write(dir.join(CONFIG), &spec.bytes).map_err(|e| io("写 audio.json", e))?;
    let cues = ex.cues_json(&p.scene.id);
    crate::work::write_json(&dir.join(CUES), &cues)?;
    let cues_sha = std::fs::read(dir.join(CUES))
        .map(|b| sha256_hex(&b))
        .unwrap_or_default();
    std::fs::rename(dir.join(crate::work::PREVIEW), dir.join(SILENT))
        .map_err(|e| io("移开静音 preview.mp4", e))?;
    let silent_sha = std::fs::read(dir.join(SILENT))
        .map(|b| sha256_hex(&b))
        .unwrap_or_default();
    let mut args = vec!["mix".to_string(), CUES.to_string()];
    args.extend(common_args(spec));
    args.extend([
        "--video".into(),
        SILENT.into(),
        "--out".into(),
        ".".into(),
        "--name".into(),
        "preview".into(),
    ]);
    let (rep, code) = run_tool(tool_command(env, spec)?, dir, &args)?;
    if code != 0 || rep["ok"] != json!(true) {
        return Err(vanilla_hint(tool_failure(&rep, "混音失败"), spec));
    }
    if rep["verify"]["videoCopy"]["ok"] != json!(true) {
        return Err(Failure::new(
            "audio",
            exit::RUNTIME,
            "audio_video_reencoded",
            "有声 MP4 的视频流与渲染出的视频流不一致（不允许重编码）",
        ));
    }
    if !dir.join(crate::work::PREVIEW).is_file() || !dir.join(WAV).is_file() {
        return Err(Failure::new(
            "audio",
            exit::RUNTIME,
            "audio_output_missing",
            "studio-audio 没有写出 preview.mp4 / preview.wav",
        ));
    }
    std::fs::remove_file(dir.join(SILENT)).map_err(|e| io("删除静音视频", e))?;

    let mut by_id: BTreeMap<String, Value> = BTreeMap::new();
    for e in rep["events"].as_array().into_iter().flatten() {
        if let Some(id) = e["id"].as_str() {
            by_id.insert(id.to_string(), e.clone());
        }
    }
    let mut lost = Vec::new();
    for en in ex.entries.iter_mut().filter(|e| e.status == "queued") {
        match by_id.remove(&en.id) {
            Some(r) => {
                en.status = r["status"].as_str().unwrap_or("error").to_string();
                if let Some(why) = r["inaudibleReason"].as_str().or(r["reason"].as_str()) {
                    en.reason = Some(why.to_string());
                }
                let mut m = json!({});
                for k in [
                    "seed",
                    "selected",
                    "applied",
                    "spatial",
                    "timing",
                    "truncated",
                ] {
                    if !r[k].is_null() {
                        m[k] = r[k].clone();
                    }
                }
                en.mix = Some(m);
            }
            None => lost.push(en.id.clone()),
        }
    }
    if !lost.is_empty() || !by_id.is_empty() {
        return Err(Failure::new(
            "audio",
            exit::RUNTIME,
            "audio_unaccounted",
            format!(
                "台账与混音报告对不上：缺 {lost:?}，多 {:?}",
                by_id.keys().collect::<Vec<_>>()
            ),
        ));
    }
    let wav_sha = std::fs::read(dir.join(WAV))
        .map(|b| sha256_hex(&b))
        .unwrap_or_default();
    let mp4_sha = std::fs::read(dir.join(crate::work::PREVIEW))
        .map(|b| sha256_hex(&b))
        .unwrap_or_default();
    Ok(json!({
        "format": format!("{FORMAT}/{FORMAT_VERSION}"),
        "status": "mixed",
        "inputsSha256": spec.inputs_sha256,
        "config": { "file": CONFIG, "path": env.display_path(&spec.path), "sha256": spec.sha256, "sceneId": spec.config.scene_id },
        "packs": spec.packs.iter().map(|x| x.to_value(env)).collect::<Vec<_>>(),
        "distribution": if spec.vanilla { "local-only" } else { "original" },
        "vanilla": spec.vanilla,
        "policy": {
            "listener": "scene-camera",
            "tail": "默认已发出的声音放完；层配置 cut 可在 cancel / end / loop 时刻提前停止（5 ms 淡出）",
            "time": "scene = startTick + (local + n·loopTicks) / timeScale，须早于 endTick 且不晚于场景末",
            "space": "world = offset + Ry(yawDeg)·(scale·p)",
            "viewer": "按各编舞层 viewer 过滤（filtered 有记录）",
        },
        "seed": spec.config.seed,
        "defaultNamespace": spec.config.default_ns,
        "volumes": spec.config.volumes,
        "tool": rep["tool"],
        "cues": { "file": CUES, "sha256": cues_sha, "events": cues["events"].as_array().map_or(0, Vec::len) },
        "video": { "silentSha256": silent_sha, "input": rep["video"], "streamSha256": rep["verify"]["videoCopy"]["outputSha256"] },
        "summary": ex.summary(true),
        "mix": { "summary": rep["summary"], "mix": rep["mix"], "verify": rep["verify"] },
        "layers": ex.layers,
        "events": ex.entries.iter().map(Entry::to_value).collect::<Vec<_>>(),
        "outputs": {
            "preview": { "file": crate::work::PREVIEW, "sha256": mp4_sha },
            "wav": { "file": WAV, "sha256": wav_sha },
            "report": { "file": MIX_REPORT },
        },
        "warnings": rep["warnings"],
    }))
}

/// 不混音时的台账预览（`validate --audio`）。
pub fn preview(spec: &AudioSpec, ex: &Extracted, env: &Env, check: Option<Value>) -> Value {
    let mut v = json!({
        "format": format!("{FORMAT}/{FORMAT_VERSION}"),
        "inputsSha256": spec.inputs_sha256,
        "config": { "path": env.display_path(&spec.path), "sha256": spec.sha256, "sceneId": spec.config.scene_id },
        "packs": spec.packs.iter().map(|x| x.to_value(env)).collect::<Vec<_>>(),
        "distribution": if spec.vanilla { "local-only" } else { "original" },
        "summary": ex.summary(false),
        "layers": ex.layers,
        "events": ex.entries.iter().map(Entry::to_value).collect::<Vec<_>>(),
    });
    if let Some(c) = check {
        v["check"] = json!({ "ok": c["ok"], "summary": c["summary"], "warnings": c["warnings"], "tool": c["tool"] });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn common(start: f64, scale: f64, lp: Option<f64>, end: Option<f64>) -> Common {
        Common {
            index: 0,
            id: "l".into(),
            kind: "choreography".into(),
            path: "x-layers[0]".into(),
            start_tick: start,
            end_tick: end,
            time_scale: scale,
            loop_ticks: lp,
            offset: [1.5, -2.0, 3.25],
            yaw_deg: 37.0,
            scale: 0.75,
            acknowledge: Vec::new(),
        }
    }

    #[test]
    fn world_roundtrips_with_layer_inverse() {
        let c = common(0.0, 1.0, None, None);
        for p in [[0.0, 0.0, 0.0], [1.0, 2.0, 3.0], [-4.5, 0.25, 9.0]] {
            let back = c.to_layer(to_world(&c, p));
            for i in 0..3 {
                assert!((back[i] - p[i]).abs() < 1e-12, "{p:?} → {back:?}");
            }
        }
    }

    #[test]
    fn occurrences_follow_scale_loop_and_end() {
        let c = common(10.0, 2.0, None, None);
        assert_eq!(occurrences(&c, 20.0, 140.0).unwrap(), vec![(0, 20.0)]);
        assert!(occurrences(&c, 300.0, 140.0).is_err());
        let c = common(5.0, 1.0, Some(40.0), Some(130.0));
        let ticks: Vec<f64> = occurrences(&c, 12.0, 140.0)
            .unwrap()
            .into_iter()
            .map(|x| x.1)
            .collect();
        assert_eq!(ticks, vec![17.0, 57.0, 97.0]);
        assert!(occurrences(&c, 45.0, 140.0)
            .unwrap_err()
            .contains("loopTicks"));
        let c = common(0.0, 1.0, None, Some(30.0));
        assert!(occurrences(&c, 30.0, 140.0)
            .unwrap_err()
            .contains("endTick"));
    }

    #[test]
    fn stops_pick_earliest_after_start() {
        let c = common(5.0, 1.0, Some(40.0), Some(130.0));
        let opt = LayerOpt {
            cut: vec![Cut::Cancel, Cut::End, Cut::Loop],
            ..Default::default()
        };
        assert_eq!(stop_for(&c, &opt, 2, 97.0, None), Some((125.0, "loop")));
        assert_eq!(
            stop_for(&c, &opt, 2, 97.0, Some(30.0)),
            Some((115.0, "cancel"))
        );
        let c = common(5.0, 1.0, None, Some(100.0));
        assert_eq!(stop_for(&c, &opt, 0, 97.0, None), Some((100.0, "end")));
        assert_eq!(stop_for(&c, &LayerOpt::default(), 0, 97.0, Some(1.0)), None);
    }

    #[test]
    fn integral_ticks_serialize_as_integers() {
        assert_eq!(tick_json(20.0).to_string(), "20");
        assert_eq!(tick_json(12.5).to_string(), "12.5");
    }

    #[test]
    fn vanilla_marked_packages_are_detected_fail_closed() {
        let root =
            std::env::temp_dir().join(format!("studio-audio-pkgmark-{}", std::process::id()));
        let case = |name: &str, manifest: Option<Value>| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            if let Some(m) = manifest {
                std::fs::write(d.join(crate::portable::MANIFEST), m.to_string()).unwrap();
            }
            package_requires_vanilla(&d)
        };
        let plain = json!(["render", "scene.json", "--audio", "audio.json"]);
        assert!(!case("none", None));
        assert!(!case(
            "unused",
            Some(json!({"audio": {"vanilla": "未使用"}, "replay": {"render": plain}}))
        ));
        assert!(!case(
            "no-audio",
            Some(json!({"replay": {"render": plain}}))
        ));
        assert!(case(
            "note",
            Some(
                json!({"audio": {"vanilla": "本机原版仅用于渲染时试听，不在包内；重放需 --audio-vanilla 与本机 assets"}})
            )
        ));
        assert!(case(
            "missing-note",
            Some(json!({"audio": {}, "replay": {"render": plain}}))
        ));
        assert!(case(
            "flag-only",
            Some(json!({"replay": {"render": ["render", "scene.json", "--audio-vanilla"]}}))
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keys_and_ids() {
        assert!(valid_key("cue:astro.sparkle"));
        assert!(valid_key("rite/cue:astro.sparkle"));
        assert!(valid_key("model:prism_chime"));
        assert!(!valid_key("sound:x"));
        assert!(!valid_key("cue:"));
        assert_eq!(
            qualify("rite.charge", "studiodemo").as_deref(),
            Some("studiodemo:rite.charge")
        );
        assert_eq!(
            qualify("minecraft:block.bell.use", "x").as_deref(),
            Some("minecraft:block.bell.use")
        );
        assert!(qualify("Bad", "x").is_none());
    }
}
