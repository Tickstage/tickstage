//! 场景文件与运行时时间轴。

use crate::camera::{
    sample_camera_effects, CameraEffectConfig, CameraLimits, CameraPose, CameraSample,
    OverlaySample,
};
use crate::decal::{
    build_decal_meshes, decal_events, decal_schedule, decal_state, estimate_decal_vertices,
    DecalConfig, DecalEventKind, DecalState, MAX_TICKS,
};
use crate::error::{Check, FxError, FxErrorCode, FxResult};
use crate::ground::{Ground, GroundConfig};
use crate::math::Vec3;
use crate::mesh::FxMesh;
use crate::ribbon::{build_ribbon_mesh, AnchorPair, AnchorSource, KeyTrack, RibbonConfig};
use serde::{Deserialize, Serialize};

pub const FORMAT: &str = "studio-spatial-fx";
pub const FORMAT_VERSION: u32 = 1;

pub const MAX_DECALS: usize = 1024;
pub const MAX_RIBBONS: usize = 1024;
pub const MAX_CAMERA_EFFECTS: usize = 1024;
const MAX_DECAL_COARSEN: f64 = 16.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObserverConfig {
    pub id: String,
    pub eye: [f64; 3],
    pub target: [f64; 3],
    #[serde(default = "default_fov")]
    pub fov_deg: f64,
}

fn default_fov() -> f64 {
    70.0
}

impl ObserverConfig {
    pub fn pose(&self) -> CameraPose {
        CameraPose {
            eye: self.eye,
            target: self.target,
            fov_deg: self.fov_deg,
        }
    }
}

/// 每帧输出预算。超出时先降低贴花细分（形状保持完整），仍超出则按列表顺序丢弃后面的实例并报告。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FxBudget {
    #[serde(default = "b_vertices")]
    pub max_vertices: usize,
    #[serde(default = "b_ribbon_points")]
    pub max_ribbon_points: usize,
}

fn b_vertices() -> usize {
    262_144
}
fn b_ribbon_points() -> usize {
    2048
}

impl Default for FxBudget {
    fn default() -> Self {
        FxBudget {
            max_vertices: b_vertices(),
            max_ribbon_points: b_ribbon_points(),
        }
    }
}

/// 场景文件（版本 1）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FxScene {
    /// 固定为 `"studio-spatial-fx"`。
    pub format: String,
    /// 固定为 1。
    pub version: u32,
    pub id: String,
    pub duration_ticks: f64,
    #[serde(default)]
    pub ground: Option<GroundConfig>,
    #[serde(default)]
    pub observers: Vec<ObserverConfig>,
    #[serde(default)]
    pub decals: Vec<DecalConfig>,
    #[serde(default)]
    pub ribbons: Vec<RibbonConfig>,
    #[serde(default)]
    pub camera_effects: Vec<CameraEffectConfig>,
    #[serde(default)]
    pub camera_limits: CameraLimits,
    #[serde(default)]
    pub budget: FxBudget,
    /// 不参与求值，供上游记录来源/备注。
    #[serde(default)]
    pub meta: Option<serde_json::Value>,
}

pub fn validate_id(id: &str, path: &str) -> FxResult<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(FxError::new(
            FxErrorCode::OutOfRange,
            path,
            "id must be 1..=128 chars of [A-Za-z0-9._-]",
        ));
    }
    Ok(())
}

fn check_unique<'a>(ids: impl Iterator<Item = (usize, &'a str)>, list: &str) -> FxResult<()> {
    let mut seen = std::collections::BTreeSet::new();
    for (i, id) in ids {
        if !seen.insert(id) {
            return Err(FxError::new(
                FxErrorCode::DuplicateId,
                format!("{list}[{i}].id"),
                format!("duplicate id `{id}`"),
            ));
        }
    }
    Ok(())
}

impl FxScene {
    pub fn from_json(text: &str) -> FxResult<FxScene> {
        // 先看版本，再做严格解析，保证未来版本给出 unsupported_version 而不是字段错误。
        let raw: serde_json::Value = serde_json::from_str(text)
            .map_err(|e| FxError::new(FxErrorCode::InvalidJson, "", e.to_string()))?;
        match raw.get("format").and_then(|v| v.as_str()) {
            Some(FORMAT) => {}
            _ => {
                return Err(FxError::new(
                    FxErrorCode::UnsupportedFormat,
                    "format",
                    format!("format must be \"{FORMAT}\""),
                ))
            }
        }
        match raw.get("version").and_then(|v| v.as_u64()) {
            Some(v) if v == FORMAT_VERSION as u64 => {}
            other => {
                return Err(FxError::new(
                    FxErrorCode::UnsupportedVersion,
                    "version",
                    format!("unsupported version {other:?}, expected {FORMAT_VERSION}"),
                ))
            }
        }
        let scene: FxScene = serde_json::from_value(raw)
            .map_err(|e| FxError::new(FxErrorCode::InvalidJson, "", e.to_string()))?;
        scene.validate()?;
        Ok(scene)
    }

