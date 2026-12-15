//! 模型数据结构与 `.bbmodel` 读取。
//!
//! 坐标保持 bbmodel 原始像素单位（1 格 = 16 像素，Y 向上）；换算到方块在采样时完成。

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::anim::{self, Animation};
use crate::diag::{Diagnostic, Diagnostics, LoadError, Severity};
use crate::math::Vec3;
use crate::texture::{self, Blend, FrameOrderType, RenderMode, Texture};

/// 单个模型最多读取的元素/骨骼/动画数，超出部分丢弃并报错，防止恶意输入耗尽内存。
pub mod limits {
    pub const MAX_ELEMENTS: usize = 16_384;
    pub const MAX_BONES: usize = 4_096;
    pub const MAX_MESH_VERTICES: usize = 4_096;
    pub const MAX_ANIMATIONS: usize = 512;
    pub const MAX_KEYFRAMES_PER_CHANNEL: usize = 4_096;
    pub const MAX_TEXTURES: usize = 64;
    pub const MAX_OUTLINER_DEPTH: usize = 128;
}

/// 面方向，顺序固定：north(-Z), east(+X), south(+Z), west(-X), up(+Y), down(-Y)。
pub const FACE_NAMES: [&str; 6] = ["north", "east", "south", "west", "up", "down"];

