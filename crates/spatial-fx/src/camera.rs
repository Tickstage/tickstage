//! 观察者专属的镜头效果：震动、FOV 冲击、闪白、暗角。
//!
//! 每个效果绑定一个 `observer`，求值时只累加目标观察者的效果，其他观察者得到严格的恒等值。
//! 震动噪声由 (seed, 格点序号) 哈希得到，没有任何带状态的随机数，任意时刻可直接求值。

use crate::decal::MAX_TICKS;
use crate::error::{Check, FxError, FxErrorCode, FxResult};
use crate::math::{clamp01, envelope, value_noise, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShakeDecay {
    None,
    #[default]
    Linear,
    Quadratic,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum CameraEffectKind {
    #[serde(rename_all = "camelCase")]
    Shake {
        duration_ticks: f64,
        /// 平移幅度（格），作用在相机局部 右/上/后 三轴。
        #[serde(default)]
        amplitude: f64,
        /// 旋转幅度（度），作用在 pitch/yaw/roll。
        #[serde(default)]
        rotation_deg: f64,
        /// 抖动频率（Hz，按 20 tick/s 换算）。
        #[serde(default = "default_freq")]
        frequency_hz: f64,
        #[serde(default)]
        decay: ShakeDecay,
        #[serde(default)]
        attack_ticks: f64,
    },
    #[serde(rename_all = "camelCase")]
    FovPunch {
        /// 正值视野变宽（冲刺感），负值收窄（聚焦）。
        delta_deg: f64,
        #[serde(default = "default_attack")]
        attack_ticks: f64,
        #[serde(default)]
        hold_ticks: f64,
        release_ticks: f64,
    },
    #[serde(rename_all = "camelCase")]
    Flash {
        #[serde(default = "white")]
        color: [f64; 3],
        alpha: f64,
        #[serde(default = "default_attack")]
        attack_ticks: f64,
        #[serde(default)]
        hold_ticks: f64,
        release_ticks: f64,
    },
    #[serde(rename_all = "camelCase")]
    Vignette {
        #[serde(default)]
        color: [f64; 3],
        /// 屏幕边缘最大不透明度 0..1。
        intensity: f64,
        /// 暗角开始的归一化半径（0 中心，1 = 屏幕半对角线）。
        #[serde(default = "default_vig_radius")]
        radius: f64,
        /// 从 radius 过渡到满强度的宽度。
        #[serde(default = "default_vig_soft")]
        softness: f64,
        #[serde(default = "default_attack")]
        attack_ticks: f64,
        #[serde(default)]
        hold_ticks: f64,
        release_ticks: f64,
    },
}

fn default_freq() -> f64 {
    12.0
}
fn default_attack() -> f64 {
    1.0
}
fn white() -> [f64; 3] {
    [1.0, 1.0, 1.0]
}
fn default_vig_radius() -> f64 {
    0.55
}
fn default_vig_soft() -> f64 {
    0.4
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CameraEffectConfig {
    pub id: String,
    /// 只作用于这个观察者。
    pub observer: String,
    pub start_tick: f64,
    /// 打断时刻：从当前强度在 `cancelReleaseTicks` 内线性收回到 0。
    #[serde(default)]
    pub cancel_tick: Option<f64>,
    #[serde(default = "default_cancel_release")]
    pub cancel_release_ticks: f64,
    /// 震动噪声种子。
    #[serde(default)]
    pub seed: u32,
    /// 可选的距离衰减：观察者相机离 `source` 越远越弱，`falloffRadius` 外为 0。
    #[serde(default)]
    pub source: Option<[f64; 3]>,
    #[serde(default)]
    pub falloff_radius: Option<f64>,
    pub effect: CameraEffectKind,
}

fn default_cancel_release() -> f64 {
    2.0
}

impl CameraEffectConfig {
    pub fn validate(&self, path: &str) -> FxResult<()> {
        let c = Check { path };
        crate::validate_id(&self.id, &c.child("id"))?;
        crate::validate_id(&self.observer, &c.child("observer"))?;
        c.range("startTick", self.start_tick, 0.0, MAX_TICKS)?;
        if let Some(t) = self.cancel_tick {
            c.range("cancelTick", t, 0.0, MAX_TICKS)?;
        }
        c.range("cancelReleaseTicks", self.cancel_release_ticks, 0.0, 200.0)?;
        if let Some(s) = self.source {
            c.vec("source", s, 30_000_000.0)?;
        }
        if let Some(r) = self.falloff_radius {
            c.range("falloffRadius", r, 0.01, 4096.0)?;
        }
        if self.source.is_some() != self.falloff_radius.is_some() {
            return Err(FxError::new(
                FxErrorCode::Degenerate,
                c.child("falloffRadius"),
                "source and falloffRadius must be given together",
            ));
        }
        let ep = c.child("effect");
        let e = Check { path: &ep };
        let lim = 200.0;
        match &self.effect {
            CameraEffectKind::Shake {
                duration_ticks,
                amplitude,
                rotation_deg,
                frequency_hz,
                attack_ticks,
                ..
            } => {
                e.range("durationTicks", *duration_ticks, 0.05, MAX_TICKS)?;
                e.range("amplitude", *amplitude, 0.0, 4.0)?;
                e.range("rotationDeg", *rotation_deg, 0.0, 45.0)?;
                e.range("frequencyHz", *frequency_hz, 0.1, 60.0)?;
                e.range("attackTicks", *attack_ticks, 0.0, *duration_ticks)?;
            }
            CameraEffectKind::FovPunch {
                delta_deg,
                attack_ticks,
                hold_ticks,
                release_ticks,
            } => {
                e.range("deltaDeg", *delta_deg, -60.0, 60.0)?;
                e.range("attackTicks", *attack_ticks, 0.0, lim)?;
                e.range("holdTicks", *hold_ticks, 0.0, MAX_TICKS)?;
                e.range("releaseTicks", *release_ticks, 0.0, lim)?;
            }
            CameraEffectKind::Flash {
                color,
                alpha,
                attack_ticks,
                hold_ticks,
                release_ticks,
            } => {
                e.color("color", color)?;
                e.range("alpha", *alpha, 0.0, 1.0)?;
                e.range("attackTicks", *attack_ticks, 0.0, lim)?;
                e.range("holdTicks", *hold_ticks, 0.0, MAX_TICKS)?;
                e.range("releaseTicks", *release_ticks, 0.0, lim)?;
            }
            CameraEffectKind::Vignette {
                color,
                intensity,
                radius,
                softness,
                attack_ticks,
                hold_ticks,
                release_ticks,
            } => {
                e.color("color", color)?;
                e.range("intensity", *intensity, 0.0, 1.0)?;
                e.range("radius", *radius, 0.0, 1.5)?;
                e.range("softness", *softness, 0.01, 2.0)?;
                e.range("attackTicks", *attack_ticks, 0.0, lim)?;
                e.range("holdTicks", *hold_ticks, 0.0, MAX_TICKS)?;
                e.range("releaseTicks", *release_ticks, 0.0, lim)?;
            }
        }
        let total = self.natural_duration();
        if total <= 0.0 {
            return Err(FxError::new(
                FxErrorCode::Degenerate,
                ep,
                "effect has zero duration",
            ));
        }
        Ok(())
    }

    fn natural_duration(&self) -> f64 {
        match &self.effect {
            CameraEffectKind::Shake { duration_ticks, .. } => *duration_ticks,
            CameraEffectKind::FovPunch {
                attack_ticks,
                hold_ticks,
                release_ticks,
                ..
            }
            | CameraEffectKind::Flash {
                attack_ticks,
                hold_ticks,
                release_ticks,
                ..
            }
            | CameraEffectKind::Vignette {
                attack_ticks,
                hold_ticks,
                release_ticks,
                ..
            } => attack_ticks + hold_ticks + release_ticks,
        }
    }

    /// 效果彻底归零的时刻。
    pub fn end_tick(&self) -> f64 {
        let natural = self.start_tick + self.natural_duration();
        match self.cancel_tick {
            Some(c) if c <= self.start_tick => self.start_tick,
            Some(c) if c < natural => c + self.cancel_release_ticks,
            _ => natural,
        }
    }

    fn base_envelope(&self, age: f64) -> f64 {
        match &self.effect {
            CameraEffectKind::Shake {
                duration_ticks,
                decay,
                attack_ticks,
                ..
            } => {
                if !(age >= 0.0) || age >= *duration_ticks {
                    return 0.0;
                }
                let up = if *attack_ticks > 0.0 {
                    clamp01(age / attack_ticks)
                } else {
                    1.0
                };
                let k = 1.0 - age / duration_ticks;
                let down = match decay {
                    ShakeDecay::None => 1.0,
                    ShakeDecay::Linear => k,
                    ShakeDecay::Quadratic => k * k,
                };
                up * down
            }
            CameraEffectKind::FovPunch {
                attack_ticks,
                hold_ticks,
                release_ticks,
                ..
            }
            | CameraEffectKind::Flash {
                attack_ticks,
                hold_ticks,
                release_ticks,
                ..
            }
            | CameraEffectKind::Vignette {
                attack_ticks,
                hold_ticks,
                release_ticks,
                ..
            } => envelope(age, *attack_ticks, *hold_ticks, *release_ticks),
        }
    }

    /// 时刻 `t` 的强度 0..1（含打断收回与距离衰减）。
    pub fn weight(&self, t: f64, eye: Option<Vec3>) -> f64 {
        if !t.is_finite() || t < self.start_tick || t >= self.end_tick() {
            return 0.0;
        }
        let mut w = match self.cancel_tick {
            Some(c) if t >= c && c > self.start_tick => {
                let at = self.base_envelope(c - self.start_tick);
                let k = if self.cancel_release_ticks > 0.0 {
                    1.0 - clamp01((t - c) / self.cancel_release_ticks)
                } else {
                    0.0
                };
                at * k
            }
            _ => self.base_envelope(t - self.start_tick),
        };
        if let (Some(src), Some(r), Some(e)) = (self.source, self.falloff_radius, eye) {
            w *= clamp01(1.0 - e.distance(Vec3::from_array(src)) / r);
        }
        clamp01(w)
    }
}

/// 相机偏移，作用在观察者的基础相机上。全部为 0 时表示无影响。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraSample {
    /// 相机局部坐标平移（格）：[右, 上, 后]。
    pub translation: [f64; 3],
    /// [pitch, yaw, roll]（度），在基础朝向上叠加。
    pub rotation_deg: [f64; 3],
    /// 垂直 FOV 增量（度）。
    pub fov_delta_deg: f64,
}

impl CameraSample {
    pub fn is_identity(&self) -> bool {
        self.translation == [0.0; 3] && self.rotation_deg == [0.0; 3] && self.fov_delta_deg == 0.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VignetteSample {
    pub color: [f64; 3],
    /// 0 表示无暗角。
    pub intensity: f64,
    pub radius: f64,
    pub softness: f64,
}

/// 屏幕叠层：渲染端最后一个全屏 pass 使用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlaySample {
    /// 闪白：RGBA（直通 alpha），`dst = mix(dst, rgb, a)`。
    pub flash: [f64; 4],
    pub vignette: VignetteSample,
}

impl OverlaySample {
    pub fn is_identity(&self) -> bool {
        self.flash[3] == 0.0 && self.vignette.intensity == 0.0
    }

    /// 屏幕归一化坐标（-1..1）处暗角的不透明度。
    pub fn vignette_alpha(&self, nx: f64, ny: f64) -> f64 {
        let v = &self.vignette;
        if v.intensity <= 0.0 {
            return 0.0;
        }
        let d = (nx * nx + ny * ny).sqrt() / std::f64::consts::SQRT_2;
        v.intensity * crate::math::smoothstep((d - v.radius) / v.softness)
    }
}

/// 叠加上限，防止多个震动叠加失控。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CameraLimits {
    #[serde(default = "lim_translation")]
    pub max_translation: f64,
    #[serde(default = "lim_rotation")]
    pub max_rotation_deg: f64,
    #[serde(default = "lim_fov")]
    pub max_fov_delta_deg: f64,
    #[serde(default = "lim_flash")]
    pub max_flash_alpha: f64,
}

fn lim_translation() -> f64 {
    0.6
}
fn lim_rotation() -> f64 {
    6.0
}
fn lim_fov() -> f64 {
    30.0
}
fn lim_flash() -> f64 {
    0.9
}

impl Default for CameraLimits {
    fn default() -> Self {
        CameraLimits {
            max_translation: lim_translation(),
            max_rotation_deg: lim_rotation(),
            max_fov_delta_deg: lim_fov(),
            max_flash_alpha: lim_flash(),
        }
    }
}

impl CameraLimits {
    pub fn validate(&self, path: &str) -> FxResult<()> {
        let c = Check { path };
        c.range("maxTranslation", self.max_translation, 0.0, 8.0)?;
        c.range("maxRotationDeg", self.max_rotation_deg, 0.0, 45.0)?;
        c.range("maxFovDeltaDeg", self.max_fov_delta_deg, 0.0, 80.0)?;
        c.range("maxFlashAlpha", self.max_flash_alpha, 0.0, 1.0)
    }
}

/// 对某个观察者在时刻 `t` 求值所有镜头效果。
pub fn sample_camera_effects<'a>(
    effects: impl IntoIterator<Item = &'a CameraEffectConfig>,
    observer: &str,
    eye: Option<Vec3>,
    t: f64,
    limits: &CameraLimits,
) -> (CameraSample, OverlaySample) {
    let mut cam = CameraSample::default();
    let mut ov = OverlaySample::default();
    let mut flash_layers: Vec<(f64, &str, [f64; 3], f64)> = Vec::new();
    let mut vig_weight_sum = 0.0;
    let mut vig_color = [0.0; 3];
    let mut vig_radius = 0.0;
    let mut vig_soft = 0.0;
    for fx in effects {
        if fx.observer != observer {
            continue;
        }
        let w = fx.weight(t, eye);
        if w <= 0.0 {
            continue;
        }
        let age = t - fx.start_tick;
        match &fx.effect {
            CameraEffectKind::Shake {
                amplitude,
                rotation_deg,
                frequency_hz,
                ..
            } => {
                // 每秒 frequency 个周期 → 每 tick frequency/20 周期；值噪声每格点约半个周期。
                let x = age * frequency_hz / 20.0 * 2.0;
                for axis in 0..3 {
                    cam.translation[axis] += amplitude * w * value_noise(fx.seed, axis as u32, x);
                    cam.rotation_deg[axis] +=
                        rotation_deg * w * value_noise(fx.seed, 3 + axis as u32, x);
                }
            }
            CameraEffectKind::FovPunch { delta_deg, .. } => cam.fov_delta_deg += delta_deg * w,
            CameraEffectKind::Flash { color, alpha, .. } => {
                flash_layers.push((fx.start_tick, &fx.id, *color, alpha * w))
            }
            CameraEffectKind::Vignette {
                color,
                intensity,
                radius,
                softness,
                ..
            } => {
                let k = intensity * w;
                ov.vignette.intensity = ov.vignette.intensity.max(k);
                vig_weight_sum += k;
                for i in 0..3 {
                    vig_color[i] += color[i] * k;
                }
                vig_radius += radius * k;
                vig_soft += softness * k;
            }
        }
    }
    // 平移按向量长度封顶，旋转/FOV 逐分量封顶。
    let tl = Vec3::from_array(cam.translation);
    if tl.length() > limits.max_translation {
        cam.translation = (tl * (limits.max_translation / tl.length())).to_array();
    }
    for r in &mut cam.rotation_deg {
        *r = r.clamp(-limits.max_rotation_deg, limits.max_rotation_deg);
    }
    cam.fov_delta_deg = cam
        .fov_delta_deg
        .clamp(-limits.max_fov_delta_deg, limits.max_fov_delta_deg);
    // 闪白按开始时间依次“盖上去”（over 合成），结果与求值顺序无关。
    flash_layers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    let mut acc = [0.0, 0.0, 0.0, 0.0];
    for (_, _, c, a) in flash_layers {
        let a = clamp01(a);
        let out_a = a + acc[3] * (1.0 - a);
        if out_a > 0.0 {
            for i in 0..3 {
                acc[i] = (c[i] * a + acc[i] * acc[3] * (1.0 - a)) / out_a;
            }
        }
        acc[3] = out_a;
    }
    acc[3] = acc[3].min(limits.max_flash_alpha);
    if acc[3] <= 0.0 {
        acc = [0.0; 4];
    }
    ov.flash = acc;
    if vig_weight_sum > 0.0 {
        ov.vignette.color = [
            vig_color[0] / vig_weight_sum,
            vig_color[1] / vig_weight_sum,
            vig_color[2] / vig_weight_sum,
        ];
        ov.vignette.radius = vig_radius / vig_weight_sum;
        ov.vignette.softness = vig_soft / vig_weight_sum;
    }
    (cam, ov)
}

/// 观察者的基础相机。
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraPose {
    pub eye: Vec3Ser,
    pub target: Vec3Ser,
    /// 垂直 FOV（度）。
    pub fov_deg: f64,
}

/// 可序列化的三元组（输出用）。
pub type Vec3Ser = [f64; 3];

/// 相机局部基：右、上、前。
pub fn camera_basis(eye: Vec3, target: Vec3) -> (Vec3, Vec3, Vec3) {
    let fwd = (target - eye).normalize_or(Vec3::new(0.0, 0.0, -1.0));
    let right = fwd.cross(Vec3::Y).normalize_or(Vec3::new(1.0, 0.0, 0.0));
    let up = right.cross(fwd);
    (right, up, fwd)
}

/// 把镜头偏移应用到基础相机，得到本帧实际使用的 (eye, target, up, fov)。
pub fn apply_camera(pose: &CameraPose, s: &CameraSample) -> (Vec3, Vec3, Vec3, f64) {
    let eye = Vec3::from_array(pose.eye);
    let target = Vec3::from_array(pose.target);
    let (right, up, fwd) = camera_basis(eye, target);
    let eye2 = eye + right * s.translation[0] + up * s.translation[1] - fwd * s.translation[2];
    let [pitch, yaw, roll] = s.rotation_deg.map(f64::to_radians);
    // 小角度：在局部基上组合 yaw（绕 up）、pitch（绕 right）、roll（绕 fwd）。
    let f1 = (fwd * yaw.cos() + right * yaw.sin()).normalize_or(fwd);
    let r1 = f1.cross(up).normalize_or(right);
    let f2 = (f1 * pitch.cos() + up * pitch.sin()).normalize_or(f1);
    let u2 = r1.cross(f2).normalize_or(up);
    let up2 = (u2 * roll.cos() + r1 * roll.sin()).normalize_or(u2);
    let dist = (target - eye).length().max(1e-3);
    let fov = (pose.fov_deg + s.fov_delta_deg).clamp(1.0, 170.0);
    (eye2, eye2 + f2 * dist, up2, fov)
}
