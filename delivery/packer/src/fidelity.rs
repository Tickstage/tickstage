//! 目标预览的输入层：只读**最终交付目录**（manifest + resourcepack.zip + effects/*.fxp.json），
//! 不回看 fx 源、不复用打包期的包围盒信息。
//!
//! 1. `bundle::verify` 全量校验（哈希、ZIP CRC、播放文件、引用闭合、版本）；有错即拒绝。
//! 2. 资源包 ZIP 按条目名白名单解压到专用目录（仅交付包内容，包外资源在内存按需读取）。
//! 3. 播放文件按 StudioFxPlayer 的执行语义转成中立层：
//!    - item-fx 时间线 v1（`docs/item-fx.md` §4，`Timeline::load_spec` 直接可读）；
//!    - 原版粒子事件（已展开到锚点坐标，含挂实体时服务端估算的平移）与声音事件。
//!
//! 插件语义（`BukkitBackend` / `EffectInstance`）：ItemDisplay、`item_display=none`、`billboard`、
//! `brightness(b, b)`、生成时插值 0；`transform` 每次 `interpolation_delay=0` + `duration`；
//! 实例在 `durationTicks` 执行完该 tick 的操作后结束并移除全部实体。

use crate::bundle;
use crate::hash::{hex, sha256};
use crate::jsonv::Issues;
use crate::zip::ZipReader;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

mod fallback;
mod overlay;
pub use overlay::*;

pub const LAYERS_FORMAT: &str = "studio-fx-target-layers";
pub const PARTICLES_FORMAT: &str = "studio-fx-vanilla-particles";
/// 输出目录标记：只有带这个文件的目录才允许被覆盖。
pub const OUT_MARKER: &str = ".studio-fx-preview";

#[derive(Debug, Clone)]
pub struct Effect {
    pub id: String,
    pub version: String,
    pub namespace: String,
    pub playback_path: String,
    pub playback_sha256: String,
    pub fxp: Value,
}

#[derive(Debug)]
pub struct OpenedBundle {
    pub manifest: Value,
    pub verify_summary: Value,
    pub warnings: Issues,
    pub pack_dir: PathBuf,
    pub pack_files: usize,
    pub effects: Vec<Effect>,
}

/// ZIP 条目名白名单：相对路径、`/` 分隔、无空段/`.`/`..`、只允许 `pack.mcmeta`、`pack.png`、`assets/**`。
pub fn safe_entry_name(name: &str) -> Result<Option<&str>, String> {
    if name.ends_with('/') {
        return Ok(None);
    }
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains(':') || name.contains('\0') {
        return Err(format!("非法条目名 `{name}`"));
    }
    if name.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return Err(format!("条目名含空段或 . / ..：`{name}`"));
    }
    if !(name == "pack.mcmeta" || name == "pack.png" || name.starts_with("assets/")) {
        return Err(format!("资源包外的条目 `{name}`"));
    }
    Ok(Some(name))
}

/// 准备输出目录：不存在则创建；已存在则必须为空或带有 [`OUT_MARKER`]（本命令此前的输出）。
pub fn prepare_out(out: &Path) -> Result<(), String> {
    if out.exists() {
        let marker = out.join(OUT_MARKER);
        if marker.is_symlink() {
            return Err("拒绝跟随预览目录标记的符号链接".into());
        }
        if marker.is_file() {
            return Ok(());
        }
        let empty = std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?.next().is_none();
        if !empty {
            return Err(format!("{} 已存在且不是 studio-fx-preview 的输出目录，拒绝覆盖", out.display()));
        }
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    std::fs::write(out.join(OUT_MARKER), b"studio-fx-preview output\n").map_err(|e| e.to_string())
}

// 重用输出时，必须确认每个现存文件都是上次解压的未改动副本。
// 遇到旧版混合目录、作者新增文件或符号链接时，保留现场，绝不递归删除。
fn previous_pack(out: &Path, root: &Path) -> Result<Vec<PathBuf>, String> {
    let refuse = "pack/ 含旧版预览、额外文件或作者改动，已保留原目录，请指定新的 --out";
    if root.is_symlink() {
        return Err(refuse.into());
    }
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    let mut stack = vec![root.to_owned()];
    let owned: BTreeMap<String, String> = std::fs::read(out.join(OUT_MARKER)).ok()
        .and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            let path = entry.path();
            if ty.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.strip_prefix(root).unwrap().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
            let Some(expected) = owned.get(&name) else { return Err(refuse.into()) };
            if !ty.is_file() || hex(&sha256(&std::fs::read(&path).map_err(|e| e.to_string())?)) != *expected {
                return Err(refuse.into());
            }
            files.push(path);
        }
    }
    Ok(files)
}

