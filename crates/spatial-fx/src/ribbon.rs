//! 连续 Ribbon 拖尾。
//!
//! 网格是 `(配置, 挂点轨迹, t)` 的纯函数：在 `[t - lifetime, t]` 内按**绝对**时间网格
//! （`k / samplesPerTick` tick）采样挂点，首尾在 `t` 与 `t - lifetime` 处精确补点。
//! 网格点对齐绝对时间，所以带子不会随帧率“游动”；也不保存任何上一帧的结果，
//! 向后跳帧、跳任意帧数都得到与从头播放完全相同的网格。

use crate::decal::{hints_for, BlendConfig, MAX_TICKS};
use crate::error::{Check, FxError, FxErrorCode, FxResult};
use crate::math::{catmull_rom_centripetal, clamp01, Vec3};
use crate::mesh::{FxMesh, MeshLayer};
use serde::{Deserialize, Serialize};

/// 一个时刻的两个挂点。单轨迹（billboard）模式只用 `a`。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchorPair {
    pub a: Vec3,
    pub b: Vec3,
}

impl AnchorPair {
    pub fn is_finite(&self) -> bool {
        self.a.is_finite() && self.b.is_finite()
    }
}

/// 挂点轨迹：任意时刻可求值的连续函数。
pub trait AnchorSource {
    /// 时刻 `t`（小数 tick）的挂点；`None` 表示此刻不发射 / 处于断开区间。
    fn sample(&self, t: f64) -> Option<AnchorPair>;
    /// 发射区间 `[start, end]`。
    fn window(&self) -> Option<(f64, f64)>;
    /// `(t0, t1)` 内必须精确采样的时刻（断点两侧等），追加到 `out`。
    fn boundaries(&self, _t0: f64, _t1: f64, _out: &mut Vec<f64>) {}
}

