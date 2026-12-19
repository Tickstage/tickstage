
use std::collections::BTreeMap;

use serde_json::{json, Map, Value};
use studio_model::model::FACE_NAMES;
use studio_model::{ChannelKind, Layer, LoopMode, Mat4, Model, Playback, RenderMode, Severity, Shape, Vec3};

pub const RIG_FORMAT: &str = "studio.actor.rig";
pub const RIG_VERSION: u32 = 1;
pub const ACTIONS: [&str; 9] = ["idle", "move", "cast", "charge", "release", "recover", "stunned", "transition", "dead"];
const HALF_RANGE: f32 = 23.99;
const ROT_EPS: f32 = 2e-4;
const AXES: [&str; 3] = ["x", "y", "z"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClipMode {
    Loop,
    Once,
    Hold,
    Progress,
}

impl ClipMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Loop => "loop",
            Self::Once => "once",
            Self::Hold => "hold",
            Self::Progress => "progress",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "loop" => Self::Loop,
            "once" => Self::Once,
            "hold" => Self::Hold,
            "progress" => Self::Progress,
            _ => return None,
        })
    }
    fn from_loop(m: LoopMode) -> Self {
        match m {
            LoopMode::Loop => Self::Loop,
            LoopMode::Once => Self::Once,
            LoopMode::Hold => Self::Hold,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diag {
    pub severity: &'static str,
    pub code: String,
    pub path: String,
    pub message: String,
}

impl Diag {
    pub fn new(severity: &'static str, code: &str, path: impl Into<String>, message: impl Into<String>) -> Self {
        Self { severity, code: code.to_string(), path: path.into(), message: message.into() }
    }
    pub fn to_json(&self) -> Value {
        json!({ "severity": self.severity, "code": self.code, "path": self.path, "message": self.message })
    }
}

impl std::fmt::Display for Diag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}[{}] {}: {}", self.severity, self.code, self.path, self.message)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionSpec {
    pub action: String,
    pub anim: String,
    pub mode: Option<ClipMode>,
}