/// 校验交付目录并把资源包解压到 `out/pack/`。
pub fn open_bundle(dir: &Path, out: &Path) -> Result<OpenedBundle, (Issues, Value)> {
    let (iss, summary) = bundle::verify(dir, None);
    if !iss.ok() {
        return Err((iss, summary));
    }
    let mut extra = Issues::default();
    let fail = |code: &str, p: &str, m: String| {
        let mut i = Issues::default();
        i.err(code, p, m);
        (i, Value::Null)
    };
    let manifest: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).map_err(|e| fail("io", "manifest.json", e.to_string()))?)
        .map_err(|e| fail("invalid_json", "manifest.json", e.to_string()))?;
    let rp = &manifest["resourcePack"];
    let zip_rel = rp["path"].as_str().unwrap_or("resourcepack.zip");
    let zip = std::fs::read(dir.join(zip_rel)).map_err(|e| fail("io", zip_rel, e.to_string()))?;
    let z = ZipReader::open(&zip).map_err(|e| fail("bad_zip", zip_rel, e))?;
    let pack_dir = out.join("pack");
    let old = previous_pack(out, &pack_dir).map_err(|e| fail("existing_pack", "pack", e))?;
    for path in old {
        std::fs::remove_file(path).map_err(|e| fail("io", "pack", e.to_string()))?;
    }
    let mut extracted = BTreeMap::new();
    for e in &z.entries {
        let name = match safe_entry_name(&e.name) {
            Ok(Some(n)) => n,
            Ok(None) => continue,
            Err(m) => return Err(fail("unsafe_zip_entry", &e.name, m)),
        };
        let data = z.read(e).map_err(|m| fail("bad_zip", &e.name, m))?;
        let dst = pack_dir.join(name);
        std::fs::create_dir_all(dst.parent().unwrap()).map_err(|err| fail("io", name, err.to_string()))?;
        std::fs::write(&dst, &data).map_err(|err| fail("io", name, err.to_string()))?;
        extracted.insert(name, hex(&sha256(&data)));
    }
    let marker = out.join(OUT_MARKER);
    if marker.is_file() && !marker.is_symlink() {
        std::fs::write(marker, serde_json::to_vec(&extracted).unwrap()).map_err(|e| fail("io", OUT_MARKER, e.to_string()))?;
    }
    let mut effects = Vec::new();
    for (i, eff) in manifest["effects"].as_array().into_iter().flatten().enumerate() {
        let path = eff["playback"]["path"].as_str().unwrap_or("").to_string();
        let fxp: Value = serde_json::from_slice(&std::fs::read(dir.join(&path)).map_err(|e| fail("io", &path, e.to_string()))?)
            .map_err(|e| fail("invalid_json", &path, e.to_string()))?;
        if fxp["resourcePack"]["sha256"] != rp["sha256"] {
            return Err(fail("version_mismatch", &path, "播放文件与资源包哈希不一致".into()));
        }
        if eff["preview"].is_object() {
            extra.warn(
                "legacy_preview",
                format!("manifest.json#/effects/{i}/preview"),
                "交付目录里的 preview/*.scene.json 是包围盒色块草稿，不作为目标预览；本命令不读取它",
            );
        }
        effects.push(Effect {
            id: eff["id"].as_str().unwrap_or("").into(),
            version: eff["version"].as_str().unwrap_or("").into(),
            namespace: eff["namespace"].as_str().unwrap_or("").into(),
            playback_sha256: eff["playback"]["sha256"].as_str().unwrap_or("").into(),
            playback_path: path,
            fxp,
        });
    }
    Ok(OpenedBundle { manifest, verify_summary: summary, warnings: extra, pack_dir, pack_files: extracted.len(), effects })
}

