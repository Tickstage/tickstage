//! 出片请求 `studio.director.shot` v1 与时间映射（输出帧 ↔ 回放 tick，含慢放）。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::fx::SlowHint;

pub const FORMAT: &str = "studio.director.shot";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotDoc {
    pub format: String,
    pub version: u32,
    #[serde(default = "d_id")]
    pub id: String,
    #[serde(default)]
    pub output: Output,
    /// 时间片，闭区间 `[fromTick, toTick]`：两端都出帧，最后一帧恰好落在 `toTick`。
    #[serde(default)]
    pub range: Option<Range>,
    /// 手动慢放/快进段。
    #[serde(default)]
    pub speed: Vec<SpeedSeg>,
    /// 片尾延长（tick）：回放结束后保持最后状态继续出片，让结尾的倒地/消散播完。
    /// 缺省：最后 30 tick 内有 death/phase 事件时为 48，否则 0。
    #[serde(default)]
    pub tail_ticks: Option<f64>,
    /// 是否按绑定里的 slowmo 提示自动慢放。
    #[serde(default)]
    pub auto_slowmo: bool,
    #[serde(default)]
    pub camera: CameraSpec,
    /// 时间段内覆盖机位。
    #[serde(default)]
    pub segments: Vec<Segment>,
    #[serde(default = "d_true")]
    pub particles: bool,
    #[serde(default = "d_true")]
    pub hud: bool,
    /// 额外关键帧（回放 tick）；另外总会按事件自动取关键帧。
    #[serde(default)]
    pub keyframes: Vec<f64>,
    /// 封面 tick；缺省自动挑选。
    #[serde(default)]
    pub cover: Option<f64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn d_id() -> String {
    "shot".into()
}
fn d_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Output {
    #[serde(default = "d_w")]
    pub width: u32,
    #[serde(default = "d_h")]
    pub height: u32,
    #[serde(default = "d_fps")]
    pub fps: u32,
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default)]
    pub bitrate_kbps: Option<u32>,
}
fn d_w() -> u32 {
    1280
}
fn d_h() -> u32 {
    720
}
fn d_fps() -> u32 {
    30
}
impl Default for Output {
    fn default() -> Self {
        Output { width: 1280, height: 720, fps: 30, codec: None, bitrate_kbps: None }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Range {
    pub from_tick: f64,
    pub to_tick: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedSeg {
    pub from_tick: f64,
    pub to_tick: f64,
    /// 回放速度倍率：0.25 = 四分之一速慢放。
    pub rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub from_tick: f64,
    pub to_tick: f64,
    pub camera: CameraSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CameraKey {
    pub tick: f64,
    pub eye: [f32; 3],
    pub target: [f32; 3],
    pub fov: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CameraSpec {
    /// Explicit world-space camera keys, at absolute replay ticks within this shot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub track: Vec<CameraKey>,
    /// auto | overview | follow | third_person | first_person | orbit | fixed
    #[serde(default = "d_mode")]
    pub mode: String,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub distance: Option<f32>,
    #[serde(default)]
    pub height: Option<f32>,
    #[serde(default)]
    pub side: Option<f32>,
    #[serde(default)]
    pub fov: Option<f32>,
    /// orbit：度/秒（回放时间）。
    #[serde(default)]
    pub orbit_speed: Option<f32>,
    #[serde(default)]
    pub yaw: Option<f32>,
    #[serde(default)]
    pub eye: Option<[f32; 3]>,
    #[serde(default)]
    pub target: Option<[f32; 3]>,
    /// 平滑角频率（rad/s），越大越跟手。
    #[serde(default)]
    pub stiffness: Option<f32>,
    /// 第一人称贴近大型角色时的处理：`push`（缺省，把视点推出对方体外）| `third_person`（该段降级为过肩）| `off`（不处理）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fp_intrusion: Option<String>,
    /// auto：是否先为击倒等关键时刻预留镜头（提前量 + 停留）。缺省 true；false 退回旧的纯贪心分镜。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_moments: Option<bool>,
}
fn d_mode() -> String {
    "auto".into()
}
impl Default for CameraSpec {
    fn default() -> Self {
        CameraSpec {
            track: Vec::new(),
            mode: "auto".into(),
            actor: None,
            distance: None,
            height: None,
            side: None,
            fov: None,
            orbit_speed: None,
            yaw: None,
            eye: None,
            target: None,
            stiffness: None,
            fp_intrusion: None,
            key_moments: None,
        }
    }
}

pub fn load_str(src: &str) -> Result<ShotDoc, String> {
    let doc: ShotDoc = serde_json::from_str(src).map_err(|e| format!("shot JSON 无效：{e}"))?;
    for cam in std::iter::once(&doc.camera).chain(doc.segments.iter().map(|s| &s.camera)) {
        if cam.mode != "keyframed" { continue; }
        if cam.track.is_empty() || cam.track.windows(2).any(|pair| pair[0].tick >= pair[1].tick) {
            return Err("keyframed 机位需要按 tick 严格递增的 track".into());
        }
        if cam.track.iter().any(|k| !(1.0..179.0).contains(&k.fov) ||
            k.eye == k.target || k.eye.iter().chain(&k.target).any(|v| !v.is_finite())) {
            return Err("无效的机位关键帧".into());
        }
    }
    Ok(doc)
}

/// 输出帧 → 回放 tick 的映射。纯函数，同一请求永远得到同一序列。
#[derive(Debug, Clone, Serialize)]
pub struct TimeMap {
    pub fps: u32,
    pub tick_rate: f64,
    pub ticks: Vec<f64>,
    pub segments: Vec<(f64, f64, f64)>,
}

const RAMP: f64 = 6.0;

impl TimeMap {
    pub fn build(from: f64, to: f64, fps: u32, tick_rate: f64, manual: &[SpeedSeg], hints: &[SlowHint]) -> TimeMap {
        let mut segs: Vec<(f64, f64, f64)> = manual.iter().filter(|s| s.rate > 0.0).map(|s| (s.from_tick, s.to_tick, s.rate)).collect();
        for h in hints {
            segs.push((h.tick - h.before as f64, h.tick + h.after as f64, h.rate.max(0.05) as f64));
        }
        let rate_at = |t: f64| -> f64 {
            let mut r = 1.0f64;
            for &(a, b, rr) in &segs {
                // 进出各 RAMP tick 的平滑过渡；手动段之间取最慢。
                let k = if t < a - RAMP || t > b + RAMP {
                    0.0
                } else if t < a {
                    (t - (a - RAMP)) / RAMP
                } else if t > b {
                    1.0 - (t - b) / RAMP
                } else {
                    1.0
                };
                let k = k.clamp(0.0, 1.0);
                let k = k * k * (3.0 - 2.0 * k);
                r = r.min(1.0 + (rr - 1.0) * k);
            }
            r.max(0.02)
        };
        let step = tick_rate / fps.max(1) as f64;
        let mut ticks = Vec::new();
        let mut t = from;
        while t <= to + 1e-9 && ticks.len() < 200_000 {
            ticks.push(t);
            // 量化到 1e-6 tick，避免累加误差让"恰好落在事件 tick 上"的帧早于事件。
            t = ((t + step * rate_at(t)) * 1e6).round() / 1e6;
        }
        // toTick 含端点：步进没恰好落在 `to` 上时补一帧，区间末尾那个 tick 的事件因此总有帧。
        if to >= from && ticks.last().is_some_and(|&l| l < to - 1e-6) && ticks.len() < 200_000 {
            ticks.push(to);
        }
        TimeMap { fps, tick_rate, ticks, segments: segs }
    }

    pub fn frames(&self) -> usize {
        self.ticks.len()
    }

    /// 首个 tick ≥ `tick` 的输出帧。
    pub fn frame_of(&self, tick: f64) -> Option<usize> {
        let i = self.ticks.partition_point(|&t| t < tick - 1e-9);
        (i < self.ticks.len()).then_some(i)
    }

    pub fn seconds(&self, frame: usize) -> f64 {
        frame as f64 / self.fps as f64
    }

    pub fn rate_at_frame(&self, i: usize) -> f64 {
        // 末尾两帧之间可能是补到 toTick 的短步，不代表慢放：沿用前一步。
        let i = i.min(self.ticks.len().saturating_sub(3));
        if i + 1 < self.ticks.len() {
            (self.ticks[i + 1] - self.ticks[i]) * self.fps as f64 / self.tick_rate
        } else {
            1.0
        }
    }
}

pub fn timecode(seconds: f64) -> String {
    let ms = (seconds * 1000.0).round() as i64;
    format!("{:02}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
}
