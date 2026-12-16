//! `from-scene`：把 studio-core 场景 v1 转成交付源草稿（fx.json + 生成的模型/贴图 + 分层资源副本）。
//! 场景里原版无法精确表达的内容不会被丢掉，而是以可识别字段保留在草稿中，
//! 由 `check`/`build` 统一给出能力等级；只有通过 `--accept` 显式确认的项才写入 degrade。
//!
//! 入口：[`import_scene_file`] / [`import_scene_json`] 读取**原始 JSON**，逐条认领 `x-layers`
//! 与其他 `x-` 扩展（core 会忽略它们）。[`import_scene`] 只拿到解析后的 core 场景，看不到扩展，
//! 它写出的草稿带 `sceneExtensions.checked = false`，在 check/build 时阻断，不对扩展作任何保证。

use crate::capability::{canonical, layer_kind_key};
use crate::hash::{hex, sha256};
use crate::jsonv::{num, vec_json, Issues};
use crate::pack::pretty;
use crate::png;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use studio_core::scene::{Ease, EmitterKind, Scene};
use studio_item_fx as fx;

fn sanitize(id: &str, used: &mut BTreeSet<String>) -> String {
    let mut s: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    if !s.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
        s = format!("e_{s}");
    }
    s.truncate(56);
    let mut out = s.clone();
    let mut n = 2;
    while !used.insert(out.clone()) {
        out = format!("{s}_{n}");
        n += 1;
    }
    out
}

fn ease_name(e: Ease) -> &'static str {
    match e {
        Ease::Linear => "linear",
        Ease::Smooth => "smooth",
        Ease::Step => "step",
    }
}

fn tick_of(t: f64, obj: &mut Map<String, Value>) -> u32 {
    let r = t.round();
    if (r - t).abs() > 1e-9 {
        obj.insert("sourceTick".into(), num(t));
    }
    r.max(0.0) as u32
}

/// 16×16 纯色贴图，边缘略暗以便看清轮廓。
fn box_texture(color: [f64; 3]) -> Vec<u8> {
    let mut px = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            let edge = x == 0 || y == 0 || x == 15 || y == 15;
            let k = if edge { 0.75 } else { 1.0 };
            for c in color {
                px.push(((c * k).clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            px.push(255);
        }
    }
    png::encode_rgba(16, 16, &px)
}

pub(crate) fn box_model() -> Value {
    let face = json!({ "uv": [0, 0, 16, 16], "texture": "#all" });
    json!({
        "elements": [{
            "from": [0, 0, 0], "to": [16, 16, 16],
            "faces": { "north": face, "south": face, "east": face, "west": face, "up": face, "down": face }
        }]
    })
}

pub struct ImportResult {
    pub fx_path: std::path::PathBuf,
    pub written: Vec<String>,
    /// 逐层导入记录（id、kind、场景指针、输入哈希、status、复制的资源）。旧接口为空。
    pub layers: Vec<Value>,
    /// 原始 JSON 的扩展检查结果（写进草稿的 `sceneExtensions`）。
    pub extensions: Value,
    /// core 解析警告、空层等非阻断提示。
    pub warnings: Issues,
}

/// 一项显式确认：`feature:action:reason`。
#[derive(Debug, Clone)]
pub struct Accept {
    pub feature: String,
    pub action: String,
    pub reason: Option<String>,
}

impl Accept {
    pub fn parse(item: &str) -> Result<Accept, String> {
        let mut parts = item.splitn(3, ':');
        let (Some(f), Some(a)) = (parts.next(), parts.next()) else {
            return Err(format!("--accept 项须为 feature:action:reason，实际 `{item}`"));
        };
        let reason = parts.next().map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
        if !reason.as_deref().is_some_and(crate::capability::valid_reason) {
            return Err("--accept 需填写实质性的降级原因".into());
        }
        Ok(Accept { feature: canonical(f), action: a.to_string(), reason })
    }

    /// 逗号分隔的多项。逗号后不是 `feature:action` 形式时视为上一项原因的一部分，所以原因里可以写逗号。
    pub fn parse_list(list: &str) -> Result<Vec<Accept>, String> {
        let starts_item = |seg: &str| {
            let mut it = seg.splitn(3, ':');
            let ok = |s: Option<&str>, extra: &str| s.is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extra.contains(c)));
            ok(it.next(), "_.-") && ok(it.next(), "_")
        };
        let mut items: Vec<String> = Vec::new();
        for seg in list.split(',') {
            match items.last_mut() {
                _ if seg.trim().is_empty() => {}
                Some(last) if !starts_item(seg) => {
                    last.push(',');
                    last.push_str(seg);
                }
                _ => items.push(seg.to_string()),
            }
        }
        items.iter().map(|i| Accept::parse(i)).collect()
    }
}

pub struct ImportOptions<'a> {
    pub namespace: &'a str,
    pub accept: &'a [Accept],
    /// 分层资源路径的基准目录；缺省为场景文件所在目录。
    pub layer_base: Option<&'a Path>,
}

#[derive(Debug)]
pub enum ImportError {
    /// core 场景解析失败。
    Scene(studio_core::SceneError),
    /// 分层配置 / 资源 / 空场景等内容错误（机器可读，指针为场景 JSON Pointer）。
    Invalid(Issues),
    Io(String),
}

/// 只看解析后的 core 场景。**看不到 `x-layers` 等扩展**：草稿带 `sceneExtensions.checked = false`，
/// check/build 会以 `scene.extensions_unchecked` 阻断，除非显式 omit。新代码请用 [`import_scene_file`]。
pub fn import_scene(scene: &Scene, out: &Path, namespace: &str, accept: &[(String, String)]) -> Result<ImportResult, String> {
    let accept: Vec<Accept> = accept.iter().map(|(f, a)| Accept { feature: canonical(f), action: a.clone(), reason: None }).collect();
    write_draft(scene, out, namespace, &accept, Draft { layers: None, extensions: json!({ "checked": false }) })
}