#[derive(Debug, Clone)]
pub struct Bone {
    pub name: String,
    pub uuid: String,
    pub parent: Option<usize>,
    /// 旋转/缩放中心（像素，模型绝对坐标）。
    pub origin: Vec3,
    /// 静态欧拉角（度，ZYX 顺序）。
    pub rotation: Vec3,
    /// 文件中的初始可见性。
    pub visible: bool,
    pub children: Vec<usize>,
    pub elements: Vec<usize>,
    pub locators: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubeFace {
    /// `[x0, y0, x1, y1]`，像素，贴图 UV 空间（单帧），左上原点。
    pub uv: [f32; 4],
    /// 顺时针 90° 的次数（0..=3）。
    pub rotation: u8,
    /// 材质槽（`Model::textures` 下标）。`None` 为无贴图（纯色白）。
    pub texture: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct CubeShape {
    pub from: Vec3,
    pub to: Vec3,
    pub inflate: f32,
    /// 按 [`FACE_NAMES`] 顺序；`None` 表示该面不绘制。
    pub faces: [Option<CubeFace>; 6],
}

#[derive(Debug, Clone)]
pub struct MeshFace {
    /// 3 或 4 个顶点下标（已排序成环）。
    pub vertices: Vec<usize>,
    /// 与 `vertices` 一一对应的 UV（像素）。
    pub uvs: Vec<[f32; 2]>,
    pub texture: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct MeshShape {
    /// 相对元素 `origin` 的顶点（像素）。
    pub vertices: Vec<Vec3>,
    pub faces: Vec<MeshFace>,
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Shape {
    Cube(CubeShape),
    Mesh(MeshShape),
}

#[derive(Debug, Clone)]
pub struct Element {
    pub name: String,
    pub uuid: String,
    pub bone: Option<usize>,
    /// 元素自身旋转中心（像素）。
    pub origin: Vec3,
    pub rotation: Vec3,
    pub visible: bool,
    pub shape: Shape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocatorKind {
    Locator,
    NullObject,
}

/// 挂点（locator / null_object）。
#[derive(Debug, Clone)]
pub struct Locator {
    pub name: String,
    pub uuid: String,
    pub kind: LocatorKind,
    pub bone: Option<usize>,
    /// 像素，模型绝对坐标。
    pub position: Vec3,
    pub rotation: Vec3,
}

#[derive(Debug, Clone)]
pub struct Model {
    pub name: String,
    pub format_version: String,
    pub model_format: String,
    /// 项目默认 UV 尺寸（贴图未声明 uv_width/uv_height 时使用）。
    pub resolution: [f32; 2],
    pub bones: Vec<Bone>,
    /// 无父骨骼的骨骼。
    pub root_bones: Vec<usize>,
    pub elements: Vec<Element>,
    pub locators: Vec<Locator>,
    pub textures: Vec<Texture>,
    pub animations: Vec<Animation>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Model {
    /// 读取 `.bbmodel` 文本。仅当输入不是 JSON 对象时返回错误；其他问题进入 [`Model::diagnostics`]。
    pub fn from_bbmodel_str(src: &str) -> Result<Model, LoadError> {
        let v: Value = serde_json::from_str(src).map_err(|e| LoadError { message: format!("JSON 无效：{e}") })?;
        Self::from_bbmodel_value(&v)
    }

    pub fn from_bbmodel_value(v: &Value) -> Result<Model, LoadError> {
        let obj = v.as_object().ok_or_else(|| LoadError { message: "顶层不是对象".into() })?;
        Ok(Loader::default().load(obj))
    }

    pub fn load_file(path: impl AsRef<std::path::Path>) -> Result<Model, LoadError> {
        let p = path.as_ref();
        let s = std::fs::read_to_string(p).map_err(|e| LoadError { message: format!("{}: {e}", p.display()) })?;
        Self::from_bbmodel_str(&s)
    }

    pub fn bone_index(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }
    pub fn locator_index(&self, name: &str) -> Option<usize> {
        self.locators.iter().position(|l| l.name == name)
    }
    pub fn animation_index(&self, name: &str) -> Option<usize> {
        self.animations.iter().position(|a| a.name == name)
    }

    /// `bone` 是否为 `ancestor` 本身或其后代。
    pub fn is_descendant(&self, bone: usize, ancestor: usize) -> bool {
        let mut cur = Some(bone);
        while let Some(b) = cur {
            if b == ancestor {
                return true;
            }
            cur = self.bones[b].parent;
        }
        false
    }

    pub fn diagnostics_at_least(&self, s: Severity) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(move |d| d.severity >= s)
    }
}

// ---------------------------------------------------------------- JSON 辅助

pub(crate) fn num(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => n.as_f64().map(|x| x as f32).filter(|x| x.is_finite()),
        Value::String(s) => s.trim().parse::<f32>().ok().filter(|x| x.is_finite()),
        _ => None,
    }
}

pub(crate) fn vec3_of(v: Option<&Value>, default: Vec3, d: &mut Diagnostics, path: &str) -> Vec3 {
    match v {
        None | Some(Value::Null) => default,
        Some(Value::Array(a)) if a.len() >= 3 => {
            let mut out = default;
            for (i, o) in out.iter_mut().enumerate() {
                match num(&a[i]) {
                    Some(x) => *o = x,
                    None => d.warn("bad_number", format!("{path}[{i}]"), "不是有限数，使用默认值"),
                }
            }
            out
        }
        Some(_) => {
            d.warn("bad_vector", path, "应为 3 元数组，使用默认值");
            default
        }
    }
}

fn str_of<'a>(o: &'a Map<String, Value>, k: &str) -> &'a str {
    o.get(k).and_then(Value::as_str).unwrap_or("")
}

fn bool_of(o: &Map<String, Value>, k: &str, default: bool) -> bool {
    o.get(k).and_then(Value::as_bool).unwrap_or(default)
}

// ---------------------------------------------------------------- 读取器

#[derive(Default)]
struct Loader {
    d: Diagnostics,
}

enum ElemRef {
    Element(usize),
    Locator(usize),
}

impl Loader {
    fn load(mut self, root: &Map<String, Value>) -> Model {
        let meta = root.get("meta").and_then(Value::as_object);
        let format_version = meta.map(|m| str_of(m, "format_version")).unwrap_or("").to_string();
        let model_format = meta.map(|m| str_of(m, "model_format")).unwrap_or("").to_string();
        let global_box_uv = meta.map(|m| bool_of(m, "box_uv", false)).unwrap_or(false);
        if format_version.is_empty() {
            self.d.warn("missing_format_version", "meta.format_version", "缺少格式版本，按 4.x 处理");
        } else if let Some(major) = format_version.split('.').next().and_then(|s| s.parse::<u32>().ok()) {
            if major > 5 {
                self.d.warn("newer_format", "meta.format_version", format!("格式 {format_version} 高于已验证的 5.x，按 5.x 尽力读取"));
            }
        }
        if model_format == "java_block" {
            self.d.info("java_block_coords", "meta.model_format", "java_block 模型坐标为 0..16，未做 -8 居中偏移");
        }

        let res = root.get("resolution").and_then(Value::as_object);
        let resolution = [
            res.and_then(|r| r.get("width")).and_then(num).filter(|x| *x > 0.0).unwrap_or(16.0),
            res.and_then(|r| r.get("height")).and_then(num).filter(|x| *x > 0.0).unwrap_or(16.0),
        ];

        let textures = self.load_textures(root.get("textures"), resolution);
        let tex_lookup = TexLookup::new(&textures);

        // 元素
        let mut elements = Vec::new();
        let mut locators = Vec::new();
        let mut by_uuid: HashMap<String, ElemRef> = HashMap::new();
        if let Some(arr) = root.get("elements").and_then(Value::as_array) {
            for (i, ev) in arr.iter().enumerate() {
                let path = format!("elements[{i}]");
                if elements.len() + locators.len() >= limits::MAX_ELEMENTS {
                    self.d.error("limit_exceeded", &path, format!("元素超过 {} 个，其余丢弃", limits::MAX_ELEMENTS));
                    break;
                }
                let Some(eo) = ev.as_object() else {
                    self.d.error("bad_element", &path, "元素不是对象，已丢弃");
                    continue;
                };
                let uuid = str_of(eo, "uuid").to_string();
                let ty = eo.get("type").and_then(Value::as_str).unwrap_or("cube");
                let r = match ty {
                    "cube" => self.load_cube(eo, &path, global_box_uv, &tex_lookup).map(|e| {
                        elements.push(e);
                        ElemRef::Element(elements.len() - 1)
                    }),
                    "mesh" => self.load_mesh(eo, &path, &tex_lookup).map(|e| {
                        elements.push(e);
                        ElemRef::Element(elements.len() - 1)
                    }),
                    "locator" | "null_object" => {
                        let kind = if ty == "locator" { LocatorKind::Locator } else { LocatorKind::NullObject };
                        let pos_key = if eo.contains_key("position") { "position" } else { "from" };
                        let position = vec3_of(eo.get(pos_key), [0.0; 3], &mut self.d, &format!("{path}.{pos_key}"));
                        let rotation = vec3_of(eo.get("rotation"), [0.0; 3], &mut self.d, &format!("{path}.rotation"));
                        if bool_of(eo, "ignore_inherited_scale", false) {
                            self.d.warn("unsupported_field", format!("{path}.ignore_inherited_scale"), "挂点 ignore_inherited_scale 不支持，仍继承父骨骼缩放");
                        }
                        locators.push(Locator {
                            name: str_of(eo, "name").to_string(),
                            uuid: uuid.clone(),
                            kind,
                            bone: None,
                            position,
                            rotation,
                        });
                        Some(ElemRef::Locator(locators.len() - 1))
                    }
                    other => {
                        self.d.error(
                            "unsupported_element_type",
                            &path,
                            format!("元素类型 `{other}`（{}）不支持，已丢弃", str_of(eo, "name")),
                        );
                        None
                    }
                };
                if let Some(r) = r {
                    if uuid.is_empty() {
                        self.d.warn("missing_uuid", &path, "元素缺少 uuid，无法被 outliner 引用，挂在根下");
                    } else if by_uuid.insert(uuid, r).is_some() {
                        self.d.warn("duplicate_uuid", &path, "uuid 重复，outliner 只能引用后者");
                    }
                }
            }
        }

        // 骨骼（outliner + 5.x groups）
        let mut groups: HashMap<String, &Map<String, Value>> = HashMap::new();
        if let Some(arr) = root.get("groups").and_then(Value::as_array) {
            for (i, g) in arr.iter().enumerate() {
                match g.as_object() {
                    Some(go) if !str_of(go, "uuid").is_empty() => {
                        groups.insert(str_of(go, "uuid").to_string(), go);
                    }
                    _ => self.d.warn("bad_group", format!("groups[{i}]"), "分组缺少 uuid，已忽略"),
                }
            }
        }
        let mut b = BoneBuilder {
            bones: Vec::new(),
            roots: Vec::new(),
            placed: vec![false; elements.len()],
            placed_loc: vec![false; locators.len()],
            groups: &groups,
            by_uuid: &by_uuid,
            elements: &mut elements,
            locators: &mut locators,
            d: &mut self.d,
        };
        match root.get("outliner") {
            Some(Value::Array(arr)) => {
                for (i, n) in arr.iter().enumerate() {
                    b.node(n, None, &format!("outliner[{i}]"), 0);
                }
            }
            None => {}
            Some(_) => b.d.warn("bad_outliner", "outliner", "outliner 不是数组，所有元素挂在根下"),
        }
        let (bones, root_bones) = (b.bones, b.roots);
        let unplaced = b.placed.iter().filter(|p| !**p).count() + b.placed_loc.iter().filter(|p| !**p).count();
        if unplaced > 0 && root.contains_key("outliner") {
            self.d.info("orphan_element", "outliner", format!("{unplaced} 个元素未出现在 outliner 中，按根级元素处理"));
        }

        let bone_by_uuid: HashMap<&str, usize> = bones.iter().enumerate().map(|(i, b)| (b.uuid.as_str(), i)).collect();
        let mut name_count: HashMap<&str, usize> = HashMap::new();
        for bn in &bones {
            *name_count.entry(bn.name.as_str()).or_default() += 1;
        }
        for (n, c) in &name_count {
            if *c > 1 {
                self.d.warn("duplicate_bone_name", "outliner", format!("骨骼名 `{n}` 出现 {c} 次，按名字查找只返回第一个"));
            }
        }

        let sequence_texture: Vec<Option<String>> = bones.iter().map(|b| sequence_texture_of(b, &elements, &textures)).collect();
        let cx = anim::LoadCtx { bones: &bones, bone_by_uuid: &bone_by_uuid, sequence_texture: &sequence_texture };
        let animations = anim::load_animations(root.get("animations"), &cx, &mut self.d);

        let unsupported_top = ["texture_groups", "animation_controllers", "display", "reference_images"];
        for k in unsupported_top {
            let present = match root.get(k) {
                None | Some(Value::Null) => false,
                Some(Value::Array(a)) => !a.is_empty(),
                Some(Value::Object(o)) => !o.is_empty(),
                Some(_) => true,
            };
            if present {
                self.d.info("ignored_section", k, "该段数据不参与姿态与几何输出");
            }
        }

        Model {
            name: str_of(root, "name").to_string(),
            format_version,
            model_format,
            resolution,
            bones,
            root_bones,
            elements,
            locators,
            textures,
            animations,
            diagnostics: self.d.items,
        }
    }

    fn load_textures(&mut self, v: Option<&Value>, resolution: [f32; 2]) -> Vec<Texture> {
        let mut out = Vec::new();
        let Some(arr) = v.and_then(Value::as_array) else { return out };
        for (i, tv) in arr.iter().enumerate() {
            let path = format!("textures[{i}]");
            if out.len() >= limits::MAX_TEXTURES {
                self.d.error("limit_exceeded", &path, "贴图过多，其余丢弃（面引用将变为无贴图）");
                break;
            }
            let Some(to) = tv.as_object() else {
                self.d.error("bad_texture", &path, "贴图不是对象");
                out.push(blank_texture(resolution));
                continue;
            };
            let mut t = blank_texture(resolution);
            t.name = str_of(to, "name").to_string();
            t.uuid = str_of(to, "uuid").to_string();
            t.id = to.get("id").map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_default();
            t.uv_width = to.get("uv_width").and_then(num).filter(|x| *x > 0.0).unwrap_or(resolution[0]);
            t.uv_height = to.get("uv_height").and_then(num).filter(|x| *x > 0.0).unwrap_or(resolution[1]);
            t.width = to.get("width").and_then(num).map(|x| x as u32).unwrap_or(0);
            t.height = to.get("height").and_then(num).map(|x| x as u32).unwrap_or(0);
            t.render_mode = match str_of(to, "render_mode") {
                "" | "default" | "normal" => RenderMode::Default,
                "emissive" => RenderMode::Emissive,
                "additive" => RenderMode::Additive,
                "layered" => {
                    self.d.warn("layered_texture", format!("{path}.render_mode"), "layered 叠层按普通贴图输出");
                    RenderMode::Layered
                }
                other => {
                    self.d.warn("unknown_render_mode", format!("{path}.render_mode"), format!("未知 render_mode `{other}`，按 default"));
                    RenderMode::Default
                }
            };
            t.double_sided = str_of(to, "render_sides") == "double";

            match to.get("source").and_then(Value::as_str) {
                Some(src) if src.starts_with("data:") => match texture::decode_data_url(src).and_then(|b| texture::decode_png(&b)) {
                    Ok((w, h, rgba)) => {
                        t.width = w;
                        t.height = h;
                        t.rgba = Some(rgba);
                    }
                    Err(e) => self.d.error("texture_decode_failed", format!("{path}.source"), format!("`{}` 解码失败：{e}；该槽输出为无像素", t.name)),
                },
                _ => self.d.error(
                    "texture_not_embedded",
                    format!("{path}.source"),
                    format!("`{}` 未内嵌 PNG（外部路径 `{}` 不读取）；该槽输出为无像素", t.name, str_of(to, "path")),
                ),
            }

            // 序列帧：图片高度是单帧高度的整数倍。
            if t.width > 0 && t.height > 0 {
                let frame_h = t.width as f32 * t.uv_height / t.uv_width;
                let n = t.height as f32 / frame_h;
                if n >= 2.0 - 1e-3 && (n - n.round()).abs() < 1e-3 {
                    t.frames = n.round() as u32;
                }
            }
            t.frame_time = to.get("frame_time").and_then(num).map(|x| x.round().max(1.0) as u32).unwrap_or(1);
            t.frame_interpolate = bool_of(to, "frame_interpolate", false);
            let order_type = match str_of(to, "frame_order_type") {
                "backwards" => FrameOrderType::Backwards,
                "back_and_forth" => FrameOrderType::BackAndForth,
                _ => FrameOrderType::Loop,
            };
            let custom = to.get("frame_order").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(|s| {
                let parsed: Vec<u32> = s.split(|c: char| c.is_whitespace() || c == ',').filter(|x| !x.is_empty()).filter_map(|x| x.parse().ok()).collect();
                parsed.into_iter().filter(|f| *f < t.frames.max(1)).collect::<Vec<_>>()
            });
            t.frame_sequence = texture::expand_sequence(t.frames, order_type, custom);

            let alpha_blend = t.rgba.as_deref().map(texture::classify_alpha).unwrap_or(Blend::Opaque);
            (t.blend, t.fullbright) = match t.render_mode {
                RenderMode::Additive => (Blend::Additive, true),
                RenderMode::Emissive => (alpha_blend, true),
                _ => (alpha_blend, false),
            };
            out.push(t);
        }
        out
    }

    fn load_cube(&mut self, eo: &Map<String, Value>, path: &str, global_box_uv: bool, tex: &TexLookup) -> Option<Element> {
        let from = vec3_of(eo.get("from"), [0.0; 3], &mut self.d, &format!("{path}.from"));
        let to = vec3_of(eo.get("to"), from, &mut self.d, &format!("{path}.to"));
        let (origin, rotation) = self.origin_rotation(eo, path);
        let inflate = eo.get("inflate").and_then(num).unwrap_or(0.0);
        if let Some(st) = eo.get("stretch").and_then(Value::as_array) {
            if st.iter().any(|v| num(v).is_some_and(|x| (x - 1.0).abs() > 1e-6)) {
                self.d.warn("unsupported_field", format!("{path}.stretch"), "cube stretch 不支持，按 [1,1,1] 输出");
            }
        }
        let box_uv = eo.get("box_uv").and_then(Value::as_bool).unwrap_or(global_box_uv);
        let mut faces: [Option<CubeFace>; 6] = [None; 6];
        let face_obj = eo.get("faces").and_then(Value::as_object);
        let box_faces = box_uv.then(|| {
            let off = eo.get("uv_offset").and_then(Value::as_array);
            let o = [
                off.and_then(|a| a.first()).and_then(num).unwrap_or(0.0),
                off.and_then(|a| a.get(1)).and_then(num).unwrap_or(0.0),
            ];
            box_uv_layout(from, to, o, bool_of(eo, "mirror_uv", false))
        });
        for (fi, fname) in FACE_NAMES.iter().enumerate() {
            let fpath = format!("{path}.faces.{fname}");
            let fo = face_obj.and_then(|f| f.get(*fname)).and_then(Value::as_object);
            let texture_v = fo.and_then(|f| f.get("texture"));
            if fo.is_none() && box_faces.is_none() {
                continue;
            }
            // texture: null 表示该面被禁用（不绘制）。
            if matches!(texture_v, Some(Value::Null)) {
                continue;
            }
            let texture = match texture_v {
                None | Some(Value::Bool(false)) => None,
                Some(v) => match tex.resolve(v) {
                    Some(i) => Some(i),
                    None => {
                        self.d.warn("missing_texture", format!("{fpath}.texture"), format!("引用的贴图 {v} 不存在，按无贴图输出"));
                        None
                    }
                },
            };
            let uv = match (&box_faces, fo.and_then(|f| f.get("uv")).and_then(Value::as_array)) {
                (Some(bf), _) => bf[fi],
                (None, Some(a)) if a.len() >= 4 => {
                    let mut uv = [0.0; 4];
                    for (k, x) in uv.iter_mut().enumerate() {
                        *x = num(&a[k]).unwrap_or(0.0);
                    }
                    uv
                }
                _ => {
                    self.d.warn("missing_uv", &fpath, "面缺少 uv，使用 [0,0,0,0]");
                    [0.0; 4]
                }
            };
            let rot_deg = fo.and_then(|f| f.get("rotation")).and_then(num).unwrap_or(0.0);
            let q = ((rot_deg / 90.0).round() as i32).rem_euclid(4) as u8;
            if (rot_deg - q as f32 * 90.0).rem_euclid(360.0) > 0.01 && rot_deg.rem_euclid(90.0) > 0.01 {
                self.d.warn("face_rotation", format!("{fpath}.rotation"), format!("面 UV 旋转 {rot_deg}° 非 90° 倍数，已取整"));
            }
            faces[fi] = Some(CubeFace { uv, rotation: q, texture });
        }
        Some(Element {
            name: str_of(eo, "name").to_string(),
            uuid: str_of(eo, "uuid").to_string(),
            bone: None,
            origin,
            rotation,
            visible: bool_of(eo, "visibility", true),
            shape: Shape::Cube(CubeShape { from, to, inflate, faces }),
        })
    }

    fn origin_rotation(&mut self, eo: &Map<String, Value>, path: &str) -> (Vec3, Vec3) {
        // 早期 Java 风格：rotation 为 {angle, axis, origin}。
        if let Some(ro) = eo.get("rotation").and_then(Value::as_object) {
            let origin = vec3_of(ro.get("origin").or(eo.get("origin")), [0.0; 3], &mut self.d, &format!("{path}.rotation.origin"));
            let angle = ro.get("angle").and_then(num).unwrap_or(0.0);
            let mut r = [0.0; 3];
            match ro.get("axis").and_then(Value::as_str) {
                Some("x") => r[0] = angle,
                Some("y") => r[1] = angle,
                Some("z") => r[2] = angle,
                _ => self.d.warn("bad_rotation", format!("{path}.rotation.axis"), "旧式旋转缺少有效 axis"),
            }
            return (origin, r);
        }
        (
            vec3_of(eo.get("origin"), [0.0; 3], &mut self.d, &format!("{path}.origin")),
            vec3_of(eo.get("rotation"), [0.0; 3], &mut self.d, &format!("{path}.rotation")),
        )
    }

    fn load_mesh(&mut self, eo: &Map<String, Value>, path: &str, tex: &TexLookup) -> Option<Element> {
        let (origin, rotation) = self.origin_rotation(eo, path);
        let Some(vo) = eo.get("vertices").and_then(Value::as_object) else {
            self.d.error("bad_mesh", path, "mesh 缺少 vertices，已丢弃");
            return None;
        };
        if vo.len() > limits::MAX_MESH_VERTICES {
            self.d.error("limit_exceeded", path, "mesh 顶点过多，已丢弃");
            return None;
        }
        let mut keys: HashMap<&str, usize> = HashMap::new();
        let mut vertices = Vec::new();
        for (k, v) in vo {
            keys.insert(k.as_str(), vertices.len());
            vertices.push(vec3_of(Some(v), [0.0; 3], &mut self.d, &format!("{path}.vertices.{k}")));
        }
        let mut faces = Vec::new();
        if let Some(fo) = eo.get("faces").and_then(Value::as_object) {
            for (fk, fv) in fo {
                let fpath = format!("{path}.faces.{fk}");
                let Some(f) = fv.as_object() else { continue };
                let vk: Vec<&str> = f.get("vertices").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                if vk.len() < 3 || vk.len() > 4 {
                    if !vk.is_empty() {
                        self.d.error("mesh_face_unsupported", &fpath, format!("{} 个顶点的面不支持（只支持三角形与四边形），已丢弃", vk.len()));
                    }
                    continue;
                }
                let Some(idx) = vk.iter().map(|k| keys.get(k).copied()).collect::<Option<Vec<_>>>() else {
                    self.d.error("bad_mesh", &fpath, "面引用了不存在的顶点，已丢弃");
                    continue;
                };
                let uvo = f.get("uv").and_then(Value::as_object);
                let uvs_raw: Vec<[f32; 2]> = vk
                    .iter()
                    .map(|k| {
                        let a = uvo.and_then(|u| u.get(*k)).and_then(Value::as_array);
                        [a.and_then(|a| a.first()).and_then(num).unwrap_or(0.0), a.and_then(|a| a.get(1)).and_then(num).unwrap_or(0.0)]
                    })
                    .collect();
                let texture_v = f.get("texture");
                if matches!(texture_v, Some(Value::Null)) {
                    continue;
                }
                let texture = match texture_v {
                    None | Some(Value::Bool(false)) => None,
                    Some(v) => {
                        let r = tex.resolve(v);
                        if r.is_none() {
                            self.d.warn("missing_texture", format!("{fpath}.texture"), format!("引用的贴图 {v} 不存在，按无贴图输出"));
                        }
                        r
                    }
                };
                let order = sort_quad(&vertices, &idx);
                faces.push(MeshFace {
                    vertices: order.iter().map(|&i| idx[i]).collect(),
                    uvs: order.iter().map(|&i| uvs_raw[i]).collect(),
                    texture,
                });
            }
        }
        Some(Element {
            name: str_of(eo, "name").to_string(),
            uuid: str_of(eo, "uuid").to_string(),
            bone: None,
            origin,
            rotation,
            visible: bool_of(eo, "visibility", true),
            shape: Shape::Mesh(MeshShape { vertices, faces }),
        })
    }
}

/// 骨骼自身元素（不含子骨骼）引用的第一张序列帧贴图名。
pub(crate) fn sequence_texture_of(bone: &Bone, elements: &[Element], textures: &[Texture]) -> Option<String> {
    bone.elements.iter().find_map(|&e| {
        let slots: Vec<Option<usize>> = match &elements[e].shape {
            Shape::Cube(c) => c.faces.iter().flatten().map(|f| f.texture).collect(),
            Shape::Mesh(m) => m.faces.iter().map(|f| f.texture).collect(),
        };
        slots.into_iter().flatten().filter_map(|t| textures.get(t)).find(|t| t.frames > 1).map(|t| t.name.clone())
    })
}

fn blank_texture(resolution: [f32; 2]) -> Texture {
    Texture {
        name: String::new(),
        uuid: String::new(),
        id: String::new(),
        width: 0,
        height: 0,
        uv_width: resolution[0],
        uv_height: resolution[1],
        rgba: None,
        frames: 1,
        frame_time: 1,
        frame_sequence: vec![0],
        frame_interpolate: false,
        render_mode: RenderMode::Default,
        blend: Blend::Opaque,
        fullbright: false,
        double_sided: false,
    }
}

struct TexLookup {
    by_uuid: HashMap<String, usize>,
    count: usize,
}

impl TexLookup {
    fn new(t: &[Texture]) -> Self {
        Self { by_uuid: t.iter().enumerate().filter(|(_, t)| !t.uuid.is_empty()).map(|(i, t)| (t.uuid.clone(), i)).collect(), count: t.len() }
    }
    /// 面的 `texture` 可为下标（数字或数字字符串）或贴图 uuid。
    fn resolve(&self, v: &Value) -> Option<usize> {
        if let Some(s) = v.as_str() {
            if let Some(i) = self.by_uuid.get(s) {
                return Some(*i);
            }
        }
        num(v).map(|x| x as i64).filter(|i| *i >= 0 && (*i as usize) < self.count).map(|i| i as usize)
    }
}

/// 四边形顶点排序成不自交的环（Blockbench 存储顺序不保证成环）。
/// 在三种可能的环序中取面积（Newell 法向长度）最大者，并保持与原顺序首三角形同向。
fn sort_quad(verts: &[Vec3], idx: &[usize]) -> Vec<usize> {
    if idx.len() != 4 {
        return (0..idx.len()).collect();
    }
    use crate::math::{cross, dot, sub};
    let p = |i: usize| verts[idx[i]];
    let newell = |o: [usize; 4]| -> Vec3 {
        let mut n = [0.0f32; 3];
        for k in 0..4 {
            let (a, b) = (p(o[k]), p(o[(k + 1) % 4]));
            n[0] += (a[1] - b[1]) * (a[2] + b[2]);
            n[1] += (a[2] - b[2]) * (a[0] + b[0]);
            n[2] += (a[0] - b[0]) * (a[1] + b[1]);
        }
        n
    };
    let cands = [[0, 1, 2, 3], [0, 1, 3, 2], [0, 2, 1, 3]];
    let mut best = cands[0];
    let mut best_len = dot(newell(best), newell(best));
    for c in &cands[1..] {
        let n = newell(*c);
        let l = dot(n, n);
        if l > best_len * (1.0 + 1e-4) {
            best = *c;
            best_len = l;
        }
    }
    let ref_n = cross(sub(p(1), p(0)), sub(p(2), p(0)));
    if dot(newell(best), ref_n) < 0.0 {
        best.reverse();
    }
    best.to_vec()
}

/// Blockbench box UV 展开（与 Bedrock 实体 UV 布局一致）。尺寸按 Blockbench 默认向下取整。
pub(crate) fn box_uv_layout(from: Vec3, to: Vec3, off: [f32; 2], mirror: bool) -> [[f32; 4]; 6] {
    let s = [(to[0] - from[0]).abs().floor(), (to[1] - from[1]).abs().floor(), (to[2] - from[2]).abs().floor()];
    let (dx, dy, dz) = (s[0], s[1], s[2]);
    let (u, v) = (off[0], off[1]);
    let mut f = [
        [u + dz, v + dz, u + dz + dx, v + dz + dy],                     // north
        [u, v + dz, u + dz, v + dz + dy],                               // east
        [u + 2.0 * dz + dx, v + dz, u + 2.0 * dz + 2.0 * dx, v + dz + dy], // south
        [u + dz + dx, v + dz, u + 2.0 * dz + dx, v + dz + dy],          // west
        [u + dz + dx, v + dz, u + dz, v],                               // up
        [u + dz + 2.0 * dx, v, u + dz + dx, v + dz],                    // down
    ];
    if mirror {
        f.swap(1, 3);
        for uv in &mut f {
            uv.swap(0, 2);
        }
    }
    f
}

struct BoneBuilder<'a> {
    bones: Vec<Bone>,
    roots: Vec<usize>,
    placed: Vec<bool>,
    placed_loc: Vec<bool>,
    groups: &'a HashMap<String, &'a Map<String, Value>>,
    by_uuid: &'a HashMap<String, ElemRef>,
    elements: &'a mut Vec<Element>,
    locators: &'a mut Vec<Locator>,
    d: &'a mut Diagnostics,
}

impl BoneBuilder<'_> {
    fn node(&mut self, n: &Value, parent: Option<usize>, path: &str, depth: usize) {
        if depth > limits::MAX_OUTLINER_DEPTH {
            self.d.error("limit_exceeded", path, "outliner 嵌套过深，已截断");
            return;
        }
        match n {
            Value::String(uuid) => match self.by_uuid.get(uuid) {
                Some(ElemRef::Element(i)) => {
                    if self.placed[*i] {
                        self.d.warn("duplicate_placement", path, "元素在 outliner 中出现多次，保留第一次");
                        return;
                    }
                    self.placed[*i] = true;
                    self.elements[*i].bone = parent;
                    if let Some(p) = parent {
                        self.bones[p].elements.push(*i);
                    }
                }
                Some(ElemRef::Locator(i)) => {
                    if self.placed_loc[*i] {
                        return;
                    }
                    self.placed_loc[*i] = true;
                    self.locators[*i].bone = parent;
                    if let Some(p) = parent {
                        self.bones[p].locators.push(*i);
                    }
                }
                None => {
                    if self.groups.contains_key(uuid) {
                        // 5.x 中少数导出把无子节点的分组写成字符串。
                        self.group(uuid, None, &[], parent, path, depth);
                    } else {
                        self.d.info("dangling_reference", path, format!("outliner 引用了不存在或不支持的元素 {uuid}"));
                    }
                }
            },
            Value::Object(o) => {
                let uuid = str_of(o, "uuid").to_string();
                let children: &[Value] = o.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
                self.group(&uuid, Some(o), children, parent, path, depth);
            }
            _ => self.d.warn("bad_outliner", path, "outliner 节点既不是 uuid 字符串也不是分组对象"),
        }
    }