/// 播放时的锚点姿态。预览把锚点放在原点；`yaw` 只在 `followYaw` 时生效（与插件一致）。
#[derive(Debug, Clone, Copy, Default)]
pub struct AnchorOpts {
    pub yaw: f64,
}

/// 与 `AnchorPose.toWorld` 相同：局部（+Z 为前方）→ 世界。
pub fn to_world(l: [f64; 3], yaw_deg: f64) -> [f64; 3] {
    let r = yaw_deg.to_radians();
    let (c, s) = (r.cos(), r.sin());
    [l[0] * c - l[2] * s, l[1], l[0] * s + l[2] * c]
}

fn vec3(v: &Value) -> [f64; 3] {
    let a = v.as_array();
    let g = |i: usize| a.and_then(|a| a.get(i)).and_then(Value::as_f64).unwrap_or(0.0);
    [g(0), g(1), g(2)]
}

/// 插件 `EffectInstance.EntityState`：服务端只估算平移，用于挂实体的粒子/声音位置。
#[derive(Clone)]
struct ServerTrack {
    from: [f64; 3],
    to: [f64; 3],
    start: i64,
    duration: i64,
}

impl ServerTrack {
    fn at(&self, tick: i64) -> [f64; 3] {
        if self.duration <= 0 || tick >= self.start + self.duration {
            return self.to;
        }
        let u = ((tick - self.start) as f64 / self.duration as f64).clamp(0.0, 1.0);
        [0, 1, 2].map(|k| self.from[k] + (self.to[k] - self.from[k]) * u)
    }
}

/// 一条待诊断的说明（不支持 / 近似 / 未渲染）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct Note {
    pub kind: &'static str,
    pub code: String,
    pub message: String,
}

fn note(kind: &'static str, code: &str, message: impl Into<String>) -> Note {
    Note { kind, code: code.into(), message: message.into() }
}

#[derive(Debug)]
pub struct Layers {
    /// item-fx 时间线 v1（JSON）。`pack` 字段由调用方按输出位置填写。
    pub timeline: Value,
    /// 原版粒子事件（锚点世界坐标）。
    pub particles: Vec<Value>,
    pub sounds: Vec<Value>,
    pub duration: u32,
    pub notes: Vec<Note>,
}

fn transformation(t: &Value) -> Value {
    json!({
        "translation": t["translation"],
        "left_rotation": t["rotation"],
        "scale": t["scale"],
        "right_rotation": [0, 0, 0, 1],
    })
}

