//! 播放描述与姿态采样。采样是纯函数：同一 (模型, Playback, tick, root) 总得到同一结果，
//! 不依赖调用顺序，因此可以任意随机访问时间点。

use crate::anim::{ChannelKind, LoopMode};
use crate::math::{self, Mat4, Vec3};
use crate::model::Model;
use crate::molang::EvalCtx;
use crate::texture::FrameSample;

pub const TICKS_PER_SECOND: f64 = 20.0;
pub const PIXELS_PER_BLOCK: f32 = 16.0;

/// 一个正在播放的动画层。层按 `Playback::layers` 顺序叠加，后面的层在上。
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// `Model::animations` 下标。
    pub animation: usize,
    /// 开始播放的绝对 tick（可为小数）。
    pub start_tick: f64,
    /// 分段播放：片段内起点（秒）。
    pub from: f32,
    /// 分段播放：片段内终点（秒），`None` 为动画长度。
    pub to: Option<f32>,
    /// `None` 使用动画自身的 loop 设置。
    pub mode: Option<LoopMode>,
    pub speed: f32,
    pub weight: f32,
    /// `None` 使用动画自身的 override 设置。
    pub override_previous: Option<bool>,
    /// 到这个 tick（含）起该层被移除（用于打断）。
    pub stop_tick: Option<f64>,
}

impl Layer {
    pub fn new(animation: usize, start_tick: f64) -> Self {
        Self { animation, start_tick, from: 0.0, to: None, mode: None, speed: 1.0, weight: 1.0, override_previous: None, stop_tick: None }
    }
    pub fn segment(mut self, from: f32, to: f32) -> Self {
        self.from = from;
        self.to = Some(to);
        self
    }
    pub fn mode(mut self, m: LoopMode) -> Self {
        self.mode = Some(m);
        self
    }
    pub fn weight(mut self, w: f32) -> Self {
        self.weight = w;
        self
    }
    pub fn speed(mut self, s: f32) -> Self {
        self.speed = s;
        self
    }
    pub fn overriding(mut self, o: bool) -> Self {
        self.override_previous = Some(o);
        self
    }
    pub fn stop_at(mut self, tick: f64) -> Self {
        self.stop_tick = Some(tick);
        self
    }
}

