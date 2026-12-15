//! 地表投影预警贴花（telegraph decal）。
//!
//! 形状在自身参数坐标（极坐标 / 直角坐标）中精确铺网格，再变换到世界 XZ，
//! 沿地面列网格线切开，逐块采样顶面高度。每块多边形只落在一列上，
//! 因此跨台阶时不会出现悬空的斜三角形；台阶处可选生成竖直的“台阶墙”保持轮廓连续。

use crate::error::{Check, FxError, FxErrorCode, FxResult};
use crate::ground::Ground;
use crate::math::{clamp01, Vec3};
use crate::mesh::{BlendMode, FxMesh, MeshLayer, RenderHints};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

pub const MAX_DECAL_EXTENT: f64 = 64.0;
pub const MAX_TICKS: f64 = 72000.0;

// ---------------------------------------------------------------------------
// 配置
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum DecalShape {
    Circle {
        radius: f64,
    },
    #[serde(rename_all = "camelCase")]
    Ring {
        inner_radius: f64,
        outer_radius: f64,
    },
    /// 扇形，以局部前方（+Z）为中线左右对称展开 `angleDeg`。
    #[serde(rename_all = "camelCase")]
    Sector {
        radius: f64,
        #[serde(default)]
        inner_radius: f64,
        angle_deg: f64,
    },
    /// 矩形 / 长条。`anchor: "start"` 时从原点沿前方延伸 `length`（冲锋路径、直线波）。
    Rect {
        width: f64,
        length: f64,
        #[serde(default)]
        anchor: RectAnchor,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RectAnchor {
    #[default]
    Center,
    Start,
}

/// 蓄力进度的填充方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProgressMode {
    /// 由内向外扩张（圆、环、扇形）；矩形等价于 `length`。
    #[default]
    Radial,
    /// 按角度扫过（圆、环、扇形）；矩形不支持。
    Sweep,
    /// 沿长度方向推进（矩形）；圆形类不支持。
    Length,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepWalls {
    None,
    /// 只给轮廓层生成台阶墙（默认）：轮廓跨台阶仍是连续闭合的。
    #[default]
    Outline,
    All,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BlendConfig {
    #[default]
    Alpha,
    Additive,
}

impl BlendConfig {
    pub fn to_mode(self) -> BlendMode {
        match self {
            BlendConfig::Alpha => BlendMode::Alpha,
            BlendConfig::Additive => BlendMode::Additive,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecalStyle {
    /// 底色（整个形状），RGBA 0..1，sRGB + 直通 alpha。
    #[serde(default = "default_fill")]
    pub fill_color: [f64; 4],
    /// 进度填充色。
    #[serde(default = "default_progress")]
    pub progress_color: [f64; 4],
    /// 轮廓色。
    #[serde(default = "default_outline")]
    pub outline_color: [f64; 4],
    /// 轮廓宽度（格），向形状内侧收。
    #[serde(default = "default_outline_width")]
    pub outline_width: f64,
    #[serde(default)]
    pub progress_mode: ProgressMode,
    /// 取消时 RGB 立即切换到的颜色（alpha 仍随渐隐下降）；缺省保持原色。
    #[serde(default)]
    pub cancel_color: Option<[f64; 3]>,
    /// 保持阶段脉冲时轮廓提亮的目标色。
    #[serde(default = "default_pulse_color")]
    pub pulse_color: [f64; 3],
    #[serde(default)]
    pub blend: BlendConfig,
}

fn default_fill() -> [f64; 4] {
    [1.0, 0.35, 0.2, 0.18]
}
fn default_progress() -> [f64; 4] {
    [1.0, 0.45, 0.25, 0.45]
}
fn default_outline() -> [f64; 4] {
    [1.0, 0.6, 0.3, 0.95]
}
fn default_outline_width() -> f64 {
    0.12
}
fn default_pulse_color() -> [f64; 3] {
    [1.0, 1.0, 1.0]
}

impl Default for DecalStyle {
    fn default() -> Self {
        DecalStyle {
            fill_color: default_fill(),
            progress_color: default_progress(),
            outline_color: default_outline(),
            outline_width: default_outline_width(),
            progress_mode: ProgressMode::Radial,
            cancel_color: None,
            pulse_color: default_pulse_color(),
            blend: BlendConfig::Alpha,
        }
    }
}

/// 时间轴，单位 tick（20/s），全部相对 `spawnTick`。
///
/// `0 ─ fadeIn ─┐` 透明度上升（与蓄力重叠）
/// `0 ──────── chargeTicks` 进度 0→1，结束时刻发 `ChargeComplete`
/// `chargeTicks ── +holdTicks` 保持、脉冲
/// `── +fadeOutTicks` 渐隐，结束发 `Expired`
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecalTiming {
    #[serde(default = "default_fade_in")]
    pub fade_in_ticks: f64,
    pub charge_ticks: f64,
    #[serde(default)]
    pub hold_ticks: f64,
    #[serde(default = "default_pulse_period")]
    pub pulse_period_ticks: f64,
    /// 0..1，保持阶段的提亮幅度。
    #[serde(default = "default_pulse_strength")]
    pub pulse_strength: f64,
    #[serde(default = "default_fade_out")]
    pub fade_out_ticks: f64,
    #[serde(default = "default_cancel_fade")]
    pub cancel_fade_ticks: f64,
}

fn default_fade_in() -> f64 {
    3.0
}
fn default_pulse_period() -> f64 {
    8.0
}
fn default_pulse_strength() -> f64 {
    0.5
}
fn default_fade_out() -> f64 {
    6.0
}
fn default_cancel_fade() -> f64 {
    4.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecalProjection {
    /// 底色层离地高度（格），防深度冲突。
    #[serde(default = "default_surface_offset")]
    pub surface_offset: f64,
    /// 每上一层（进度、轮廓）额外抬升。
    #[serde(default = "default_layer_spacing")]
    pub layer_spacing: f64,
    /// 形状网格最大边长（格）；越小越贴合斜坡。
    #[serde(default = "default_max_edge")]
    pub max_edge: f64,
    /// 圆弧弦高容差（格）。
    #[serde(default = "default_chord_tolerance")]
    pub chord_tolerance: f64,
    /// 连续地形上线性插值与真实高度的最大偏差，超出则细分。
    #[serde(default = "default_height_tolerance")]
    pub height_tolerance: f64,
    /// 只投到 `position.y - maxDrop ..= position.y + maxRise` 的表面上，避免贴到悬崖底或屋顶。
    #[serde(default = "default_max_rise")]
    pub max_rise: f64,
    #[serde(default = "default_max_drop")]
    pub max_drop: f64,
    #[serde(default)]
    pub step_walls: StepWalls,
    /// 相邻列高差超过此值才算台阶。
    #[serde(default = "default_step_threshold")]
    pub step_threshold: f64,
}

fn default_surface_offset() -> f64 {
    0.015
}
fn default_layer_spacing() -> f64 {
    0.004
}
fn default_max_edge() -> f64 {
    0.5
}
fn default_chord_tolerance() -> f64 {
    0.01
}
fn default_height_tolerance() -> f64 {
    0.02
}
fn default_max_rise() -> f64 {
    3.0
}
fn default_max_drop() -> f64 {
    4.0
}
fn default_step_threshold() -> f64 {
    0.05
}

impl Default for DecalProjection {
    fn default() -> Self {
        DecalProjection {
            surface_offset: default_surface_offset(),
            layer_spacing: default_layer_spacing(),
            max_edge: default_max_edge(),
            chord_tolerance: default_chord_tolerance(),
            height_tolerance: default_height_tolerance(),
            max_rise: default_max_rise(),
            max_drop: default_max_drop(),
            step_walls: StepWalls::Outline,
            step_threshold: default_step_threshold(),
        }
    }
}

/// 一个贴花实例的完整配置（场景文件中的 `decals[i]`）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecalConfig {
    pub id: String,
    pub spawn_tick: f64,
    /// 打断时刻；`null` 表示不打断。运行时也可用 `FxTimeline::cancel` 设置。
    #[serde(default)]
    pub cancel_tick: Option<f64>,
    /// 贴花原点；`y` 只作为投影高度范围的参考，实际高度来自地面采样。
    pub position: [f64; 3],
    /// 绕 Y 轴旋转（度）。0 时局部前方为世界 +Z，局部 x 为世界 +X。
    #[serde(default)]
    pub yaw_deg: f64,
    pub shape: DecalShape,
    #[serde(default)]
    pub style: DecalStyle,
    pub timing: DecalTiming,
    #[serde(default)]
    pub projection: DecalProjection,
    /// 仅对这些观察者可见；缺省对所有人可见。
    #[serde(default)]
    pub visible_to: Option<Vec<String>>,
}

impl DecalConfig {
    pub fn validate(&self, path: &str) -> FxResult<()> {
        let c = Check { path };
        crate::validate_id(&self.id, &c.child("id"))?;
        c.range("spawnTick", self.spawn_tick, 0.0, MAX_TICKS)?;
        if let Some(t) = self.cancel_tick {
            c.range("cancelTick", t, 0.0, MAX_TICKS)?;
        }
        c.vec("position", self.position, 30_000_000.0)?;
        c.range("yawDeg", self.yaw_deg, -3600.0, 3600.0)?;

        let sp = c.child("shape");
        let s = Check { path: &sp };
        let min_extent = match &self.shape {
            DecalShape::Circle { radius } => {
                s.range("radius", *radius, 0.05, MAX_DECAL_EXTENT)?;
                *radius
            }
            DecalShape::Ring {
                inner_radius,
                outer_radius,
            } => {
                s.range("innerRadius", *inner_radius, 0.0, MAX_DECAL_EXTENT)?;
                s.range("outerRadius", *outer_radius, 0.05, MAX_DECAL_EXTENT)?;
                s.order(
                    "outerRadius",
                    *inner_radius,
                    *outer_radius,
                    "innerRadius < outerRadius",
                )?;
                outer_radius - inner_radius
            }
            DecalShape::Sector {
                radius,
                inner_radius,
                angle_deg,
            } => {
                s.range("radius", *radius, 0.05, MAX_DECAL_EXTENT)?;
                s.range("innerRadius", *inner_radius, 0.0, MAX_DECAL_EXTENT)?;
                s.order("radius", *inner_radius, *radius, "innerRadius < radius")?;
                s.range("angleDeg", *angle_deg, 1.0, 360.0)?;
                radius - inner_radius
            }
            DecalShape::Rect { width, length, .. } => {
                s.range("width", *width, 0.05, MAX_DECAL_EXTENT * 2.0)?;
                s.range("length", *length, 0.05, MAX_DECAL_EXTENT * 2.0)?;
                width.min(*length)
            }
        };

        let stp = c.child("style");
        let st = Check { path: &stp };
        st.color("fillColor", &self.style.fill_color)?;
        st.color("progressColor", &self.style.progress_color)?;
        st.color("outlineColor", &self.style.outline_color)?;
        st.color("pulseColor", &self.style.pulse_color)?;
        if let Some(cc) = &self.style.cancel_color {
            st.color("cancelColor", cc)?;
        }
        st.range(
            "outlineWidth",
            self.style.outline_width,
            0.0,
            MAX_DECAL_EXTENT,
        )?;
        let mode_ok = match (&self.shape, self.style.progress_mode) {
            (DecalShape::Rect { .. }, ProgressMode::Sweep) => false,
            (DecalShape::Rect { .. }, _) => true,
            (_, ProgressMode::Length) => false,
            _ => true,
        };
        if !mode_ok {
            return Err(FxError::new(
                FxErrorCode::OutOfRange,
                st.child("progressMode"),
                "progressMode not supported for this shape (rect: radial|length; circle/ring/sector: radial|sweep)",
            ));
        }

        let tp = c.child("timing");
        let t = Check { path: &tp };
        let tm = &self.timing;
        t.range("fadeInTicks", tm.fade_in_ticks, 0.0, MAX_TICKS)?;
        t.range("chargeTicks", tm.charge_ticks, 0.0, MAX_TICKS)?;
        t.range("holdTicks", tm.hold_ticks, 0.0, MAX_TICKS)?;
        t.range("pulsePeriodTicks", tm.pulse_period_ticks, 1.0, MAX_TICKS)?;
        t.range("pulseStrength", tm.pulse_strength, 0.0, 1.0)?;
        t.range("fadeOutTicks", tm.fade_out_ticks, 0.0, MAX_TICKS)?;
        t.range("cancelFadeTicks", tm.cancel_fade_ticks, 0.0, MAX_TICKS)?;
        if tm.charge_ticks + tm.hold_ticks + tm.fade_out_ticks <= 0.0 {
            return Err(FxError::new(
                FxErrorCode::Degenerate,
                tp,
                "decal has zero total duration",
            ));
        }

        let pp = c.child("projection");
        let p = Check { path: &pp };
        let pr = &self.projection;
        p.range("surfaceOffset", pr.surface_offset, 0.0005, 1.0)?;
        p.range("layerSpacing", pr.layer_spacing, 0.0, 0.5)?;
        p.range("maxEdge", pr.max_edge, 0.05, 8.0)?;
        p.range("chordTolerance", pr.chord_tolerance, 0.001, 1.0)?;
        p.range("heightTolerance", pr.height_tolerance, 0.001, 4.0)?;
        p.range("maxRise", pr.max_rise, 0.0, 256.0)?;
        p.range("maxDrop", pr.max_drop, 0.0, 256.0)?;
        p.range("stepThreshold", pr.step_threshold, 0.001, 16.0)?;

        if self.style.outline_width * 2.0 > min_extent + 1e-9
            && !matches!(self.shape, DecalShape::Circle { .. })
        {
            return Err(FxError::new(
                FxErrorCode::Degenerate,
                st.child("outlineWidth"),
                "outline bands would overlap: outlineWidth * 2 must not exceed the shape's thinnest extent",
            ));
        }
        if self.style.outline_width > min_extent {
            return Err(FxError::new(
                FxErrorCode::Degenerate,
                st.child("outlineWidth"),
                "outlineWidth exceeds radius",
            ));
        }
        if let Some(v) = &self.visible_to {
            for (i, id) in v.iter().enumerate() {
                crate::validate_id(id, &c.child(&format!("visibleTo[{i}]")))?;
            }
        }
        Ok(())
    }

    pub fn visible_for(&self, observer: &str) -> bool {
        self.visible_to
            .as_ref()
            .map_or(true, |v| v.iter().any(|o| o == observer))
    }
}

// ---------------------------------------------------------------------------
// 时间轴求值（纯函数）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DecalPhase {
    Pending,
    Charging,
    Holding,
    FadingOut,
    Cancelled,
    Expired,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecalState {
    pub phase: DecalPhase,
    /// 蓄力进度 0..1；取消后冻结在取消时刻的值。
    pub progress: f64,
    /// 整体透明度乘子 0..1。
    pub alpha: f64,
    /// 保持阶段脉冲 0..1（已乘 `pulseStrength`）。
    pub pulse: f64,
    /// 是否已切换为取消色。
    pub cancelled: bool,
}

impl DecalState {
    pub fn is_visible(&self) -> bool {
        !matches!(self.phase, DecalPhase::Pending | DecalPhase::Expired) && self.alpha > 0.0
    }
}

/// 贴花时间节点（绝对 tick）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalSchedule {
    pub spawn: f64,
    pub charge_end: f64,
    pub hold_end: f64,
    /// 生效的打断时刻（只在 `(spawn, hold_end)` 内的打断才生效）。
    pub cancel: Option<f64>,
    /// 网格彻底消失的时刻。
    pub end: f64,
    /// 打断早于或等于出生：整个贴花不出现，也不发任何事件。
    pub suppressed: bool,
}

pub fn decal_schedule(cfg: &DecalConfig) -> DecalSchedule {
    let tm = &cfg.timing;
    let spawn = cfg.spawn_tick;
    let charge_end = spawn + tm.charge_ticks;
    let hold_end = charge_end + tm.hold_ticks;
    let natural_end = hold_end + tm.fade_out_ticks;
    match cfg.cancel_tick {
        Some(c) if c <= spawn => DecalSchedule {
            spawn,
            charge_end,
            hold_end,
            cancel: None,
            end: spawn,
            suppressed: true,
        },
        Some(c) if c < hold_end => DecalSchedule {
            spawn,
            charge_end,
            hold_end,
            cancel: Some(c),
            end: c + tm.cancel_fade_ticks,
            suppressed: false,
        },
        _ => DecalSchedule {
            spawn,
            charge_end,
            hold_end,
            cancel: None,
            end: natural_end,
            suppressed: false,
        },
    }
}

fn natural_state(cfg: &DecalConfig, s: &DecalSchedule, t: f64) -> DecalState {
    let tm = &cfg.timing;
    let age = t - s.spawn;
    let fade_in = if tm.fade_in_ticks > 0.0 {
        clamp01(age / tm.fade_in_ticks)
    } else {
        1.0
    };
    if t < s.charge_end {
        let progress = if tm.charge_ticks > 0.0 {
            clamp01(age / tm.charge_ticks)
        } else {
            1.0
        };
        DecalState {
            phase: DecalPhase::Charging,
            progress,
            alpha: fade_in,
            pulse: 0.0,
            cancelled: false,
        }
    } else if t < s.hold_end {
        let k = (t - s.charge_end) / tm.pulse_period_ticks;
        let pulse = (0.5 - 0.5 * (k * TAU).cos()) * tm.pulse_strength;
        DecalState {
            phase: DecalPhase::Holding,
            progress: 1.0,
            alpha: fade_in,
            pulse,
            cancelled: false,
        }
    } else {
        let f = if tm.fade_out_ticks > 0.0 {
            1.0 - clamp01((t - s.hold_end) / tm.fade_out_ticks)
        } else {
            0.0
        };
        DecalState {
            phase: DecalPhase::FadingOut,
            progress: 1.0,
            alpha: fade_in * f,
            pulse: 0.0,
            cancelled: false,
        }
    }
}

/// 任意时刻的贴花状态，只依赖配置与 `t`，可随意前后跳。
pub fn decal_state(cfg: &DecalConfig, t: f64) -> DecalState {
    let s = decal_schedule(cfg);
    let hidden = |phase| DecalState {
        phase,
        progress: 0.0,
        alpha: 0.0,
        pulse: 0.0,
        cancelled: false,
    };
    if s.suppressed {
        return hidden(DecalPhase::Expired);
    }
    if !(t >= s.spawn) {
        return hidden(DecalPhase::Pending);
    }
    if t >= s.end {
        return hidden(DecalPhase::Expired);
    }
    if let Some(c) = s.cancel {
        if t >= c {
            let at_cancel = natural_state(cfg, &s, c);
            let k = 1.0 - clamp01((t - c) / cfg.timing.cancel_fade_ticks);
            return DecalState {
                phase: DecalPhase::Cancelled,
                progress: at_cancel.progress,
                alpha: at_cancel.alpha.max(0.25) * k,
                pulse: 0.0,
                cancelled: true,
            };
        }
    }
    natural_state(cfg, &s, t)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DecalEventKind {
    Spawned,
    /// 蓄力结束：技能真正生效的时刻（伤害判定、爆发特效应挂在这里）。
    ChargeComplete,
    Cancelled,
    /// 网格彻底消失，之后不会再有任何输出。
    Expired,
}

/// 按时间排序的全部事件（绝对 tick）。
pub fn decal_events(cfg: &DecalConfig) -> Vec<(f64, DecalEventKind)> {
    let s = decal_schedule(cfg);
    if s.suppressed {
        return Vec::new();
    }
    let mut out = vec![(s.spawn, DecalEventKind::Spawned)];
    match s.cancel {
        Some(c) => {
            if s.charge_end <= c {
                out.push((s.charge_end, DecalEventKind::ChargeComplete));
            }
            out.push((c, DecalEventKind::Cancelled));
        }
        None => out.push((s.charge_end, DecalEventKind::ChargeComplete)),
    }
    out.push((s.end, DecalEventKind::Expired));
    out
}

// ---------------------------------------------------------------------------
// 几何
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Patch {
    /// 极坐标：半径 r0..r1，角度 a0..a1（弧度，0 = 局部前方，向局部 +x 为正）。
    Polar { r0: f64, r1: f64, a0: f64, a1: f64 },
    /// 局部直角坐标：x0..x1（横向），z0..z1（前方）。
    Rect { x0: f64, x1: f64, z0: f64, z1: f64 },
    /// 扇形径向边上的等宽轮廓带：沿 `angle` 方向半径 r_lo..r_hi，向扇形内侧偏 `width`。
    EdgeBand {
        r_lo: f64,
        r_hi: f64,
        angle: f64,
        width: f64,
        inward: f64,
    },
}

/// 形状的 UV 归一化范围。
#[derive(Clone, Copy, Debug)]
enum UvFrame {
    Polar {
        a_min: f64,
        a_span: f64,
        r_max: f64,
    },
    Rect {
        x_min: f64,
        w: f64,
        z_min: f64,
        l: f64,
    },
}

/// 局部 2D 点 + uv。
#[derive(Clone, Copy, Debug)]
struct P2 {
    x: f64,
    z: f64,
    u: f64,
    v: f64,
}

impl P2 {
    fn lerp(self, o: P2, t: f64) -> P2 {
        P2 {
            x: self.x + (o.x - self.x) * t,
            z: self.z + (o.z - self.z) * t,
            u: self.u + (o.u - self.u) * t,
            v: self.v + (o.v - self.v) * t,
        }
    }
}

fn shape_uv_frame(shape: &DecalShape) -> UvFrame {
    match *shape {
        DecalShape::Circle { radius } => UvFrame::Polar {
            a_min: 0.0,
            a_span: TAU,
            r_max: radius,
        },
        DecalShape::Ring { outer_radius, .. } => UvFrame::Polar {
            a_min: 0.0,
            a_span: TAU,
            r_max: outer_radius,
        },
        DecalShape::Sector {
            radius, angle_deg, ..
        } => {
            let a = angle_deg.to_radians();
            UvFrame::Polar {
                a_min: -a / 2.0,
                a_span: a,
                r_max: radius,
            }
        }
        DecalShape::Rect {
            width,
            length,
            anchor,
        } => {
            let z_min = match anchor {
                RectAnchor::Center => -length / 2.0,
                RectAnchor::Start => 0.0,
            };
            UvFrame::Rect {
                x_min: -width / 2.0,
                w: width,
                z_min,
                l: length,
            }
        }
    }
}

fn rect_bounds(width: f64, length: f64, anchor: RectAnchor) -> (f64, f64, f64, f64) {
    match anchor {
        RectAnchor::Center => (-width / 2.0, width / 2.0, -length / 2.0, length / 2.0),
        RectAnchor::Start => (-width / 2.0, width / 2.0, 0.0, length),
    }
}

fn sector_span(shape: &DecalShape) -> (f64, f64) {
    match *shape {
        DecalShape::Sector { angle_deg, .. } => {
            let a = angle_deg.to_radians();
            (-a / 2.0, a / 2.0)
        }
        _ => (0.0, TAU),
    }
}

fn fill_patches(shape: &DecalShape) -> Vec<Patch> {
    match *shape {
        DecalShape::Circle { radius } => vec![Patch::Polar {
            r0: 0.0,
            r1: radius,
            a0: 0.0,
            a1: TAU,
        }],
        DecalShape::Ring {
            inner_radius,
            outer_radius,
        } => {
            vec![Patch::Polar {
                r0: inner_radius,
                r1: outer_radius,
                a0: 0.0,
                a1: TAU,
            }]
        }
        DecalShape::Sector {
            radius,
            inner_radius,
            ..
        } => {
            let (a0, a1) = sector_span(shape);
            vec![Patch::Polar {
                r0: inner_radius,
                r1: radius,
                a0,
                a1,
            }]
        }
        DecalShape::Rect {
            width,
            length,
            anchor,
        } => {
            let (x0, x1, z0, z1) = rect_bounds(width, length, anchor);
            vec![Patch::Rect { x0, x1, z0, z1 }]
        }
    }
}

fn progress_patches(shape: &DecalShape, mode: ProgressMode, p: f64) -> Vec<Patch> {
    if p <= 1e-6 {
        return Vec::new();
    }
    let p = p.min(1.0);
    match *shape {
        DecalShape::Rect {
            width,
            length,
            anchor,
        } => {
            let (x0, x1, z0, z1) = rect_bounds(width, length, anchor);
            vec![Patch::Rect {
                x0,
                x1,
                z0,
                z1: z0 + (z1 - z0) * p,
            }]
        }
        _ => {
            let (r_in, r_out) = match *shape {
                DecalShape::Circle { radius } => (0.0, radius),
                DecalShape::Ring {
                    inner_radius,
                    outer_radius,
                } => (inner_radius, outer_radius),
                DecalShape::Sector {
                    radius,
                    inner_radius,
                    ..
                } => (inner_radius, radius),
                DecalShape::Rect { .. } => unreachable!(),
            };
            let (a0, a1) = sector_span(shape);
            match mode {
                ProgressMode::Sweep => vec![Patch::Polar {
                    r0: r_in,
                    r1: r_out,
                    a0,
                    a1: a0 + (a1 - a0) * p,
                }],
                _ => {
                    let r1 = r_in + (r_out - r_in) * p;
                    if r1 - r_in < 1e-6 {
                        Vec::new()
                    } else {
                        vec![Patch::Polar {
                            r0: r_in,
                            r1,
                            a0,
                            a1,
                        }]
                    }
                }
            }
        }
    }
}

fn outline_patches(shape: &DecalShape, w: f64) -> Vec<Patch> {
    if w <= 1e-6 {
        return Vec::new();
    }
    match *shape {
        DecalShape::Circle { radius } => {
            vec![Patch::Polar {
                r0: (radius - w).max(0.0),
                r1: radius,
                a0: 0.0,
                a1: TAU,
            }]
        }
        DecalShape::Ring {
            inner_radius,
            outer_radius,
        } => {
            let mut v = vec![Patch::Polar {
                r0: outer_radius - w,
                r1: outer_radius,
                a0: 0.0,
                a1: TAU,
            }];
            if inner_radius > 0.0 {
                v.push(Patch::Polar {
                    r0: inner_radius,
                    r1: inner_radius + w,
                    a0: 0.0,
                    a1: TAU,
                });
            }
            v
        }
        DecalShape::Sector {
            radius,
            inner_radius,
            angle_deg,
        } => {
            let (a0, a1) = sector_span(shape);
            let mut v = vec![Patch::Polar {
                r0: radius - w,
                r1: radius,
                a0,
                a1,
            }];
            if inner_radius > 0.0 {
                v.push(Patch::Polar {
                    r0: inner_radius,
                    r1: inner_radius + w,
                    a0,
                    a1,
                });
            }
            if angle_deg < 360.0 - 1e-9 {
                let a = angle_deg.to_radians();
                let mut r_lo = if inner_radius > 0.0 {
                    inner_radius + w
                } else {
                    0.0
                };
                // 两条径向带在顶点附近会互相穿出对边；从 w/sin(A) 处开始，顶点处用一小块扇形补满。
                if a < PI - 1e-6 {
                    let apex = w / a.sin();
                    if apex > r_lo {
                        if inner_radius <= 0.0 {
                            v.push(Patch::Polar {
                                r0: 0.0,
                                r1: apex.min(radius - w),
                                a0,
                                a1,
                            });
                        }
                        r_lo = apex;
                    }
                }
                let r_hi = radius - w;
                if r_hi > r_lo {
                    v.push(Patch::EdgeBand {
                        r_lo,
                        r_hi,
                        angle: a0,
                        width: w,
                        inward: 1.0,
                    });
                    v.push(Patch::EdgeBand {
                        r_lo,
                        r_hi,
                        angle: a1,
                        width: w,
                        inward: -1.0,
                    });
                }
            }
            v
        }
        DecalShape::Rect {
            width,
            length,
            anchor,
        } => {
            let (x0, x1, z0, z1) = rect_bounds(width, length, anchor);
            vec![
                Patch::Rect {
                    x0,
                    x1,
                    z0,
                    z1: z0 + w,
                },
                Patch::Rect {
                    x0,
                    x1,
                    z0: z1 - w,
                    z1,
                },
                Patch::Rect {
                    x0,
                    x1: x0 + w,
                    z0: z0 + w,
                    z1: z1 - w,
                },
                Patch::Rect {
                    x0: x1 - w,
                    x1,
                    z0: z0 + w,
                    z1: z1 - w,
                },
            ]
        }
    }
}

struct Tess {
    max_edge: f64,
    chord_tol: f64,
}

fn polar_point(r: f64, a: f64, frame: UvFrame) -> P2 {
    let (u, v) = match frame {
        UvFrame::Polar {
            a_min,
            a_span,
            r_max,
        } => ((a - a_min) / a_span, r / r_max),
        UvFrame::Rect { .. } => (0.0, 0.0),
    };
    P2 {
        x: r * a.sin(),
        z: r * a.cos(),
        u,
        v,
    }
}

fn rect_point(x: f64, z: f64, frame: UvFrame) -> P2 {
    let (u, v) = match frame {
        UvFrame::Rect { x_min, w, z_min, l } => ((x - x_min) / w, (z - z_min) / l),
        UvFrame::Polar {
            a_min,
            a_span,
            r_max,
        } => {
            let r = (x * x + z * z).sqrt();
            let mut a = x.atan2(z);
            if a < a_min {
                a += TAU;
            }
            ((a - a_min) / a_span, r / r_max)
        }
    };
    P2 { x, z, u, v }
}

/// 把补丁铺成局部 2D 三角形。
/// 补丁的网格分段数 (i 方向, j 方向)；为 None 表示退化补丁不出三角形。
fn patch_grid(patch: &Patch, tess: &Tess) -> Option<(usize, usize)> {
    let segs = |len: f64, max: f64| (len / tess.max_edge).ceil().clamp(1.0, max) as usize;
    match *patch {
        Patch::EdgeBand {
            r_lo, r_hi, width, ..
        } => (r_hi - r_lo > 1e-9 && width > 1e-9)
            .then(|| (segs(r_hi - r_lo, 1024.0), segs(width, 64.0))),
        Patch::Polar { r0, r1, a0, a1 } => {
            let span = a1 - a0;
            if span <= 1e-9 || r1 - r0 <= 1e-9 {
                return None;
            }
            // 角向分段同时满足：弧长 ≤ max_edge、弦高 ≤ chord_tol。
            let max_step_chord = 2.0 * (1.0 - (tess.chord_tol / r1).min(1.0)).acos();
            let n_chord = if max_step_chord > 1e-9 {
                (span / max_step_chord).ceil()
            } else {
                512.0
            };
            let n_arc = (span * r1 / tess.max_edge).ceil();
            let min_seg = (span / TAU * 12.0).ceil();
            let n_a = n_chord.max(n_arc).max(min_seg).clamp(1.0, 720.0) as usize;
            Some((segs(r1 - r0, 512.0), n_a))
        }
        Patch::Rect { x0, x1, z0, z1 } => (x1 - x0 > 1e-9 && z1 - z0 > 1e-9)
            .then(|| (segs(x1 - x0, 1024.0), segs(z1 - z0, 1024.0))),
    }
}

fn patch_to_local_triangles(patch: &Patch, frame: UvFrame, tess: &Tess, out: &mut Vec<[P2; 3]>) {
    let Some((ni, nj)) = patch_grid(patch, tess) else {
        return;
    };
    match *patch {
        Patch::EdgeBand {
            r_lo,
            r_hi: r1,
            angle,
            width: w,
            inward,
        } => {
            let dir = (angle.sin(), angle.cos());
            // 角度增大方向为 (cos a, -sin a)；a0 边向内取正，a1 边取负。
            let side = (dir.1 * inward, -dir.0 * inward);
            let (n_len, n_w) = (ni, nj);
            let pt = |i: usize, j: usize| {
                let r = r_lo + (r1 - r_lo) * i as f64 / n_len as f64;
                let o = w * j as f64 / n_w as f64;
                rect_point(dir.0 * r + side.0 * o, dir.1 * r + side.1 * o, frame)
            };
            for i in 0..n_len {
                for j in 0..n_w {
                    let (a, b, c, d) = (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1));
                    out.push([a, b, c]);
                    out.push([a, c, d]);
                }
            }
        }
        Patch::Polar { r0, r1, a0, a1 } => {
            let span = a1 - a0;
            let (n_r, n_a) = (ni, nj);
            let pt = |i: usize, j: usize| {
                let r = r0 + (r1 - r0) * i as f64 / n_r as f64;
                let a = a0 + span * j as f64 / n_a as f64;
                polar_point(r, a, frame)
            };
            for i in 0..n_r {
                for j in 0..n_a {
                    let (a, b, c, d) = (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1));
                    if i == 0 && r0 <= 1e-9 {
                        out.push([a, b, c]); // 圆心处退化为扇形三角
                    } else {
                        out.push([a, b, c]);
                        out.push([a, c, d]);
                    }
                }
            }
        }
        Patch::Rect { x0, x1, z0, z1 } => {
            let (nx, nz) = (ni, nj);
            let pt = |i: usize, j: usize| {
                rect_point(
                    x0 + (x1 - x0) * i as f64 / nx as f64,
                    z0 + (z1 - z0) * j as f64 / nz as f64,
                    frame,
                )
            };
            for i in 0..nx {
                for j in 0..nz {
                    let (a, b, c, d) = (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1));
                    out.push([a, b, c]);
                    out.push([a, c, d]);
                }
            }
        }
    }
}

/// Sutherland–Hodgman：用轴对齐半平面裁剪；`axis` 0=x 1=z，`keep_greater` 保留 ≥ 一侧。
/// 交点坐标精确写成边界值，保证后续“边是否在列边界上”的判断稳定。
fn clip_axis(poly: &[P2], axis: usize, bound: f64, keep_greater: bool) -> Vec<P2> {
    let coord = |p: &P2| if axis == 0 { p.x } else { p.z };
    let inside = |p: &P2| {
        if keep_greater {
            coord(p) >= bound
        } else {
            coord(p) <= bound
        }
    };
    let mut out = Vec::with_capacity(poly.len() + 2);
    for i in 0..poly.len() {
        let cur = poly[i];
        let prev = poly[(i + poly.len() - 1) % poly.len()];
        let (ci, pi) = (inside(&cur), inside(&prev));
        if ci != pi {
            let t = (bound - coord(&prev)) / (coord(&cur) - coord(&prev));
            let mut p = prev.lerp(cur, t);
            if axis == 0 {
                p.x = bound;
            } else {
                p.z = bound;
            }
            out.push(p);
        }
        if ci {
            out.push(cur);
        }
    }
    out
}

/// 以首点为原点计算，避免大世界坐标下的抵消误差。
fn polygon_area(poly: &[P2]) -> f64 {
    let o = poly[0];
    let mut a = 0.0;
    for i in 1..poly.len().saturating_sub(1) {
        let (p, q) = (poly[i], poly[i + 1]);
        a += (p.x - o.x) * (q.z - o.z) - (q.x - o.x) * (p.z - o.z);
    }
    a * 0.5
}

/// 列边界上的片边：`(轴, 网格线序号)` → [(朝外方向, 区间下界, 区间上界)]。
type GridEdges = std::collections::BTreeMap<(u8, i64), Vec<(f64, f64, f64)>>;

/// 片多边形落在列网格线上的边：(轴 0=x/1=z, 线序号, 朝外符号, 端点 a, 端点 b)。
fn grid_edges(poly: &[P2], cs: f64) -> Vec<(u8, i64, f64, P2, P2)> {
    let (cx, cz) = poly_centroid(poly);
    let mut out = Vec::new();
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        if (b.x - a.x).abs() + (b.z - a.z).abs() < 1e-6 {
            continue;
        }
        if on_grid(a.x, cs) && a.x == b.x {
            out.push((0, (a.x / cs).round() as i64, (a.x - cx).signum(), a, b));
        } else if on_grid(a.z, cs) && a.z == b.z {
            out.push((1, (a.z / cs).round() as i64, (a.z - cz).signum(), a, b));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 投影与网格输出
// ---------------------------------------------------------------------------

/// 贴花网格构建统计（诊断用）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecalBuildStats {
    /// 因无地面（虚空）被裁掉的块数。
    pub dropped_void: usize,
    /// 因超出 `maxRise/maxDrop` 被裁掉的块数。
    pub dropped_range: usize,
    /// 连续地形上细分到上限仍无法贴合而丢弃的块数（悬崖）。
    pub dropped_cliff: usize,
    pub step_walls: usize,
}

#[derive(Clone, Copy, Debug)]
struct LayerSpec {
    layer: MeshLayer,
    index: usize,
    color: [f64; 4],
    walls: bool,
}

struct Projector<'a> {
    ground: &'a dyn Ground,
    column: Option<f64>,
    origin: Vec3,
    axis_x: (f64, f64),
    axis_z: (f64, f64),
    proj: &'a DecalProjection,
}

const NUDGE: f64 = 1e-4;
const MAX_HEIGHT_SPLIT_DEPTH: u32 = 4;

impl Projector<'_> {
    fn to_world(&self, p: P2) -> P2 {
        P2 {
            x: self.origin.x + self.axis_x.0 * p.x + self.axis_z.0 * p.z,
            z: self.origin.z + self.axis_x.1 * p.x + self.axis_z.1 * p.z,
            u: p.u,
            v: p.v,
        }
    }

    fn sample_nudged(&self, p: P2, cx: f64, cz: f64) -> Option<f64> {
        let dx = cx - p.x;
        let dz = cz - p.z;
        let l = (dx * dx + dz * dz).sqrt();
        let (nx, nz) = if l > 1e-12 {
            (
                p.x + dx / l * NUDGE.min(l * 0.5),
                p.z + dz / l * NUDGE.min(l * 0.5),
            )
        } else {
            (p.x, p.z)
        };
        self.ground.height_at(nx, nz).filter(|h| h.is_finite())
    }

    fn in_range(&self, h: f64) -> bool {
        h >= self.origin.y - self.proj.max_drop && h <= self.origin.y + self.proj.max_rise
    }

    fn emit(
        &self,
        tris: &[[P2; 3]],
        spec: LayerSpec,
        mesh: &mut FxMesh,
        stats: &mut DecalBuildStats,
    ) {
        let lift = self.proj.surface_offset + self.proj.layer_spacing * spec.index as f64;
        let mut pieces: Vec<Vec<P2>> = Vec::new();
        for tri in tris {
            let w = [
                self.to_world(tri[0]),
                self.to_world(tri[1]),
                self.to_world(tri[2]),
            ];
            match self.column {
                Some(cs) => {
                    let min_x = w.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
                    let max_x = w.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
                    let min_z = w.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
                    let max_z = w.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
                    let (ix0, ix1) = ((min_x / cs).floor() as i64, (max_x / cs).ceil() as i64);
                    let (iz0, iz1) = ((min_z / cs).floor() as i64, (max_z / cs).ceil() as i64);
                    for ix in ix0..ix1.max(ix0 + 1) {
                        let poly_x = clip_axis(&w, 0, ix as f64 * cs, true);
                        let poly_x = clip_axis(&poly_x, 0, (ix + 1) as f64 * cs, false);
                        if poly_x.len() < 3 {
                            continue;
                        }
                        for iz in iz0..iz1.max(iz0 + 1) {
                            let poly = clip_axis(&poly_x, 1, iz as f64 * cs, true);
                            let poly = clip_axis(&poly, 1, (iz + 1) as f64 * cs, false);
                            if poly.len() >= 3 && polygon_area(&poly).abs() > 1e-9 {
                                pieces.push(poly);
                            }
                        }
                    }
                }
                None => pieces.push(w.to_vec()),
            }
        }
        // 台阶墙只在“形状确实跨过这条列边界”的地方生成：对侧必须有同层的片共享这段边。
        let mut edges = GridEdges::new();
        if let (true, Some(cs)) = (spec.walls, self.column) {
            for poly in &pieces {
                for (axis, k, out, a, b) in grid_edges(poly, cs) {
                    let (lo, hi) = if axis == 0 {
                        (a.z.min(b.z), a.z.max(b.z))
                    } else {
                        (a.x.min(b.x), a.x.max(b.x))
                    };
                    edges.entry((axis, k)).or_default().push((out, lo, hi));
                }
            }
        }
        for poly in &pieces {
            let (cx, cz) = poly_centroid(poly);
            // 扇形三角化后逐三角细分。
            for k in 1..poly.len() - 1 {
                let tri = [poly[0], poly[k], poly[k + 1]];
                self.emit_tri(tri, (cx, cz), 0, lift, spec, mesh, stats);
            }
            if let (true, Some(cs)) = (spec.walls, self.column) {
                self.emit_walls(poly, cs, &edges, lift, spec, mesh, stats);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_tri(
        &self,
        tri: [P2; 3],
        piece_center: (f64, f64),
        depth: u32,
        lift: f64,
        spec: LayerSpec,
        mesh: &mut FxMesh,
        stats: &mut DecalBuildStats,
    ) {
        if triangle_area(&tri) < 1e-9 {
            return;
        }
        // 用“片中心”做内推：同一列内的点都落在本列上，避免在列边界上取到邻列高度。
        let (cx, cz) = piece_center;
        let tcx = (tri[0].x + tri[1].x + tri[2].x) / 3.0;
        let tcz = (tri[0].z + tri[1].z + tri[2].z) / 3.0;
        let (cx, cz) = if depth == 0 { (cx, cz) } else { (tcx, tcz) };
        let mut h = [0.0; 3];
        for i in 0..3 {
            match self.sample_nudged(tri[i], cx, cz) {
                Some(v) => h[i] = v,
                None => {
                    stats.dropped_void += 1;
                    return;
                }
            }
        }
        // 高度误差：边中点与重心的真实高度 vs 线性插值。
        let mids = [
            tri[0].lerp(tri[1], 0.5),
            tri[1].lerp(tri[2], 0.5),
            tri[2].lerp(tri[0], 0.5),
        ];
        let lin_mid = [
            (h[0] + h[1]) / 2.0,
            (h[1] + h[2]) / 2.0,
            (h[2] + h[0]) / 2.0,
        ];
        let mut err: f64 = 0.0;
        for i in 0..3 {
            match self.sample_nudged(mids[i], tcx, tcz) {
                Some(v) => err = err.max((v - lin_mid[i]).abs()),
                None => {
                    err = f64::INFINITY;
                }
            }
        }
        match self.ground.height_at(tcx, tcz) {
            Some(v) => err = err.max((v - (h[0] + h[1] + h[2]) / 3.0).abs()),
            None => err = f64::INFINITY,
        }
        if err > self.proj.height_tolerance {
            if depth < MAX_HEIGHT_SPLIT_DEPTH {
                let [a, b, c] = tri;
                let [ab, bc, ca] = mids;
                for sub in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                    self.emit_tri(sub, piece_center, depth + 1, lift, spec, mesh, stats);
                }
            } else {
                stats.dropped_cliff += 1;
            }
            return;
        }
        if !h.iter().all(|&v| self.in_range(v)) {
            stats.dropped_range += 1;
            return;
        }
        let p = [0, 1, 2].map(|i| Vec3::new(tri[i].x, h[i] + lift, tri[i].z));
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        let n = if n.y < 0.0 { -n } else { n }.normalize_or(Vec3::Y);
        mesh.push_triangle_world(p, n, [0, 1, 2].map(|i| [tri[i].u, tri[i].v]), spec.color);
    }

    /// 片的某条边落在列边界上、对侧有同层的片（形状延伸过去）、且对侧列更高并在投影范围内时，
    /// 在两片共享的那段边上生成从本片顶面到对侧顶面的竖直墙。
    #[allow(clippy::too_many_arguments)]
    fn emit_walls(
        &self,
        poly: &[P2],
        cs: f64,
        edges: &GridEdges,
        lift: f64,
        spec: LayerSpec,
        mesh: &mut FxMesh,
        stats: &mut DecalBuildStats,
    ) {
        let (cx, cz) = poly_centroid(poly);
        for (axis, k, out, a, b) in grid_edges(poly, cs) {
            let Some(others) = edges.get(&(axis, k)) else {
                continue;
            };
            let (ox, oz) = if axis == 0 { (out, 0.0) } else { (0.0, out) };
            let along = |p: &P2| if axis == 0 { p.z } else { p.x };
            let (sa, sb) = (along(&a), along(&b));
            for &(other_out, lo, hi) in others {
                if other_out != -out {
                    continue;
                }
                let (lo, hi) = (lo.max(sa.min(sb)), hi.min(sa.max(sb)));
                if hi - lo < 1e-6 {
                    continue;
                }
                // 共享段的两个端点（按 a→b 方向插值 uv）。
                let at = |s: f64| a.lerp(b, (s - sa) / (sb - sa));
                let (p0, p1) = if sa <= sb {
                    (at(lo), at(hi))
                } else {
                    (at(hi), at(lo))
                };
                let here = match (
                    self.sample_nudged(p0, cx, cz),
                    self.sample_nudged(p1, cx, cz),
                ) {
                    (Some(h0), Some(h1)) if self.in_range(h0) && self.in_range(h1) => (h0, h1),
                    _ => continue,
                };
                let mid = p0.lerp(p1, 0.5);
                let there = match self
                    .ground
                    .height_at(mid.x + ox * NUDGE, mid.z + oz * NUDGE)
                {
                    Some(h) if h.is_finite() && self.in_range(h) => h,
                    _ => continue,
                };
                if there - here.0.max(here.1) <= self.proj.step_threshold {
                    continue;
                }
                let off = Vec3::new(-ox * lift, 0.0, -oz * lift);
                let n = Vec3::new(-ox, 0.0, -oz);
                let quad = [
                    Vec3::new(p0.x, here.0 + lift, p0.z) + off,
                    Vec3::new(p1.x, here.1 + lift, p1.z) + off,
                    Vec3::new(p1.x, there + lift, p1.z) + off,
                    Vec3::new(p0.x, there + lift, p0.z) + off,
                ];
                let uv = [[p0.u, p0.v], [p1.u, p1.v], [p1.u, p1.v], [p0.u, p0.v]];
                mesh.push_triangle_world(
                    [quad[0], quad[1], quad[2]],
                    n,
                    [uv[0], uv[1], uv[2]],
                    spec.color,
                );
                mesh.push_triangle_world(
                    [quad[0], quad[2], quad[3]],
                    n,
                    [uv[0], uv[2], uv[3]],
                    spec.color,
                );
                stats.step_walls += 1;
            }
        }
    }
}

fn on_grid(v: f64, cs: f64) -> bool {
    (v / cs - (v / cs).round()).abs() * cs < 1e-9
}

fn poly_centroid(poly: &[P2]) -> (f64, f64) {
    let n = poly.len() as f64;
    (
        poly.iter().map(|p| p.x).sum::<f64>() / n,
        poly.iter().map(|p| p.z).sum::<f64>() / n,
    )
}

fn triangle_area(t: &[P2; 3]) -> f64 {
    ((t[1].x - t[0].x) * (t[2].z - t[0].z) - (t[2].x - t[0].x) * (t[1].z - t[0].z)).abs() * 0.5
}

fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn layer_hints(layer: MeshLayer, blend: BlendMode) -> RenderHints {
    let (sort_order, bias) = match layer {
        MeshLayer::DecalFill => (100, -1),
        MeshLayer::DecalProgress => (101, -2),
        MeshLayer::DecalOutline => (102, -3),
        MeshLayer::Ribbon => (200, 0),
    };
    RenderHints {
        blend,
        depth_test: true,
        depth_write: false,
        double_sided: true,
        depth_bias_constant: bias,
        depth_bias_slope_scale: if bias != 0 { -1.0 } else { 0.0 },
        sort_order,
    }
}

pub(crate) fn hints_for(layer: MeshLayer, blend: BlendMode) -> RenderHints {
    layer_hints(layer, blend)
}

/// 在时刻 `t` 生成贴花的三层网格（底色、进度、轮廓）。不可见时返回空 Vec。
/// `quality` ≥ 1，越大越粗（用于预算降级；形状仍完整，只是分段更少）。
pub fn build_decal_meshes(
    cfg: &DecalConfig,
    t: f64,
    ground: &dyn Ground,
    quality: f64,
) -> (Vec<FxMesh>, DecalBuildStats) {
    let mut stats = DecalBuildStats::default();
    let state = decal_state(cfg, t);
    if !state.is_visible() {
        return (Vec::new(), stats);
    }
    let q = quality.max(1.0);
    let tess = Tess {
        max_edge: cfg.projection.max_edge * q,
        chord_tol: cfg.projection.chord_tolerance * q,
    };
    let yaw = cfg.yaw_deg.to_radians();
    let projector = Projector {
        ground,
        column: ground.column_size().filter(|c| c.is_finite() && *c > 1e-3),
        origin: Vec3::from_array(cfg.position),
        axis_x: (yaw.cos(), -yaw.sin()),
        axis_z: (yaw.sin(), yaw.cos()),
        proj: &cfg.projection,
    };
    let style = &cfg.style;
    let frame = shape_uv_frame(&cfg.shape);

    let tint = |c: [f64; 4], pulse_k: f64| -> [f64; 4] {
        let mut rgb = [c[0], c[1], c[2]];
        if state.cancelled {
            if let Some(cc) = style.cancel_color {
                rgb = cc;
            }
        }
        rgb = lerp3(rgb, style.pulse_color, clamp01(state.pulse * pulse_k));
        let a = clamp01(c[3] * state.alpha * (1.0 + state.pulse * pulse_k * 0.5));
        [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2]), a]
    };
    let walls = cfg.projection.step_walls;
    let blend = style.blend.to_mode();
    let layers: [(LayerSpec, Vec<Patch>); 3] = [
        (
            LayerSpec {
                layer: MeshLayer::DecalFill,
                index: 0,
                color: tint(style.fill_color, 0.3),
                walls: walls == StepWalls::All,
            },
            fill_patches(&cfg.shape),
        ),
        (
            LayerSpec {
                layer: MeshLayer::DecalProgress,
                index: 1,
                color: tint(style.progress_color, 0.3),
                walls: walls == StepWalls::All,
            },
            progress_patches(&cfg.shape, style.progress_mode, state.progress),
        ),
        (
            LayerSpec {
                layer: MeshLayer::DecalOutline,
                index: 2,
                color: tint(style.outline_color, 1.0),
                walls: walls != StepWalls::None,
            },
            outline_patches(&cfg.shape, style.outline_width),
        ),
    ];
    let mut meshes = Vec::new();
    for (spec, patches) in layers {
        if spec.color[3] <= 0.0 || patches.is_empty() {
            continue;
        }
        let mut tris = Vec::new();
        for p in &patches {
            patch_to_local_triangles(p, frame, &tess, &mut tris);
        }
        let mut mesh = FxMesh::new(
            &cfg.id,
            spec.layer,
            layer_hints(spec.layer, blend),
            projector.origin,
        );
        projector.emit(&tris, spec, &mut mesh, &mut stats);
        if !mesh.is_empty() {
            meshes.push(mesh);
        }
    }
    (meshes, stats)
}

/// 在给定细分倍率下贴花网格顶点数的上界估计（不实际生成）。预算降级据此选档，
/// 避免先生成远超预算的网格再丢弃。
pub fn estimate_decal_vertices(cfg: &DecalConfig, quality: f64, column: Option<f64>) -> usize {
    let q = quality.max(1.0);
    let tess = Tess {
        max_edge: cfg.projection.max_edge * q,
        chord_tol: cfg.projection.chord_tolerance * q,
    };
    // 列切分：边长 e 的三角形平均被 (1 + e/cs)² 个列裁开，每块约 4 个顶点。
    let split = column.map_or(3.0, |cs| 4.0 * (1.0 + tess.max_edge / cs).powi(2));
    let patches = fill_patches(&cfg.shape)
        .into_iter()
        .chain(progress_patches(&cfg.shape, cfg.style.progress_mode, 1.0))
        .chain(outline_patches(&cfg.shape, cfg.style.outline_width));
    let tris: usize = patches
        .filter_map(|p| patch_grid(&p, &tess))
        .map(|(a, b)| a * b * 2)
        .sum();
    (tris as f64 * split) as usize
}

/// 解析面积（XZ 投影），供测试/验收对比。
pub fn analytic_area(shape: &DecalShape) -> f64 {
    match *shape {
        DecalShape::Circle { radius } => PI * radius * radius,
        DecalShape::Ring {
            inner_radius,
            outer_radius,
        } => PI * (outer_radius.powi(2) - inner_radius.powi(2)),
        DecalShape::Sector {
            radius,
            inner_radius,
            angle_deg,
        } => angle_deg.to_radians() / 2.0 * (radius.powi(2) - inner_radius.powi(2)),
        DecalShape::Rect { width, length, .. } => width * length,
    }
}