    fn group(&mut self, uuid: &str, inline: Option<&Map<String, Value>>, children: &[Value], parent: Option<usize>, path: &str, depth: usize) {
        if self.bones.len() >= limits::MAX_BONES {
            self.d.error("limit_exceeded", path, "骨骼过多，其余丢弃");
            return;
        }
        // 新结构：属性在顶层 groups；旧结构：属性内嵌在 outliner 节点。两者都有时以 groups 为准。
        let g = self.groups.get(uuid).copied();
        let get = |k: &str| g.and_then(|g| g.get(k)).or_else(|| inline.and_then(|o| o.get(k)));
        let name = get("name").and_then(Value::as_str).unwrap_or("").to_string();
        if g.is_none() && inline.is_some_and(|o| !o.contains_key("name") && !o.contains_key("origin")) {
            self.d.warn("missing_group", path, format!("分组 {uuid} 在 groups 中找不到，使用默认属性"));
        }
        let origin = vec3_of(get("origin"), [0.0; 3], self.d, &format!("{path}.origin"));
        let rotation = vec3_of(get("rotation"), [0.0; 3], self.d, &format!("{path}.rotation"));
        let visible = get("visibility").and_then(Value::as_bool).unwrap_or(true);
        let idx = self.bones.len();
        self.bones.push(Bone {
            name,
            uuid: uuid.to_string(),
            parent,
            origin,
            rotation,
            visible,
            children: Vec::new(),
            elements: Vec::new(),
            locators: Vec::new(),
        });
        match parent {
            Some(p) => self.bones[p].children.push(idx),
            None => self.roots.push(idx),
        }
        for (i, c) in children.iter().enumerate() {
            self.node(c, Some(idx), &format!("{path}.children[{i}]"), depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_sorting_fixes_bowtie() {
        let v = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
        let o = sort_quad(&v, &[0, 1, 2, 3]);
        // 0,1,3,2 成环
        let ring: Vec<usize> = o.clone();
        assert!(ring == vec![0, 1, 3, 2] || ring == vec![2, 3, 1, 0], "{ring:?}");
    }

    #[test]
    fn box_uv_basic() {
        let f = box_uv_layout([0.0; 3], [4.0, 8.0, 2.0], [0.0, 0.0], false);
        assert_eq!(f[0], [2.0, 2.0, 6.0, 10.0]);
        assert_eq!(f[4], [6.0, 2.0, 2.0, 0.0]);
    }
}