// ---------------------------------------------------------------------------
// 配置
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RibbonMode {
    /// 两个移动挂点（如武器根部与尖端）之间张成宽带。
    #[default]
    TwoAnchor,
    /// 单条轨迹（挂点 a），宽度方向始终朝向观察者相机。
    Billboard,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Interpolation {
    Linear,
    /// 向心 Catmull-Rom，对关键帧 / 录制轨迹平滑。
    #[default]
    CatmullRom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UvMode {
    /// v = 归一化年龄：头 0 → 尾 1。
    #[default]
    Stretch,
    /// v = 采样绝对时刻 / `uvTicksPerRepeat`：纹理钉在轨迹上，不随时间滑动。
    World,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GradientKey {
    /// 归一化年龄 0（头）..1（尾）。
    pub t: f64,
    /// RGBA 0..1（sRGB + 直通 alpha）。
    pub color: [f64; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RibbonKey {
    pub tick: f64,
    pub a: [f64; 3],
    /// 第二挂点；billboard 模式可省略。
    #[serde(default)]
    pub b: Option<[f64; 3]>,
    /// 为 true 时与上一个关键帧之间断开（瞬移、换手），不连带子。
    #[serde(default, rename = "break")]
    pub break_before: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum RibbonMotion {
    /// 关键帧 / 录制轨迹。运行时可用 `FxTimeline::record_anchor` 继续追加（同 tick 覆盖，幂等）。
    Keyframes {
        #[serde(default)]
        keys: Vec<RibbonKey>,
    },
    /// 解析圆周运动：两挂点在同一角度、不同半径/高度上绕 `axis` 旋转（挥砍光带）。
    #[serde(rename_all = "camelCase")]
    Orbit {
        center: [f64; 3],
        #[serde(default = "default_axis")]
        axis: [f64; 3],
        start_tick: f64,
        end_tick: f64,
        #[serde(default)]
        start_deg: f64,
        deg_per_tick: f64,
        radius_a: f64,
        radius_b: f64,
        #[serde(default)]
        height_a: f64,
        #[serde(default)]
        height_b: f64,
    },
}

fn default_axis() -> [f64; 3] {
    [0.0, 1.0, 0.0]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RibbonStyle {
    /// 每个采样点存活时间（tick）。
    pub lifetime_ticks: f64,
    /// 每 tick 固定采样次数（1..=8）。
    #[serde(default = "default_spt")]
    pub samples_per_tick: u32,
    #[serde(default)]
    pub interpolation: Interpolation,
    /// 相邻采样点挂点位移超过此长度时，在两者之间按真实轨迹插值补点（快速挥动不折线）。
    #[serde(default = "default_max_seg")]
    pub max_segment_length: f64,
    /// 每个采样区间最多补多少点。
    #[serde(default = "default_max_subdiv")]
    pub max_subdivisions: u32,
    /// 挂点速度超过此值（格/tick）视为瞬移并断开；0 表示不检测。
    #[serde(default)]
    pub break_speed: f64,
    /// billboard 模式的带宽（格）。
    #[serde(default = "default_width")]
    pub width: f64,
    /// 宽度乘子：头 → 尾。
    #[serde(default = "one")]
    pub width_start: f64,
    #[serde(default)]
    pub width_end: f64,
    #[serde(default = "default_gradient")]
    pub gradient: Vec<GradientKey>,
    #[serde(default)]
    pub uv_mode: UvMode,
    #[serde(default = "default_uv_repeat")]
    pub uv_ticks_per_repeat: f64,
    #[serde(default = "additive")]
    pub blend: BlendConfig,
}

fn default_spt() -> u32 {
    4
}
fn default_max_seg() -> f64 {
    0.25
}
fn default_max_subdiv() -> u32 {
    16
}
fn default_width() -> f64 {
    0.3
}
fn one() -> f64 {
    1.0
}
fn default_uv_repeat() -> f64 {
    10.0
}
fn additive() -> BlendConfig {
    BlendConfig::Additive
}
fn default_gradient() -> Vec<GradientKey> {
    vec![
        GradientKey {
            t: 0.0,
            color: [1.0, 1.0, 1.0, 1.0],
        },
        GradientKey {
            t: 1.0,
            color: [1.0, 1.0, 1.0, 0.0],
        },
    ]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RibbonConfig {
    pub id: String,
    #[serde(default)]
    pub mode: RibbonMode,
    pub motion: RibbonMotion,
    /// 打断 / 脱离时刻：此后不再发射，已有部分按寿命自然消失。
    #[serde(default)]
    pub stop_tick: Option<f64>,
    pub style: RibbonStyle,
    #[serde(default)]
    pub visible_to: Option<Vec<String>>,
}

pub const MAX_RIBBON_KEYS: usize = 65536;
pub const MAX_LIFETIME_TICKS: f64 = 400.0;

impl RibbonConfig {
    pub fn validate(&self, path: &str) -> FxResult<()> {
        let c = Check { path };
        crate::validate_id(&self.id, &c.child("id"))?;
        if let Some(s) = self.stop_tick {
            c.range("stopTick", s, 0.0, MAX_TICKS)?;
        }
        let mp = c.child("motion");
        let m = Check { path: &mp };
        match &self.motion {
            RibbonMotion::Keyframes { keys } => {
                if keys.len() > MAX_RIBBON_KEYS {
                    return Err(FxError::new(
                        FxErrorCode::LimitExceeded,
                        m.child("keys"),
                        "too many keys",
                    ));
                }
                let mut prev = f64::NEG_INFINITY;
                for (i, k) in keys.iter().enumerate() {
                    let kp = m.child(&format!("keys[{i}]"));
                    let kc = Check { path: &kp };
                    kc.range("tick", k.tick, 0.0, MAX_TICKS)?;
                    if k.tick <= prev {
                        return Err(FxError::new(
                            FxErrorCode::InvalidOrder,
                            kc.child("tick"),
                            "key ticks must be strictly increasing",
                        ));
                    }
                    prev = k.tick;
                    kc.vec("a", k.a, 30_000_000.0)?;
                    match k.b {
                        Some(b) => kc.vec("b", b, 30_000_000.0)?,
                        None if self.mode == RibbonMode::TwoAnchor => {
                            return Err(FxError::new(
                                FxErrorCode::Degenerate,
                                kc.child("b"),
                                "twoAnchor mode requires b",
                            ));
                        }
                        None => {}
                    }
                }
            }
            RibbonMotion::Orbit {
                center,
                axis,
                start_tick,
                end_tick,
                start_deg,
                deg_per_tick,
                radius_a,
                radius_b,
                height_a,
                height_b,
            } => {
                m.vec("center", *center, 30_000_000.0)?;
                m.vec("axis", *axis, 1.0e6)?;
                if Vec3::from_array(*axis).length() < 1e-6 {
                    return Err(FxError::new(
                        FxErrorCode::Degenerate,
                        m.child("axis"),
                        "axis must be non-zero",
                    ));
                }
                m.range("startTick", *start_tick, 0.0, MAX_TICKS)?;
                m.range("endTick", *end_tick, 0.0, MAX_TICKS)?;
                m.order("endTick", *start_tick, *end_tick, "startTick < endTick")?;
                m.range("startDeg", *start_deg, -36000.0, 36000.0)?;
                m.range("degPerTick", *deg_per_tick, -3600.0, 3600.0)?;
                m.range("radiusA", *radius_a, 0.0, 64.0)?;
                m.range("radiusB", *radius_b, 0.0, 64.0)?;
                m.range("heightA", *height_a, -64.0, 64.0)?;
                m.range("heightB", *height_b, -64.0, 64.0)?;
            }
        }
        let sp = c.child("style");
        let s = Check { path: &sp };
        let st = &self.style;
        s.range("lifetimeTicks", st.lifetime_ticks, 0.05, MAX_LIFETIME_TICKS)?;
        if !(1..=8).contains(&st.samples_per_tick) {
            return Err(FxError::new(
                FxErrorCode::OutOfRange,
                s.child("samplesPerTick"),
                "samplesPerTick must be 1..=8",
            ));
        }
        s.range("maxSegmentLength", st.max_segment_length, 0.01, 64.0)?;
        if st.max_subdivisions > 64 {
            return Err(FxError::new(
                FxErrorCode::OutOfRange,
                s.child("maxSubdivisions"),
                "maxSubdivisions must be <= 64",
            ));
        }
        s.range("breakSpeed", st.break_speed, 0.0, 1.0e4)?;
        s.range("width", st.width, 0.001, 64.0)?;
        s.range("widthStart", st.width_start, 0.0, 16.0)?;
        s.range("widthEnd", st.width_end, 0.0, 16.0)?;
        s.range("uvTicksPerRepeat", st.uv_ticks_per_repeat, 0.01, MAX_TICKS)?;
        if st.gradient.is_empty() || st.gradient.len() > 16 {
            return Err(FxError::new(
                FxErrorCode::OutOfRange,
                s.child("gradient"),
                "gradient needs 1..=16 keys",
            ));
        }
        let mut prev = f64::NEG_INFINITY;
        for (i, g) in st.gradient.iter().enumerate() {
            let gp = s.child(&format!("gradient[{i}]"));
            let gc = Check { path: &gp };
            gc.range("t", g.t, 0.0, 1.0)?;
            if g.t < prev {
                return Err(FxError::new(
                    FxErrorCode::InvalidOrder,
                    gc.child("t"),
                    "gradient keys must be sorted",
                ));
            }
            prev = g.t;
            gc.color("color", &g.color)?;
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

    /// 网格彻底消失的时刻（之后不会再有任何输出）。
    pub fn end_tick(&self, source: &dyn AnchorSource) -> Option<f64> {
        let (_, we) = source.window()?;
        let stop = self.stop_tick.map_or(we, |s| s.min(we));
        Some(stop + self.style.lifetime_ticks)
    }

    /// 关键帧类运动构建可继续录制的轨迹；解析运动返回 `None`。
    pub fn build_track(&self) -> Option<KeyTrack> {
        let RibbonMotion::Keyframes { keys } = &self.motion else {
            return None;
        };
        let mut track = KeyTrack::new(self.style.interpolation);
        for k in keys {
            let a = Vec3::from_array(k.a);
            let b = k.b.map(Vec3::from_array).unwrap_or(a);
            track.record(k.tick, AnchorPair { a, b });
            if k.break_before {
                track.mark_break(k.tick);
            }
        }
        Some(track)
    }

    pub fn build_source(&self) -> Box<dyn AnchorSource + Send + Sync> {
        match &self.motion {
            RibbonMotion::Keyframes { .. } => Box::new(
                self.build_track()
                    .unwrap_or(KeyTrack::new(self.style.interpolation)),
            ),
            RibbonMotion::Orbit {
                center,
                axis,
                start_tick,
                end_tick,
                start_deg,
                deg_per_tick,
                radius_a,
                radius_b,
                height_a,
                height_b,
            } => Box::new(OrbitSource::new(
                Vec3::from_array(*center),
                Vec3::from_array(*axis),
                (*start_tick, *end_tick),
                *start_deg,
                *deg_per_tick,
                (*radius_a, *height_a),
                (*radius_b, *height_b),
            )),
        }
    }
}

// ---------------------------------------------------------------------------
// 轨迹来源
// ---------------------------------------------------------------------------

/// 解析圆周轨迹。
#[derive(Clone, Debug)]
pub struct OrbitSource {
    center: Vec3,
    axis: Vec3,
    u: Vec3,
    w: Vec3,
    window: (f64, f64),
    start_rad: f64,
    rad_per_tick: f64,
    a: (f64, f64),
    b: (f64, f64),
}

impl OrbitSource {
    pub fn new(
        center: Vec3,
        axis: Vec3,
        window: (f64, f64),
        start_deg: f64,
        deg_per_tick: f64,
        a: (f64, f64),
        b: (f64, f64),
    ) -> Self {
        let axis = axis.normalize_or(Vec3::Y);
        let reference = if axis.y.abs() < 0.9 {
            Vec3::Y
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let w = (reference - axis * reference.dot(axis)).normalize_or(Vec3::new(0.0, 0.0, 1.0));
        let u = axis.cross(w);
        OrbitSource {
            center,
            axis,
            u,
            w,
            window,
            start_rad: start_deg.to_radians(),
            rad_per_tick: deg_per_tick.to_radians(),
            a,
            b,
        }
    }
}

impl AnchorSource for OrbitSource {
    fn sample(&self, t: f64) -> Option<AnchorPair> {
        if t < self.window.0 || t > self.window.1 {
            return None;
        }
        let ang = self.start_rad + self.rad_per_tick * (t - self.window.0);
        let dir = self.u * ang.sin() + self.w * ang.cos();
        Some(AnchorPair {
            a: self.center + dir * self.a.0 + self.axis * self.a.1,
            b: self.center + dir * self.b.0 + self.axis * self.b.1,
        })
    }
    fn window(&self) -> Option<(f64, f64)> {
        Some(self.window)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TrackKey {
    t: f64,
    pair: AnchorPair,
    break_before: bool,
}

/// 关键帧 / 录制轨迹。按绝对时刻存储，`record` 同时刻覆盖，因此重复写入是幂等的。
#[derive(Clone, Debug)]
pub struct KeyTrack {
    keys: Vec<TrackKey>,
    interp: Interpolation,
}

impl KeyTrack {
    pub fn new(interp: Interpolation) -> Self {
        KeyTrack {
            keys: Vec::new(),
            interp,
        }
    }

    /// 写入 `tick` 时刻的挂点。非有限值被拒绝并返回 false。
    pub fn record(&mut self, tick: f64, pair: AnchorPair) -> bool {
        if !tick.is_finite() || !pair.is_finite() {
            return false;
        }
        match self.keys.binary_search_by(|k| k.t.total_cmp(&tick)) {
            Ok(i) => self.keys[i].pair = pair,
            Err(i) => self.keys.insert(
                i,
                TrackKey {
                    t: tick,
                    pair,
                    break_before: false,
                },
            ),
        }
        true
    }

    /// 标记 `tick` 处的关键帧与前一个之间断开。该时刻必须已有关键帧。
    pub fn mark_break(&mut self, tick: f64) -> bool {
        match self.keys.binary_search_by(|k| k.t.total_cmp(&tick)) {
            Ok(i) => {
                self.keys[i].break_before = true;
                true
            }
            Err(_) => false,
        }
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn segment_point(&self, i: usize, s: f64, pick: fn(&AnchorPair) -> Vec3) -> Vec3 {
        let p1 = pick(&self.keys[i].pair);
        let p2 = pick(&self.keys[i + 1].pair);
        match self.interp {
            Interpolation::Linear => p1.lerp(p2, s),
            Interpolation::CatmullRom => {
                let p0 = if i > 0 && !self.keys[i].break_before {
                    pick(&self.keys[i - 1].pair)
                } else {
                    p1 * 2.0 - p2
                };
                let p3 = if i + 2 < self.keys.len() && !self.keys[i + 2].break_before {
                    pick(&self.keys[i + 2].pair)
                } else {
                    p2 * 2.0 - p1
                };
                catmull_rom_centripetal(p0, p1, p2, p3, s)
            }
        }
    }
}

impl AnchorSource for KeyTrack {
    fn sample(&self, t: f64) -> Option<AnchorPair> {
        let n = self.keys.len();
        if n == 0 || !t.is_finite() {
            return None;
        }
        let i = match self.keys.binary_search_by(|k| k.t.total_cmp(&t)) {
            Ok(i) => return Some(self.keys[i].pair),
            Err(i) => i,
        };
        if i == 0 || i >= n {
            return None;
        }
        let (k0, k1) = (&self.keys[i - 1], &self.keys[i]);
        if k1.break_before {
            return None;
        }
        let s = (t - k0.t) / (k1.t - k0.t);
        Some(AnchorPair {
            a: self.segment_point(i - 1, s, |p| p.a),
            b: self.segment_point(i - 1, s, |p| p.b),
        })
    }

    fn window(&self) -> Option<(f64, f64)> {
        Some((self.keys.first()?.t, self.keys.last()?.t))
    }

    fn boundaries(&self, t0: f64, t1: f64, out: &mut Vec<f64>) {
        for (i, k) in self.keys.iter().enumerate() {
            if k.break_before && i > 0 {
                for bt in [self.keys[i - 1].t, k.t] {
                    if bt > t0 && bt < t1 {
                        out.push(bt);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 网格构建
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RibbonStats {
    pub points: usize,
    pub runs: usize,
    /// 来源返回非有限值的采样数（已跳过）。
    pub invalid_samples: usize,
    /// 因瞬移速度检测而断开的次数。
    pub speed_breaks: usize,
    /// 网格采样被稀疏的倍数（1 = 未稀疏）。
    pub decimation: usize,
    /// 因点数预算而少补的细分点数。
    pub subdivisions_skipped: usize,
}

fn gradient_at(keys: &[GradientKey], t: f64) -> [f64; 4] {
    let t = clamp01(t);
    if t <= keys[0].t {
        return keys[0].color;
    }
    for w in keys.windows(2) {
        if t <= w[1].t {
            let span = w[1].t - w[0].t;
            let s = if span > 1e-12 {
                (t - w[0].t) / span
            } else {
                1.0
            };
            let mut c = [0.0; 4];
            for (i, ci) in c.iter_mut().enumerate() {
                *ci = w[0].color[i] + (w[1].color[i] - w[0].color[i]) * s;
            }
            return c;
        }
    }
    keys[keys.len() - 1].color
}

/// 在时刻 `t` 生成拖尾网格。`eye` 为观察者相机位置（billboard 朝向用）；
/// `max_points` 为该条拖尾的采样点上限（预算）。
pub fn build_ribbon_mesh(
    cfg: &RibbonConfig,
    source: &dyn AnchorSource,
    t: f64,
    eye: Option<Vec3>,
    max_points: usize,
) -> (Option<FxMesh>, RibbonStats) {
    let mut stats = RibbonStats {
        decimation: 1,
        ..Default::default()
    };
    let st = &cfg.style;
    let life = st.lifetime_ticks;
    let Some((ws, we)) = source.window() else {
        return (None, stats);
    };
    let we = cfg.stop_tick.map_or(we, |s| s.min(we));
    if !t.is_finite() || !(life > 0.0) {
        return (None, stats);
    }
    let lo = (t - life).max(ws);
    let hi = t.min(we);
    if hi <= lo {
        return (None, stats);
    }
    let max_points = max_points.max(4);

    // 1. 绝对时间网格 + 首尾 + 来源边界。
    let base_h = 1.0 / st.samples_per_tick as f64;
    // 稀疏倍数只取决于配置与预算，不随 t 变化，避免逐帧跳变。
    let base_count = (life / base_h).ceil() as usize + 2;
    let decimation = if base_count > max_points / 2 {
        base_count.div_ceil(max_points / 2)
    } else {
        1
    };
    stats.decimation = decimation;
    let h = base_h * decimation as f64;
    let mut times = vec![lo];
    let k0 = (lo / h).floor() as i64 + 1;
    let k1 = (hi / h).ceil() as i64 - 1;
    for k in k0..=k1 {
        let tk = k as f64 * h;
        if tk > lo && tk < hi {
            times.push(tk);
        }
    }
    source.boundaries(lo, hi, &mut times);
    times.push(hi);
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-9);

    // 2. 采样，切分连续段。
    let mut runs: Vec<Vec<(f64, AnchorPair)>> = Vec::new();
    let mut cur: Vec<(f64, AnchorPair)> = Vec::new();
    for &ti in &times {
        match source.sample(ti) {
            Some(p) if p.is_finite() => {
                if let Some(&(tp, _)) = cur.last() {
                    // 两个采样时刻之间若有断开区间（例如断点恰好落在相邻两个网格点上），中点会是 None。
                    if !source
                        .sample((tp + ti) * 0.5)
                        .is_some_and(|m| m.is_finite())
                    {
                        runs.push(std::mem::take(&mut cur));
                    }
                }
                if let Some(&(tp, pp)) = cur.last() {
                    let dt = (ti - tp).max(1e-9);
                    let speed = pp.a.distance(p.a).max(pp.b.distance(p.b)) / dt;
                    if st.break_speed > 0.0 && speed > st.break_speed && dt > 1e-6 {
                        stats.speed_breaks += 1;
                        runs.push(std::mem::take(&mut cur));
                    }
                }
                cur.push((ti, p));
            }
            Some(_) => {
                stats.invalid_samples += 1;
                runs.push(std::mem::take(&mut cur));
            }
            None => runs.push(std::mem::take(&mut cur)),
        }
    }
    runs.push(cur);
    runs.retain(|r| r.len() >= 2);

    // 3. 快速运动细分：沿真实轨迹补点（而不是在已渲染的折线上插值）。
    let mut budget = max_points.saturating_sub(runs.iter().map(|r| r.len()).sum());
    let mut dense_runs = Vec::with_capacity(runs.len());
    for run in runs {
        let mut dense = Vec::with_capacity(run.len());
        for w in run.windows(2) {
            let (t0, p0) = w[0];
            let (t1, p1) = w[1];
            dense.push((t0, p0));
            // 用经过中点的两段折线估计弧长（比弦长更接近真实路径，弯得厉害时不低估）。
            let d = match source.sample((t0 + t1) * 0.5) {
                Some(pm) if pm.is_finite() => (p0.a.distance(pm.a) + pm.a.distance(p1.a))
                    .max(p0.b.distance(pm.b) + pm.b.distance(p1.b)),
                _ => p0.a.distance(p1.a).max(p0.b.distance(p1.b)),
            };
            let want = ((d / st.max_segment_length).ceil() as usize)
                .saturating_sub(1)
                .min(st.max_subdivisions as usize);
            let n = want.min(budget);
            stats.subdivisions_skipped += want - n;
            budget -= n;
            for j in 1..=n {
                let tj = t0 + (t1 - t0) * j as f64 / (n + 1) as f64;
                match source.sample(tj) {
                    Some(p) if p.is_finite() => dense.push((tj, p)),
                    _ => stats.invalid_samples += 1,
                }
            }
        }
        dense.push(*run.last().unwrap());
        dense_runs.push(dense);
    }

    // 4. 生成三角带。
    let blend = st.blend.to_mode();
    let anchor = dense_runs
        .iter()
        .find_map(|r| r.first())
        .map_or(Vec3::ZERO, |p| p.1.a);
    let mut mesh = FxMesh::new(
        &cfg.id,
        MeshLayer::Ribbon,
        hints_for(MeshLayer::Ribbon, blend),
        anchor,
    );
    for run in &dense_runs {
        stats.runs += 1;
        stats.points += run.len();
        let n = run.len();
        let mut prev_side = Vec3::new(1.0, 0.0, 0.0);
        let mut rows: Vec<(u32, u32, Vec3, Vec3)> = Vec::with_capacity(n);
        for i in 0..n {
            let (ti, p) = run[i];
            let age = clamp01((t - ti) / life);
            let color = gradient_at(&st.gradient, age);
            let color = [
                clamp01(color[0]),
                clamp01(color[1]),
                clamp01(color[2]),
                clamp01(color[3]),
            ];
            let wm = st.width_start + (st.width_end - st.width_start) * age;
            let v = match st.uv_mode {
                UvMode::Stretch => age,
                UvMode::World => ti / st.uv_ticks_per_repeat,
            };
            let prev = run[i.saturating_sub(1)].1;
            let next = run[(i + 1).min(n - 1)].1;
            let (l, r, normal) = match cfg.mode {
                RibbonMode::TwoAnchor => {
                    let mid = (p.a + p.b) * 0.5;
                    let l = mid + (p.a - mid) * wm;
                    let r = mid + (p.b - mid) * wm;
                    let tangent = ((next.a + next.b) - (prev.a + prev.b)).normalize_or(Vec3::ZERO);
                    let normal = tangent.cross(p.b - p.a).normalize_or(Vec3::Y);
                    (l, r, normal)
                }
                RibbonMode::Billboard => {
                    let c = p.a;
                    let tangent = (next.a - prev.a).normalize_or(Vec3::ZERO);
                    let view = match eye {
                        Some(e) => (e - c).normalize_or(Vec3::Y),
                        None => Vec3::Y,
                    };
                    let side = tangent.cross(view).normalize_or(prev_side);
                    prev_side = side;
                    let half = st.width * wm * 0.5;
                    (c - side * half, c + side * half, view)
                }
            };
            let il = mesh.push_vertex(l, normal, [0.0, v], color);
            let ir = mesh.push_vertex(r, normal, [1.0, v], color);
            rows.push((il, ir, normal, l));
        }
        for i in 0..rows.len().saturating_sub(1) {
            let (l0, r0, n0, _) = rows[i];
            let (l1, r1, _, _) = rows[i + 1];
            push_tri_if_valid(&mut mesh, l0, r0, r1, n0);
            push_tri_if_valid(&mut mesh, l0, r1, l1, n0);
        }
    }
    if mesh.is_empty() {
        return (None, stats);
    }
    (Some(mesh), stats)
}

fn push_tri_if_valid(mesh: &mut FxMesh, a: u32, b: u32, c: u32, n: Vec3) {
    // 用 f32 化之后的局部坐标判断，保证输出的三角形在 validate() 下非退化。
    let (pa, pb, pc) = (mesh.pos(a), mesh.pos(b), mesh.pos(c));
    let o = Vec3::from_array(mesh.origin);
    let (pa, pb, pc) = (pa - o, pb - o, pc - o);
    if (pb - pa).cross(pc - pa).length() > 1e-9 {
        mesh.push_triangle_oriented(a, b, c, n);
    }
}