#[derive(Debug, Clone)]
pub struct CompileOptions {
    pub id: String,
    pub namespace: String,
    pub forward_neg_z: bool,
    pub scale: f32,
    pub max_parts: usize,
    pub actions: Vec<ActionSpec>,
    pub source_name: String,
    pub source_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JFace {
    pub uv: [f32; 4],
    pub rotation: u32,
    pub texture: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PElem {
    pub name: String,
    pub from: Vec3,
    pub to: Vec3,
    pub rotation: Option<(usize, f32, Vec3)>,
    pub faces: [Option<JFace>; 6],
    pub light: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Anchor {
    Root,
    Bone(usize),
    Rotated { bone: Option<usize>, rot: Vec3 },
}

#[derive(Debug, Clone)]
pub struct Part {
    pub name: String,
    pub item: String,
    pub anchor: Anchor,
    pub center: Vec3,
    pub fit: f32,
    pub elements: Vec<PElem>,
    pub bones: Vec<String>,
    source_bones: Vec<Option<usize>>,
}

impl Part {
    pub fn emissive(&self) -> bool {
        self.elements.iter().any(|e| e.light > 0)
    }
    pub fn fullbright(&self) -> bool {
        !self.elements.is_empty() && self.elements.iter().all(|e| e.light > 0)
    }
}

#[derive(Debug, Clone)]
pub struct Clip {
    pub key: String,
    pub anim: usize,
    pub mode: ClipMode,
    pub frames: usize,
}

pub struct RigPlan {
    pub model: Model,
    pub parts: Vec<Part>,
    pub root: Mat4,
    pub clips: Vec<Clip>,
    pub actions: BTreeMap<String, String>,
}

pub struct Compiled {
    pub id: String,
    pub plan: RigPlan,
    pub files: BTreeMap<String, Vec<u8>>,
    pub rig: Value,
    pub diagnostics: Vec<Diag>,
}

impl Compiled {
    pub fn errors(&self) -> impl Iterator<Item = &Diag> {
        self.diagnostics.iter().filter(|d| d.severity == "error")
    }
    pub fn ok(&self) -> bool {
        self.errors().next().is_none()
    }
}

pub fn sanitize(s: &str) -> String {
    let mut out: String = s
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { c } else { '_' })
        .collect();
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let t = out.trim_matches('_').to_string();
    if t.is_empty() { "x".into() } else { t }
}

fn rot3(m: &Mat4) -> [[f32; 3]; 3] {
    let c = &m.cols;
    [[c[0][0], c[0][1], c[0][2]], [c[1][0], c[1][1], c[1][2]], [c[2][0], c[2][1], c[2][2]]]
}

fn mat3_eq(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> bool {
    (0..3).all(|c| (0..3).all(|r| (a[c][r] - b[c][r]).abs() < ROT_EPS))
}

pub fn classify_rotation(m: &Mat4) -> Option<Option<(usize, f32)>> {
    let r = rot3(m);
    if mat3_eq(&r, &rot3(&Mat4::IDENTITY)) {
        return Some(None);
    }
    for axis in 0..3 {
        for angle in [-45.0f32, -22.5, 22.5, 45.0] {
            let c = match axis {
                0 => Mat4::rotation_x(angle),
                1 => Mat4::rotation_y(angle),
                _ => Mat4::rotation_z(angle),
            };
            if mat3_eq(&r, &rot3(&c)) {
                return Some(Some((axis, angle)));
            }
        }
    }
    None
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn transpose_apply(m: &Mat4, v: Vec3) -> Vec3 {
    let c = &m.cols;
    [
        c[0][0] * v[0] + c[0][1] * v[1] + c[0][2] * v[2],
        c[1][0] * v[0] + c[1][1] * v[1] + c[1][2] * v[2],
        c[2][0] * v[0] + c[2][1] * v[1] + c[2][2] * v[2],
    ]
}

fn static_chain(model: &Model, anchor: Option<usize>, bone: Option<usize>) -> Mat4 {
    let mut chain = Vec::new();
    let mut cur = bone;
    while cur != anchor {
        let Some(b) = cur else { break };
        chain.push(b);
        cur = model.bones[b].parent;
    }
    let mut m = Mat4::IDENTITY;
    for &b in chain.iter().rev() {
        let bone = &model.bones[b];
        let porigin = bone.parent.map(|p| model.bones[p].origin).unwrap_or([0.0; 3]);
        m = m * Mat4::translation(sub(bone.origin, porigin)) * Mat4::rotation_euler_zyx(bone.rotation);
    }
    m
}

fn bone_hidden(model: &Model, b: Option<usize>) -> bool {
    let mut cur = b;
    while let Some(i) = cur {
        if !model.bones[i].visible {
            return true;
        }
        cur = model.bones[i].parent;
    }
    false
}

fn bone_name(model: &Model, b: Option<usize>) -> String {
    b.map(|i| model.bones[i].name.clone()).unwrap_or_else(|| "<root>".into())
}

impl RigPlan {
    pub fn frame(&self, pose: &studio_model::Pose, part: &Part) -> Mat4 {
        let bone_world = |b: Option<usize>| match b {
            Some(i) => pose.bones[i].world,
            None => pose.base(),
        };
        match &part.anchor {
            Anchor::Root => pose.base(),
            Anchor::Bone(b) => pose.bones[*b].world,
            Anchor::Rotated { bone, rot } => bone_world(*bone) * Mat4::rotation_euler_zyx(*rot),
        }
    }

    pub fn entity_matrix(&self, pose: &studio_model::Pose, part: &Part) -> Mat4 {
        self.frame(pose, part) * Mat4::translation(part.center) * Mat4::scale([16.0 / part.fit; 3]) * Mat4::rotation_y(180.0)
    }

    pub(crate) fn preview_parts(&self) -> Value {
        let mut parts = Vec::new();
        for p in &self.parts {
            let (anchor, unrotate) = match &p.anchor {
                Anchor::Bone(b) => (Some(*b), Mat4::IDENTITY),
                Anchor::Root => (None, Mat4::IDENTITY),
                Anchor::Rotated { bone, rot } => (*bone, Mat4::rotation_x(-rot[0]) * Mat4::rotation_y(-rot[1]) * Mat4::rotation_z(-rot[2])),
            };
            let undo = Mat4::rotation_y(-180.0) * Mat4::scale([p.fit / 16.0; 3]) * Mat4::translation(p.center.map(|v| -v)) * unrotate;
            let mut targets = vec![anchor];
            targets.extend(p.source_bones.iter().copied().filter(|b| *b != anchor));
            let offsets: Vec<_> = targets.into_iter().map(|bone| {
                let m = undo * static_chain(&self.model, anchor, bone);
                json!({ "bone": bone, "cols": m.cols })
            }).collect();
            parts.push(json!({ "name": p.name, "offsets": offsets }));
        }
        Value::Array(parts)
    }

    pub fn pose(&self, pb: &Playback, tick: f64) -> studio_model::Pose {
        self.model.sample(pb, tick, self.root)
    }

    pub fn matrices(&self, pb: &Playback, tick: f64) -> Vec<Mat4> {
        let pose = self.pose(pb, tick);
        self.parts.iter().map(|p| self.entity_matrix(&pose, p)).collect()
    }

    pub fn clip_playback(&self, clip: &Clip) -> Playback {
        let mode = if clip.mode == ClipMode::Loop { LoopMode::Loop } else { LoopMode::Hold };
        Playback { layers: vec![Layer::new(clip.anim, 0.0).mode(mode)], ..Default::default() }
    }

    pub fn clip(&self, key: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.key == key)
    }
}

pub fn row_major12(m: &Mat4) -> [f64; 12] {
    let mut out = [0.0; 12];
    for r in 0..3 {
        for c in 0..4 {
            out[r * 4 + c] = round5(m.cols[c][r] as f64);
        }
    }
    out
}

pub fn round5(x: f64) -> f64 {
    let v = (x * 1e5).round() / 1e5;
    if v == 0.0 { 0.0 } else { v }
}

fn round4(x: f32) -> f64 {
    let v = (x as f64 * 1e4).round() / 1e4;
    if v == 0.0 { 0.0 } else { v }
}

fn num(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

fn vec_json(v: Vec3) -> Value {
    Value::Array(v.iter().map(|x| num(round4(*x))).collect())
}

pub fn compile(src: &str, opts: &CompileOptions) -> Compiled {
    let mut diags = Vec::new();
    let model = match Model::from_bbmodel_str(src) {
        Ok(m) => m,
        Err(e) => {
            diags.push(Diag::new("error", "bbmodel_unreadable", &opts.source_name, e.to_string()));
            let model = Model::from_bbmodel_str("{}").expect("empty model");
            let plan = RigPlan { model, parts: vec![], root: Mat4::IDENTITY, clips: vec![], actions: BTreeMap::new() };
            return Compiled { id: opts.id.clone(), plan, files: BTreeMap::new(), rig: Value::Null, diagnostics: diags };
        }
    };
    for d in &model.diagnostics {
        let sev = match d.severity {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        };
        diags.push(Diag::new(sev, &format!("model.{}", d.code), d.path.clone(), d.message.clone()));
    }

    let ns = &opts.namespace;
    let id = &opts.id;
    let mut root = Mat4::scale([opts.scale; 3]);
    if opts.forward_neg_z {
        root = root * Mat4::rotation_y(180.0);
    }

    let mut specs: Vec<ActionSpec> = opts.actions.clone();
    for a in ACTIONS {
        if specs.iter().any(|s| s.action == a) {
            continue;
        }
        let candidates: &[&str] = match a {
            "move" => &["move", "walk"],
            "dead" => &["dead", "death"],
            _ => std::slice::from_ref(&a),
        };
        if let Some(n) = candidates.iter().find(|n| model.animation_index(n).is_some()) {
            specs.push(ActionSpec { action: a.to_string(), anim: n.to_string(), mode: None });
        }
    }
    let mut clips: Vec<Clip> = Vec::new();
    let mut actions = BTreeMap::new();
    for s in &specs {
        let Some(ai) = model.animation_index(&s.anim) else {
            diags.push(Diag::new("error", "unknown_animation", format!("actions.{}", s.action), format!("bbmodel 中没有动画 `{}`", s.anim)));
            continue;
        };
        let anim = &model.animations[ai];
        let mode = s.mode.unwrap_or(if s.action == "cast" { ClipMode::Progress } else { ClipMode::from_loop(anim.loop_mode) });
        let key = format!("{}@{}", s.anim, mode.name());
        if !clips.iter().any(|c| c.key == key) {
            let frames = match mode {
                ClipMode::Loop => (((anim.length + anim.loop_delay) * 20.0).round() as usize).max(1),
                _ => (anim.length * 20.0).round() as usize + 1,
            };
            let period = if mode == ClipMode::Loop { anim.length + anim.loop_delay } else { anim.length } * 20.0;
            if (period - period.round()).abs() > 0.05 {
                diags.push(Diag::new("warning", "clip_length_rounded", format!("animations.{}", anim.name), format!("片段长 {period:.2} tick 不是整数，按 {frames} 帧烘焙")));
            }
            if mode == ClipMode::Loop && anim.start_delay > 0.0 {
                diags.push(Diag::new("warning", "loop_start_delay_approximated", format!("animations.{}", anim.name), "循环片段的 start_delay 只影响首轮，Paper 端按无延迟循环"));
            }
            clips.push(Clip { key: key.clone(), anim: ai, mode, frames });
        }
        actions.insert(s.action.clone(), key);
    }
    if !actions.contains_key("idle") {
        diags.push(Diag::new("warning", "no_idle", "actions.idle", "没有 idle 片段：未映射的动作回到静止姿态"));
    }

    let used: Vec<usize> = clips.iter().map(|c| c.anim).collect();
    let mut animated = vec![false; model.bones.len()];
    for (ai, anim) in model.animations.iter().enumerate() {
        for tr in &anim.tracks {
            for ch in &tr.channels {
                if ch.kind.is_material() {
                    if used.contains(&ai) {
                        diags.push(Diag::new(
                            "warning",
                            "material_channel_dropped",
                            format!("animations.{}.{}", anim.name, model.bones[tr.bone].name),
                            format!("`{}` 通道在原版物品模型上不可表达，已忽略", ch.kind.name()),
                        ));
                    }
                } else if matches!(ch.kind, ChannelKind::Rotation | ChannelKind::Position | ChannelKind::Scale) && !ch.keys.is_empty() {
                    animated[tr.bone] = true;
                }
            }
        }
        if !anim.events.is_empty() && used.contains(&ai) {
            diags.push(Diag::new("info", "effect_events_ignored", format!("animations.{}", anim.name), "effects 关键帧（粒子/声音）不进入 Paper 回放，战斗特效仍由 fx 映射负责"));
        }
    }
    if !model.locators.is_empty() {
        diags.push(Diag::new("info", "locators_ignored", "locators", format!("{} 个挂点未导出（Paper 端不使用）", model.locators.len())));
    }

    let mut tex_paths: Vec<Option<String>> = vec![None; model.textures.len()];
    let mut files = BTreeMap::new();
    let mut used_names = Vec::<String>::new();
    for (ti, t) in model.textures.iter().enumerate() {
        let Some(rgba) = &t.rgba else {
            diags.push(Diag::new("error", "texture_not_embedded", format!("textures[{ti}]"), format!("贴图 `{}` 未嵌入 PNG，无法打包", t.name)));
            continue;
        };
        let mut name = sanitize(t.name.trim_end_matches(".png"));
        if used_names.contains(&name) {
            name = format!("{name}_{ti}");
        }
        used_names.push(name.clone());
        let frames = t.frames.max(1);
        let fh = t.height / frames;
        if frames > 1 {
            diags.push(Diag::new("warning", "sequence_texture_first_frame", format!("textures[{ti}]"), format!("序列帧贴图 `{}` 只取第 1 帧", t.name)));
        }
        match t.render_mode {
            RenderMode::Additive => diags.push(Diag::new("warning", "additive_not_expressible", format!("textures[{ti}]"), "加色混合不可表达，按自发光不透明/半透明处理")),
            RenderMode::Layered => diags.push(Diag::new("warning", "layered_as_default", format!("textures[{ti}]"), "layered 按普通贴图处理")),
            _ => {}
        }
        let px = &rgba[..(t.width * fh * 4) as usize];
        files.insert(format!("assets/{ns}/textures/item/{id}/{name}.png"), studio_delivery::png::encode_rgba(t.width, fh, px));
        tex_paths[ti] = Some(format!("{ns}:item/{id}/{name}"));
    }
    let tex_light = |ti: usize| match model.textures[ti].render_mode {
        RenderMode::Emissive | RenderMode::Additive => 15u8,
        _ => 0,
    };

    let anchor_of = |b: Option<usize>| -> Option<usize> {
        let mut cur = b;
        while let Some(i) = cur {
            if animated[i] {
                return Some(i);
            }
            cur = model.bones[i].parent;
        }
        None
    };
    let mut parts: Vec<Part> = Vec::new();
    let mut part_keys: Vec<(Option<usize>, Option<[u32; 3]>, Option<usize>)> = Vec::new();
    let mut hidden_reported = Vec::new();
    for (ei, e) in model.elements.iter().enumerate() {
        let path = format!("elements[{ei}]({})", e.name);
        if !e.visible {
            diags.push(Diag::new("info", "hidden_element_skipped", path, "隐藏的元素不导出"));
            continue;
        }
        if bone_hidden(&model, e.bone) {
            let bn = bone_name(&model, e.bone);
            if !hidden_reported.contains(&bn) {
                diags.push(Diag::new("info", "hidden_bone_skipped", format!("bones.{bn}"), "文件中隐藏的骨骼子树不导出"));
                hidden_reported.push(bn);
            }
            continue;
        }
        let cube = match &e.shape {
            Shape::Cube(c) => c,
            Shape::Mesh(_) => {
                diags.push(Diag::new("error", "mesh_not_expressible", path, "mesh 元素不能转成原版 cube"));
                continue;
            }
        };
        let borigin = e.bone.map(|b| model.bones[b].origin).unwrap_or([0.0; 3]);
        let anchor = anchor_of(e.bone);
        let rel = static_chain(&model, anchor, e.bone);
        let local = rel * Mat4::translation(sub(e.origin, borigin)) * Mat4::rotation_euler_zyx(e.rotation);
        let o_e = local.translation_part();
        let inf = cube.inflate;
        let lo = [cube.from[0] - inf, cube.from[1] - inf, cube.from[2] - inf];
        let hi = [cube.to[0] + inf, cube.to[1] + inf, cube.to[2] + inf];
        let (key, from, to, rotation) = match classify_rotation(&local) {
            Some(r) => {
                let from = add(o_e, sub(lo, e.origin));
                let to = add(o_e, sub(hi, e.origin));
                ((anchor, None, None), from, to, r.map(|(axis, angle)| (axis, angle, o_e)))
            }
            None => {
                let rot_m = Mat4::rotation_euler_zyx(e.rotation);
                let o1 = sub(e.origin, borigin);
                let d = sub(transpose_apply(&rot_m, o1), e.origin);
                let bits = e.rotation.map(f32::to_bits);
                diags.push(Diag::new(
                    "info",
                    "element_split_part",
                    path.clone(),
                    "cube 旋转不是单轴 ±22.5°/±45°，拆为独立部件，由实体变换承担旋转",
                ));
                ((e.bone, Some(bits), Some(usize::MAX)), add(lo, d), add(hi, d), None)
            }
        };
        let mut faces = [None; 6];
        let mut light = 0u8;
        for (fi, f) in cube.faces.iter().enumerate() {
            let Some(f) = f else { continue };
            let Some(ti) = f.texture else {
                diags.push(Diag::new("warning", "face_without_texture", format!("{path}.faces.{}", FACE_NAMES[fi]), "无贴图的面不导出"));
                continue;
            };
            if tex_paths.get(ti).and_then(|p| p.as_ref()).is_none() {
                continue;
            }
            let t = &model.textures[ti];
            let (uw, vh) = (if t.uv_width > 0.0 { t.uv_width } else { 16.0 }, if t.uv_height > 0.0 { t.uv_height } else { 16.0 });
            let uv = [f.uv[0] * 16.0 / uw, f.uv[1] * 16.0 / vh, f.uv[2] * 16.0 / uw, f.uv[3] * 16.0 / vh];
            faces[fi] = Some(JFace { uv, rotation: f.rotation as u32 * 90, texture: ti });
            light = light.max(tex_light(ti));
        }
        if faces.iter().all(Option::is_none) {
            continue;
        }
        let pi = match part_keys.iter().position(|k| *k == key) {
            Some(i) => i,
            None => {
                let (anchor_v, base_name) = match key {
                    (a, None, _) => (a.map(Anchor::Bone).unwrap_or(Anchor::Root), bone_name(&model, a)),
                    (b, Some(_), _) => (Anchor::Rotated { bone: b, rot: e.rotation }, format!("{}_r", bone_name(&model, b))),
                };
                let mut name = sanitize(if base_name == "<root>" { "root" } else { &base_name });
                let mut k = 2;
                while parts.iter().any(|p| p.name == name) {
                    name = format!("{}_{k}", sanitize(&base_name));
                    k += 1;
                }
                parts.push(Part {
                    item: format!("{ns}:{id}/{name}"),
                    name,
                    anchor: anchor_v,
                    center: [0.0; 3],
                    fit: 1.0,
                    elements: vec![],
                    bones: vec![],
                    source_bones: vec![],
                });
                part_keys.push(key);
                parts.len() - 1
            }
        };
        if !parts[pi].source_bones.contains(&e.bone) {
            parts[pi].source_bones.push(e.bone);
        }
        let bn = bone_name(&model, e.bone);
        if !parts[pi].bones.contains(&bn) {
            parts[pi].bones.push(bn);
        }
        parts[pi].elements.push(PElem { name: e.name.clone(), from, to, rotation, faces, light });
    }
    if parts.is_empty() {
        diags.push(Diag::new("error", "no_geometry", &opts.source_name, "没有可导出的 cube"));
    }
    if parts.len() > opts.max_parts {
        diags.push(Diag::new(
            "error",
            "too_many_parts",
            &opts.source_name,
            format!("需要 {} 个部件（实体），超过上限 {}；合并静止骨骼或减少独立旋转的 cube", parts.len(), opts.max_parts),
        ));
    }

    for p in &mut parts {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for e in &p.elements {
            for k in 0..3 {
                lo[k] = lo[k].min(e.from[k].min(e.to[k]));
                hi[k] = hi[k].max(e.from[k].max(e.to[k]));
            }
        }
        let fits_at_zero = (0..3).all(|k| lo[k] >= -HALF_RANGE && hi[k] <= HALF_RANGE);
        if !fits_at_zero {
            p.center = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
            let h = (0..3).map(|k| (hi[k] - lo[k]) / 2.0).fold(0.0f32, f32::max);
            if h > HALF_RANGE {
                p.fit = HALF_RANGE / h;
            }
        }
        let q = |x: Vec3| -> Vec3 { [8.0 + (x[0] - p.center[0]) * p.fit, 8.0 + (x[1] - p.center[1]) * p.fit, 8.0 + (x[2] - p.center[2]) * p.fit] };
        let mut tex_vars = Map::new();
        let mut used_tex: Vec<usize> = p.elements.iter().flat_map(|e| e.faces.iter().flatten().map(|f| f.texture)).collect();
        used_tex.sort();
        used_tex.dedup();
        if let Some(first) = used_tex.first() {
            tex_vars.insert("particle".into(), json!(tex_paths[*first].clone().unwrap()));
        }
        for ti in &used_tex {
            tex_vars.insert(format!("t{ti}"), json!(tex_paths[*ti].clone().unwrap()));
        }
        let elements: Vec<Value> = p
            .elements
            .iter()
            .map(|e| {
                let mut o = Map::new();
                o.insert("from".into(), vec_json(q(e.from)));
                o.insert("to".into(), vec_json(q(e.to)));
                if let Some((axis, angle, origin)) = e.rotation {
                    o.insert("rotation".into(), json!({ "origin": vec_json(q(origin)), "axis": AXES[axis], "angle": angle }));
                }
                if e.light > 0 {
                    o.insert("light_emission".into(), json!(e.light));
                }
                let mut fo = Map::new();
                for (fi, f) in e.faces.iter().enumerate() {
                    let Some(f) = f else { continue };
                    let mut face = Map::new();
                    face.insert("uv".into(), Value::Array(f.uv.iter().map(|x| num(round4(*x))).collect()));
                    face.insert("texture".into(), json!(format!("#t{}", f.texture)));
                    if f.rotation != 0 {
                        face.insert("rotation".into(), json!(f.rotation));
                    }
                    fo.insert(FACE_NAMES[fi].into(), Value::Object(face));
                }
                o.insert("faces".into(), Value::Object(fo));
                Value::Object(o)
            })
            .collect();
        let model_json = json!({ "textures": tex_vars, "elements": elements });
        files.insert(format!("assets/{ns}/models/item/{id}/{}.json", p.name), studio_delivery::pack::pretty(&model_json));
        let item_json = json!({ "model": { "type": "minecraft:model", "model": format!("{ns}:item/{id}/{}", p.name) } });
        files.insert(format!("assets/{ns}/items/{id}/{}.json", p.name), studio_delivery::pack::pretty(&item_json));
    }

    let plan = RigPlan { model, parts, root, clips, actions };
    for c in plan.clips.iter().filter(|c| c.mode == ClipMode::Loop) {
        let anim = &plan.model.animations[c.anim];
        let hold = Playback { layers: vec![Layer::new(c.anim, 0.0).mode(LoopMode::Hold)], ..Default::default() };
        let end = plan.matrices(&hold, ((anim.length + anim.loop_delay) * 20.0) as f64);
        let start = plan.matrices(&hold, 0.0);
        let bad: Vec<&str> = plan
            .parts
            .iter()
            .zip(end.iter().zip(&start))
            .filter(|(_, (a, b))| (0..4).any(|i| (0..4).any(|j| (a.cols[i][j] - b.cols[i][j]).abs() > 1e-3)))
            .map(|(p, _)| p.name.as_str())
            .collect();
        if !bad.is_empty() {
            diags.push(Diag::new(
                "warning",
                "loop_not_seamless",
                format!("animations.{}", anim.name),
                format!("循环片段首尾姿态不一致（部件 {}），回绕时会倒转或跳位；自转请用 360° 的整数倍", bad.join(", ")),
            ));
        }
    }
    let rig = if diags.iter().any(|d| d.severity == "error") { Value::Null } else { rig_json(&plan, opts, &diags) };
    Compiled { id: id.clone(), plan, files, rig, diagnostics: diags }
}

fn track_json(mats: &[[f64; 12]]) -> Value {
    let first = mats[0];
    let constant = mats.iter().all(|m| m == &first);
    let flat: Vec<Value> = if constant { first.iter().map(|x| num(*x)).collect() } else { mats.iter().flat_map(|m| m.iter().map(|x| num(*x))).collect() };
    Value::Array(flat)
}

fn rig_json(plan: &RigPlan, opts: &CompileOptions, diags: &[Diag]) -> Value {
    let bounds = |pb: &Playback, t: f64, lo: &mut [f32; 3], hi: &mut [f32; 3]| {
        let g = plan.model.frame(pb, t, plan.root);
        for v in g.batches.iter().flat_map(|b| &b.vertices) {
            for k in 0..3 {
                lo[k] = lo[k].min(v.position[k]);
                hi[k] = hi[k].max(v.position[k]);
            }
        }
    };
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let rest_pb = Playback::default();
    bounds(&rest_pb, 0.0, &mut lo, &mut hi);
    let rest_height = hi[1];
    let mut grow = |pb: &Playback, t: f64| bounds(pb, t, &mut lo, &mut hi);
    let mut clips = Map::new();
    for c in &plan.clips {
        let pb = plan.clip_playback(c);
        let mut per_part: Vec<Vec<[f64; 12]>> = vec![Vec::with_capacity(c.frames); plan.parts.len()];
        for t in 0..c.frames {
            grow(&pb, t as f64);
            for (pi, m) in plan.matrices(&pb, t as f64).iter().enumerate() {
                per_part[pi].push(row_major12(m));
            }
        }
        clips.insert(
            c.key.clone(),
            json!({
                "anim": plan.model.animations[c.anim].name,
                "mode": c.mode.name(),
                "frames": c.frames,
                "tracks": per_part.iter().map(|t| track_json(t)).collect::<Vec<_>>(),
            }),
        );
    }
    let rest: Vec<Value> = plan.matrices(&rest_pb, 0.0).iter().map(|m| track_json(&[row_major12(m)])).collect();
    let radius = [lo[0].abs(), hi[0].abs(), lo[2].abs(), hi[2].abs()].into_iter().fold(0.0f32, f32::max);
    json!({
        "format": RIG_FORMAT,
        "version": RIG_VERSION,
        "id": opts.id,
        "source": { "file": opts.source_name, "sha256": opts.source_sha256 },
        "itemDisplay": "none",
        "bounds": { "min": lo.map(|x| round5(x as f64)), "max": hi.map(|x| round5(x as f64)) },
        "height": round5(hi[1] as f64),
        "restHeight": round5(rest_height as f64),
        "radius": round5(radius as f64),
        "parts": plan.parts.iter().map(|p| json!({
            "name": p.name,
            "item": p.item,
            "emissive": p.emissive(),
            "fullbright": p.fullbright(),
            "bones": p.bones,
            "elements": p.elements.len(),
        })).collect::<Vec<_>>(),
        "rest": rest,
        "clips": clips,
        "actions": plan.actions,
        "diagnostics": diags.iter().filter(|d| d.severity != "info").map(Diag::to_json).collect::<Vec<_>>(),
    })
}