/// 读取场景文件原始字节并导入（资源路径默认相对场景文件目录）。
pub fn import_scene_file(path: &Path, out: &Path, opts: &ImportOptions) -> Result<ImportResult, ImportError> {
    let bytes = std::fs::read(path).map_err(|e| ImportError::Io(format!("{}: {e}", path.display())))?;
    let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
    import_scene_json(&bytes, &base, out, opts)
}

/// 从原始 JSON 字节导入。`scene_dir` 是场景文件所在目录（`opts.layer_base` 可覆盖）。
pub fn import_scene_json(bytes: &[u8], scene_dir: &Path, out: &Path, opts: &ImportOptions) -> Result<ImportResult, ImportError> {
    let text = std::str::from_utf8(bytes).map_err(|e| ImportError::Io(format!("场景不是 UTF-8: {e}")))?;
    let parsed = studio_core::parse_scene(text).map_err(ImportError::Scene)?;
    let raw: Value = serde_json::from_str(text).map_err(|e| ImportError::Io(e.to_string()))?;
    let base = opts.layer_base.unwrap_or(scene_dir);
    let mut iss = Issues::default();
    for w in &parsed.warnings {
        let code = serde_json::to_value(w.code).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        iss.warn(&format!("scene.{code}"), json_pointer_of(&w.path), w.message.clone());
    }
    let layers = analyze_layers(&raw, &parsed.scene, base, opts.accept, &mut iss);
    let ignored = ignored_extensions(&raw);
    let scene = &parsed.scene;
    if iss.ok() && scene.displays.is_empty() && scene.emitters.is_empty() && layers.as_ref().is_none_or(|l| l.is_empty()) {
        iss.err(
            "scene_empty",
            "",
            "场景没有展示体、粒子发射器或分层轨道，没有可导出的内容（与“内容全部被省略”的 nothing_to_export 不同）",
        );
    }
    if !iss.ok() {
        return Err(ImportError::Invalid(iss));
    }
    let extensions = json!({ "checked": true, "ignored": ignored });
    let mut r = write_draft(scene, out, opts.namespace, opts.accept, Draft { layers, extensions }).map_err(ImportError::Io)?;
    r.warnings.extend(iss);
    Ok(r)
}

/// core 的问题路径（`displays[0].keyframes`）→ JSON Pointer（`/displays/0/keyframes`）。
fn json_pointer_of(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for seg in path.split('.') {
        let (name, rest) = seg.split_once('[').map(|(a, b)| (a, Some(b))).unwrap_or((seg, None));
        if !name.is_empty() {
            out.push('/');
            out.push_str(&name.replace('~', "~0").replace('/', "~1"));
        }
        if let Some(rest) = rest {
            for idx in rest.split('[') {
                out.push('/');
                out.push_str(idx.trim_end_matches(']'));
            }
        }
    }
    out
}

/// `x-layers` 以外的 `x-` 扩展（任意深度）：语义未知，逐条记录，check/build 时以 `scene.extension` 阻断。
pub fn ignored_extensions(raw: &Value) -> Vec<Value> {
    let mut ignored = Vec::new();
    collect_extensions(raw, "", &mut ignored);
    ignored
}

fn collect_extensions(v: &Value, at: &str, out: &mut Vec<Value>) {
    match v {
        Value::Object(o) => {
            for (k, child) in o {
                let p = format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
                if k.starts_with("x-") {
                    if !(at.is_empty() && k == LAYERS_KEY) {
                        out.push(json!({ "pointer": p, "sha256": hex(&sha256(&serde_json::to_vec(child).unwrap_or_default())) }));
                    }
                } else {
                    collect_extensions(child, &p, out);
                }
            }
        }
        Value::Array(a) => {
            for (i, child) in a.iter().enumerate() {
                collect_extensions(child, &format!("{at}/{i}"), out);
            }
        }
        _ => {}
    }
}

pub const LAYERS_KEY: &str = "x-layers";
/// 与 `./studio` 的 x-layers 公共字段一致。
const COMMON_FIELDS: &[&str] = &["kind", "id", "enabled", "startTick", "endTick", "timeScale", "loopTicks", "offset", "yawDeg", "scale", "acknowledge", "note"];
const ITEM_FX_FIELDS: &[&str] = &["pack", "timeline", "daylight", "cull"];
const MODEL_FIELDS: &[&str] = &["model", "play", "director"];
const PLAY_FIELDS: &[&str] = &["animation", "startTick", "mode", "speed", "weight", "stopTick"];
/// 不导出的轨道里会被哈希进 `inputSha256` 的资源字段（存在且可读时）。
const RESOURCE_FIELDS: &[(&str, &str)] = &[("model", "model"), ("choreography", "timeline"), ("choreography", "inputs"), ("spatial-fx", "scene")];

struct LayerPlan {
    record: Value,
    /// 写进草稿 `layers[i]` 的对象（资源路径在复制后改写）。
    entry: Map<String, Value>,
    /// (角色, 源路径, 是否目录)
    copies: Vec<(&'static str, PathBuf, bool)>,
}

fn walk_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let ft = e.file_type()?;
        if ft.is_dir() {
            walk_files(root, &e.path(), out)?;
        } else if ft.is_file() {
            let rel = e.path().strip_prefix(root).unwrap_or(&e.path()).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
            // 旧预览可能只写出一部分 overlay，甚至没有 report 或 marker。先审核完整的复制清单，
            // 不能等到导出闭包发现冲突；未使用的残留文件和独立的 .mcmeta 也不能进入草稿。
            let lower = rel.to_ascii_lowercase();
            if lower.ends_with(".jar") || lower.ends_with(".zip") {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
                    format!("资源包中含有独立归档 {rel}，可能包含本机资源，不能随草稿复制。")));
            }
            let parts: Vec<_> = lower.split('/').collect();
            if parts.windows(3).any(|w| w[0] == "assets" && w[1] == "minecraft"
                && matches!(w[2], "models" | "textures" | "particles" | "items" | "blockstates" | "sounds" | "sounds.json")) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
                    format!("发现原版命名空间资源 {rel}，可能是旧预览的本机副本，无法判定分发权限。请从原创包重新生成预览，或使用自己的命名空间。")));
            }
            out.push(rel);
        }
    }
    Ok(())
}

