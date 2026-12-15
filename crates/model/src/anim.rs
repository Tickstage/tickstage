//! 动画：通道、关键帧与插值（linear / step / Catmull-Rom / bezier）。
//!
//! 与 Blockbench 预览一致的约定（见 docs/model.md §动画约定）：
//! - 关键帧时间单位为秒；采样时由 tick（20/s）换算。
//! - 同一关键帧可有两个 data_points：`[0]` 为到达值，`[1]` 为离开值（不连续跳变）。
//! - 旋转/位移在套用到骨骼时取反 X、Y 旋转与 X 位移（见 `pose.rs`），此处只存原值。

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::diag::Diagnostics;
use crate::model::{limits, num, Bone};
use crate::molang::{self, EvalCtx, Expr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopMode {
    /// 播完后不再贡献（回到静止姿态）。
    Once,
    /// 播完后停在最后一帧。
    Hold,
    /// 循环。
    Loop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChannelKind {
    /// 欧拉角增量（度）。
    Rotation,
    /// 位移增量（像素）。
    Position,
    /// 缩放倍数。
    Scale,
    /// `color`（兼容 `ember_color`）：RGB 乘数，1 为原色，可大于 1，下限 0。
    Color,
    /// `opacity`（兼容 `ember_opacity`）：透明度乘数，1 为原值，可大于 1，下限 0。
    Opacity,
    /// `uv_offset`（兼容 `ember_uv`）：UV 偏移，单位为贴图 UV 空间（`uv_width/uv_height`），x 向右、y 向下。
    Uv,
}

impl ChannelKind {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "rotation" => Self::Rotation,
            "position" => Self::Position,
            "scale" => Self::Scale,
            "color" | "ember_color" => Self::Color,
            "opacity" | "ember_opacity" => Self::Opacity,
            "uv_offset" | "ember_uv" => Self::Uv,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Rotation => "rotation",
            Self::Position => "position",
            Self::Scale => "scale",
            Self::Color => "color",
            Self::Opacity => "opacity",
            Self::Uv => "uv_offset",
        }
    }
    /// 材质通道（颜色、透明度、UV 偏移）。sidecar 只能覆盖这类通道。
    pub fn is_material(self) -> bool {
        matches!(self, Self::Color | Self::Opacity | Self::Uv)
    }
    pub fn axes(self) -> usize {
        match self {
            Self::Opacity => 1,
            Self::Uv => 2,
            _ => 3,
        }
    }
    pub fn default_value(self) -> f32 {
        match self {
            Self::Scale | Self::Color | Self::Opacity => 1.0,
            _ => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interp {
    Linear,
    Step,
    CatmullRom,
    Bezier,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BezierHandles {
    pub left_time: [f32; 3],
    pub left_value: [f32; 3],
    pub right_time: [f32; 3],
    pub right_value: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct Keyframe {
    /// 秒。
    pub time: f32,
    pub interp: Interp,
    /// 到达值，每轴一个表达式（长度 = `ChannelKind::axes`）。
    pub pre: Vec<Expr>,
    /// 离开值（第二个 data_point）；`None` 表示与到达值相同。
    pub post: Option<Vec<Expr>>,
    pub bezier: BezierHandles,
}

impl Keyframe {
    fn pre(&self, axis: usize, ctx: &EvalCtx) -> f32 {
        self.pre[axis].eval(ctx)
    }
    fn post(&self, axis: usize, ctx: &EvalCtx) -> f32 {
        self.post.as_ref().unwrap_or(&self.pre)[axis].eval(ctx)
    }
}

#[derive(Debug, Clone)]
pub struct Channel {
    pub kind: ChannelKind,
    /// 按时间排序。
    pub keys: Vec<Keyframe>,
}

const EPS: f32 = 1.0 / 1200.0;

impl Channel {
    /// 在片段时间 `ctx.anim_time`（秒）采样，返回 3 轴（不足 3 轴的补默认值）。
    pub fn sample(&self, ctx: &EvalCtx) -> [f32; 3] {
        let mut out = [self.kind.default_value(); 3];
        for (axis, o) in out.iter_mut().enumerate().take(self.kind.axes()) {
            *o = self.sample_axis(axis, ctx);
        }
        out
    }

    fn sample_axis(&self, axis: usize, ctx: &EvalCtx) -> f32 {
        let t = ctx.anim_time;
        let keys = &self.keys;
        if keys.is_empty() {
            return self.kind.default_value();
        }
        let split = keys.partition_point(|k| k.time < t);
        let before = split.checked_sub(1);
        let after = (split < keys.len()).then_some(split);
        match (before, after) {
            (Some(b), _) if (keys[b].time - t).abs() < EPS => keys[b].pre(axis, ctx),
            (_, Some(a)) if (keys[a].time - t).abs() < EPS => keys[a].pre(axis, ctx),
            (Some(b), _) if keys[b].interp == Interp::Step => keys[b].post(axis, ctx),
            (Some(b), None) => keys[b].post(axis, ctx),
            (None, Some(a)) => keys[a].pre(axis, ctx),
            (None, None) => self.kind.default_value(),
            (Some(b), Some(a)) => {
                let (kb, ka) = (&keys[b], &keys[a]);
                let span = ka.time - kb.time;
                let alpha = if span > 0.0 { ((t - kb.time) / span).clamp(0.0, 1.0) } else { 1.0 };
                let p1 = kb.post(axis, ctx);
                let p2 = ka.pre(axis, ctx);
                if kb.interp == Interp::CatmullRom || ka.interp == Interp::CatmullRom {
                    let p0 = match b.checked_sub(1) {
                        Some(bp) if kb.post.is_none() => keys[bp].post(axis, ctx),
                        _ => p1,
                    };
                    let p3 = match keys.get(a + 1) {
                        Some(ap) if ka.post.is_none() => ap.pre(axis, ctx),
                        _ => p2,
                    };
                    catmull_rom(alpha, p0, p1, p2, p3)
                } else if kb.interp == Interp::Bezier || ka.interp == Interp::Bezier {
                    let (h1t, h1v) = if kb.interp == Interp::Bezier { (kb.bezier.right_time[axis], kb.bezier.right_value[axis]) } else { (0.0, 0.0) };
                    let (h2t, h2v) = if ka.interp == Interp::Bezier { (ka.bezier.left_time[axis], ka.bezier.left_value[axis]) } else { (0.0, 0.0) };
                    bezier(t, [kb.time, p1], [kb.time + h1t, p1 + h1v], [ka.time + h2t, p2 + h2v], [ka.time, p2])
                } else {
                    p1 + (p2 - p1) * alpha
                }
            }
        }
    }
}

/// 均匀 Catmull-Rom（张力 0.5），与 Blockbench 使用的 three.js SplineCurve 一致。
pub fn catmull_rom(t: f32, p0: f32, p1: f32, p2: f32, p3: f32) -> f32 {
    let v0 = (p2 - p0) * 0.5;
    let v1 = (p3 - p1) * 0.5;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * p1 - 2.0 * p2 + v0 + v1) * t3 + (-3.0 * p1 + 3.0 * p2 - 2.0 * v0 - v1) * t2 + v0 * t + p1
}

/// 时间-数值平面上的三次贝塞尔：控制点时间被夹到区间内保证单调，二分求参数。
fn bezier(t: f32, p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2]) -> f32 {
    let (t0, t1) = (p0[0], p3[0]);
    let c1 = p1[0].clamp(t0, t1);
    let c2 = p2[0].clamp(t0, t1);
    let eval = |s: f32, a: f32, b: f32, c: f32, d: f32| {
        let u = 1.0 - s;
        u * u * u * a + 3.0 * u * u * s * b + 3.0 * u * s * s * c + s * s * s * d
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..32 {
        let mid = 0.5 * (lo + hi);
        if eval(mid, t0, c1, c2, t1) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    eval(0.5 * (lo + hi), p0[1], p1[1], p2[1], p3[1])
}

#[derive(Debug, Clone)]
pub struct Track {
    pub bone: usize,
    pub channels: Vec<Channel>,
}

impl Track {
    pub fn channel(&self, kind: ChannelKind) -> Option<&Channel> {
        self.channels.iter().find(|c| c.kind == kind)
    }
}

/// effects 动画器里的粒子/声音/脚本关键帧，原样暴露给接线方（本 crate 不生成粒子）。
#[derive(Debug, Clone, PartialEq)]
pub struct EffectEvent {
    pub time: f32,
    /// `particle` / `sound` / `timeline`。
    pub channel: String,
    pub effect: String,
    pub locator: String,
    pub script: String,
}

#[derive(Debug, Clone)]
pub struct Animation {
    pub name: String,
    pub uuid: String,
    pub loop_mode: LoopMode,
    /// 秒。
    pub length: f32,
    /// bbmodel `override`：播放时清除更低层在同一骨骼同一通道上的贡献。
    pub override_previous: bool,
    pub start_delay: f32,
    pub loop_delay: f32,
    /// `blend_weight`，空为 1。
    pub blend_weight: Expr,
    pub tracks: Vec<Track>,
    pub events: Vec<EffectEvent>,
}

impl Animation {
    pub fn track(&self, bone: usize) -> Option<&Track> {
        self.tracks.iter().find(|t| t.bone == bone)
    }

    /// 片段时间窗 `[from, to)` 内（秒）触发的效果事件。
    pub fn events_between(&self, from: f32, to: f32) -> impl Iterator<Item = &EffectEvent> {
        self.events.iter().filter(move |e| e.time >= from && e.time < to)
    }
}

// ---------------------------------------------------------------- 读取

/// 读取动画所需的模型上下文。
pub(crate) struct LoadCtx<'a> {
    pub bones: &'a [Bone],
    pub bone_by_uuid: &'a HashMap<&'a str, usize>,
    /// 每根骨骼自身元素引用的序列帧贴图名（`None` 为没有），用于 V 偏移警告。
    pub sequence_texture: &'a [Option<String>],
}

pub(crate) fn load_animations(v: Option<&Value>, cx: &LoadCtx, d: &mut Diagnostics) -> Vec<Animation> {
    let mut out = Vec::new();
    let Some(arr) = v.and_then(Value::as_array) else { return out };
    for (i, av) in arr.iter().enumerate() {
        let path = format!("animations[{i}]");
        if out.len() >= limits::MAX_ANIMATIONS {
            d.error("limit_exceeded", &path, "动画过多，其余丢弃");
            break;
        }
        let Some(ao) = av.as_object() else {
            d.error("bad_animation", &path, "动画不是对象，已丢弃");
            continue;
        };
        out.push(load_animation(ao, &path, cx, d));
    }
    out
}

fn const_expr(v: Option<&Value>, path: &str, d: &mut Diagnostics) -> f32 {
    let Some(v) = v else { return 0.0 };
    if let Some(x) = num(v) {
        return x;
    }
    let s = v.as_str().unwrap_or("");
    match molang::parse(s) {
        Ok(e) => match e.constant() {
            Some(x) => x,
            None => {
                d.warn("molang_not_constant", path, format!("`{s}` 依赖时间，此字段只支持常量，按 0 处理"));
                0.0
            }
        },
        Err(e) => {
            d.warn("molang_unsupported", path, format!("`{s}` 无法计算（{e}），按 0 处理"));
            0.0
        }
    }
}

fn load_animation(ao: &Map<String, Value>, path: &str, cx: &LoadCtx, d: &mut Diagnostics) -> Animation {
    let name = ao.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let loop_mode = match ao.get("loop").and_then(Value::as_str).unwrap_or("once") {
        "loop" => LoopMode::Loop,
        "hold" => LoopMode::Hold,
        "once" => LoopMode::Once,
        other => {
            d.warn("bad_loop_mode", format!("{path}.loop"), format!("未知循环模式 `{other}`，按 once"));
            LoopMode::Once
        }
    };
    let blend_weight = match ao.get("blend_weight") {
        None | Some(Value::Null) => Expr::Num(1.0),
        Some(v) => match num(v) {
            Some(x) => Expr::Num(x),
            None => {
                let s = v.as_str().unwrap_or("");
                if s.trim().is_empty() {
                    Expr::Num(1.0)
                } else {
                    molang::parse(s).unwrap_or_else(|e| {
                        d.warn("molang_unsupported", format!("{path}.blend_weight"), format!("`{s}` 无法计算（{e}），按 1 处理"));
                        Expr::Num(1.0)
                    })
                }
            }
        },
    };
    if ao.get("anim_time_update").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()) {
        d.warn("unsupported_field", format!("{path}.anim_time_update"), "anim_time_update 不支持，片段时间按真实时间推进");
    }

    let mut tracks: Vec<Track> = Vec::new();
    let mut events = Vec::new();
    if let Some(animators) = ao.get("animators").and_then(Value::as_object) {
        for (key, anv) in animators {
            let apath = format!("{path}.animators.{key}");
            let Some(an) = anv.as_object() else { continue };
            let ty = an.get("type").and_then(Value::as_str).unwrap_or("bone");
            let kfs: &[Value] = an.get("keyframes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            if ty == "effect" || key == "effects" {
                load_effects(kfs, &apath, &mut events, d);
                continue;
            }
            if ty != "bone" && ty != "group" {
                if !kfs.is_empty() {
                    d.warn("unsupported_animator", &apath, format!("`{ty}` 动画器（{}）不支持，已忽略", an.get("name").and_then(Value::as_str).unwrap_or("")));
                }
                continue;
            }
            let an_name = an.get("name").and_then(Value::as_str).unwrap_or("");
            let bone = match cx.bone_by_uuid.get(key.as_str()) {
                Some(b) => *b,
                None => match cx.bones.iter().position(|b| b.name == an_name) {
                    Some(b) if !an_name.is_empty() => {
                        d.info("animator_matched_by_name", &apath, format!("uuid 未匹配，按名字 `{an_name}` 绑定"));
                        b
                    }
                    _ => {
                        if !kfs.is_empty() {
                            d.warn("animator_target_missing", &apath, format!("找不到目标骨骼 `{an_name}`，该动画器已忽略"));
                        }
                        continue;
                    }
                },
            };
            let track_idx = match tracks.iter().position(|t| t.bone == bone) {
                Some(i) => i,
                None => {
                    tracks.push(Track { bone, channels: Vec::new() });
                    tracks.len() - 1
                }
            };
            ingest_keyframes(&mut tracks[track_idx], kfs, &apath, false, cx.sequence_texture.get(bone).and_then(Option::as_deref), d);
        }
    }
    let mut max_time = 0.0f32;
    for tr in &mut tracks {
        tr.finish();
        for ch in &tr.channels {
            if let Some(k) = ch.keys.last() {
                max_time = max_time.max(k.time);
            }
        }
    }
    tracks.retain(|t| !t.channels.is_empty());
    events.sort_by(|a: &EffectEvent, b| a.time.total_cmp(&b.time));

    let mut length = ao.get("length").and_then(num).unwrap_or(0.0);
    if length <= 0.0 {
        length = max_time.max(events.last().map(|e| e.time).unwrap_or(0.0));
        d.info("derived_length", format!("{path}.length"), format!("动画 `{name}` 未声明长度，按最后关键帧取 {length}s"));
    }

    Animation {
        uuid: ao.get("uuid").and_then(Value::as_str).unwrap_or("").to_string(),
        loop_mode,
        length,
        override_previous: ao.get("override").and_then(Value::as_bool).unwrap_or(false),
        start_delay: const_expr(ao.get("start_delay"), &format!("{path}.start_delay"), d).max(0.0),
        loop_delay: const_expr(ao.get("loop_delay"), &format!("{path}.loop_delay"), d).max(0.0),
        blend_weight,
        tracks,
        events,
        name,
    }
}

impl Track {
    /// 通道按种类排序，关键帧按时间排序。
    pub(crate) fn finish(&mut self) {
        self.channels.sort_by_key(|c| c.kind);
        for ch in &mut self.channels {
            ch.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        }
    }
}

/// 把一组 bbmodel 格式的关键帧读入轨道。`material_only` 时只接受材质通道（sidecar）。
/// `sequence` 为该骨骼自身元素引用的序列帧贴图名：V 偏移在序列帧上会被忽略，此处给出可定位警告。
pub(crate) fn ingest_keyframes(tr: &mut Track, kfs: &[Value], apath: &str, material_only: bool, sequence: Option<&str>, d: &mut Diagnostics) {
    for (k, kv) in kfs.iter().enumerate() {
        let kpath = format!("{apath}.keyframes[{k}]");
        let Some(ko) = kv.as_object() else { continue };
        let ch_name = ko.get("channel").and_then(Value::as_str).unwrap_or("");
        let Some(kind) = ChannelKind::from_name(ch_name) else {
            d.warn("unknown_channel", &kpath, format!("未知通道 `{ch_name}`，关键帧已忽略"));
            continue;
        };
        if material_only && !kind.is_material() {
            d.warn("sidecar_channel_not_material", format!("{kpath}.channel"), format!("sidecar 只覆盖材质通道，`{ch_name}` 已忽略"));
            continue;
        }
        let Some(kf) = load_keyframe(ko, kind, &kpath, d) else { continue };
        if kind == ChannelKind::Uv {
            if let Some(tex) = sequence {
                let points = std::iter::once(&kf.pre).chain(kf.post.as_ref());
                for (j, p) in points.enumerate() {
                    if p.get(1).is_some_and(|e| e.constant() != Some(0.0)) {
                        d.warn(
                            "uv_v_ignored_on_sequence",
                            format!("{kpath}.data_points[{j}].y"),
                            format!("骨骼元素使用序列帧贴图 `{tex}`，V 偏移会被忽略（只滚 U，避免串帧）"),
                        );
                    }
                }
            }
        }
        let ch = match tr.channels.iter().position(|c| c.kind == kind) {
            Some(i) => &mut tr.channels[i],
            None => {
                tr.channels.push(Channel { kind, keys: Vec::new() });
                tr.channels.last_mut().unwrap()
            }
        };
        if ch.keys.len() >= limits::MAX_KEYFRAMES_PER_CHANNEL {
            d.error("limit_exceeded", &kpath, "通道关键帧过多，其余丢弃");
            continue;
        }
        ch.keys.push(kf);
    }
}

fn load_keyframe(ko: &Map<String, Value>, kind: ChannelKind, path: &str, d: &mut Diagnostics) -> Option<Keyframe> {
    let mut time = ko.get("time").and_then(num).unwrap_or(0.0);
    if time < 0.0 {
        d.warn("bad_time", format!("{path}.time"), "关键帧时间为负，按 0");
        time = 0.0;
    }
    let interp = match ko.get("interpolation").and_then(Value::as_str).unwrap_or("linear") {
        "linear" => Interp::Linear,
        "step" => Interp::Step,
        "catmullrom" => Interp::CatmullRom,
        "bezier" => Interp::Bezier,
        other => {
            d.warn("bad_interpolation", format!("{path}.interpolation"), format!("未知插值 `{other}`，按 linear"));
            Interp::Linear
        }
    };
    let dps = ko.get("data_points").and_then(Value::as_array);
    let Some(dps) = dps.filter(|a| !a.is_empty()) else {
        d.warn("bad_keyframe", path, "关键帧缺少 data_points，已忽略");
        return None;
    };
    if dps.len() > 2 {
        d.warn("bad_keyframe", format!("{path}.data_points"), "多于 2 个 data_points，只取前两个");
    }
    let pre = load_point(&dps[0], kind, &format!("{path}.data_points[0]"), d);
    let post = dps.get(1).map(|p| load_point(p, kind, &format!("{path}.data_points[1]"), d));
    let vec3 = |k: &str| -> [f32; 3] {
        let a = ko.get(k).and_then(Value::as_array);
        let mut out = [0.0; 3];
        for (i, o) in out.iter_mut().enumerate() {
            *o = a.and_then(|a| a.get(i)).and_then(num).unwrap_or(0.0);
        }
        out
    };
    let mut bezier = BezierHandles {
        left_time: vec3("bezier_left_time"),
        left_value: vec3("bezier_left_value"),
        right_time: vec3("bezier_right_time"),
        right_value: vec3("bezier_right_value"),
    };
    if interp == Interp::Bezier {
        if !ko.contains_key("bezier_left_time") {
            bezier.left_time = [-0.1; 3];
        }
        if !ko.contains_key("bezier_right_time") {
            bezier.right_time = [0.1; 3];
        }
    }
    Some(Keyframe { time, interp, pre, post, bezier })
}

fn load_point(p: &Value, kind: ChannelKind, path: &str, d: &mut Diagnostics) -> Vec<Expr> {
    let po = p.as_object();
    let axes = ["x", "y", "z"];
    let def = kind.default_value();
    let mut out = Vec::with_capacity(kind.axes());
    for (i, ax) in axes.iter().take(kind.axes()).enumerate() {
        let v = po.and_then(|o| o.get(*ax));
        let e = match v {
            None => {
                // 缩放只给 x 时按等比处理。
                if kind == ChannelKind::Scale && i > 0 {
                    if let Some(x) = out.first().cloned() {
                        out.push(x);
                        continue;
                    }
                }
                Expr::Num(def)
            }
            Some(v) => match num(v) {
                Some(x) => Expr::Num(x),
                None => {
                    let s = v.as_str().unwrap_or("");
                    match molang::parse(s) {
                        Ok(e) => e,
                        Err(err) => {
                            d.warn(
                                "molang_unsupported",
                                format!("{path}.{ax}"),
                                format!("{} 通道表达式 `{s}` 无法计算（{err}），采样时按 {def} 处理", kind.name()),
                            );
                            Expr::Num(def)
                        }
                    }
                }
            },
        };
        if let Some(c) = e.constant() {
            if matches!(kind, ChannelKind::Color | ChannelKind::Opacity) && c < 0.0 {
                d.warn("value_out_of_range", format!("{path}.{ax}"), format!("{} 乘数 {c} 为负，采样时按 0", kind.name()));
            }
        }
        out.push(e);
    }
    out
}

fn load_effects(kfs: &[Value], path: &str, events: &mut Vec<EffectEvent>, d: &mut Diagnostics) {
    for (k, kv) in kfs.iter().enumerate() {
        let Some(ko) = kv.as_object() else { continue };
        let channel = ko.get("channel").and_then(Value::as_str).unwrap_or("").to_string();
        if !matches!(channel.as_str(), "particle" | "sound" | "timeline") {
            d.warn("unknown_channel", format!("{path}.keyframes[{k}]"), format!("effects 未知通道 `{channel}`"));
            continue;
        }
        let time = ko.get("time").and_then(num).unwrap_or(0.0).max(0.0);
        for dp in ko.get("data_points").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            let s = |k: &str| dp.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            events.push(EffectEvent { time, channel: channel.clone(), effect: s("effect"), locator: s("locator"), script: s("script") });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(time: f32, v: f32, interp: Interp) -> Keyframe {
        Keyframe { time, interp, pre: vec![Expr::Num(v); 3], post: None, bezier: BezierHandles::default() }
    }
    fn at(c: &Channel, t: f32) -> f32 {
        c.sample(&EvalCtx { anim_time: t, life_time: 0.0 })[0]
    }

    #[test]
    fn linear_step_catmull() {
        let lin = Channel { kind: ChannelKind::Position, keys: vec![key(0.0, 0.0, Interp::Linear), key(1.0, 10.0, Interp::Linear)] };
        assert_eq!(at(&lin, 0.5), 5.0);
        assert_eq!(at(&lin, 2.0), 10.0);
        assert_eq!(at(&lin, -1.0), 0.0);
        let step = Channel { kind: ChannelKind::Position, keys: vec![key(0.0, 0.0, Interp::Step), key(1.0, 10.0, Interp::Linear)] };
        assert_eq!(at(&step, 0.99), 0.0);
        assert_eq!(at(&step, 1.0), 10.0);
        let cr = Channel {
            kind: ChannelKind::Position,
            keys: vec![key(0.0, 0.0, Interp::CatmullRom), key(1.0, 10.0, Interp::CatmullRom), key(2.0, 0.0, Interp::CatmullRom)],
        };
        // 经过关键帧且在峰值附近平滑
        assert_eq!(at(&cr, 1.0), 10.0);
        let a = at(&cr, 0.9);
        let b = at(&cr, 1.1);
        assert!((a - b).abs() < 1e-4 && a < 10.0 && a > 9.0, "{a} {b}");
    }

    #[test]
    fn discontinuous_keyframe_uses_post_after_time() {
        let mut k0 = key(0.0, 0.0, Interp::Linear);
        k0.post = Some(vec![Expr::Num(5.0); 3]);
        let c = Channel { kind: ChannelKind::Position, keys: vec![k0, key(1.0, 15.0, Interp::Linear)] };
        assert_eq!(at(&c, 0.0), 0.0);
        assert_eq!(at(&c, 0.5), 10.0);
    }

    #[test]
    fn bezier_endpoints() {
        let mut a = key(0.0, 0.0, Interp::Bezier);
        a.bezier.right_time = [0.3; 3];
        let mut b = key(1.0, 10.0, Interp::Bezier);
        b.bezier.left_time = [-0.3; 3];
        let c = Channel { kind: ChannelKind::Position, keys: vec![a, b] };
        assert!((at(&c, 0.5) - 5.0).abs() < 1e-3);
        assert!(at(&c, 0.1) < 1.0);
    }
}
