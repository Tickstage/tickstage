//! 资源包组装（Minecraft Java 1.21.11，资源包格式 75）与引用闭合检查。
//!
//! 链路：item_model 键 `ns:effect/model` → `assets/ns/items/effect/model.json`
//! → `assets/ns/models/item/effect/model.json` → `assets/ns/textures/item/effect/*.png`；
//! 自定义声音：`ns:effect.name` → `assets/ns/sounds.json` → `assets/ns/sounds/effect/*.ogg`。

use crate::jsonv::*;
use crate::png;
use crate::source::{check_rel_path, Source};
use crate::zip::ZipReader;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const MINECRAFT_VERSION: &str = "1.21.11";
pub const RESOURCE_PACK_FORMAT: i64 = 75;
pub const PROTOCOL_VERSION: i64 = 774;
pub const JAVA_VERSION: i64 = 21;

pub const ALLOWED_PARENTS: &[&str] = &[
    "minecraft:block/block", "minecraft:item/generated", "minecraft:item/handheld",
    "minecraft:block/cube_all", "minecraft:block/cube_column", "minecraft:block/cube_bottom_top", "minecraft:block/cube_top",
];

/// 仅接收继承完整单位立方体的变体。合并源文件的纹理覆盖后还要逐个解析必填变量。
fn cube_textures(parent: &str) -> Option<&'static [&'static str]> {
    match parent {
        "minecraft:block/cube_all" => Some(&["all"]),
        "minecraft:block/cube_column" => Some(&["side", "end"]),
        "minecraft:block/cube_bottom_top" => Some(&["side", "bottom", "top"]),
        "minecraft:block/cube_top" => Some(&["side", "top"]),
        _ => None,
    }
}
const FACES: &[&str] = &["north", "south", "east", "west", "up", "down"];
const DISPLAY_CONTEXTS: &[&str] = &[
    "thirdperson_righthand",
    "thirdperson_lefthand",
    "firstperson_righthand",
    "firstperson_lefthand",
    "gui",
    "head",
    "ground",
    "fixed",
    "on_shelf",
];
const ANGLES: &[f64] = &[-45.0, -22.5, 0.0, 22.5, 45.0];

pub type Files = BTreeMap<String, Vec<u8>>;

/// 模型元数据（预览用）：包围盒（方块单位，已居中）和平均色。
#[derive(Debug, Clone)]
pub struct ModelInfo {
    pub key: String,
    pub size: [f64; 3],
    pub center: [f64; 3],
    pub color: [f64; 3],
}

pub fn pack_mcmeta(description: &str) -> Vec<u8> {
    let v = json!({
        "pack": {
            "description": description,
            "min_format": RESOURCE_PACK_FORMAT,
            "max_format": RESOURCE_PACK_FORMAT
        }
    });
    pretty(&v)
}

pub fn pretty(v: &Value) -> Vec<u8> {
    let mut s = serde_json::to_vec_pretty(v).expect("serialize json");
    s.push(b'\n');
    s
}

fn canonical_parent(p: &str) -> String {
    if p.contains(':') {
        p.to_string()
    } else {
        format!("minecraft:{p}")
    }
}

fn read_file(dir: &Path, rel: &str, p: &str, iss: &mut Issues) -> Option<Vec<u8>> {
    match std::fs::read(dir.join(rel)) {
        Ok(b) => Some(b),
        Err(e) => {
            iss.err("missing_file", p, format!("无法读取 {rel}: {e}"));
            None
        }
    }
}

fn texture_stem(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.trim_end_matches(".png").to_string()
}

