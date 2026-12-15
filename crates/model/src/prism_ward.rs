//! 样例「棱光守护」五片晶体护盾的事件导演。
//!
//! 动作状态（Dormant → Deploying → Active → Dissipating → Cleared）由事件与 [`WardTiming`]
//! 决定，与动画片段长度无关：片段只负责“看起来怎样”，状态机决定“何时开始/结束/清场”。
//! 任意 tick 的状态都由事件表从头推导，因此随机访问可重复。

use serde_json::Value;

use crate::anim::LoopMode;
use crate::geometry::FrameGeometry;
use crate::math::{Mat4, Vec3};
use crate::model::Model;
use crate::pose::{layer_time, Layer, Playback, TICKS_PER_SECOND};

pub const SHARD_COUNT: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitStyle {
    /// 碎裂：晶体闪白后崩成四枚碎片飞散。
    Shatter,
    /// 熄灭：晶体变暗、下沉、收缩后消失。
    Dim,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WardEvent {
    Deploy,
    /// `shard = None` 时取编号最小的完好晶片。
    Hit { shard: Option<usize>, style: HitStyle },
    /// `immediate = false` 播放消散后清场；`true` 立即清场。
    Cancel { immediate: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimedEvent {
    pub tick: u32,
    pub event: WardEvent,
}

/// 动作状态时长（tick），与动画片段长度相互独立。
#[derive(Debug, Clone, PartialEq)]
pub struct WardTiming {
    /// 展开状态持续多久后转为 Active（deploy 片段本身 20 tick，可继续在 Active 中播完）。
    pub deploy_ticks: u32,
    /// 碎裂后多久移除整片子树。
    pub shatter_clear_ticks: u32,
    /// 熄灭后多久移除整片子树。
    pub dim_clear_ticks: u32,
    /// 最后一片失去后多久自动消散。
    pub collapse_delay_ticks: u32,
    /// 消散状态持续多久后清场（片段 28 tick；更长则停在末帧，更短则提前截断）。
    pub dissipate_ticks: u32,
    /// 跟随平滑窗口（tick），0 为硬跟随。
    pub follow_lag_ticks: u32,
}

impl Default for WardTiming {
    fn default() -> Self {
        Self { deploy_ticks: 14, shatter_clear_ticks: 16, dim_clear_ticks: 14, collapse_delay_ticks: 8, dissipate_ticks: 30, follow_lag_ticks: 6 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Dormant,
    Deploying,
    Active,
    Dissipating,
    Cleared,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShardState {
    Intact,
    Breaking { start: f64, style: HitStyle },
    Gone { start: f64, style: HitStyle },
}

impl ShardState {
    pub fn is_intact(self) -> bool {
        matches!(self, ShardState::Intact)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WardState {
    pub phase: Phase,
    pub phase_start: f64,
    pub deploy_tick: f64,
    pub dissipate_tick: Option<f64>,
    pub shards: [ShardState; SHARD_COUNT],
    /// 被忽略的事件（tick, 原因），便于调试脚本。
    pub ignored: Vec<(u32, String)>,
}

/// 效果提示（来自动画 effects 关键帧），带触发时刻挂点世界坐标。接线方可选择生成粒子/声音；
/// 忽略它们不影响护盾形体与动画。
#[derive(Debug, Clone, PartialEq)]
pub struct EffectCue {
    pub tick: f64,
    pub channel: String,
    pub effect: String,
    pub locator: String,
    pub position: Option<Vec3>,
}

#[derive(Debug, Clone)]
pub struct WardFrame {
    pub tick: f64,
    pub phase: Phase,
    pub geometry: FrameGeometry,
}

struct Handles {
    deploy: usize,
    idle: usize,
    dissipate: usize,
    shatter: [usize; SHARD_COUNT],
    dim: [usize; SHARD_COUNT],
    shard: [usize; SHARD_COUNT],
    frags: [usize; SHARD_COUNT],
    veil: [usize; SHARD_COUNT],
}

pub struct WardDirector<'a> {
    pub model: &'a Model,
    pub timing: WardTiming,
    events: Vec<TimedEvent>,
    h: Handles,
}

impl<'a> WardDirector<'a> {
    /// 按名字解析样例模型中的动画与骨骼；缺失时返回错误说明。
    pub fn new(model: &'a Model, mut events: Vec<TimedEvent>, timing: WardTiming) -> Result<Self, String> {
        let anim = |n: &str| model.animation_index(n).ok_or_else(|| format!("模型缺少动画 `{n}`"));
        let bone = |n: &str| model.bone_index(n).ok_or_else(|| format!("模型缺少骨骼 `{n}`"));
        let mut h = Handles {
            deploy: anim("deploy")?,
            idle: anim("idle")?,
            dissipate: anim("dissipate")?,
            shatter: [0; SHARD_COUNT],
            dim: [0; SHARD_COUNT],
            shard: [0; SHARD_COUNT],
            frags: [0; SHARD_COUNT],
            veil: [0; SHARD_COUNT],
        };
        for k in 0..SHARD_COUNT {
            h.shatter[k] = anim(&format!("shard_{k}_shatter"))?;
            h.dim[k] = anim(&format!("shard_{k}_dim"))?;
            h.shard[k] = bone(&format!("shard_{k}"))?;
            h.frags[k] = bone(&format!("shard_{k}_frags"))?;
            h.veil[k] = bone(&format!("veil_{k}"))?;
        }
        events.sort_by_key(|e| e.tick);
        Ok(Self { model, timing, events, h })
    }

    pub fn events(&self) -> &[TimedEvent] {
        &self.events
    }

    /// 推导 `tick` 时刻的动作状态。事件在其 tick（含）起生效。
    pub fn state_at(&self, tick: f64) -> WardState {
        let tm = &self.timing;
        let mut st = WardState {
            phase: Phase::Dormant,
            phase_start: 0.0,
            deploy_tick: 0.0,
            dissipate_tick: None,
            shards: [ShardState::Intact; SHARD_COUNT],
            ignored: Vec::new(),
        };
        let mut ev = self.events.iter().filter(|e| e.tick as f64 <= tick).peekable();
        loop {
            // 下一个内部转换时刻
            let mut next: Option<f64> = None;
            let mut consider = |t: f64| next = Some(next.map_or(t, |n: f64| n.min(t)));
            match st.phase {
                Phase::Deploying => consider(st.deploy_tick + tm.deploy_ticks as f64),
                Phase::Dissipating => consider(st.dissipate_tick.unwrap_or(st.phase_start) + tm.dissipate_ticks as f64),
                _ => {}
            }
            if matches!(st.phase, Phase::Deploying | Phase::Active | Phase::Dissipating) {
                for s in &st.shards {
                    if let ShardState::Breaking { start, style } = s {
                        consider(start + self.clear_ticks(*style) as f64);
                    }
                }
            }
            if matches!(st.phase, Phase::Deploying | Phase::Active) && st.shards.iter().all(|s| !s.is_intact()) {
                consider(self.last_loss(&st) + tm.collapse_delay_ticks as f64);
            }
            let next_internal = next.filter(|t| *t <= tick);
            let next_event = ev.peek().map(|e| e.tick as f64);
            match (next_internal, next_event) {
                (Some(ti), Some(te)) if ti <= te => self.internal(&mut st, ti),
                (Some(ti), None) => self.internal(&mut st, ti),
                (_, Some(_)) => {
                    let e = ev.next().unwrap();
                    self.apply(&mut st, e);
                }
                (None, None) => break,
            }
        }
        st
    }

    fn clear_ticks(&self, s: HitStyle) -> u32 {
        match s {
            HitStyle::Shatter => self.timing.shatter_clear_ticks,
            HitStyle::Dim => self.timing.dim_clear_ticks,
        }
    }

    fn last_loss(&self, st: &WardState) -> f64 {
        st.shards
            .iter()
            .map(|s| match s {
                ShardState::Breaking { start, .. } | ShardState::Gone { start, .. } => *start,
                ShardState::Intact => f64::MIN,
            })
            .fold(f64::MIN, f64::max)
    }

    fn internal(&self, st: &mut WardState, t: f64) {
        let tm = &self.timing;
        if st.phase == Phase::Deploying && t >= st.deploy_tick + tm.deploy_ticks as f64 {
            st.phase = Phase::Active;
            st.phase_start = t;
        }
        if st.phase == Phase::Dissipating && t >= st.dissipate_tick.unwrap_or(st.phase_start) + tm.dissipate_ticks as f64 {
            st.phase = Phase::Cleared;
            st.phase_start = t;
            return;
        }
        for i in 0..SHARD_COUNT {
            if let ShardState::Breaking { start, style } = st.shards[i] {
                if t >= start + self.clear_ticks(style) as f64 {
                    st.shards[i] = ShardState::Gone { start, style };
                }
            }
        }
        if matches!(st.phase, Phase::Deploying | Phase::Active)
            && st.shards.iter().all(|s| !s.is_intact())
            && t >= self.last_loss(st) + tm.collapse_delay_ticks as f64
        {
            st.phase = Phase::Dissipating;
            st.phase_start = t;
            st.dissipate_tick = Some(t);
        }
    }

    fn apply(&self, st: &mut WardState, e: &TimedEvent) {
        if let Some(why) = self.apply_inner(st, e) {
            st.ignored.push((e.tick, why.to_string()));
        }
    }

    fn apply_inner(&self, st: &mut WardState, e: &TimedEvent) -> Option<&'static str> {
        let t = e.tick as f64;
        match &e.event {
            WardEvent::Deploy => {
                if matches!(st.phase, Phase::Dormant | Phase::Cleared) {
                    *st = WardState {
                        phase: Phase::Deploying,
                        phase_start: t,
                        deploy_tick: t,
                        dissipate_tick: None,
                        shards: [ShardState::Intact; SHARD_COUNT],
                        ignored: std::mem::take(&mut st.ignored),
                    };
                    None
                } else {
                    Some("护盾已存在，忽略重复展开")
                }
            }
            WardEvent::Hit { shard, style } => {
                if !matches!(st.phase, Phase::Deploying | Phase::Active) {
                    return Some("护盾未处于可受击状态");
                }
                let target = match shard {
                    Some(i) if *i < SHARD_COUNT && st.shards[*i].is_intact() => Some(*i),
                    Some(_) => None,
                    None => st.shards.iter().position(|s| s.is_intact()),
                };
                match target {
                    Some(i) => {
                        st.shards[i] = ShardState::Breaking { start: t, style: *style };
                        None
                    }
                    None => Some("目标晶片不存在或已失去"),
                }
            }
            WardEvent::Cancel { immediate } => match st.phase {
                Phase::Deploying | Phase::Active => {
                    if *immediate {
                        st.phase = Phase::Cleared;
                    } else {
                        st.phase = Phase::Dissipating;
                        st.dissipate_tick = Some(t);
                    }
                    st.phase_start = t;
                    None
                }
                Phase::Dissipating if *immediate => {
                    st.phase = Phase::Cleared;
                    st.phase_start = t;
                    None
                }
                _ => Some("没有可取消的护盾"),
            },
        }
    }

    /// 由状态构造播放描述。`None` 表示此刻没有任何可见内容（未展开或已清场）。
    pub fn playback_at(&self, tick: f64) -> Option<Playback> {
        let st = self.state_at(tick);
        self.playback_for(&st)
    }

    pub fn playback_for(&self, st: &WardState) -> Option<Playback> {
        if matches!(st.phase, Phase::Dormant | Phase::Cleared) {
            return None;
        }
        let h = &self.h;
        let d = st.deploy_tick;
        let mut pb = Playback { life_origin_tick: d, ..Default::default() };
        pb.layers.push(Layer::new(h.idle, d).mode(LoopMode::Loop));
        pb.layers.push(Layer::new(h.deploy, d).mode(LoopMode::Once));
        for k in 0..SHARD_COUNT {
            let (start, style, gone) = match st.shards[k] {
                ShardState::Intact => continue,
                ShardState::Breaking { start, style } => (start, style, false),
                ShardState::Gone { start, style } => (start, style, true),
            };
            let clip = match style {
                HitStyle::Shatter => h.shatter[k],
                HitStyle::Dim => h.dim[k],
            };
            pb.layers.push(Layer::new(clip, start).mode(LoopMode::Hold));
            if style == HitStyle::Shatter {
                pb.visibility.push((h.frags[k], true));
            }
            if gone {
                let prev = (k + SHARD_COUNT - 1) % SHARD_COUNT;
                pb.visibility.extend([(h.shard[k], false), (h.veil[k], false), (h.veil[prev], false)]);
            }
        }
        if let Some(t) = st.dissipate_tick {
            pb.layers.push(Layer::new(h.dissipate, t).mode(LoopMode::Hold));
        }
        Some(pb)
    }

    /// 跟随：对锚点（持有者位置，方块）取最近 `follow_lag_ticks` 的加权平均，纯函数。
    pub fn root_at(&self, tick: f64, anchor: &dyn Fn(f64) -> Vec3) -> Mat4 {
        let n = self.timing.follow_lag_ticks;
        let (mut sum, mut wsum) = ([0.0f32; 3], 0.0f32);
        for i in 0..=n {
            let w = (n + 1 - i) as f32;
            let p = anchor(tick - i as f64);
            for k in 0..3 {
                sum[k] += p[k] * w;
            }
            wsum += w;
        }
        Mat4::translation([sum[0] / wsum, sum[1] / wsum, sum[2] / wsum])
    }

    /// 一帧：几何 + 挂点。已清场或未展开时几何与挂点都为空。
    pub fn frame(&self, tick: f64, anchor: &dyn Fn(f64) -> Vec3) -> WardFrame {
        let st = self.state_at(tick);
        let geometry = match self.playback_for(&st) {
            Some(pb) => self.model.frame(&pb, tick, self.root_at(tick, anchor)),
            None => FrameGeometry::default(),
        };
        WardFrame { tick, phase: st.phase, geometry }
    }

    /// `(from, to]` 时间窗内触发的效果提示（粒子/声音），按时间排序。
    pub fn effects_between(&self, from: f64, to: f64, anchor: &dyn Fn(f64) -> Vec3) -> Vec<EffectCue> {
        let mut out = Vec::new();
        let st = self.state_at(to);
        let Some(pb) = self.playback_for(&st) else { return out };
        for layer in &pb.layers {
            let anim = &self.model.animations[layer.animation];
            for e in &anim.events {
                let t = layer.start_tick + (e.time + anim.start_delay) as f64 * TICKS_PER_SECOND;
                if t > from && t <= to && layer_time(self.model, layer, t).is_some() {
                    let position = self.model.locator_index(&e.locator).map(|li| {
                        let pb_t = self.playback_at(t).unwrap_or_default();
                        self.model.sample(&pb_t, t, self.root_at(t, anchor)).locator(self.model, li).position
                    });
                    out.push(EffectCue { tick: t, channel: e.channel.clone(), effect: e.effect.clone(), locator: e.locator.clone(), position });
                }
            }
        }
        out.sort_by(|a, b| a.tick.total_cmp(&b.tick));
        out
    }
}

/// 事件脚本（`examples/models/prism_ward.events.json`）。
#[derive(Debug, Clone, PartialEq)]
pub struct WardScript {
    pub events: Vec<TimedEvent>,
    /// 持有者路径关键点 (tick, 位置)，线性插值，两端保持。
    pub owner_path: Vec<(f64, Vec3)>,
    pub duration_ticks: u32,
}

impl WardScript {
    pub fn parse(src: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(src).map_err(|e| format!("JSON 无效：{e}"))?;
        let mut events = Vec::new();
        for (i, e) in v.get("events").and_then(Value::as_array).ok_or("缺少 events 数组")?.iter().enumerate() {
            let tick = e.get("tick").and_then(Value::as_u64).ok_or(format!("events[{i}].tick 应为非负整数"))? as u32;
            let event = match e.get("type").and_then(Value::as_str) {
                Some("deploy") => WardEvent::Deploy,
                Some("hit") => WardEvent::Hit {
                    shard: e.get("shard").and_then(Value::as_u64).map(|x| x as usize),
                    style: match e.get("style").and_then(Value::as_str).unwrap_or("shatter") {
                        "shatter" => HitStyle::Shatter,
                        "dim" => HitStyle::Dim,
                        other => return Err(format!("events[{i}].style 未知 `{other}`")),
                    },
                },
                Some("cancel") => WardEvent::Cancel { immediate: e.get("immediate").and_then(Value::as_bool).unwrap_or(false) },
                other => return Err(format!("events[{i}].type 未知 {other:?}")),
            };
            events.push(TimedEvent { tick, event });
        }
        let mut owner_path = Vec::new();
        if let Some(arr) = v.get("owner_path").and_then(Value::as_array) {
            for (i, p) in arr.iter().enumerate() {
                let tick = p.get("tick").and_then(Value::as_f64).ok_or(format!("owner_path[{i}].tick 缺失"))?;
                let pos = p.get("position").and_then(Value::as_array).filter(|a| a.len() == 3).ok_or(format!("owner_path[{i}].position 应为 3 元数组"))?;
                let f = |k: usize| pos[k].as_f64().map(|x| x as f32).ok_or(format!("owner_path[{i}].position[{k}] 不是数"));
                owner_path.push((tick, [f(0)?, f(1)?, f(2)?]));
            }
        }
        owner_path.sort_by(|a, b| a.0.total_cmp(&b.0));
        let duration_ticks = v.get("duration_ticks").and_then(Value::as_u64).unwrap_or(0) as u32;
        Ok(Self { events, owner_path, duration_ticks })
    }

    pub fn owner_position(&self, tick: f64) -> Vec3 {
        let p = &self.owner_path;
        match p.len() {
            0 => [0.0; 3],
            _ if tick <= p[0].0 => p[0].1,
            _ if tick >= p[p.len() - 1].0 => p[p.len() - 1].1,
            _ => {
                let i = p.partition_point(|x| x.0 <= tick);
                let (a, b) = (p[i - 1], p[i]);
                let t = ((tick - a.0) / (b.0 - a.0)) as f32;
                [a.1[0] + (b.1[0] - a.1[0]) * t, a.1[1] + (b.1[1] - a.1[1]) * t, a.1[2] + (b.1[2] - a.1[2]) * t]
            }
        }
    }
}