/// 播放文件 → 中立层。只认 `validate_playback` 通过的文件（调用方保证已校验）。
pub fn layers_from_playback(fxp: &Value, anchor: AnchorOpts) -> Layers {
    let mut notes = Vec::new();
    let duration = fxp["durationTicks"].as_u64().unwrap_or(0) as u32;
    let follow_yaw = fxp["anchor"]["followYaw"].as_bool().unwrap_or(false);
    let mode = fxp["anchor"]["mode"].as_str().unwrap_or("?");
    let yaw = if follow_yaw { anchor.yaw } else { 0.0 };
    if mode != "fixed" {
        notes.push(note(
            "approximated",
            "anchor_static",
            format!("锚点模式 `{mode}`：预览把锚点固定在原点（施法者不移动），未模拟跟随传送的 teleport_duration 平滑"),
        ));
    }
    let specs: BTreeMap<String, &Value> =
        fxp["entities"].as_array().into_iter().flatten().filter_map(|e| Some((e["id"].as_str()?.to_string(), e))).collect();

    // 实体实例（同一 id 被移除后再次生成时编号递增）
    let mut out_entities: Vec<Map<String, Value>> = Vec::new();
    let mut live: BTreeMap<String, (usize, ServerTrack)> = BTreeMap::new();
    let mut gen: BTreeMap<String, u32> = BTreeMap::new();
    let mut particles = Vec::new();
    let mut sounds = Vec::new();

    for step in fxp["timeline"].as_array().into_iter().flatten() {
        let tick = step["tick"].as_i64().unwrap_or(0);
        for op in step["ops"].as_array().into_iter().flatten() {
            let ent = op["entity"].as_str();
            match op["op"].as_str().unwrap_or("") {
                "spawn" => {
                    let id = ent.unwrap_or("?").to_string();
                    let spec = specs.get(&id).copied().unwrap_or(&Value::Null);
                    let k = gen.entry(id.clone()).or_insert(0);
                    *k += 1;
                    let name = if *k == 1 { id.clone() } else { format!("{id}#{k}") };
                    let mut e = Map::new();
                    e.insert("id".into(), json!(name));
                    e.insert("spawnTick".into(), json!(tick));
                    e.insert("itemModel".into(), op["model"].clone());
                    e.insert("itemDisplay".into(), json!("none"));
                    e.insert("position".into(), json!([0, 0, 0]));
                    e.insert("yaw".into(), json!(yaw));
                    let bb = spec["billboard"].as_str().unwrap_or("fixed");
                    if bb != "fixed" {
                        notes.push(note("unsupported", "billboard", format!("实体 {id} 的 billboard `{bb}` 依赖相机朝向，预览按 fixed 绘制")));
                    }
                    e.insert("billboard".into(), json!("fixed"));
                    e.insert("transformation".into(), transformation(&op["transform"]));
                    e.insert("interpolationDuration".into(), json!(0));
                    match spec["brightness"].as_u64() {
                        Some(b) => {
                            e.insert("brightness".into(), json!({ "block": b, "sky": b }));
                        }
                        None => notes.push(note(
                            "approximated",
                            "world_light",
                            format!("实体 {id} 未设 brightness：游戏中取所在位置的世界光照，预览按露天（方块光 0、天空光 15）查原版光照贴图，随 --time 的昼夜变化"),
                        )),
                    }
                    e.insert("updates".into(), json!([]));
                    let t0 = vec3(&op["transform"]["translation"]);
                    live.insert(id, (out_entities.len(), ServerTrack { from: t0, to: t0, start: tick, duration: 0 }));
                    out_entities.push(e);
                }
                "model" => {
                    if let Some((i, _)) = ent.and_then(|id| live.get(id)) {
                        out_entities[*i]["updates"].as_array_mut().unwrap().push(json!({ "tick": tick, "itemModel": op["model"] }));
                    }
                }
                "transform" => {
                    if let Some((i, tr)) = ent.and_then(|id| live.get_mut(id)) {
                        let d = op["duration"].as_i64().unwrap_or(0);
                        let cur = tr.at(tick);
                        *tr = ServerTrack { from: cur, to: vec3(&op["transform"]["translation"]), start: tick, duration: d };
                        out_entities[*i]["updates"].as_array_mut().unwrap().push(json!({
                            "tick": tick,
                            "transformation": transformation(&op["transform"]),
                            "interpolationDuration": d,
                            "startInterpolation": 0,
                        }));
                    }
                }
                "despawn" => {
                    if let Some((i, _)) = ent.and_then(|id| live.remove(id)) {
                        out_entities[i].insert("cancelTick".into(), json!(tick));
                    }
                }
                kind @ ("particle" | "sound") => {
                    let mut local = vec3(&op["offset"]);
                    if let Some((_, tr)) = ent.and_then(|id| live.get(id)) {
                        let t = tr.at(tick);
                        local = [0, 1, 2].map(|k| local[k] + t[k]);
                    }
                    let pos = to_world(local, yaw);
                    let mut ev = op.as_object().cloned().unwrap_or_default();
                    ev.remove("op");
                    ev.remove("offset");
                    ev.insert("tick".into(), json!(tick));
                    ev.insert("position".into(), json!(pos.map(crate::jsonv::num)));
                    if kind == "particle" {
                        particles.push(Value::Object(ev));
                    } else {
                        sounds.push(Value::Object(ev));
                    }
                }
                other => notes.push(note("unsupported", "unknown_op", format!("tick {tick}: 未知操作 `{other}`，预览忽略"))),
            }
        }
    }
    // 实例在 durationTicks 结束时移除全部实体
    for e in &mut out_entities {
        let end = e.get("cancelTick").and_then(Value::as_u64).map(|c| c.min(duration as u64)).unwrap_or(duration as u64);
        e.insert("cancelTick".into(), json!(end));
    }
    if !sounds.is_empty() {
        notes.push(note("not_rendered", "sound", format!("{} 个声音事件不渲染（列在 sounds 中，含时刻与位置）", sounds.len())));
    }
    if !particles.is_empty() {
        notes.push(note(
            "approximated",
            "particles",
            "粒子按 1.21.11 客户端构造参数近似（寿命、初速抖动、摩擦、重力、尺寸、颜色随机化），随机序列与客户端不同；无方块碰撞",
        ));
    }
    let timeline = json!({
        "version": 1,
        "durationTicks": duration,
        "meta": {
            "generatedBy": "studio-fx-preview（由交付播放文件转换）",
            "effect": format!("{}:{}@{}", fxp["effect"]["namespace"].as_str().unwrap_or(""), fxp["effect"]["id"].as_str().unwrap_or(""), fxp["effect"]["version"].as_str().unwrap_or("")),
            "resourcePackSha256": fxp["resourcePack"]["sha256"],
            "anchor": { "mode": mode, "followYaw": follow_yaw, "previewYaw": yaw },
        },
        "entities": out_entities,
    });
    Layers { timeline, particles, sounds, duration, notes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_names_are_whitelisted() {
        assert!(safe_entry_name("assets/a/models/x.json").unwrap().is_some());
        assert!(safe_entry_name("pack.mcmeta").unwrap().is_some());
        assert!(safe_entry_name("assets/").unwrap().is_none());
        for bad in ["../x", "assets/../../x", "/etc/passwd", "assets\\x", "C:/x", "assets//x", "other/x.json", "assets/./x"] {
            assert!(safe_entry_name(bad).is_err(), "{bad}");
        }
    }

    fn fxp() -> Value {
        json!({
            "durationTicks": 10,
            "effect": {"namespace": "t", "id": "e", "version": "1"},
            "resourcePack": {"sha256": "x"},
            "anchor": {"mode": "caster", "followYaw": true},
            "entities": [{"id": "a", "billboard": "fixed", "brightness": 15}],
            "timeline": [
                {"tick": 0, "ops": [{"op": "spawn", "entity": "a", "model": "t:m0", "transform": {"translation": [0, 1, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}}]},
                {"tick": 2, "ops": [{"op": "transform", "entity": "a", "transform": {"translation": [0, 3, 0], "rotation": [0, 0, 0, 1], "scale": [2, 2, 2]}, "duration": 4},
                                    {"op": "model", "entity": "a", "model": "t:m1"}]},
                {"tick": 4, "ops": [{"op": "particle", "entity": "a", "particle": "minecraft:end_rod", "offset": [1, 0, 0], "count": 1, "spread": [0, 0, 0], "speed": 0, "force": false},
                                    {"op": "sound", "sound": "minecraft:x", "category": "player", "volume": 1, "pitch": 1, "offset": [0, 0, 0]}]},
                {"tick": 6, "ops": [{"op": "despawn", "entity": "a"}]},
                {"tick": 7, "ops": [{"op": "spawn", "entity": "a", "model": "t:m0", "transform": {"translation": [0, 0, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}}]}
            ]
        })
    }

    #[test]
    fn playback_maps_to_item_fx_timeline() {
        let l = layers_from_playback(&fxp(), AnchorOpts { yaw: 90.0 });
        let es = l.timeline["entities"].as_array().unwrap();
        assert_eq!(es.len(), 2);
        assert_eq!(es[0]["cancelTick"], 6);
        assert_eq!(es[1]["id"], "a#2");
        assert_eq!(es[1]["cancelTick"], 10);
        assert_eq!(es[0]["yaw"], 90.0);
        assert_eq!(es[0]["brightness"], json!({"block": 15, "sky": 15}));
        assert_eq!(es[0]["updates"][0]["interpolationDuration"], 4);
        assert_eq!(es[0]["updates"][1]["itemModel"], "t:m1");
        // 粒子：服务端估算平移 y = 1 + (3-1)*2/4 = 2；局部 x=1 经 yaw 90 → 世界 z=1
        let p = &l.particles[0];
        assert_eq!(p["tick"], 4);
        let pos = vec3(&p["position"]);
        assert!((pos[0]).abs() < 1e-9 && (pos[1] - 2.0).abs() < 1e-9 && (pos[2] - 1.0).abs() < 1e-9, "{pos:?}");
        assert_eq!(l.sounds.len(), 1);
        assert!(l.notes.iter().any(|n| n.code == "sound"));
    }
}
