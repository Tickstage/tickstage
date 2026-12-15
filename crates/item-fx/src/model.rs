//! 方块/物品模型 JSON（`assets/<ns>/models/*.json`）的原始结构与 `display` 变换。

use crate::math::{Mat4, Quat, Vec3};
use serde::Serialize;
use serde_json::{Map, Value};

/// 单个模型的元素数上限。
pub const MAX_ELEMENTS: usize = 4096;

/// ItemDisplay 的 `item_display` 取值（即模型 `display` 段的上下文）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DisplayContext {
    /// 展示实体默认值：不应用任何 display 变换。
    #[default]
    None,
    ThirdpersonLefthand,
    ThirdpersonRighthand,
    FirstpersonLefthand,
    FirstpersonRighthand,
    Head,
    Gui,
    Ground,
    Fixed,
    OnShelf,
}

impl DisplayContext {
    pub const WITH_TRANSFORM: [DisplayContext; 9] = [
        Self::ThirdpersonLefthand,
        Self::ThirdpersonRighthand,
        Self::FirstpersonLefthand,
        Self::FirstpersonRighthand,
        Self::Head,
        Self::Gui,
        Self::Ground,
        Self::Fixed,
        Self::OnShelf,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ThirdpersonLefthand => "thirdperson_lefthand",
            Self::ThirdpersonRighthand => "thirdperson_righthand",
            Self::FirstpersonLefthand => "firstperson_lefthand",
            Self::FirstpersonRighthand => "firstperson_righthand",
            Self::Head => "head",
            Self::Gui => "gui",
            Self::Ground => "ground",
            Self::Fixed => "fixed",
            Self::OnShelf => "on_shelf",
        }
    }

    pub fn is_left_hand(self) -> bool {
        matches!(self, Self::ThirdpersonLefthand | Self::FirstpersonLefthand)
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// `display.<context>` 的一项。平移已换算为方块单位（像素 / 16，先夹到 ±80 像素），缩放夹到 ±4。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ItemTransform {
    pub rotation: Vec3,
    pub translation: Vec3,
    pub scale: Vec3,
}

impl Default for ItemTransform {
    fn default() -> Self {
        Self { rotation: [0.0; 3], translation: [0.0; 3], scale: [1.0; 3] }
    }
}

impl ItemTransform {
    /// 与原版 `ItemTransform.apply` 一致：`T · R_xyz · S`；左手上下文镜像 X 平移与 Y/Z 旋转。
    pub fn matrix(&self, left_hand: bool) -> Mat4 {
        let m = if left_hand { -1.0 } else { 1.0 };
        let rot = [self.rotation[0], self.rotation[1] * m, self.rotation[2] * m];
        Mat4::translation([self.translation[0] * m, self.translation[1], self.translation[2]])
            * Quat::rotation_xyz_deg(rot).to_mat4()
            * Mat4::scale(self.scale)
    }
}

/// 模型（含父链合并后）的全部 display 变换。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DisplayTransforms {
    entries: [Option<ItemTransform>; 10],
}

impl DisplayTransforms {
    pub fn get(&self, ctx: DisplayContext) -> Option<&ItemTransform> {
        self.entries[ctx.index()].as_ref()
    }

    pub fn set(&mut self, ctx: DisplayContext, t: ItemTransform) {
        self.entries[ctx.index()] = Some(t);
    }