/// 目录哈希：与 `./studio` 的依赖记录相同（排序后每个非隐藏文件的「相对路径\0sha256\n」再求 sha256）。
fn dir_digest(dir: &Path) -> std::io::Result<(String, Vec<String>)> {
    let mut files = Vec::new();
    walk_files(dir, dir, &mut files)?;
    let mut manifest = String::new();
    for rel in &files {
        manifest.push_str(&format!("{rel}\0{}\n", hex(&sha256(&std::fs::read(dir.join(rel))?))));
    }
    Ok((hex(&sha256(manifest.as_bytes())), files))
}

fn analyze_layers(raw: &Value, scene: &Scene, base: &Path, accept: &[Accept], iss: &mut Issues) -> Option<Vec<LayerPlan>> {
    let entries = raw.get(LAYERS_KEY)?;
    let Some(arr) = entries.as_array() else {
        iss.err("layer_bad_type", format!("/{LAYERS_KEY}"), "x-layers 应为数组");
        return Some(Vec::new());
    };
    let mut plans = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for (i, e) in arr.iter().enumerate() {
        let p = format!("/{LAYERS_KEY}/{i}");
        let Some(map) = e.as_object() else {
            iss.err("layer_bad_type", p, "每一项应为对象");
            continue;
        };
        let at = |k: &str| format!("{p}/{k}");
        let kind = match map.get("kind") {
            Some(Value::String(k)) if !k.is_empty() => k.clone(),
            Some(Value::String(_)) | None | Some(Value::Null) => {
                iss.err("layer_missing_field", at("kind"), "缺少 kind（未知用途的分层不能被静默忽略）");
                continue;
            }
            Some(_) => {
                iss.err("layer_bad_type", at("kind"), "kind 应为字符串");
                continue;
            }
        };
        let num = |k: &str, iss: &mut Issues| -> Option<f64> {
            match map.get(k) {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_f64().filter(|x| x.is_finite()) {
                    Some(x) => Some(x),
                    None => {
                        iss.err("layer_bad_type", at(k), "应为有限数");
                        None
                    }
                },
            }
        };
        let string = |k: &str, iss: &mut Issues| -> Option<String> {
            match map.get(k) {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    iss.err("layer_bad_type", at(k), "应为字符串");
                    None
                }
            }
        };
        let id = string("id", iss).unwrap_or_else(|| format!("{kind}-{i}"));
        if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) {
            iss.err("layer_bad_id", at("id"), format!("id {id:?} 只能含 [A-Za-z0-9._-]，1..=64 字符"));
        }
        if ids.contains(&id) {
            iss.err("layer_duplicate_id", at("id"), format!("id {id:?} 重复"));
        }
        ids.push(id.clone());
        let start = num("startTick", iss).unwrap_or(0.0);
        if start < 0.0 {
            iss.err("layer_bad_value", at("startTick"), "startTick 必须 ≥ 0");
        }
        let time_scale = num("timeScale", iss).unwrap_or(1.0);
        if time_scale <= 0.0 {
            iss.err("layer_bad_value", at("timeScale"), "timeScale 必须 > 0");
        }
        let loop_ticks = num("loopTicks", iss);
        if loop_ticks.is_some_and(|l| l <= 0.0) {
            iss.err("layer_bad_value", at("loopTicks"), "loopTicks 必须 > 0");
        }
        let end = num("endTick", iss);
        if end.is_some_and(|e| e <= start) {
            iss.err("layer_bad_value", at("endTick"), "endTick 必须大于 startTick");
        }
        let scale = num("scale", iss).unwrap_or(1.0);
        if scale <= 0.0 {
            iss.err("layer_bad_value", at("scale"), "scale 必须 > 0");
        }
        let yaw = num("yawDeg", iss).unwrap_or(0.0);
        let offset = match map.get("offset") {
            None | Some(Value::Null) => [0.0; 3],
            Some(v) => match v.as_array().filter(|a| a.len() == 3).map(|a| a.iter().filter_map(Value::as_f64).filter(|x| x.is_finite()).collect::<Vec<_>>()) {
                Some(x) if x.len() == 3 => [x[0], x[1], x[2]],
                _ => {
                    iss.err("layer_bad_type", at("offset"), "应为 [x, y, z]");
                    [0.0; 3]
                }
            },
        };
        let enabled = match map.get("enabled") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                iss.err("layer_bad_type", at("enabled"), "应为 true/false");
                true
            }
        };
        if !matches!(map.get("acknowledge"), None | Some(Value::Null)) && !map["acknowledge"].as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
            iss.err("layer_bad_type", at("acknowledge"), "应为字符串数组");
        }
        let _ = string("note", iss);
        let feature = format!("layer.{}", layer_kind_key(&kind));
        let omit = accept.iter().find(|a| a.feature == feature && a.action == "omit");

        // 输入哈希：层对象原文 + 可读的资源
        let mut digest = format!("layer\0{}\n", serde_json::to_string(e).unwrap_or_default());
        let mut copies = Vec::new();
        let mut entry = Map::new();
        entry.insert("id".into(), json!(id));
        entry.insert("kind".into(), json!(kind));
        entry.insert("scenePointer".into(), json!(p));
        let resolve = |k: &str, iss: &mut Issues| -> Option<PathBuf> {
            let rel = string(k, iss)?;
            if rel.is_empty() || Path::new(&rel).is_absolute() {
                iss.err("layer_path", at(k), format!("资源路径必须是相对场景文件目录（或 --layer-base）的相对路径，得到 {rel:?}"));
                return None;
            }
            match base.join(&rel).canonicalize() {
                Ok(pth) => Some(pth),
                Err(err) => {
                    iss.err("layer_resource_missing", at(k), format!("找不到 {rel}（相对 {}）: {err}", base.display()));
                    None
                }
            }
        };

        let empty_reason = if !enabled {
            Some("enabled = false（作者禁用，预览也不渲染）".to_string())
        } else if start >= scene.duration_ticks as f64 {
            Some(format!("startTick {start} 不早于场景时长 {}，本层不会出现", scene.duration_ticks))
        } else {
            None
        };
        let status;
        if kind == "item-fx" {
            for k in map.keys() {
                if !COMMON_FIELDS.contains(&k.as_str()) && !ITEM_FX_FIELDS.contains(&k.as_str()) {
                    iss.err("layer_unknown_field", at(k), format!("item-fx 轨道不认识字段 {k}（可用：{}）", ITEM_FX_FIELDS.join(", ")));
                }
            }
            if map.get("pack").is_none() {
                iss.err("layer_missing_field", at("pack"), "缺少必填字段 pack");
            }
            if map.get("timeline").is_none() {
                iss.err("layer_missing_field", at("timeline"), "缺少必填字段 timeline");
            }
            let daylight = num("daylight", iss);
            let cull = string("cull", iss);
            if cull.as_deref().is_some_and(|c| c != "back" && c != "none") {
                iss.err("layer_bad_value", at("cull"), "cull 只能是 \"back\" 或 \"none\"");
            }
            let pack = resolve("pack", iss);
            let tl = resolve("timeline", iss);
            if let (Some(pack), Some(tl)) = (&pack, &tl) {
                match dir_digest(pack) {
                    Ok((h, _)) => digest.push_str(&format!("pack\0{}\0{h}\n", map["pack"].as_str().unwrap_or(""))),
                    Err(err) => {
                        let code = if err.kind() == std::io::ErrorKind::InvalidData { "layer_resource_invalid" } else { "layer_resource_unreadable" };
                        iss.err(code, at("pack"), err.to_string());
                        continue;
                    }
                }
                match std::fs::read(tl) {
                    Ok(b) => digest.push_str(&format!("timeline\0{}\0{}\n", map["timeline"].as_str().unwrap_or(""), hex(&sha256(&b)))),
                    Err(err) => iss.err("layer_resource_unreadable", at("timeline"), format!("{}: {err}", tl.display())),
                }
                // 用 item-fx 本身校验资源包与时间线（与预览同一套规则），失败则不写任何草稿
                match fx::AssetLibrary::open_with_fallback(pack, crate::fidelity::Overlay::offline()) {
                    Err(d) => iss.err("layer_resource_invalid", at("pack"), d.to_string()),
                    Ok(mut lib) => match fx::Timeline::load_spec(tl) {
                        Err(d) => iss.err("layer_resource_invalid", at("timeline"), d.to_string()),
                        Ok(spec) => {
                            if let Err(ds) = fx::Timeline::compile(&spec, &mut lib) {
                                for d in ds {
                                    iss.err("layer_resource_invalid", at("timeline"), d.to_string());
                                }
                            }
                            if empty_reason.is_none() && omit.is_none() {
                                for d in lib.diagnostics().iter().filter(|d| d.severity == fx::Severity::Error) {
                                    iss.err("layer_resource_invalid", at("pack"), d.to_string());
                                }
                            }
                        }
                    },
                }
            }
            if let Some(r) = &empty_reason {
                status = ("empty", Some(r.clone()));
            } else if let Some(a) = omit {
                status = ("unexported", Some(a.reason.clone().unwrap_or_else(|| "from-scene --accept 显式省略".into())));
            } else {
                status = ("export", None);
                if let (Some(pack), Some(tl)) = (pack, tl) {
                    copies.push(("pack", pack, true));
                    copies.push(("timeline", tl, false));
                }
                for (k, v) in [("startTick", Some(start)), ("endTick", end), ("timeScale", Some(time_scale)), ("loopTicks", loop_ticks), ("yawDeg", Some(yaw)), ("scale", Some(scale)), ("daylight", daylight)] {
                    if let Some(v) = v {
                        entry.insert(k.into(), crate::jsonv::num(v));
                    }
                }
                entry.insert("offset".into(), vec_json(&offset));
                if let Some(c) = cull {
                    entry.insert("cull".into(), json!(c));
                }
            }
        } else if matches!(kind.as_str(), "choreography" | "spatial-fx") && empty_reason.is_none() && omit.is_none() {
            let spatial = kind == "spatial-fx";
            let (file, viewer) = if spatial { ("scene", "observer") } else { ("timeline", "viewer") };
            for k in map.keys() {
                if !COMMON_FIELDS.contains(&k.as_str()) && k != file && k != viewer && (spatial || k != "inputs") {
                    iss.err("layer_unknown_field", at(k), format!("{kind} 轨道不认识字段 {k}"));
                }
            }
            if let Some(label) = string(viewer, iss) {
                entry.insert(viewer.into(), json!(label));
            }
            for key in [file, "inputs"] {
                if key == "inputs" && (spatial || !map.contains_key(key)) { continue; }
                let Some(path) = resolve(key, iss) else {
                    if map.get(key).map_or(true, Value::is_null) { iss.err("layer_missing_field", at(key), format!("缺少 {key}")); }
                    continue;
                };
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        digest.push_str(&format!("{key}\0{}\n", hex(&sha256(&bytes))));
                        copies.push((key, path, false));
                    }
                    Err(e) => iss.err("layer_resource_missing", at(key), e.to_string()),
                }
            }
            if spatial {
                if yaw != 0.0 || scale != 1.0 {
                    iss.err("layer_bad_value", p.clone(), "spatial-fx 只支持 offset 摆放");
                }
                // Match the preview's projection against the parent scene, not the FX test ground.
                let cols: Vec<_> = scene.blocks.iter().map(|b| {
                    let lo = b.position - b.size * 0.5;
                    let hi = b.position + b.size * 0.5;
                    [lo.x, lo.z, hi.x, hi.z, hi.y]
                }).collect();
                entry.insert("columns".into(), json!(cols));
                entry.insert("groundY".into(), json!(scene.environment.ground_y));
                entry.insert("eye".into(), json!(scene.camera.pose.eye.to_array()));
            }
            for k in ["startTick", "endTick", "timeScale", "loopTicks", "offset", "yawDeg", "scale"] {
                if let Some(v) = map.get(k).filter(|v| !v.is_null()) { entry.insert(k.into(), v.clone()); }
            }
            status = ("export", None);
        } else if kind == "model" && empty_reason.is_none() && omit.is_none() {
            for k in map.keys() {
                if !COMMON_FIELDS.contains(&k.as_str()) && !MODEL_FIELDS.contains(&k.as_str()) {
                    iss.err("layer_unknown_field", at(k), format!("model 轨道不认识字段 {k}（可用：{}）", MODEL_FIELDS.join(", ")));
                }
            }
            if map.get("model").is_none() {
                iss.err("layer_missing_field", at("model"), "缺少必填字段 model");
            }
            let model_path = resolve("model", iss);
            // 与不导出存根相同的哈希项（模型文件）；导出时另加导演事件脚本
            if let (Some(mp), Some(Value::String(rel))) = (&model_path, map.get("model")) {
                match std::fs::read(mp) {
                    Ok(b) => digest.push_str(&format!("model\0{rel}\0{}\n", hex(&sha256(&b)))),
                    Err(err) => iss.err("layer_resource_unreadable", at("model"), format!("{}: {err}", mp.display())),
                }
            }
            if model_path.as_ref().is_some_and(|m| m.extension().and_then(|e| e.to_str()) != Some("bbmodel")) {
                iss.err("layer_bad_value", at("model"), "model 应为 .bbmodel 文件");
            }
            let model = model_path.as_ref().and_then(|mp| match studio_model::Model::load_file(mp) {
                Ok(m) => Some(m),
                Err(e) => {
                    iss.err("layer_resource_invalid", at("model"), e.to_string());
                    None
                }
            });
            if let Some(m) = &model {
                for d in m.diagnostics.iter().filter(|d| d.severity == studio_model::Severity::Error) {
                    iss.err(&format!("model.{}", d.code), at("model"), format!("{}: {}", d.path, d.message));
                }
            }
            let mut events_path = None;
            match (map.get("play"), map.get("director")) {
                (Some(play), None) => match play.as_array() {
                    None => iss.err("layer_bad_type", at("play"), "play 应为数组"),
                    Some(items) => {
                        for (j, it) in items.iter().enumerate() {
                            let ip = format!("{p}/play/{j}");
                            let Some(o) = it.as_object() else {
                                iss.err("layer_bad_type", ip, "应为对象");
                                continue;
                            };
                            for k in o.keys() {
                                if !PLAY_FIELDS.contains(&k.as_str()) {
                                    iss.err("layer_unknown_field", format!("{ip}/{k}"), format!("play 项不认识字段 {k}（可用：{}）", PLAY_FIELDS.join(", ")));
                                }
                            }
                            match o.get("animation").and_then(Value::as_str) {
                                None => iss.err("layer_missing_field", format!("{ip}/animation"), "缺少 animation"),
                                Some(a) => {
                                    if model.as_ref().is_some_and(|m| m.animation_index(a).is_none()) {
                                        iss.err("layer_bad_value", format!("{ip}/animation"), format!("模型没有动画 {a:?}"));
                                    }
                                }
                            }
                            if let Some(m) = o.get("mode") {
                                if !matches!(m.as_str(), Some("once" | "hold" | "loop")) {
                                    iss.err("layer_bad_value", format!("{ip}/mode"), "mode 应为 once / hold / loop");
                                }
                            }
                            for k in ["startTick", "speed", "weight", "stopTick"] {
                                if o.get(k).is_some_and(|v| !v.as_f64().is_some_and(f64::is_finite)) {
                                    iss.err("layer_bad_type", format!("{ip}/{k}"), "应为有限数");
                                }
                            }
                        }
                        entry.insert("play".into(), play.clone());
                    }
                },
                (None, Some(dir)) => match dir.as_object() {
                    None => iss.err("layer_bad_type", at("director"), "director 应为对象"),
                    Some(d) => {
                        for k in d.keys() {
                            if !["kind", "events"].contains(&k.as_str()) {
                                iss.err("layer_unknown_field", format!("{p}/director/{k}"), format!("director 不认识字段 {k}"));
                            }
                        }
                        if d.get("kind").and_then(Value::as_str) != Some("prism-ward") {
                            iss.err("layer_bad_value", format!("{p}/director/kind"), "未知导演（可用：prism-ward）");
                        }
                        match d.get("events").and_then(Value::as_str) {
                            None => iss.err("layer_missing_field", format!("{p}/director/events"), "缺少 events"),
                            Some(rel) if rel.is_empty() || Path::new(rel).is_absolute() => {
                                iss.err("layer_path", format!("{p}/director/events"), format!("资源路径必须是相对路径，得到 {rel:?}"))
                            }
                            Some(rel) => match base.join(rel).canonicalize().and_then(|pth| std::fs::read(&pth).map(|b| (pth, b))) {
                                Err(err) => iss.err("layer_resource_missing", format!("{p}/director/events"), format!("找不到 {rel}（相对 {}）: {err}", base.display())),
                                Ok((pth, b)) => {
                                    digest.push_str(&format!("director.events\0{rel}\0{}\n", hex(&sha256(&b))));
                                    match studio_model::prism_ward::WardScript::parse(&String::from_utf8_lossy(&b)) {
                                        Err(e) => iss.err("layer_resource_invalid", format!("{p}/director/events"), e),
                                        Ok(script) => {
                                            if let Some(m) = &model {
                                                if let Err(e) = studio_model::prism_ward::WardDirector::new(m, script.events.clone(), Default::default()) {
                                                    iss.err("layer_resource_invalid", format!("{p}/director"), e);
                                                }
                                            }
                                        }
                                    }
                                    events_path = Some(pth);
                                }
                            },
                        }
                        entry.insert("director".into(), json!({ "kind": "prism-ward" }));
                    }
                },
                _ => iss.err("layer_bad_value", p.clone(), "model 轨道需要 play 或 director 之一"),
            }
            status = ("export", None);
            if let Some(mp) = model_path {
                copies.push(("model", mp, false));
            }
            if let Some(ev) = events_path {
                copies.push(("director.events", ev, false));
            }
            for (k, v) in [("startTick", Some(start)), ("endTick", end), ("timeScale", Some(time_scale)), ("loopTicks", loop_ticks), ("yawDeg", Some(yaw)), ("scale", Some(scale))] {
                if let Some(v) = v {
                    entry.insert(k.into(), crate::jsonv::num(v));
                }
            }
            entry.insert("offset".into(), vec_json(&offset));
        } else {
            for (k_kind, field) in RESOURCE_FIELDS {
                if *k_kind == kind {
                    if let Some(Value::String(rel)) = map.get(*field) {
                        if let Ok(b) = base.join(rel).canonicalize().and_then(std::fs::read) {
                            digest.push_str(&format!("{field}\0{rel}\0{}\n", hex(&sha256(&b))));
                        }
                    }
                }
            }
            status = if let Some(r) = &empty_reason {
                ("empty", Some(r.clone()))
            } else if let Some(a) = omit {
                ("unexported", Some(a.reason.clone().unwrap_or_else(|| "from-scene --accept 显式省略".into())))
            } else {
                let known = ["model", "choreography", "spatial-fx"].contains(&kind.as_str());
                ("unexported", Some(if known { format!("{kind} 轨道本管线不导出") } else { format!("未知轨道类型 {kind:?}，语义不明，不导出") }))
            };
        }
        let input_sha = hex(&sha256(digest.as_bytes()));
        entry.insert("inputSha256".into(), json!(input_sha));
        if status.0 != "export" {
            entry.insert("status".into(), json!(status.0));
            entry.insert("reason".into(), json!(status.1.clone().unwrap_or_default()));
            entry.insert("original".into(), e.clone());
        }
        let record = json!({
            "index": i, "id": id, "kind": kind, "scenePointer": p, "inputSha256": input_sha,
            "feature": feature, "status": status.0, "reason": status.1,
        });
        plans.push(LayerPlan { record, entry, copies });
    }
    Some(plans)
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c.to_ascii_lowercase() } else { '_' }).collect()
}