/// 将所有源合并为一个资源包的文件表，并返回每个 item_model 的预览信息。
pub fn build_pack(sources: &[Source], description: &str) -> Result<(Files, Vec<ModelInfo>), Issues> {
    let mut iss = Issues::default();
    let mut files: Files = BTreeMap::new();
    let mut infos = Vec::new();
    files.insert("pack.mcmeta".into(), pack_mcmeta(description));
    let mut sounds_json: BTreeMap<String, Map<String, Value>> = BTreeMap::new();

    for (si, src) in sources.iter().enumerate() {
        let sp = if sources.len() > 1 { format!("[{si}]") } else { String::new() };
        let ns = &src.namespace;
        let mut tex_paths: BTreeMap<String, String> = BTreeMap::new(); // stem -> rel path
        for m in &src.models {
            let mp = format!("{sp}{}", m.pointer);
            let Some(raw) = read_file(&src.dir, &m.model, &format!("{mp}/model"), &mut iss) else { continue };
            let model: Value = match serde_json::from_slice(&raw) {
                Ok(v) => v,
                Err(e) => {
                    iss.err("invalid_json", format!("{mp}/model"), format!("{}: {e}", m.model));
                    continue;
                }
            };
            let mut tex_map: BTreeMap<String, String> = BTreeMap::new();
            let fp = format!("{}#", m.model);
            let Some((mut out, bounds)) = check_model(&model, &fp, &mut tex_map, &mut iss) else { continue };
            for (k, v) in &m.textures {
                tex_map.insert(k.clone(), v.clone());
            }
            // 解析贴图：相对路径 → 包内资源位置；#别名保持；minecraft: 原样
            let mut textures_out = Map::new();
            let mut colors = Vec::new();
            for (var, val) in &tex_map {
                if val.starts_with("minecraft:") && studio_item_fx::ResourceLocation::parse(val).is_err() {
                    iss.err("invalid_value", format!("{mp}/textures/{var}"), format!("原版贴图引用不合法：{val}"));
                    continue;
                }
                let resolved = if val.starts_with('#') || val.starts_with("minecraft:") {
                    val.clone()
                } else {
                    let before = iss.errors.len();
                    check_rel_path(val, &format!("{mp}/textures/{var}"), ".png", &mut iss);
                    if iss.errors.len() > before {
                        continue;
                    }
                    let stem = texture_stem(val);
                    if !charset_ok(&stem, "_.-") {
                        iss.err("invalid_value", format!("{mp}/textures/{var}"), format!("贴图文件名 `{stem}` 须为 [a-z0-9_.-]"));
                        continue;
                    }
                    if let Some(prev) = tex_paths.get(&stem) {
                        if prev != val {
                            iss.err(
                                "duplicate_id",
                                format!("{mp}/textures/{var}"),
                                format!("贴图 `{val}` 与 `{prev}` 文件名相同，会在包内冲突"),
                            );
                            continue;
                        }
                    }
                    let entry = format!("assets/{ns}/textures/item/{}/{stem}.png", src.id);
                    if !files.contains_key(&entry) {
                        let Some(bytes) = read_file(&src.dir, val, &format!("{mp}/textures/{var}"), &mut iss) else { continue };
                        match png::inspect(&bytes) {
                            Err(e) => {
                                iss.err("bad_texture", format!("{mp}/textures/{var}"), format!("{val}: {e}"));
                                continue;
                            }
                            Ok(info) => {
                                if info.width != info.height {
                                    iss.err(
                                        "bad_texture",
                                        format!("{mp}/textures/{var}"),
                                        format!("{val}: {}x{} 非正方形（第一阶段不支持动画贴图）", info.width, info.height),
                                    );
                                    continue;
                                }
                                if info.width > 512 {
                                    iss.err("bad_texture", format!("{mp}/textures/{var}"), format!("{val}: 边长超过 512"));
                                    continue;
                                }
                                if !info.width.is_power_of_two() {
                                    iss.warn("texture_size", format!("{mp}/textures/{var}"), format!("{val}: 边长不是 2 的幂"));
                                }
                            }
                        }
                        files.insert(entry.clone(), bytes);
                    }
                    if let Some(c) = files.get(&entry).and_then(|b| png::inspect(b).ok()).and_then(|i| i.average_color) {
                        colors.push(c);
                    }
                    tex_paths.insert(stem.clone(), val.clone());
                    format!("{ns}:item/{}/{stem}", src.id)
                };
                textures_out.insert(var.clone(), Value::String(resolved));
            }
            check_texture_refs(&out, &textures_out, &format!("{mp}/model"), &mut iss);
            if !textures_out.is_empty() {
                out.insert("textures".into(), Value::Object(textures_out));
            }
            let model_loc = format!("{ns}:item/{}/{}", src.id, m.id);
            files.insert(format!("assets/{ns}/models/item/{}/{}.json", src.id, m.id), pretty(&Value::Object(out)));
            files.insert(
                format!("assets/{ns}/items/{}/{}.json", src.id, m.id),
                pretty(&json!({ "model": { "type": "minecraft:model", "model": model_loc } })),
            );
            let color = m.preview_color.unwrap_or_else(|| {
                if colors.is_empty() {
                    [0.8, 0.8, 0.8]
                } else {
                    let n = colors.len() as f64;
                    [0, 1, 2].map(|k| colors.iter().map(|c| c[k]).sum::<f64>() / n)
                }
            });
            infos.push(ModelInfo { key: src.item_model_key(&m.id), size: bounds.0, center: bounds.1, color });
        }

        for cs in &src.custom_sounds {
            let cp = format!("{sp}{}", cs.pointer);
            let mut entries = Vec::new();
            for (j, f) in cs.files.iter().enumerate() {
                let Some(bytes) = read_file(&src.dir, f, &format!("{cp}/files/{j}"), &mut iss) else { continue };
                if bytes.len() < 64 || &bytes[..4] != b"OggS" || !bytes.windows(6).take(256).any(|w| w == b"vorbis") {
                    iss.err("bad_sound", format!("{cp}/files/{j}"), format!("{f}: 不是 Ogg Vorbis 文件"));
                    continue;
                }
                let stem = f.rsplit('/').next().unwrap_or(f).trim_end_matches(".ogg").to_string();
                if !charset_ok(&stem, "_.-") {
                    iss.err("invalid_value", format!("{cp}/files/{j}"), "声音文件名须为 [a-z0-9_.-]");
                    continue;
                }
                let entry = format!("assets/{ns}/sounds/{}/{stem}.ogg", src.id);
                if files.get(&entry).is_some_and(|b| b != &bytes) {
                    iss.err("duplicate_id", format!("{cp}/files/{j}"), format!("{f}: 与已有声音文件名冲突"));
                    continue;
                }
                files.insert(entry, bytes);
                entries.push(json!({ "name": format!("{ns}:{}/{stem}", src.id), "stream": cs.stream }));
            }
            sounds_json
                .entry(ns.clone())
                .or_default()
                .insert(format!("{}.{}", src.id, cs.name), json!({ "sounds": entries }));
        }
    }
    for (ns, map) in sounds_json {
        files.insert(format!("assets/{ns}/sounds.json"), pretty(&Value::Object(map)));
    }
    // 多源合并时的 item_model 冲突
    let mut seen = BTreeSet::new();
    for i in &infos {
        if !seen.insert(i.key.clone()) {
            iss.err("duplicate_id", "", format!("item_model `{}` 在多个源中重复", i.key));
        }
    }
    if iss.ok() {
        Ok((files, infos))
    } else {
        Err(iss)
    }
}

