
use crate::diag::{DiagCode, Diagnostic};
use crate::frame::{DrawCall, EntityFrame, FrameData, LayerFrame, TickTime, TICKS_PER_SECOND};
use crate::library::{AssetLibrary, ResolvedItem};
use crate::math::{Mat4, Quat, Vec3};
use crate::model::DisplayContext;
use crate::transform::{parse_transformation, Transformation, TransformationValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

pub const TIMELINE_VERSION: u32 = 1;
pub const MAX_ENTITIES: usize = 4096;
pub const MAX_UPDATES_PER_ENTITY: usize = 4096;
pub const MAX_TICKS: u32 = 72_000;
pub const MAX_TELEPORT_DURATION: u32 = 59;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brightness {
    pub block: u8,
    pub sky: u8,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimelineSpec {
    pub version: u32,
    #[serde(default)]
    pub pack: Option<String>,
    #[serde(default)]
    pub duration_ticks: Option<u32>,
    #[serde(default)]
    pub meta: Option<Value>,
    pub entities: Vec<EntitySpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EntitySpec {
    pub id: String,
    pub spawn_tick: u32,
    #[serde(default)]
    pub lifetime: Option<u32>,
    #[serde(default)]
    pub cancel_tick: Option<u32>,
    pub item_model: String,
    #[serde(default)]
    pub item_display: DisplayContext,
    #[serde(default)]
    pub position: [f64; 3],
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub pitch: f32,
    #[serde(default)]
    pub billboard: Option<String>,
    #[serde(default)]
    pub transformation: Option<Value>,
    #[serde(default)]
    pub interpolation_duration: Option<u32>,
    #[serde(default)]
    pub teleport_duration: Option<u32>,
    #[serde(default)]
    pub brightness: Option<Brightness>,
    #[serde(default)]
    pub updates: Vec<UpdateSpec>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateSpec {
    pub tick: u32,
    #[serde(default)]
    pub item_model: Option<String>,
    #[serde(default)]
    pub item_display: Option<DisplayContext>,
    #[serde(default)]
    pub transformation: Option<Value>,
    #[serde(default)]
    pub interpolation_duration: Option<u32>,
    #[serde(default)]
    pub start_interpolation: Option<u32>,
    #[serde(default)]
    pub position: Option<[f64; 3]>,
    #[serde(default)]
    pub yaw: Option<f32>,
    #[serde(default)]
    pub pitch: Option<f32>,
    #[serde(default)]
    pub teleport_duration: Option<u32>,
    #[serde(default)]
    pub brightness: Option<Brightness>,
    #[serde(default)]
    pub clear_brightness: bool,
}

#[derive(Debug, Clone)]
struct TfSeg {
    set: u64,
    start: u64,
    duration: u32,
    from: Transformation,
    to: Transformation,
}

#[derive(Debug, Clone, Copy)]
struct Pose {
    pos: [f64; 3],
    yaw: f32,
    pitch: f32,
}

#[derive(Debug, Clone)]
struct PoseSeg {
    set: u64,
    duration: u32,
    from: Pose,
    to: Pose,
}

#[derive(Debug, Clone)]
struct CompiledEntity {
    id: String,
    spawn: u64,
    end: Option<u64>,
    models: Vec<(u64, String, Arc<ResolvedItem>, DisplayContext)>,
    tf: Vec<TfSeg>,
    pose: Vec<PoseSeg>,
    brightness: Vec<(u64, Option<Brightness>)>,
}

#[derive(Debug, Clone)]
pub struct Timeline {
    entities: Vec<CompiledEntity>,
    duration: u64,
    pub ambient: Brightness,
    pub daylight: f32,
    diagnostics: Vec<Diagnostic>,
}

fn wrap_deg(d: f32) -> f32 {
    let mut x = d % 360.0;
    if x >= 180.0 {
        x -= 360.0;
    }
    if x < -180.0 {
        x += 360.0;
    }
    x
}

impl Pose {
    fn lerp(&self, to: &Pose, t: f64) -> Pose {
        let tf = t as f32;
        Pose {
            pos: [0, 1, 2].map(|k| self.pos[k] + (to.pos[k] - self.pos[k]) * t),
            yaw: self.yaw + wrap_deg(to.yaw - self.yaw) * tf,
            pitch: self.pitch + wrap_deg(to.pitch - self.pitch) * tf,
        }
    }
}

impl TfSeg {
    fn at(&self, t: TickTime) -> Transformation {
        if t.tick < self.start {
            return self.from;
        }
        if self.duration == 0 {
            return self.to;
        }
        let p = (((t.tick - self.start) as f64 + t.frac) / self.duration as f64).min(1.0);
        self.from.interpolate(&self.to, p as f32)
    }
}

impl PoseSeg {
    fn at(&self, t: TickTime) -> Pose {
        if self.duration == 0 || t.tick < self.set {
            return if t.tick < self.set { self.from } else { self.to };
        }
        let p = (((t.tick - self.set) as f64 + t.frac) / self.duration as f64).min(1.0);
        self.from.lerp(&self.to, p)
    }
}

fn last_le<T>(v: &[T], tick: u64, key: impl Fn(&T) -> u64) -> Option<&T> {
    let i = v.partition_point(|x| key(x) <= tick);
    i.checked_sub(1).map(|i| &v[i])
}

fn parse_tf(v: &Value, subject: &str) -> Result<Transformation, Diagnostic> {
    match parse_transformation(v) {
        Ok(TransformationValue::Decomposed(t)) => Ok(t),
        Ok(TransformationValue::Matrix(_)) => Err(Diagnostic::error(DiagCode::InvalidTimeline, subject, "时间线的 transformation 暂只支持分解写法（矩阵写法需 SVD 分解后才能插值）")),
        Err(e) => Err(Diagnostic::error(DiagCode::InvalidTimeline, subject, e)),
    }
}

fn check_brightness(b: &Option<Brightness>, subject: &str) -> Result<(), Diagnostic> {
    match b {
        Some(b) if b.block > 15 || b.sky > 15 => Err(Diagnostic::error(DiagCode::InvalidTimeline, subject, "brightness 分量必须在 0..=15")),
        _ => Ok(()),
    }
}

impl Timeline {
    pub fn load_spec(path: impl AsRef<Path>) -> Result<TimelineSpec, Diagnostic> {
        let shown = path.as_ref().display().to_string();
        let bytes = std::fs::read(path.as_ref()).map_err(|e| Diagnostic::error(DiagCode::Io, &shown, e.to_string()))?;
        serde_json::from_slice(&bytes).map_err(|e| Diagnostic::error(DiagCode::InvalidTimeline, shown, e.to_string()))
    }

    pub fn compile(spec: &TimelineSpec, lib: &mut AssetLibrary) -> Result<Timeline, Vec<Diagnostic>> {
        let mut errors = Vec::new();
        let mut notes = Vec::new();
        if spec.version != TIMELINE_VERSION {
            errors.push(Diagnostic::error(DiagCode::InvalidTimeline, "version", format!("只支持 version {TIMELINE_VERSION}")));
        }
        if spec.entities.len() > MAX_ENTITIES {
            errors.push(Diagnostic::error(DiagCode::LimitExceeded, "entities", format!("实体数超过 {MAX_ENTITIES}")));
        }
        let mut ids = std::collections::HashSet::new();
        let mut entities = Vec::new();
        let mut max_end = 0u64;
        for (ei, e) in spec.entities.iter().enumerate() {
            let subj = format!("entities[{ei}]({})", e.id);
            let mut err = |d: Diagnostic| errors.push(d);
            if e.id.is_empty() || !ids.insert(e.id.clone()) {
                err(Diagnostic::error(DiagCode::InvalidTimeline, &subj, "id 为空或重复"));
            }
            if e.spawn_tick >= MAX_TICKS || e.lifetime.is_some_and(|l| l == 0 || l > MAX_TICKS) {
                err(Diagnostic::error(DiagCode::InvalidTimeline, &subj, format!("spawnTick 必须 < {MAX_TICKS}，lifetime 必须在 1..={MAX_TICKS}")));
            }
            if e.updates.len() > MAX_UPDATES_PER_ENTITY {
                err(Diagnostic::error(DiagCode::LimitExceeded, &subj, format!("updates 超过 {MAX_UPDATES_PER_ENTITY}")));
            }
            if let Some(b) = &e.billboard {
                if b != "fixed" {
                    err(Diagnostic::error(DiagCode::InvalidTimeline, &subj, format!("billboard `{b}` 依赖相机朝向，本模块只支持 fixed")));
                }
            }
            if !e.position.iter().all(|v| v.is_finite() && v.abs() <= 3.0e7) || !e.yaw.is_finite() || !e.pitch.is_finite() {
                err(Diagnostic::error(DiagCode::InvalidTimeline, &subj, "position/yaw/pitch 必须是有限数"));
            }
            if let Err(d) = check_brightness(&e.brightness, &subj) {
                err(d);
            }
            let spawn = e.spawn_tick as u64;
            let end = match (e.lifetime, e.cancel_tick) {
                (Some(l), Some(c)) => Some((spawn + l as u64).min(c as u64)),
                (Some(l), None) => Some(spawn + l as u64),
                (None, Some(c)) => Some(c as u64),
                (None, None) => None,
            };
            if end.is_some_and(|x| x <= spawn) {
                notes.push(Diagnostic::warning(DiagCode::InvalidTimeline, &subj, "cancelTick 不晚于 spawnTick，实体永不可见"));
            }
            let initial_tf = match &e.transformation {
                Some(v) => parse_tf(v, &format!("{subj}.transformation")).unwrap_or_else(|d| {
                    errors.push(d);
                    Transformation::IDENTITY
                }),
                None => Transformation::IDENTITY,
            };

            let mut interp = e.interpolation_duration.unwrap_or(0);
            let mut teleport = e.teleport_duration.unwrap_or(0).min(MAX_TELEPORT_DURATION);
            let mut display = e.item_display;
            let mut models = vec![(spawn, e.item_model.clone(), lib.item(&e.item_model), display)];
            let mut tf = vec![TfSeg { set: spawn, start: spawn, duration: 0, from: initial_tf, to: initial_tf }];
            let pose0 = Pose { pos: e.position, yaw: e.yaw, pitch: e.pitch };
            let mut pose = vec![PoseSeg { set: spawn, duration: 0, from: pose0, to: pose0 }];
            let mut brightness = vec![(spawn, e.brightness)];

            let mut updates: Vec<(usize, &UpdateSpec)> = e.updates.iter().enumerate().collect();
            updates.sort_by_key(|(i, u)| (u.tick, *i));
            for (ui, u) in updates {
                let us = format!("{subj}.updates[{ui}]@{}", u.tick);
                let t = u.tick as u64;
                if t < spawn {
                    errors.push(Diagnostic::error(DiagCode::InvalidTimeline, &us, "更新早于生成 tick"));
                    continue;
                }
                if end.is_some_and(|x| t >= x) {
                    notes.push(Diagnostic::info(DiagCode::InvalidTimeline, &us, "更新发生在实体移除之后，已忽略"));
                    continue;
                }
                if let Err(d) = check_brightness(&u.brightness, &us) {
                    errors.push(d);
                }
                if let Some(d) = u.interpolation_duration {
                    interp = d;
                }
                if let Some(d) = u.teleport_duration {
                    teleport = d.min(MAX_TELEPORT_DURATION);
                }
                if let Some(c) = u.item_display {
                    display = c;
                }
                if u.item_model.is_some() || u.item_display.is_some() {
                    let id = u.item_model.clone().unwrap_or_else(|| models.last().unwrap().1.clone());
                    models.push((t, id.clone(), lib.item(&id), display));
                }
                let at_spawn = t == spawn;
                if at_spawn && ((u.transformation.is_some() && interp > 0) || ((u.position.is_some() || u.yaw.is_some() || u.pitch.is_some()) && teleport > 0)) {
                    notes.push(Diagnostic::warning(DiagCode::InvalidTimeline, &us, "与生成同 tick 的插值/传送插值在客户端不会发生，按立即生效处理；如需动画请放到 spawnTick+1"));
                }
                if let Some(v) = &u.transformation {
                    match parse_tf(v, &format!("{us}.transformation")) {
                        Ok(to) => {
                            let from = if at_spawn { to } else { last_le(&tf, t, |s| s.set).unwrap().at(TickTime { tick: t, frac: 0.0 }) };
                            let start = t + u.start_interpolation.unwrap_or(0) as u64;
                            let duration = if at_spawn { 0 } else { interp };
                            tf.push(TfSeg { set: t, start, duration, from, to });
                        }
                        Err(d) => errors.push(d),
                    }
                }
                if u.position.is_some() || u.yaw.is_some() || u.pitch.is_some() {
                    let cur = last_le(&pose, t, |s| s.set).unwrap();
                    let from = cur.at(TickTime { tick: t, frac: 0.0 });
                    let mut to = cur.to;
                    if let Some(p) = u.position {
                        if !p.iter().all(|v| v.is_finite() && v.abs() <= 3.0e7) {
                            errors.push(Diagnostic::error(DiagCode::InvalidTimeline, &us, "position 必须是有限数"));
                        }
                        to.pos = p;
                    }
                    to.yaw = u.yaw.unwrap_or(to.yaw);
                    to.pitch = u.pitch.unwrap_or(to.pitch);
                    pose.push(PoseSeg { set: t, duration: if at_spawn { 0 } else { teleport }, from: if at_spawn { to } else { from }, to });
                }
                if u.brightness.is_some() || u.clear_brightness {
                    brightness.push((t, if u.clear_brightness { None } else { u.brightness }));
                }
            }
            let last_event = models.last().map(|m| m.0).unwrap_or(spawn).max(tf.last().map(|s| s.start + s.duration as u64).unwrap_or(spawn)).max(pose.last().map(|p| p.set + p.duration as u64).unwrap_or(spawn));
            max_end = max_end.max(end.unwrap_or(last_event + 1));
            entities.push(CompiledEntity { id: e.id.clone(), spawn, end, models, tf, pose, brightness });
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let duration = spec.duration_ticks.map(|d| d as u64).unwrap_or(max_end);
        Ok(Timeline { entities, duration, ambient: Brightness { block: 0, sky: 15 }, daylight: 1.0, diagnostics: notes })
    }

    pub fn duration_ticks(&self) -> u64 {
        self.duration
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn entity_spans(&self) -> Vec<(String, u64, Option<u64>)> {
        self.entities.iter().map(|e| (e.id.clone(), e.spawn, e.end)).collect()
    }

    pub fn sample(&self, lib: &AssetLibrary, t: TickTime) -> FrameData {
        self.sample_with_light(lib, t, |_| self.ambient)
    }

    pub fn sample_with_light(&self, lib: &AssetLibrary, t: TickTime, at: impl Fn(Vec3) -> Brightness) -> FrameData {
        let mut entities = Vec::new();
        for e in &self.entities {
            if t.tick < e.spawn || e.end.is_some_and(|end| t.tick >= end) {
                continue;
            }
            let (_, item_id, item, ctx) = last_le(&e.models, t.tick, |m| m.0).unwrap();
            let tf = last_le(&e.tf, t.tick, |s| s.set).unwrap().at(t);
            let pose = last_le(&e.pose, t.tick, |s| s.set).unwrap().at(t);
            let pos: Vec3 = pose.pos.map(|v| v as f32);
            let bright = last_le(&e.brightness, t.tick, |b| b.0).unwrap().1.unwrap_or_else(|| at(pos));
            let orient = Quat::rotation_yxz(-pose.yaw.to_radians(), pose.pitch.to_radians(), 0.0);
            let entity_matrix = Mat4::translation(pos) * orient.to_mat4() * tf.matrix();
            let layers = item_layers(item, *ctx, entity_matrix, bright, self.daylight, t, lib);
            entities.push(EntityFrame {
                id: e.id.clone(),
                item_model: item_id.clone(),
                item_display: *ctx,
                position: pos,
                yaw: pose.yaw,
                pitch: pose.pitch,
                transformation: tf,
                entity_matrix,
                block_light: bright.block,
                sky_light: bright.sky,
                age: (t.tick - e.spawn) as f64 + t.frac,
                layers,
            });
        }
        FrameData { time: t, seconds: t.as_f64() / TICKS_PER_SECOND as f64, entities }
    }

    pub fn sample_frame(&self, lib: &AssetLibrary, frame: u64, fps: u32, slowdown: u32) -> FrameData {
        self.sample(lib, TickTime::from_frame(frame, fps, slowdown))
    }

    pub fn frame_count(&self, fps: u32, slowdown: u32) -> u64 {
        (self.duration * fps.max(1) as u64 * slowdown.max(1) as u64).div_ceil(TICKS_PER_SECOND as u64)
    }
}

pub const ITEM_DISPLAY_Y_FLIP: bool = true;

pub fn light_factor(block: u8, sky: u8, daylight: f32) -> f32 {
    let curve = |level: f32| {
        let f = (level / 15.0).clamp(0.0, 1.0);
        f / (4.0 - 3.0 * f)
    };
    let b = curve(block as f32).max(curve(sky as f32 * daylight.clamp(0.0, 1.0)));
    let boosted = 1.0 - (1.0 - b).powi(4);
    (0.5 * b + 0.5 * boosted).max(0.03)
}

#[allow(clippy::too_many_arguments)]
pub fn item_layers(item: &ResolvedItem, ctx: DisplayContext, entity_matrix: Mat4, light: Brightness, daylight: f32, t: TickTime, lib: &AssetLibrary) -> Vec<LayerFrame> {
    let flip = if ITEM_DISPLAY_Y_FLIP { Quat::from_axis_angle([0.0, 1.0, 0.0], std::f32::consts::PI).to_mat4() } else { Mat4::IDENTITY };
    item.layers
        .iter()
        .map(|layer| {
            let model = layer.model.clone();
            let model_to_world = entity_matrix * flip * model.display.matrix(ctx) * layer.transform * Mat4::translation([-0.5; 3]);
            let draws = model
                .batches
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let tint = layer.tint(b.tint_index);
                    let block_light = light.block.max(b.light_emission);
                    DrawCall {
                        batch: i,
                        texture: b.texture,
                        texture_frame: lib.texture(b.texture).frame_at(t.tick),
                        material: b.material,
                        color: [tint[0], tint[1], tint[2], 1.0],
                        block_light,
                        sky_light: light.sky,
                        light_factor: light_factor(block_light, light.sky, daylight),
                        emissive: b.light_emission as f32 / 15.0,
                        shade: b.shade,
                    }
                })
                .collect();
            LayerFrame { model_id: model.id.clone(), model_to_world, draws, model }
        })
        .collect()
}