struct Draft {
    layers: Option<Vec<LayerPlan>>,
    extensions: Value,
}

fn write_draft(scene: &Scene, out: &Path, namespace: &str, accept: &[Accept], draft: Draft) -> Result<ImportResult, String> {
    let mut used = BTreeSet::new();
    let id = sanitize(&scene.id, &mut BTreeSet::new());
    let mut written = Vec::new();
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let write = |rel: &str, data: &[u8], written: &mut Vec<String>| -> Result<(), String> {
        let p = out.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{rel}: {e}"))?;
        }
        std::fs::write(p, data).map_err(|e| format!("{rel}: {e}"))?;
        written.push(rel.to_string());
        Ok(())
    };
    if !scene.displays.is_empty() {
        write("models/box.json", &pretty(&box_model()), &mut written)?;
    }

    let mut models = Vec::new();
    let mut entities = Vec::new();
    let mut ent_ids = Vec::new();
    for d in &scene.displays {
        let eid = sanitize(&d.id, &mut used);
        ent_ids.push(eid.clone());
        let tex = format!("textures/{eid}.png");
        write(&tex, &box_texture(d.color), &mut written)?;
        models.push(json!({ "id": format!("box_{eid}"), "model": "models/box.json", "textures": { "all": tex }, "previewColor": vec_json(&d.color) }));
        let mut keys = Vec::new();
        let mut last_tick: Option<u32> = None;
        for k in &d.keyframes {
            let mut ko = Map::new();
            let t = tick_of(k.tick, &mut ko);
            if last_tick.is_some_and(|lt| t <= lt) {
                // 取整后与上一帧重合：保留源 tick 便于追溯，并顺延 1 tick 保持严格递增
                ko.insert("sourceTick".into(), num(k.tick));
            }
            let t = match last_tick {
                Some(lt) if t <= lt => lt + 1,
                _ => t,
            };
            last_tick = Some(t);
            ko.insert("tick".into(), json!(t.min(scene.duration_ticks)));
            ko.insert("translation".into(), vec_json(&k.value.translation.to_array()));
            ko.insert("rotation".into(), vec_json(&k.value.rotation.to_array()));
            let s = k.value.scale.mul_elem(d.size);
            ko.insert("scale".into(), vec_json(&s.to_array()));
            ko.insert("ease".into(), json!(ease_name(k.ease)));
            keys.push(Value::Object(ko));
        }
        entities.push(json!({
            "id": eid, "model": format!("box_{eid}"), "spawnTick": 0, "despawnTick": scene.duration_ticks,
            "brightness": 15, "generated": true, "keyframes": keys,
        }));
    }

    let mut particles = Vec::new();
    for e in &scene.emitters {
        let mut p = Map::new();
        let (pattern, base_count) = match e.kind {
            EmitterKind::Ring => ("ring", e.count),
            EmitterKind::Spiral => ("ring", e.count),
            EmitterKind::Burst => ("burst", e.count),
            EmitterKind::Trail => ("point", e.count),
        };
        p.insert("pattern".into(), json!(pattern));
        p.insert("start".into(), json!(e.start));
        p.insert("end".into(), json!(e.end));
        // 发射速率：每次发射的数量与间隔
        let (per, every) = if base_count >= 1.0 { (base_count.round().max(1.0), 1.0) } else { (1.0, (1.0 / base_count.max(1e-3)).round()) };
        if (per.min(256.0) / every.min(1200.0) - base_count).abs() > 1e-9 {
            p.insert("sourceRate".into(), num(base_count));
        }
        if every > 1.0 {
            p.insert("every".into(), json!(every.min(1200.0) as u32));
        }
        let max_radius = if matches!(e.kind, EmitterKind::Trail | EmitterKind::Burst) { 16.0 } else { 64.0 };
        match e.kind {
            EmitterKind::Ring => {
                p.insert("points".into(), json!((per as u32).clamp(1, 256)));
            }
            EmitterKind::Spiral => {
                p.insert("points".into(), json!(e.arms.clamp(1, 256)));
                if (per - e.arms as f64).abs() > 1e-9 {
                    p.insert("sourceRate".into(), num(base_count));
                }
            }
            EmitterKind::Burst => {
                p.insert("points".into(), json!((per as u32).clamp(1, 256)));
            }
            EmitterKind::Trail => {
                p.insert("count".into(), json!((per as u32).clamp(1, 256)));
                let r = e.radius.min(16.0);
                p.insert("spread".into(), vec_json(&[r, r, r]));
            }
        }
        if matches!(e.kind, EmitterKind::Ring | EmitterKind::Spiral | EmitterKind::Burst) {
            p.insert("radius".into(), num(e.radius.min(max_radius)));
        }
        if matches!(e.kind, EmitterKind::Ring | EmitterKind::Spiral) {
            p.insert("axis".into(), vec_json(&e.axis.normalize().to_array()));
            if e.spin != 0.0 {
                p.insert("spin".into(), num(e.spin));
            }
        }
        if let Some(a) = e.attach {
            let disp = &scene.displays[a];
            p.insert("entity".into(), json!(ent_ids[a]));
            let has_frame = disp.keyframes.iter().any(|k| k.value.rotation.to_array() != [0.0; 3] || k.value.scale.to_array() != [1.0; 3]);
            if has_frame && e.position.length() > 1e-9 {
                p.insert("attachFrame".into(), json!("full"));
            }
        }
        p.insert("offset".into(), vec_json(&e.position.to_array()));
        if !e.motion.is_empty() {
            // Sample the original easing, even when several authored keys
            // land on the same tick. Never discard a key while rounding.
            let mut keys = Vec::new();
            let step = (e.end - e.start).div_ceil((crate::source::MAX_KEYFRAMES - 1) as u32).max(1);
            for t in (e.start..e.end).step_by(step as usize).chain([e.end]) {
                let m = studio_core::anim::sample(&e.motion, t as f64);
                keys.push(json!({ "tick": t, "offset": vec_json(&m.offset.to_array()) }));
            }
            if e.motion.iter().any(|m| m.tick.fract() != 0.0) {
                p.insert("subtickMotion".into(), json!(true));
            }
            p.insert("motion".into(), Value::Array(keys));
        }
        let fade = e.color_end != e.color;
        p.insert("particle".into(), json!(if fade { "minecraft:dust_color_transition" } else { "minecraft:dust" }));
        p.insert("color".into(), vec_json(&e.color));
        if fade {
            p.insert("colorEnd".into(), vec_json(&e.color_end));
        }
        p.insert("size".into(), num((e.size * 5.0).clamp(0.01, 4.0)));
        if e.radius > max_radius || !(0.01..=4.0).contains(&(e.size * 5.0)) || (e.kind == EmitterKind::Burst && e.speed > 4.0) {
            p.insert("clamped".into(), json!(true));
        }
        if e.kind == EmitterKind::Burst && e.speed > 0.0 {
            p.insert("speed".into(), num(e.speed.min(4.0)));
        }
        // 原版无法逐粒子控制的属性：保留为可识别字段
        p.insert("lifetime".into(), json!(e.lifetime));
        if e.gravity != 0.0 {
            p.insert("gravity".into(), num(e.gravity));
        }
        if (e.drag - 0.02).abs() > 1e-12 {
            p.insert("drag".into(), num(e.drag));
        }
        if e.rise != 0.0 {
            p.insert("rise".into(), num(e.rise));
        }
        if matches!(e.kind, EmitterKind::Ring | EmitterKind::Spiral | EmitterKind::Trail) && e.speed > 0.0 {
            p.insert("radialSpeed".into(), num(e.speed));
        }
        if e.alpha_end < 1.0 {
            p.insert("alphaEnd".into(), num(e.alpha_end));
        }
        if (e.size_end - e.size).abs() > 1e-12 {
            p.insert("sizeEnd".into(), num(e.size_end));
        }
        if !e.collide {
            p.insert("collide".into(), json!(false));
        }
        if e.collide && (e.bounce > 0.0 || (e.friction - 0.3).abs() > 1e-12) {
            p.insert("bounce".into(), num(e.bounce));
            p.insert("friction".into(), num(e.friction));
        }
        particles.push(Value::Object(p));
    }

    let mut fx = Map::new();
    fx.insert("format".into(), json!("studio-fx-source"));
    fx.insert("formatVersion".into(), json!(1));
    fx.insert("id".into(), json!(id));
    fx.insert("version".into(), json!("0.1.0"));
    fx.insert("namespace".into(), json!(namespace));
    fx.insert("title".into(), json!(format!("from scene {}", scene.id)));
    fx.insert("durationTicks".into(), json!(scene.duration_ticks));
    fx.insert("anchor".into(), json!({ "mode": "caster", "followYaw": false }));
    fx.insert("models".into(), Value::Array(models));
    fx.insert("entities".into(), Value::Array(entities));
    fx.insert("particles".into(), Value::Array(particles));
    if !scene.camera.keyframes.is_empty() {
        let keys: Vec<Value> = scene
            .camera
            .keyframes
            .iter()
            .map(|k| json!({ "tick": num(k.tick), "eye": vec_json(&k.value.eye.to_array()), "target": vec_json(&k.value.target.to_array()), "fov": num(k.value.fov) }))
            .collect();
        fx.insert("camera".into(), json!({ "keyframes": keys }));
    }
    fx.insert(
        "previewCamera".into(),
        json!({ "eye": vec_json(&scene.camera.pose.eye.to_array()), "target": vec_json(&scene.camera.pose.target.to_array()), "fov": num(scene.camera.pose.fov) }),
    );
    fx.insert(
        "previewEnvironment".into(),
        json!({ "sky": vec_json(&scene.environment.sky), "ground": vec_json(&scene.environment.ground), "groundY": num(scene.environment.ground_y) }),
    );
    if !scene.blocks.is_empty() {
        let blocks: Vec<Value> = scene
            .blocks
            .iter()
            .map(|b| json!({ "position": vec_json(&b.position.to_array()), "size": vec_json(&b.size.to_array()), "color": vec_json(&b.color) }))
            .collect();
        fx.insert("blocks".into(), Value::Array(blocks));
    }
    // 分层：资源按内容哈希复制到 layers/ 下（同一资源包只复制一份），草稿路径相对 fx.json
    let mut layer_records = Vec::new();
    if let Some(plans) = draft.layers.or_else(|| scene.displays.is_empty().then(Vec::new)) {
        let mut entries = Vec::new();
        for mut plan in plans {
            let mut copied = Vec::new();
            for (role, from, is_dir) in &plan.copies {
                let name = safe_name(&from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                let rel = if *is_dir {
                    let (h, files) = dir_digest(from).map_err(|e| format!("{}: {e}", from.display()))?;
                    let rel = format!("layers/{}-{}", &h[..12], strip_hash_prefix(&name, &h));
                    for f in &files {
                        let data = std::fs::read(from.join(f)).map_err(|e| format!("{}: {e}", from.join(f).display()))?;
                        write(&format!("{rel}/{f}"), &data, &mut written)?;
                    }
                    copied.push(json!({ "role": role, "from": name, "to": rel, "sha256": h, "files": files.len() }));
                    rel
                } else {
                    let data = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
                    let h = hex(&sha256(&data));
                    // .json 沿用旧写法；其他扩展名（.bbmodel）原样保留
                    let rel = match name.strip_suffix(".json") {
                        Some(stem) => format!("layers/{}-{}.json", &h[..12], strip_hash_prefix(stem, &h)),
                        None => format!("layers/{}-{}", &h[..12], strip_hash_prefix(&name, &h)),
                    };
                    write(&rel, &data, &mut written)?;
                    copied.push(json!({ "role": role, "from": name, "to": rel, "sha256": h }));
                    rel
                };
                match role.split_once('.') {
                    Some((outer, inner)) => {
                        if let Some(Value::Object(o)) = plan.entry.get_mut(outer) {
                            o.insert(inner.into(), json!(rel));
                        }
                    }
                    None => {
                        plan.entry.insert((*role).into(), json!(rel));
                    }
                }
            }
            let mut rec = plan.record;
            rec["resources"] = Value::Array(copied);
            layer_records.push(rec);
            entries.push(Value::Object(plan.entry));
        }
        fx.insert("layers".into(), Value::Array(entries));
    }
    fx.insert("sceneExtensions".into(), draft.extensions.clone());
    if !accept.is_empty() {
        let d: Vec<Value> = accept
            .iter()
            .map(|a| json!({ "feature": a.feature, "action": a.action, "reason": a.reason.clone().unwrap_or_else(|| "from-scene --accept 显式确认".into()) }))
            .collect();
        fx.insert("degrade".into(), Value::Array(d));
    }
    fx.insert("meta".into(), json!({ "importedFrom": "studio-core scene v1", "sceneId": scene.id }));
    let fx_path = out.join(format!("{id}.fx.json"));
    std::fs::write(&fx_path, pretty(&Value::Object(fx))).map_err(|e| e.to_string())?;
    written.push(format!("{id}.fx.json"));
    Ok(ImportResult { fx_path, written, layers: layer_records, extensions: draft.extensions, warnings: Issues::default() })
}

/// 源名已带同一哈希前缀（如 portable 资源目录）时不重复加。
fn strip_hash_prefix<'a>(name: &'a str, h: &str) -> &'a str {
    name.strip_prefix(&h[..12]).and_then(|r| r.strip_prefix('-')).filter(|r| !r.is_empty()).unwrap_or(name)
}