    /// 该上下文的完整矩阵（缺省为单位阵；`None` 上下文恒为单位阵）。
    pub fn matrix(&self, ctx: DisplayContext) -> Mat4 {
        match (ctx, self.get(ctx)) {
            (DisplayContext::None, _) | (_, None) => Mat4::IDENTITY,
            (c, Some(t)) => t.matrix(c.is_left_hand()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RawTexture {
    /// `#name` 引用另一个纹理变量。
    Alias(String),
    Sprite { id: String, force_translucent: bool },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ElementRotation {
    /// 旧写法 `axis` + `angle`，可带 `rescale`。
    Single { origin: Vec3, axis: usize, angle: f32, rescale: bool },
    /// 1.21.11 新写法：依次绕 X、Y、Z 旋转（度）。
    Multi { origin: Vec3, angles: Vec3 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawFace {
    pub dir: usize,
    pub uv: Option<[f32; 4]>,
    /// 原样保留的纹理引用（通常为 `#var`）。
    pub texture: String,
    pub rotation: u32,
    pub tint_index: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawElement {
    pub from: Vec3,
    pub to: Vec3,
    pub rotation: Option<ElementRotation>,
    pub shade: bool,
    pub light_emission: u8,
    pub faces: Vec<RawFace>,
}

/// 单个模型文件的解析结果（未合并父模型）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawModel {
    pub parent: Option<String>,
    pub textures: Vec<(String, RawTexture)>,
    pub elements: Option<Vec<RawElement>>,
    pub display: Vec<(DisplayContext, ItemTransform)>,
    /// 非致命问题（解析时收集，交给调用方转为诊断）。
    pub warnings: Vec<String>,
}

/// 面方向，顺序与原版 `Direction` 一致：down, up, north, south, west, east。
pub const FACE_NAMES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

fn vec3(v: Option<&Value>, what: &str) -> Result<Vec3, String> {
    let a = v.and_then(Value::as_array).ok_or_else(|| format!("{what} 必须是 3 个数的数组"))?;
    if a.len() != 3 {
        return Err(format!("{what} 必须是 3 个数的数组"));
    }
    let mut out = [0.0; 3];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64().filter(|f| f.is_finite()).ok_or_else(|| format!("{what} 含非数字"))? as f32;
    }
    Ok(out)
}

fn parse_item_transform(v: &Value) -> Result<ItemTransform, String> {
    let o = v.as_object().ok_or("display 项必须是对象")?;
    let mut t = ItemTransform::default();
    if o.contains_key("rotation") {
        t.rotation = vec3(o.get("rotation"), "display.rotation")?;
    }
    if o.contains_key("translation") {
        let tr = vec3(o.get("translation"), "display.translation")?;
        t.translation = tr.map(|x| x.clamp(-80.0, 80.0) / 16.0);
    }
    if o.contains_key("scale") {
        t.scale = vec3(o.get("scale"), "display.scale")?.map(|x| x.clamp(-4.0, 4.0));
    }
    Ok(t)
}

fn parse_rotation(v: &Value, warnings: &mut Vec<String>) -> Result<ElementRotation, String> {
    let o = v.as_object().ok_or("rotation 必须是对象")?;
    let origin = vec3(o.get("origin"), "rotation.origin")?;
    if let (Some(axis), Some(angle)) = (o.get("axis"), o.get("angle")) {
        let axis = match axis.as_str() {
            Some("x") => 0,
            Some("y") => 1,
            Some("z") => 2,
            _ => return Err("rotation.axis 必须是 x/y/z".into()),
        };
        let angle = angle.as_f64().filter(|f| f.is_finite()).ok_or("rotation.angle 必须是数字")? as f32;
        let rescale = o.get("rescale").and_then(Value::as_bool).unwrap_or(false);
        if o.contains_key("x") || o.contains_key("y") || o.contains_key("z") {
            warnings.push("rotation 同时含 axis/angle 与 x/y/z，按原版规则采用 axis/angle".into());
        }
        return Ok(ElementRotation::Single { origin, axis, angle, rescale });
    }
    let mut angles = [0.0f32; 3];
    for (i, k) in ["x", "y", "z"].iter().enumerate() {
        if let Some(a) = o.get(*k) {
            angles[i] = a.as_f64().filter(|f| f.is_finite()).ok_or_else(|| format!("rotation.{k} 必须是数字"))? as f32;
        }
    }
    if o.contains_key("rescale") {
        warnings.push("rescale 只对 axis/angle 写法生效，已忽略".into());
    }
    Ok(ElementRotation::Multi { origin, angles })
}

fn parse_face(dir: usize, v: &Value) -> Result<RawFace, String> {
    let o = v.as_object().ok_or("face 必须是对象")?;
    let texture = o.get("texture").and_then(Value::as_str).ok_or_else(|| format!("{} 面缺少 texture", FACE_NAMES[dir]))?.to_string();
    let uv = match o.get("uv") {
        None => None,
        Some(Value::Array(a)) if a.len() == 4 => {
            let mut uv = [0.0; 4];
            for (u, x) in uv.iter_mut().zip(a) {
                *u = x.as_f64().filter(|f| f.is_finite()).ok_or("uv 含非数字")? as f32;
            }
            Some(uv)
        }
        Some(_) => return Err(format!("{} 面 uv 必须是 4 个数", FACE_NAMES[dir])),
    };
    let rotation = match o.get("rotation") {
        None => 0,
        Some(r) => match r.as_i64() {
            Some(x @ (0 | 90 | 180 | 270)) => x as u32,
            _ => return Err(format!("{} 面 rotation 只能是 0/90/180/270", FACE_NAMES[dir])),
        },
    };
    let tint_index = o.get("tintindex").and_then(Value::as_i64).unwrap_or(-1).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    Ok(RawFace { dir, uv, texture, rotation, tint_index })
}

fn parse_element(v: &Value, warnings: &mut Vec<String>) -> Result<RawElement, String> {
    let o = v.as_object().ok_or("element 必须是对象")?;
    let from = vec3(o.get("from"), "from")?;
    let to = vec3(o.get("to"), "to")?;
    // 原版加载时拒绝越界元素（整个模型失效），这里保持一致。
    if from.iter().chain(&to).any(|v| !(-16.0..=32.0).contains(v)) {
        return Err(format!("from/to 必须在 [-16, 32] 内，当前 from={from:?} to={to:?}"));
    }
    let rotation = o.get("rotation").map(|r| parse_rotation(r, warnings)).transpose()?;
    let shade = o.get("shade").and_then(Value::as_bool).unwrap_or(true);
    let light_emission = match o.get("light_emission") {
        None => 0,
        Some(x) => match x.as_i64() {
            Some(n @ 0..=15) => n as u8,
            _ => return Err("light_emission 必须是 0..=15 的整数".into()),
        },
    };
    let mut faces = Vec::new();
    if let Some(f) = o.get("faces") {
        let fo = f.as_object().ok_or("faces 必须是对象")?;
        for (k, fv) in fo {
            let dir = FACE_NAMES.iter().position(|n| n == k).ok_or_else(|| format!("未知面名 `{k}`"))?;
            faces.push(parse_face(dir, fv)?);
        }
        faces.sort_by_key(|f| f.dir);
    }
    Ok(RawElement { from, to, rotation, shade, light_emission, faces })
}

/// 解析单个模型文件。结构性错误返回 `Err`（整个模型视为缺失）。
pub fn parse_model(json: &Value) -> Result<RawModel, String> {
    let o: &Map<String, Value> = json.as_object().ok_or("模型根必须是对象")?;
    let mut m = RawModel::default();
    if let Some(p) = o.get("parent") {
        m.parent = Some(p.as_str().ok_or("parent 必须是字符串")?.to_string());
    }
    if let Some(t) = o.get("textures") {
        for (k, v) in t.as_object().ok_or("textures 必须是对象")? {
            let tex = match v {
                Value::String(s) => match s.strip_prefix('#') {
                    Some(alias) => RawTexture::Alias(alias.to_string()),
                    None => RawTexture::Sprite { id: s.clone(), force_translucent: false },
                },
                Value::Object(obj) => RawTexture::Sprite {
                    id: obj.get("sprite").and_then(Value::as_str).ok_or_else(|| format!("纹理变量 `{k}` 缺少 sprite"))?.to_string(),
                    force_translucent: obj.get("force_translucent").and_then(Value::as_bool).unwrap_or(false),
                },
                _ => return Err(format!("纹理变量 `{k}` 必须是字符串或对象")),
            };
            m.textures.push((k.clone(), tex));
        }
    }
    if let Some(e) = o.get("elements") {
        let list = e.as_array().ok_or("elements 必须是数组")?;
        if list.len() > MAX_ELEMENTS {
            return Err(format!("elements 共 {} 个，超过上限 {MAX_ELEMENTS}", list.len()));
        }
        let mut warnings = Vec::new();
        let elements = list.iter().enumerate().map(|(i, v)| parse_element(v, &mut warnings).map_err(|e| format!("elements[{i}]: {e}"))).collect::<Result<Vec<_>, _>>()?;
        m.warnings.extend(warnings);
        m.elements = Some(elements);
    }
    if let Some(d) = o.get("display") {
        let d = d.as_object().ok_or("display 必须是对象")?;
        for ctx in DisplayContext::WITH_TRANSFORM {
            if let Some(v) = d.get(ctx.key()) {
                m.display.push((ctx, parse_item_transform(v).map_err(|e| format!("display.{}: {e}", ctx.key()))?));
            }
        }
        for k in d.keys() {
            if !DisplayContext::WITH_TRANSFORM.iter().any(|c| c.key() == k) {
                m.warnings.push(format!("display 含未知上下文 `{k}`，已忽略"));
            }
        }
        // 原版反序列化规则：同一文件内缺左手时复制右手（渲染时再镜像）。
        for (left, right) in [
            (DisplayContext::ThirdpersonLefthand, DisplayContext::ThirdpersonRighthand),
            (DisplayContext::FirstpersonLefthand, DisplayContext::FirstpersonRighthand),
        ] {
            if !m.display.iter().any(|(c, _)| *c == left) {
                if let Some(t) = m.display.iter().find(|(c, _)| *c == right).map(|(_, t)| *t) {
                    m.display.push((left, t));
                }
            }
        }
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn display_clamps_and_left_copy() {
        let m = parse_model(&json!({"display": {"thirdperson_righthand": {"translation": [160, 8, 0], "scale": [9, 1, -9], "rotation": [0, 45, 10]}}})).unwrap();
        let (_, l) = m.display.iter().find(|(c, _)| *c == DisplayContext::ThirdpersonLefthand).unwrap();
        assert_eq!(l.translation, [5.0, 0.5, 0.0]);
        assert_eq!(l.scale, [4.0, 1.0, -4.0]);
        let mut d = DisplayTransforms::default();
        d.set(DisplayContext::ThirdpersonRighthand, *l);
        d.set(DisplayContext::ThirdpersonLefthand, *l);
        let r = d.matrix(DisplayContext::ThirdpersonRighthand).transform_point([0.0; 3]);
        let lp = d.matrix(DisplayContext::ThirdpersonLefthand).transform_point([0.0; 3]);
        assert_eq!(r[0], -lp[0]);
    }

    #[test]
    fn rotation_forms() {
        let m = parse_model(&json!({"elements": [
            {"from": [0,0,0], "to": [1,1,1], "rotation": {"origin": [8,8,8], "axis": "y", "angle": 30, "rescale": true}},
            {"from": [0,0,0], "to": [1,1,1], "rotation": {"origin": [8,8,8], "x": 10, "z": 70}}
        ]})).unwrap();
        let e = m.elements.unwrap();
        assert!(matches!(e[0].rotation, Some(ElementRotation::Single { axis: 1, rescale: true, .. })));
        assert!(matches!(e[1].rotation, Some(ElementRotation::Multi { angles: [10.0, 0.0, 70.0], .. })));
    }

    #[test]
    fn bad_models() {
        for v in [json!([]), json!({"elements": [{"from": [0, 0], "to": [1, 1, 1]}]}), json!({"elements": [{"from": [0,0,0], "to": [1,1,1], "light_emission": 16}]}), json!({"elements": [{"from": [0,0,0], "to": [1,1,1], "faces": {"top": {"texture": "#a"}}}]}), json!({"elements": [{"from": [0,0,0], "to": [40,1,1]}]})] {
            assert!(parse_model(&v).is_err(), "{v}");
        }
    }
}