/// 校验模型 JSON；返回去掉编辑器元数据后的对象和包围盒（尺寸, 中心，方块单位，以模型中心 8,8,8 为原点）。
/// (尺寸, 中心)
type Bounds = ([f64; 3], [f64; 3]);

fn check_model(v: &Value, fp: &str, tex_map: &mut BTreeMap<String, String>, iss: &mut Issues) -> Option<(Map<String, Value>, Bounds)> {
    let mut o = obj(v, fp, iss)?;
    let mut out = Map::new();
    let parent = o.opt_str("parent", iss).map(canonical_parent);
    if let Some(p) = &parent {
        if !ALLOWED_PARENTS.contains(&p.as_str()) {
            iss.err("invalid_value", o.p("parent"), format!("parent `{p}` 不在允许列表 {ALLOWED_PARENTS:?}"));
        }
        out.insert("parent".into(), Value::String(p.clone()));
    }
    if let Some(t) = o.get("textures") {
        if let Some(to) = obj(t, &o.p("textures"), iss) {
            for (k, val) in to.map {
                if let Some(s) = as_str(val, &ptr(&o.p("textures"), k), iss) {
                    tex_map.insert(k.clone(), s.to_string());
                }
            }
        }
    }
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut has_elements = false;
    if let Some(arr) = o.opt_arr("elements", 512, iss) {
        let ep = o.p("elements");
        let mut els = Vec::new();
        for (i, e) in arr.iter().enumerate() {
            let p = ptr_i(&ep, i);
            let Some(mut eo) = obj(e, &p, iss) else { continue };
            let from = eo.req_vec3("from", -16.0, 32.0, iss);
            let to = eo.req_vec3("to", -16.0, 32.0, iss);
            let mut el = Map::new();
            if let (Some(f), Some(t)) = (from, to) {
                for k in 0..3 {
                    if f[k] > t[k] {
                        iss.err("invalid_order", eo.p("to"), "to 的每个分量须 ≥ from");
                    }
                    lo[k] = lo[k].min(f[k]);
                    hi[k] = hi[k].max(t[k]);
                }
                el.insert("from".into(), vec_json(&f));
                el.insert("to".into(), vec_json(&t));
            }
            if let Some(r) = eo.get("rotation") {
                let rp = eo.p("rotation");
                if let Some(mut ro) = obj(r, &rp, iss) {
                    let origin = ro.req_vec3("origin", -16.0, 32.0, iss);
                    let axis = ro.req_str("axis", iss);
                    if axis.is_some_and(|a| !["x", "y", "z"].contains(&a)) {
                        iss.err("invalid_value", ro.p("axis"), "axis 只能是 x|y|z");
                    }
                    let angle = ro.req_num("angle", -45.0, 45.0, iss);
                    if angle.is_some_and(|a| !ANGLES.contains(&a)) {
                        iss.err("invalid_value", ro.p("angle"), "angle 只能是 -45/-22.5/0/22.5/45（与原版 1.21.11 模型一致）");
                    }
                    let rescale = ro.opt_bool("rescale", iss).flatten();
                    ro.finish(iss);
                    let mut rm = Map::new();
                    if let Some(o) = origin {
                        rm.insert("origin".into(), vec_json(&o));
                    }
                    rm.insert("axis".into(), json!(axis.unwrap_or("y")));
                    rm.insert("angle".into(), num(angle.unwrap_or(0.0)));
                    if let Some(rs) = rescale {
                        rm.insert("rescale".into(), json!(rs));
                    }
                    el.insert("rotation".into(), Value::Object(rm));
                }
            }
            if let Some(s) = eo.opt_bool("shade", iss).flatten() {
                el.insert("shade".into(), json!(s));
            }
            let fp2 = eo.p("faces");
            if let Some(fv) = eo.req("faces", iss) {
                if let Some(fo) = obj(fv, &fp2, iss) {
                    let mut faces = Map::new();
                    for (dir, face) in fo.map {
                        let dp = ptr(&fp2, dir);
                        if !FACES.contains(&dir.as_str()) {
                            iss.err("invalid_value", dp.clone(), format!("未知面 `{dir}`"));
                            continue;
                        }
                        let Some(mut fo2) = obj(face, &dp, iss) else { continue };
                        let mut fm = Map::new();
                        if let Some(uv) = fo2.get("uv") {
                            if let Some(uv) = as_vec::<4>(uv, &fo2.p("uv"), 0.0, 16.0, iss) {
                                fm.insert("uv".into(), vec_json(&uv));
                            }
                        }
                        if let Some(t) = fo2.req_str("texture", iss) {
                            if !t.starts_with('#') || t.len() < 2 {
                                iss.err("invalid_value", fo2.p("texture"), "面贴图须为 #变量");
                            }
                            fm.insert("texture".into(), json!(t));
                        }
                        if let Some(c) = fo2.opt_str("cullface", iss) {
                            if !FACES.contains(&c) {
                                iss.err("invalid_value", fo2.p("cullface"), "cullface 须为六个方向之一");
                            }
                            fm.insert("cullface".into(), json!(c));
                        }
                        if let Some(r) = fo2.opt_int("rotation", 0, 270, iss).flatten() {
                            if r % 90 != 0 {
                                iss.err("invalid_value", fo2.p("rotation"), "面 rotation 只能是 0/90/180/270");
                            }
                            fm.insert("rotation".into(), json!(r));
                        }
                        if let Some(t) = fo2.opt_int("tintindex", -1, 255, iss).flatten() {
                            fm.insert("tintindex".into(), json!(t));
                        }
                        fo2.finish(iss);
                        faces.insert(dir.clone(), Value::Object(fm));
                    }
                    if faces.is_empty() {
                        iss.err("out_of_range", fp2.clone(), "元素至少需要一个面");
                    }
                    el.insert("faces".into(), Value::Object(faces));
                }
            }
            eo.finish(iss);
            els.push(Value::Object(el));
            has_elements = true;
        }
        out.insert("elements".into(), Value::Array(els));
    }
    let is_generated = parent.as_deref().is_some_and(|p| p.starts_with("minecraft:item/"));
    if parent.as_deref().and_then(cube_textures).is_some() {
        if out.contains_key("elements") {
            iss.err("invalid_value", format!("{fp}/elements"), "立方体父模型必须继承其几何，不能覆盖 elements");
        }
        lo = [0.0; 3];
        hi = [16.0; 3];
    } else if is_generated {
        if has_elements {
            iss.err("invalid_value", fp, "parent 为 item/generated|handheld 时不能有 elements");
        }
        if !tex_map.contains_key("layer0") {
            iss.err("missing_field", format!("{fp}/textures"), "item/generated 需要 textures.layer0");
        }
        lo = [0.0, 0.0, 7.5];
        hi = [16.0, 16.0, 8.5];
    } else if !has_elements && parent.is_none() {
        iss.err("missing_field", format!("{fp}/elements"), "模型既无 parent 也无 elements");
    }
    if let Some(d) = o.get("display") {
        let dp = o.p("display");
        if let Some(dobj) = obj(d, &dp, iss) {
            let mut dm = Map::new();
            for (ctx, val) in dobj.map {
                let cp = ptr(&dp, ctx);
                if !DISPLAY_CONTEXTS.contains(&ctx.as_str()) {
                    iss.err("invalid_value", cp.clone(), format!("未知 display 上下文 `{ctx}`"));
                    continue;
                }
                let Some(mut co) = obj(val, &cp, iss) else { continue };
                let mut cm = Map::new();
                for (k, lim) in [("rotation", 360.0), ("translation", 80.0), ("scale", 4.0)] {
                    if let Some(v) = co.opt_vec3(k, -lim, lim, iss).flatten() {
                        cm.insert(k.into(), vec_json(&v));
                    }
                }
                co.finish(iss);
                dm.insert(ctx.clone(), Value::Object(cm));
            }
            out.insert("display".into(), Value::Object(dm));
        }
    }
    if let Some(b) = o.opt_bool("ambientocclusion", iss).flatten() {
        out.insert("ambientocclusion".into(), json!(b));
    }
    if let Some(g) = o.opt_str("gui_light", iss) {
        if g != "front" && g != "side" {
            iss.err("invalid_value", o.p("gui_light"), "gui_light 只能是 front|side");
        }
        out.insert("gui_light".into(), json!(g));
    }
    if let Some(ts) = o.get("texture_size") {
        if ts != &json!([16, 16]) {
            iss.err(
                "invalid_value",
                o.p("texture_size"),
                "原版不读取 texture_size，UV 必须按 16×16 空间书写（否则贴图会错位）",
            );
        }
    }
    // 编辑器元数据：不影响渲染，剥离
    o.mark("credit");
    o.mark("groups");
    o.finish(iss);
    let size = [0, 1, 2].map(|k| if hi[k] > lo[k] { (hi[k] - lo[k]) / 16.0 } else { 1.0 });
    let center = [0, 1, 2].map(|k| if hi[k] > lo[k] { ((hi[k] + lo[k]) / 2.0 - 8.0) / 16.0 } else { 0.0 });
    Some((out, (size, center)))
}