    pub fn validate(&self) -> FxResult<()> {
        let c = Check { path: "" };
        if self.format != FORMAT {
            return Err(FxError::new(
                FxErrorCode::UnsupportedFormat,
                "format",
                "bad format",
            ));
        }
        if self.version != FORMAT_VERSION {
            return Err(FxError::new(
                FxErrorCode::UnsupportedVersion,
                "version",
                "bad version",
            ));
        }
        validate_id(&self.id, "id")?;
        c.range("durationTicks", self.duration_ticks, 1.0, MAX_TICKS)?;
        if let Some(g) = &self.ground {
            g.validate("ground")?;
        }
        for (name, n, max) in [
            ("decals", self.decals.len(), MAX_DECALS),
            ("ribbons", self.ribbons.len(), MAX_RIBBONS),
            (
                "cameraEffects",
                self.camera_effects.len(),
                MAX_CAMERA_EFFECTS,
            ),
            ("observers", self.observers.len(), 64),
        ] {
            if n > max {
                return Err(FxError::new(
                    FxErrorCode::LimitExceeded,
                    name,
                    format!("at most {max} entries"),
                ));
            }
        }
        for (i, o) in self.observers.iter().enumerate() {
            let p = format!("observers[{i}]");
            validate_id(&o.id, &format!("{p}.id"))?;
            let oc = Check { path: &p };
            oc.vec("eye", o.eye, 30_000_000.0)?;
            oc.vec("target", o.target, 30_000_000.0)?;
            oc.range("fovDeg", o.fov_deg, 1.0, 170.0)?;
            if Vec3::from_array(o.eye).distance(Vec3::from_array(o.target)) < 1e-6 {
                return Err(FxError::new(
                    FxErrorCode::Degenerate,
                    format!("{p}.target"),
                    "eye and target coincide",
                ));
            }
        }
        check_unique(
            self.observers
                .iter()
                .enumerate()
                .map(|(i, o)| (i, o.id.as_str())),
            "observers",
        )?;
        for (i, d) in self.decals.iter().enumerate() {
            d.validate(&format!("decals[{i}]"))?;
        }
        for (i, r) in self.ribbons.iter().enumerate() {
            r.validate(&format!("ribbons[{i}]"))?;
        }
        for (i, e) in self.camera_effects.iter().enumerate() {
            e.validate(&format!("cameraEffects[{i}]"))?;
            if !self.observers.is_empty() && !self.observers.iter().any(|o| o.id == e.observer) {
                return Err(FxError::new(
                    FxErrorCode::UnknownReference,
                    format!("cameraEffects[{i}].observer"),
                    format!("unknown observer `{}`", e.observer),
                ));
            }
        }
        // 贴花与拖尾共用网格 id 空间（FxMesh.source_id）。
        let mesh_ids = self
            .decals
            .iter()
            .map(|d| d.id.as_str())
            .chain(self.ribbons.iter().map(|r| r.id.as_str()));
        check_unique(mesh_ids.enumerate(), "decals|ribbons")?;
        check_unique(
            self.camera_effects
                .iter()
                .enumerate()
                .map(|(i, e)| (i, e.id.as_str())),
            "cameraEffects",
        )?;
        self.camera_limits.validate("cameraLimits")?;
        if self.budget.max_vertices < 64 || self.budget.max_vertices > 16_000_000 {
            return Err(FxError::new(
                FxErrorCode::OutOfRange,
                "budget.maxVertices",
                "maxVertices must be 64..=16000000",
            ));
        }
        if self.budget.max_ribbon_points < 8 || self.budget.max_ribbon_points > 65536 {
            return Err(FxError::new(
                FxErrorCode::OutOfRange,
                "budget.maxRibbonPoints",
                "maxRibbonPoints must be 8..=65536",
            ));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 运行时
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FxEventKind {
    DecalSpawned,
    /// 蓄力结束：技能生效时刻。
    DecalChargeComplete,
    DecalCancelled,
    DecalExpired,
    /// 拖尾最后一段寿命耗尽，网格彻底消失。
    RibbonExpired,
    /// 镜头效果归零。
    CameraEffectEnded,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxEvent {
    pub tick: f64,
    pub source_id: String,
    pub kind: FxEventKind,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxDiagnostic {
    pub code: &'static str,
    pub source_id: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxFrame {
    pub tick: f64,
    /// 按 `hints.sort_order` 稳定排序。
    pub meshes: Vec<FxMesh>,
    pub camera: CameraSample,
    pub overlay: OverlaySample,
    pub decal_states: Vec<(String, DecalState)>,
    pub diagnostics: Vec<FxDiagnostic>,
    pub vertex_count: usize,
    pub triangle_count: usize,
    /// 实际使用的贴花细分倍率（1 = 未降级）。
    pub decal_quality: f64,
}

impl FxFrame {
    pub fn is_empty(&self) -> bool {
        self.meshes.is_empty() && self.camera.is_identity() && self.overlay.is_identity()
    }
}

/// 求值视角：哪位观察者、相机在哪。
#[derive(Clone, Debug)]
pub struct ViewContext<'a> {
    pub observer_id: &'a str,
    pub eye: Option<Vec3>,
}

enum RibbonSource {
    /// 关键帧类拖尾，运行时可继续录制。
    Track(KeyTrack),
    Analytic(Box<dyn AnchorSource + Send + Sync>),
}

struct RibbonEntry {
    cfg: RibbonConfig,
    source: RibbonSource,
}

impl RibbonEntry {
    fn source(&self) -> &dyn AnchorSource {
        match &self.source {
            RibbonSource::Track(t) => t,
            RibbonSource::Analytic(s) => s.as_ref(),
        }
    }
}

/// 运行时时间轴：实例按“出生 tick / 打断 tick”记录，求值时只看 `t`，可前后任意跳。
pub struct FxTimeline {
    decals: Vec<DecalConfig>,
    ribbons: Vec<RibbonEntry>,
    camera_effects: Vec<CameraEffectConfig>,
    pub camera_limits: CameraLimits,
    pub budget: FxBudget,
}

impl Default for FxTimeline {
    fn default() -> Self {
        Self::new()
    }
}

fn not_found(id: &str) -> FxError {
    FxError::new(
        FxErrorCode::UnknownReference,
        id,
        format!("no instance `{id}`"),
    )
}

impl FxTimeline {
    pub fn new() -> Self {
        FxTimeline {
            decals: Vec::new(),
            ribbons: Vec::new(),
            camera_effects: Vec::new(),
            camera_limits: CameraLimits::default(),
            budget: FxBudget::default(),
        }
    }

    pub fn from_scene(scene: &FxScene) -> FxResult<Self> {
        scene.validate()?;
        let mut tl = FxTimeline::new();
        tl.camera_limits = scene.camera_limits;
        tl.budget = scene.budget;
        for d in &scene.decals {
            tl.add_decal(d.clone())?;
        }
        for r in &scene.ribbons {
            tl.add_ribbon(r.clone())?;
        }
        for e in &scene.camera_effects {
            tl.add_camera_effect(e.clone())?;
        }
        Ok(tl)
    }

    fn mesh_id_taken(&self, id: &str) -> bool {
        self.decals.iter().any(|d| d.id == id) || self.ribbons.iter().any(|r| r.cfg.id == id)
    }

    pub fn add_decal(&mut self, cfg: DecalConfig) -> FxResult<()> {
        cfg.validate("decal")?;
        if self.mesh_id_taken(&cfg.id) {
            return Err(FxError::new(
                FxErrorCode::DuplicateId,
                "decal.id",
                format!("duplicate id `{}`", cfg.id),
            ));
        }
        if self.decals.len() >= MAX_DECALS {
            return Err(FxError::new(
                FxErrorCode::LimitExceeded,
                "decals",
                "too many decals",
            ));
        }
        self.decals.push(cfg);
        Ok(())
    }

    /// 在 `tick` 打断贴花。重复调用以最早的打断为准（幂等）。
    pub fn cancel_decal(&mut self, id: &str, tick: f64) -> FxResult<()> {
        Check { path: "tick" }.range("", tick, 0.0, MAX_TICKS)?;
        let d = self
            .decals
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or_else(|| not_found(id))?;
        d.cancel_tick = Some(d.cancel_tick.map_or(tick, |c| c.min(tick)));
        Ok(())
    }

    pub fn add_ribbon(&mut self, cfg: RibbonConfig) -> FxResult<()> {
        cfg.validate("ribbon")?;
        if self.mesh_id_taken(&cfg.id) {
            return Err(FxError::new(
                FxErrorCode::DuplicateId,
                "ribbon.id",
                format!("duplicate id `{}`", cfg.id),
            ));
        }
        if self.ribbons.len() >= MAX_RIBBONS {
            return Err(FxError::new(
                FxErrorCode::LimitExceeded,
                "ribbons",
                "too many ribbons",
            ));
        }
        let source = match cfg.build_track() {
            Some(t) => RibbonSource::Track(t),
            None => RibbonSource::Analytic(cfg.build_source()),
        };
        self.ribbons.push(RibbonEntry { cfg, source });
        Ok(())
    }

    /// 用自定义挂点来源（骨骼挂点、武器插槽等）添加拖尾。`cfg.motion` 仅作占位，不参与求值。
    /// 来源必须是时间的纯函数：同一 `t` 永远返回同一结果，才能保证跳帧一致。
    pub fn add_ribbon_with_source(
        &mut self,
        cfg: RibbonConfig,
        source: Box<dyn AnchorSource + Send + Sync>,
    ) -> FxResult<()> {
        cfg.validate("ribbon")?;
        if self.mesh_id_taken(&cfg.id) {
            return Err(FxError::new(
                FxErrorCode::DuplicateId,
                "ribbon.id",
                format!("duplicate id `{}`", cfg.id),
            ));
        }
        if self.ribbons.len() >= MAX_RIBBONS {
            return Err(FxError::new(
                FxErrorCode::LimitExceeded,
                "ribbons",
                "too many ribbons",
            ));
        }
        self.ribbons.push(RibbonEntry {
            cfg,
            source: RibbonSource::Analytic(source),
        });
        Ok(())
    }

    /// 为关键帧类拖尾录制 `tick` 时刻的挂点（同 tick 覆盖，幂等）。非有限值被拒绝。
    pub fn record_anchor(&mut self, id: &str, tick: f64, a: Vec3, b: Vec3) -> FxResult<()> {
        let e = self
            .ribbons
            .iter_mut()
            .find(|r| r.cfg.id == id)
            .ok_or_else(|| not_found(id))?;
        let RibbonSource::Track(track) = &mut e.source else {
            return Err(FxError::new(
                FxErrorCode::Degenerate,
                id,
                "only keyframes ribbons accept recorded anchors",
            ));
        };
        if track.len() >= crate::ribbon::MAX_RIBBON_KEYS {
            return Err(FxError::new(
                FxErrorCode::LimitExceeded,
                id,
                "too many recorded keys",
            ));
        }
        if !(0.0..=MAX_TICKS).contains(&tick) || !track.record(tick, AnchorPair { a, b }) {
            return Err(FxError::new(
                FxErrorCode::NotFinite,
                id,
                "anchor sample must be finite and within tick range",
            ));
        }
        Ok(())
    }

    /// 标记录制轨迹在 `tick`（已录制）处与上一帧断开。
    pub fn mark_ribbon_break(&mut self, id: &str, tick: f64) -> FxResult<()> {
        let e = self
            .ribbons
            .iter_mut()
            .find(|r| r.cfg.id == id)
            .ok_or_else(|| not_found(id))?;
        let ok = match &mut e.source {
            RibbonSource::Track(t) => t.mark_break(tick),
            RibbonSource::Analytic(_) => false,
        };
        if ok {
            Ok(())
        } else {
            Err(FxError::new(
                FxErrorCode::UnknownReference,
                id,
                "no recorded key at that tick",
            ))
        }
    }

    /// 在 `tick` 停止发射（打断 / 脱离）。已有部分按寿命消失。
    pub fn stop_ribbon(&mut self, id: &str, tick: f64) -> FxResult<()> {
        Check { path: "tick" }.range("", tick, 0.0, MAX_TICKS)?;
        let e = self
            .ribbons
            .iter_mut()
            .find(|r| r.cfg.id == id)
            .ok_or_else(|| not_found(id))?;
        e.cfg.stop_tick = Some(e.cfg.stop_tick.map_or(tick, |s| s.min(tick)));
        Ok(())
    }

    pub fn add_camera_effect(&mut self, cfg: CameraEffectConfig) -> FxResult<()> {
        cfg.validate("cameraEffect")?;
        if self.camera_effects.iter().any(|e| e.id == cfg.id) {
            return Err(FxError::new(
                FxErrorCode::DuplicateId,
                "cameraEffect.id",
                format!("duplicate id `{}`", cfg.id),
            ));
        }
        if self.camera_effects.len() >= MAX_CAMERA_EFFECTS {
            return Err(FxError::new(
                FxErrorCode::LimitExceeded,
                "cameraEffects",
                "too many camera effects",
            ));
        }
        self.camera_effects.push(cfg);
        Ok(())
    }

    pub fn cancel_camera_effect(&mut self, id: &str, tick: f64) -> FxResult<()> {
        Check { path: "tick" }.range("", tick, 0.0, MAX_TICKS)?;
        let e = self
            .camera_effects
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| not_found(id))?;
        e.cancel_tick = Some(e.cancel_tick.map_or(tick, |c| c.min(tick)));
        Ok(())
    }

    /// 所有实例都结束（不再产生任何输出）的最早时刻。
    pub fn quiet_after(&self) -> f64 {
        let d = self.decals.iter().map(|d| decal_schedule(d).end);
        let r = self
            .ribbons
            .iter()
            .filter_map(|r| r.cfg.end_tick(r.source()));
        let c = self.camera_effects.iter().map(|e| e.end_tick());
        d.chain(r).chain(c).fold(0.0, f64::max)
    }

    /// 删除在 `tick` 之前已彻底结束的实例（释放内存）。之后无法再回放到这些实例存活的时段。
    pub fn prune_before(&mut self, tick: f64) {
        self.decals.retain(|d| decal_schedule(d).end >= tick);
        self.ribbons
            .retain(|r| r.cfg.end_tick(r.source()).map_or(true, |e| e >= tick));
        self.camera_effects.retain(|e| e.end_tick() >= tick);
    }

    /// `(from, to]` 区间内发生的事件，按时间排序。`to <= from`（向后跳帧）时返回空：
    /// 事件只在时间前进越过它时出现一次，向后跳再前进会再次出现（与回放一致）。
    pub fn events_between(&self, from: f64, to: f64) -> Vec<FxEvent> {
        let mut out = Vec::new();
        if !(to > from) {
            return out;
        }
        let inside = |t: f64| t > from && t <= to;
        for d in &self.decals {
            for (t, k) in decal_events(d) {
                if inside(t) {
                    let kind = match k {
                        DecalEventKind::Spawned => FxEventKind::DecalSpawned,
                        DecalEventKind::ChargeComplete => FxEventKind::DecalChargeComplete,
                        DecalEventKind::Cancelled => FxEventKind::DecalCancelled,
                        DecalEventKind::Expired => FxEventKind::DecalExpired,
                    };
                    out.push(FxEvent {
                        tick: t,
                        source_id: d.id.clone(),
                        kind,
                    });
                }
            }
        }
        for r in &self.ribbons {
            if let Some(t) = r.cfg.end_tick(r.source()) {
                if inside(t) {
                    out.push(FxEvent {
                        tick: t,
                        source_id: r.cfg.id.clone(),
                        kind: FxEventKind::RibbonExpired,
                    });
                }
            }
        }
        for e in &self.camera_effects {
            let t = e.end_tick();
            if inside(t) && t > e.start_tick {
                out.push(FxEvent {
                    tick: t,
                    source_id: e.id.clone(),
                    kind: FxEventKind::CameraEffectEnded,
                });
            }
        }
        out.sort_by(|a, b| a.tick.total_cmp(&b.tick));
        out
    }

    /// 时刻 `t` 的完整输出。纯函数：不修改任何状态，不依赖之前求值过哪些帧。
    pub fn evaluate(&self, t: f64, view: &ViewContext, ground: &dyn Ground) -> FxFrame {
        let mut diagnostics = Vec::new();
        let observer = view.observer_id;

        let decal_states: Vec<(String, DecalState)> = self
            .decals
            .iter()
            .map(|d| (d.id.clone(), decal_state(d, t)))
            .collect();

        // 拖尾。
        let mut ribbon_meshes = Vec::new();
        let mut ribbon_vertices = 0;
        for r in &self.ribbons {
            if !r.cfg.visible_for(observer) {
                continue;
            }
            let (mesh, stats) = build_ribbon_mesh(
                &r.cfg,
                r.source(),
                t,
                view.eye,
                self.budget.max_ribbon_points,
            );
            if stats.invalid_samples > 0 {
                diagnostics.push(FxDiagnostic {
                    code: "ribbon_invalid_samples",
                    source_id: r.cfg.id.clone(),
                    message: format!(
                        "{} non-finite anchor samples skipped",
                        stats.invalid_samples
                    ),
                });
            }
            if stats.decimation > 1 || stats.subdivisions_skipped > 0 {
                diagnostics.push(FxDiagnostic {
                    code: "ribbon_budget_limited",
                    source_id: r.cfg.id.clone(),
                    message: format!(
                        "decimation x{}, {} subdivisions skipped",
                        stats.decimation, stats.subdivisions_skipped
                    ),
                });
            }
            if let Some(m) = mesh {
                // 顶点预算对拖尾同样生效：放不下就整条丢弃（不截断），并报告。
                if ribbon_vertices + m.vertices.len() > self.budget.max_vertices {
                    diagnostics.push(FxDiagnostic {
                        code: "ribbon_dropped_budget",
                        source_id: r.cfg.id.clone(),
                        message: "ribbon skipped: maxVertices exceeded".into(),
                    });
                    continue;
                }
                ribbon_vertices += m.vertices.len();
                ribbon_meshes.push(m);
            }
        }

        // 贴花：逐级降低细分，直到满足预算。
        let visible: Vec<&DecalConfig> = self
            .decals
            .iter()
            .filter(|d| d.visible_for(observer) && decal_state(d, t).is_visible())
            .collect();
        let decal_budget = self.budget.max_vertices.saturating_sub(ribbon_vertices);
        // 先按估计选档（不生成网格），再实际生成；实际仍超出时再升一档。
        let column = ground.column_size();
        let mut quality = 1.0;
        while quality < MAX_DECAL_COARSEN
            && visible
                .iter()
                .map(|d| estimate_decal_vertices(d, quality, column))
                .sum::<usize>()
                > decal_budget
        {
            quality *= 2.0;
        }
        let mut built: Vec<(String, Vec<FxMesh>, usize)>;
        loop {
            built = visible
                .iter()
                .map(|d| {
                    let (ms, _) = build_decal_meshes(d, t, ground, quality);
                    let n = ms.iter().map(|m| m.vertices.len()).sum();
                    (d.id.clone(), ms, n)
                })
                .collect();
            let total: usize = built.iter().map(|b| b.2).sum();
            if total <= decal_budget || quality >= MAX_DECAL_COARSEN {
                break;
            }
            quality *= 2.0;
        }
        if quality > 1.0 {
            diagnostics.push(FxDiagnostic {
                code: "decal_quality_reduced",
                source_id: String::new(),
                message: format!("decal tessellation coarsened x{quality} to fit maxVertices"),
            });
        }
        // 最粗一档仍超预算：按列表顺序保留完整实例，丢弃放不下的（绝不截断单个形状）。
        let mut used = 0;
        let mut kept = Vec::new();
        for (id, ms, n) in built {
            if used + n <= decal_budget {
                used += n;
                kept.extend(ms);
            } else {
                diagnostics.push(FxDiagnostic {
                    code: "decal_dropped_budget",
                    source_id: id,
                    message: "decal skipped: maxVertices exceeded even at coarsest tessellation"
                        .into(),
                });
            }
        }

        let mut meshes = kept;
        meshes.extend(ribbon_meshes);
        meshes.sort_by_key(|m| m.hints.sort_order);

        let (camera, overlay) = sample_camera_effects(
            &self.camera_effects,
            observer,
            view.eye,
            t,
            &self.camera_limits,
        );
        let vertex_count = meshes.iter().map(|m| m.vertices.len()).sum();
        let triangle_count = meshes.iter().map(|m| m.triangle_count()).sum();
        FxFrame {
            tick: t,
            meshes,
            camera,
            overlay,
            decal_states,
            diagnostics,
            vertex_count,
            triangle_count,
            decal_quality: quality,
        }
    }

    pub fn decals(&self) -> &[DecalConfig] {
        &self.decals
    }
    pub fn ribbon_configs(&self) -> impl Iterator<Item = &RibbonConfig> {
        self.ribbons.iter().map(|r| &r.cfg)
    }
    pub fn camera_effects(&self) -> &[CameraEffectConfig] {
        &self.camera_effects
    }
}