/// 某一时刻的完整播放描述。由调用方（或事件导演）按 tick 构造。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Playback {
    pub layers: Vec<Layer>,
    /// 骨骼子树可见性覆盖，按顺序生效（后者覆盖前者）。隐藏的骨骼整棵子树不输出几何。
    pub visibility: Vec<(usize, bool)>,
    /// 骨骼颜色/透明度乘数（RGBA，1 为原值，可大于 1，下限 0），与该骨骼的动画乘数相乘后沿子树继承。
    pub tints: Vec<(usize, [f32; 4])>,
    /// 实例出生原点（tick）。`q.life_time = (tick − life_origin_tick) / 20` 秒，贴图序列帧也从这里起算。
    pub life_origin_tick: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BonePose {
    /// 把骨骼所在像素坐标（模型绝对坐标）映射到世界方块坐标的矩阵，已含根变换与 1/16 缩放。
    /// 元素几何 = `world * T(-bone.origin)` 作用在模型绝对像素坐标上。
    pub world: Mat4,
    pub visible: bool,
    /// 沿父链相乘后的 RGB 乘数（≥0，未裁限，可大于 1；输出几何时才裁到 0..1）。
    pub color: [f32; 3],
    /// 沿父链相乘后的透明度乘数（≥0，未裁限）。
    pub opacity: f32,
    /// 本骨骼自身的 UV 偏移（贴图 UV 空间单位），**不**继承父骨骼。
    pub uv_offset: [f32; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocatorPose {
    pub index: usize,
    pub name: String,
    /// 方块单位的世界坐标。
    pub position: Vec3,
    /// 局部到世界（方块）矩阵，可用来取挂点朝向。
    pub world: Mat4,
    /// 所在骨骼子树是否可见。隐藏子树里的挂点仍输出位置，由接线方决定是否使用。
    pub visible: bool,
}

#[derive(Debug, Clone)]
pub struct Pose {
    pub tick: f64,
    pub life_ticks: f64,
    /// 模型根（像素→方块之前）的世界变换。
    pub root: Mat4,
    pub bones: Vec<BonePose>,
    /// 每个材质槽当前的序列帧。
    pub texture_frames: Vec<FrameSample>,
}

impl Pose {
    /// 模型像素坐标 → 世界方块坐标的基础矩阵（无骨骼时）。
    pub fn base(&self) -> Mat4 {
        self.root * Mat4::scale([1.0 / PIXELS_PER_BLOCK; 3])
    }

    pub fn locator(&self, model: &Model, index: usize) -> LocatorPose {
        let l = &model.locators[index];
        let (parent, origin, visible) = match l.bone {
            Some(b) => (self.bones[b].world, model.bones[b].origin, self.bones[b].visible),
            None => (self.base(), [0.0; 3], true),
        };
        let world = parent * Mat4::translation(math::sub(l.position, origin)) * Mat4::rotation_euler_zyx(l.rotation);
        LocatorPose { index, name: l.name.clone(), position: world.translation_part(), world, visible }
    }

    pub fn locators(&self, model: &Model) -> Vec<LocatorPose> {
        (0..model.locators.len()).map(|i| self.locator(model, i)).collect()
    }

    pub fn locator_by_name(&self, model: &Model, name: &str) -> Option<LocatorPose> {
        model.locator_index(name).map(|i| self.locator(model, i))
    }
}

/// 层在 `tick` 时的片段时间（秒）；`None` 表示该层此刻不贡献。
pub fn layer_time(model: &Model, layer: &Layer, tick: f64) -> Option<f32> {
    if layer.stop_tick.is_some_and(|s| tick >= s) || tick < layer.start_tick {
        return None;
    }
    let anim = model.animations.get(layer.animation)?;
    let elapsed = ((tick - layer.start_tick) / TICKS_PER_SECOND * layer.speed as f64) as f32 - anim.start_delay;
    if elapsed < 0.0 {
        return None;
    }
    let len = anim.length.max(0.0);
    let from = layer.from.clamp(0.0, len);
    let to = layer.to.unwrap_or(len).clamp(from, len.max(from));
    let dur = to - from;
    match layer.mode.unwrap_or(anim.loop_mode) {
        LoopMode::Once => (elapsed <= dur + 1e-6).then(|| from + elapsed.min(dur)),
        LoopMode::Hold => Some(from + elapsed.min(dur)),
        LoopMode::Loop => {
            if dur <= 0.0 {
                return Some(from);
            }
            let cycle = dur + anim.loop_delay;
            // 以 f64 取模，避免长时间运行后精度漂移。
            let e = (((tick - layer.start_tick) / TICKS_PER_SECOND * layer.speed as f64) - anim.start_delay as f64).rem_euclid(cycle as f64) as f32;
            Some(from + e.min(dur))
        }
    }
}

#[derive(Clone, Copy)]
struct Acc {
    rot: Vec3,
    pos: Vec3,
    scale: Vec3,
    color: Vec3,
    opacity: f32,
    uv: [f32; 2],
}

impl Default for Acc {
    fn default() -> Self {
        Self { rot: [0.0; 3], pos: [0.0; 3], scale: [1.0; 3], color: [1.0; 3], opacity: 1.0, uv: [0.0; 2] }
    }
}

impl Acc {
    fn reset(&mut self, kind: ChannelKind) {
        let d = Acc::default();
        match kind {
            ChannelKind::Rotation => self.rot = d.rot,
            ChannelKind::Position => self.pos = d.pos,
            ChannelKind::Scale => self.scale = d.scale,
            ChannelKind::Color => self.color = d.color,
            ChannelKind::Opacity => self.opacity = d.opacity,
            ChannelKind::Uv => self.uv = d.uv,
        }
    }
    fn apply(&mut self, kind: ChannelKind, v: [f32; 3], w: f32) {
        // 材质乘数：lerp(1, v, w)，各项下限 0，不设上限。
        let mul = |v: f32| (1.0 + (v.max(0.0) - 1.0) * w).max(0.0);
        match kind {
            ChannelKind::Rotation => (0..3).for_each(|i| self.rot[i] += v[i] * w),
            ChannelKind::Position => (0..3).for_each(|i| self.pos[i] += v[i] * w),
            ChannelKind::Scale => (0..3).for_each(|i| self.scale[i] *= 1.0 + (v[i] - 1.0) * w),
            ChannelKind::Color => (0..3).for_each(|i| self.color[i] *= mul(v[i])),
            ChannelKind::Opacity => self.opacity *= mul(v[0]),
            // UV 偏移不乘权重：正权重层的偏移直接相加。
            ChannelKind::Uv => (0..2).for_each(|i| self.uv[i] += v[i]),
        }
    }
}

impl Model {
    /// 采样姿态。`root` 是模型原点在世界中的变换（方块单位），由调用方提供，用于跟随/朝向。
    pub fn sample(&self, playback: &Playback, tick: f64, root: Mat4) -> Pose {
        let life_ticks = tick - playback.life_origin_tick;
        let life_s = (life_ticks / TICKS_PER_SECOND) as f32;
        let mut acc = vec![Acc::default(); self.bones.len()];
        for layer in &playback.layers {
            let Some(t) = layer_time(self, layer, tick) else { continue };
            let anim = &self.animations[layer.animation];
            let ctx = EvalCtx { anim_time: t, life_time: life_s };
            let w = layer.weight * anim.blend_weight.eval(&ctx);
            if w == 0.0 {
                continue;
            }
            let ov = layer.override_previous.unwrap_or(anim.override_previous);
            for tr in &anim.tracks {
                let a = &mut acc[tr.bone];
                for ch in &tr.channels {
                    // 材质通道只认正权重层（含 override）。
                    if ch.kind.is_material() && w <= 0.0 {
                        continue;
                    }
                    if ov {
                        a.reset(ch.kind);
                    }
                    a.apply(ch.kind, ch.sample(&ctx), w);
                }
            }
        }

        let mut vis_override: Vec<Option<bool>> = vec![None; self.bones.len()];
        for &(b, v) in &playback.visibility {
            if let Some(slot) = vis_override.get_mut(b) {
                *slot = Some(v);
            }
        }
        let mut tint = vec![[1.0f32; 4]; self.bones.len()];
        for &(b, c) in &playback.tints {
            if let Some(t) = tint.get_mut(b) {
                for i in 0..4 {
                    t[i] *= c[i].max(0.0);
                }
            }
        }

        let base = root * Mat4::scale([1.0 / PIXELS_PER_BLOCK; 3]);
        let mut bones: Vec<BonePose> = Vec::with_capacity(self.bones.len());
        // 骨骼按先序存储：父骨骼下标总小于子骨骼。
        for (i, b) in self.bones.iter().enumerate() {
            let a = &acc[i];
            let (pw, porigin, pvis, pcol, pop) = match b.parent {
                Some(p) => {
                    let pp = &bones[p];
                    (pp.world, self.bones[p].origin, pp.visible, pp.color, pp.opacity)
                }
                None => (base, [0.0; 3], true, [1.0; 3], 1.0),
            };
            // Blockbench 动画约定：X、Y 旋转与 X 位移取反后叠加到静态值上。
            let pos = [-a.pos[0], a.pos[1], a.pos[2]];
            let rot = [b.rotation[0] - a.rot[0], b.rotation[1] - a.rot[1], b.rotation[2] + a.rot[2]];
            let local = Mat4::translation(math::add(math::sub(b.origin, porigin), pos)) * Mat4::rotation_euler_zyx(rot) * Mat4::scale(a.scale);
            let t = tint[i];
            bones.push(BonePose {
                world: pw * local,
                visible: pvis && vis_override[i].unwrap_or(b.visible),
                color: [pcol[0] * a.color[0] * t[0], pcol[1] * a.color[1] * t[1], pcol[2] * a.color[2] * t[2]],
                opacity: pop * a.opacity * t[3],
                uv_offset: a.uv,
            });
        }
        Pose { tick, life_ticks, root, bones, texture_frames: self.textures.iter().map(|t| t.frame_at(life_ticks)).collect() }
    }
}