fn check_texture_refs(model: &Map<String, Value>, textures: &Map<String, Value>, p: &str, iss: &mut Issues) {
    let resolve = |var: &str| -> bool {
        let mut cur = var.to_string();
        for _ in 0..16 {
            match textures.get(&cur).and_then(Value::as_str) {
                Some(next) if next.starts_with('#') => cur = next[1..].to_string(),
                Some(_) => return true,
                None => return false,
            }
        }
        false
    };
    let mut vars = BTreeSet::new();
    if let Some(required) = model.get("parent").and_then(Value::as_str).and_then(cube_textures) {
        vars.extend(required.iter().map(|v| v.to_string()));
        for dir in FACES {
            if textures.contains_key(*dir) {
                iss.err("invalid_value", p, format!("立方体模板不能覆盖继承的面变量 #{dir}"));
            }
        }
    }
    if let Some(Value::Array(els)) = model.get("elements") {
        for e in els {
            if let Some(Value::Object(faces)) = e.get("faces") {
                for f in faces.values() {
                    if let Some(t) = f.get("texture").and_then(Value::as_str) {
                        vars.insert(t.trim_start_matches('#').to_string());
                    }
                }
            }
        }
    }
    for v in vars {
        if !resolve(&v) {
            iss.err("unknown_reference", p, format!("面引用的贴图变量 #{v} 未定义"));
        }
    }
}

/// 原版客户端资源（只读）：用于离线校验 parent / 贴图 / 声音键是否存在于 1.21.11。
#[derive(Default)]
pub struct Vanilla {
    pub version: Option<String>,
    pub resource_major: Option<i64>,
    pub entries: BTreeSet<String>,
    pub sounds: Option<BTreeSet<String>>,
}

impl Vanilla {
    pub fn from_client_jar(path: &Path) -> Result<Vanilla, String> {
        let data = std::fs::read(path).map_err(|e| format!("无法读取本机资源 ZIP：{e}"))?;
        let z = ZipReader::open(&data)?;
        let mut v = Vanilla::default();
        if let Some(vj) = z.read_name("version.json")? {
            let j: Value = serde_json::from_slice(&vj).map_err(|e| format!("version.json: {e}"))?;
            v.version = j["id"].as_str().map(str::to_string);
            v.resource_major = j["pack_version"]["resource_major"].as_i64();
        }
        v.entries = z.entries.iter().filter(|e| e.name.starts_with("assets/minecraft/")).map(|e| e.name.clone()).collect();
        Ok(v)
    }
    pub fn load_sounds(&mut self, sounds_json: &Path) -> Result<(), String> {
        let data = std::fs::read(sounds_json).map_err(|e| format!("无法读取本机 sounds.json：{e}"))?;
        let j: Value = serde_json::from_slice(&data).map_err(|e| format!("sounds.json: {e}"))?;
        let keys = j.as_object().ok_or("sounds.json 不是对象")?.keys().map(|k| format!("minecraft:{k}")).collect();
        self.sounds = Some(keys);
        Ok(())
    }
    fn has_model(&self, loc: &str) -> bool {
        let path = loc.trim_start_matches("minecraft:");
        self.entries.contains(&format!("assets/minecraft/models/{path}.json"))
    }
    fn has_texture(&self, loc: &str) -> bool {
        let path = loc.trim_start_matches("minecraft:");
        self.entries.contains(&format!("assets/minecraft/textures/{path}.png"))
    }
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Closure {
    /// 引用了原版资源但未提供客户端 jar 时无法确认的条目（不算通过）。
    pub unverified_vanilla: Vec<String>,
    pub orphans: Vec<String>,
    pub item_models: Vec<String>,
    pub custom_sounds: Vec<String>,
}

fn loc_to_path(loc: &str, kind: &str, ext: &str) -> Option<String> {
    let (ns, path) = loc.split_once(':')?;
    Some(format!("assets/{ns}/{kind}/{path}{ext}"))
}

#[allow(clippy::too_many_arguments)]
fn walk_model(
    files: &Files,
    vanilla: Option<&Vanilla>,
    loc: &str,
    from: &str,
    depth: usize,
    iss: &mut Issues,
    referenced: &mut BTreeSet<String>,
    c: &mut Closure,
) {
    if depth > 8 {
        iss.err("unknown_reference", from, "模型 parent 链过深");
        return;
    }
    let Some(path) = loc_to_path(loc, "models", ".json") else {
        iss.err("unknown_reference", from, format!("非法模型位置 `{loc}`"));
        return;
    };
    if let Some(bytes) = files.get(&path) {
        referenced.insert(path.clone());
        let Ok(m) = serde_json::from_slice::<Value>(bytes) else {
            iss.err("invalid_json", path.clone(), "模型不是合法 JSON");
            return;
        };
        if let Some(p) = m.get("parent").and_then(Value::as_str) {
            walk_model(files, vanilla, &canonical_parent(p), &path, depth + 1, iss, referenced, c);
        }
        if let Some(Value::Object(t)) = m.get("textures") {
            for (var, v) in t {
                let Some(v) = v.as_str().or_else(|| v.get("sprite").and_then(Value::as_str)) else { continue };
                if v.starts_with('#') {
                    continue;
                }
                let loc = canonical_parent(v);
                let tp = loc_to_path(&loc, "textures", ".png").unwrap_or_default();
                if files.contains_key(&tp) {
                    referenced.insert(tp.clone());
                    let mcmeta = format!("{tp}.mcmeta");
                    if files.contains_key(&mcmeta) {
                        referenced.insert(mcmeta);
                    }
                } else if loc.starts_with("minecraft:") {
                    match vanilla {
                        Some(van) if van.has_texture(&loc) => {}
                        Some(_) => iss.err("unknown_reference", format!("{path}#textures/{var}"), format!("原版 1.21.11 不存在贴图 `{loc}`")),
                        None => c.unverified_vanilla.push(format!("texture {loc}")),
                    }
                } else {
                    iss.err("missing_file", format!("{path}#textures/{var}"), format!("贴图 `{loc}` 不在包内（{tp}）"));
                }
            }
        }
    } else if loc.starts_with("minecraft:") {
        match vanilla {
            Some(van) if van.has_model(loc) => {}
            Some(_) => iss.err("unknown_reference", from, format!("原版 1.21.11 不存在模型 `{loc}`")),
            None => c.unverified_vanilla.push(format!("model {loc}")),
        }
    } else {
        iss.err("missing_file", from, format!("模型 `{loc}` 不在包内（{path}）"));
    }
}

/// 物品模型定义（1.21.11 `items/*.json` 的 `model` 节点）里引用的全部模型位置：
/// `model` / `special.base` 直接引用；`composite`、`condition`、`select`、`range_dispatch` 递归到各分支。
fn item_node_models(v: &Value, depth: usize, out: &mut Vec<String>) -> Result<(), String> {
    if depth > 32 {
        return Err("物品模型定义嵌套过深".into());
    }
    let Some(o) = v.as_object() else { return Err("物品模型节点须为对象".into()) };
    let ty = o.get("type").and_then(Value::as_str).ok_or("物品模型节点缺少 type")?;
    let mut child = |c: &Value| item_node_models(c, depth + 1, out);
    match ty.strip_prefix("minecraft:").unwrap_or(ty) {
        "model" => {
            let m = o.get("model").and_then(Value::as_str).ok_or("minecraft:model 缺少 model")?;
            out.push(m.to_string());
        }
        "special" => {
            let m = o.get("base").and_then(Value::as_str).ok_or("minecraft:special 缺少 base")?;
            out.push(m.to_string());
        }
        "composite" => {
            for c in o.get("models").and_then(Value::as_array).ok_or("composite 缺少 models")? {
                child(c)?;
            }
        }
        "condition" => {
            for k in ["on_true", "on_false"] {
                child(o.get(k).ok_or(format!("condition 缺少 {k}"))?)?;
            }
        }
        "select" => {
            for case in o.get("cases").and_then(Value::as_array).into_iter().flatten() {
                child(case.get("model").ok_or("select 分支缺少 model")?)?;
            }
            if let Some(f) = o.get("fallback") {
                child(f)?;
            }
        }
        "range_dispatch" => {
            for e in o.get("entries").and_then(Value::as_array).into_iter().flatten() {
                child(e.get("model").ok_or("range_dispatch 项缺少 model")?)?;
            }
            if let Some(f) = o.get("fallback") {
                child(f)?;
            }
        }
        "empty" | "bundle/selected_item" => {}
        other => return Err(format!("未知物品模型类型 `{other}`")),
    }
    Ok(())
}

/// 对最终 ZIP 的文件表做独立的引用闭合检查（不依赖构建期数据结构）。
pub fn check_closure(
    files: &Files,
    item_models: &BTreeSet<String>,
    sounds: &BTreeSet<String>,
    vanilla: Option<&Vanilla>,
    iss: &mut Issues,
) -> Closure {
    let mut c = Closure::default();
    let mut referenced: BTreeSet<String> = BTreeSet::new();
    referenced.insert("pack.mcmeta".into());
    referenced.insert("pack.png".into());

    for name in files.keys() {
        let ok = name.split('/').all(|s| !s.is_empty() && s != "..")
            && name.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || "_.-/".contains(ch));
        if !ok {
            iss.err("bad_path", name.clone(), "资源包路径只能包含 [a-z0-9_.-/]");
        }
    }
    match files.get("pack.mcmeta").map(|b| serde_json::from_slice::<Value>(b)) {
        None => iss.err("missing_file", "pack.mcmeta", "缺少 pack.mcmeta"),
        Some(Err(e)) => iss.err("invalid_json", "pack.mcmeta", e.to_string()),
        Some(Ok(m)) => {
            let major = |v: &Value| v.as_i64().or_else(|| v.get(0).and_then(Value::as_i64));
            let min = major(&m["pack"]["min_format"]);
            let max = major(&m["pack"]["max_format"]);
            match (min, max) {
                (Some(a), Some(b)) if a <= RESOURCE_PACK_FORMAT && RESOURCE_PACK_FORMAT <= b => {}
                _ => iss.err(
                    "version_mismatch",
                    "pack.mcmeta",
                    format!("min_format/max_format 未覆盖 1.21.11 的资源包格式 {RESOURCE_PACK_FORMAT}"),
                ),
            }
            if let Some(van) = vanilla {
                if let Some(major) = van.resource_major {
                    if !(min.unwrap_or(i64::MAX) <= major && major <= max.unwrap_or(i64::MIN)) {
                        iss.err(
                            "version_mismatch",
                            "pack.mcmeta",
                            format!("客户端 jar {:?} 的资源包主版本 {major} 不在包声明范围内", van.version),
                        );
                    }
                }
            }
        }
    }

    for key in item_models {
        let Some(path) = loc_to_path(key, "items", ".json") else {
            iss.err("unknown_reference", key.clone(), "非法 item_model 键");
            continue;
        };
        let Some(bytes) = files.get(&path) else {
            iss.err("missing_file", key.clone(), format!("item_model `{key}` 缺少物品模型定义 {path}"));
            continue;
        };
        referenced.insert(path.clone());
        c.item_models.push(key.clone());
        match serde_json::from_slice::<Value>(bytes) {
            Ok(def) if def["model"].is_object() => {
                let mut models = Vec::new();
                if let Err(e) = item_node_models(&def["model"], 0, &mut models) {
                    iss.err("invalid_value", path.clone(), e);
                }
                if models.is_empty() {
                    iss.err("invalid_value", path.clone(), "物品模型定义没有引用任何模型");
                }
                for m in models {
                    walk_model(files, vanilla, &canonical_parent(&m), &path, 0, iss, &mut referenced, &mut c);
                }
            }
            Ok(_) => iss.err("invalid_value", path.clone(), "物品模型定义须为 {\"model\":{\"type\":…}}"),
            Err(e) => iss.err("invalid_json", path.clone(), e.to_string()),
        }
    }

    let mut sound_defs: BTreeMap<String, Value> = BTreeMap::new();
    for (name, bytes) in files {
        if let Some(ns) = name.strip_prefix("assets/").and_then(|r| r.strip_suffix("/sounds.json")) {
            referenced.insert(name.clone());
            match serde_json::from_slice::<Value>(bytes) {
                Ok(Value::Object(m)) => {
                    for (k, v) in m {
                        sound_defs.insert(format!("{ns}:{k}"), v);
                    }
                }
                _ => iss.err("invalid_json", name.clone(), "sounds.json 须为对象"),
            }
        }
    }
    for key in sounds {
        if key.starts_with("minecraft:") {
            match vanilla.and_then(|v| v.sounds.as_ref()) {
                Some(set) if set.contains(key) => {}
                Some(_) => iss.err("unknown_reference", key.clone(), format!("原版 1.21.11 不存在声音事件 `{key}`")),
                None => c.unverified_vanilla.push(format!("sound {key}")),
            }
            continue;
        }
        let Some(def) = sound_defs.get(key) else {
            iss.err("missing_file", key.clone(), format!("自定义声音 `{key}` 不在 sounds.json 中"));
            continue;
        };
        c.custom_sounds.push(key.clone());
        for s in def["sounds"].as_array().into_iter().flatten() {
            let n = s.as_str().or_else(|| s["name"].as_str()).unwrap_or("");
            let p = loc_to_path(&canonical_parent(n), "sounds", ".ogg").unwrap_or_default();
            if files.contains_key(&p) {
                referenced.insert(p);
            } else {
                iss.err("missing_file", key.clone(), format!("声音文件 {p} 不在包内"));
            }
        }
    }
    for name in files.keys() {
        if !referenced.contains(name) {
            c.orphans.push(name.clone());
        }
    }
    if !c.orphans.is_empty() {
        iss.warn("orphan_files", "", format!("包内有 {} 个未被引用的文件: {:?}", c.orphans.len(), c.orphans));
    }
    c.unverified_vanilla.sort();
    c.unverified_vanilla.dedup();
    c
}
