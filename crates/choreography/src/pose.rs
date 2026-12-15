//! Phase-based layered poses: an action play is compiled into absolute-time
//! spans once (on start / release / interrupt) and then sampled as a pure function.

use crate::doc::{Ease, Interrupt, LayerMode};
use crate::library::{CAction, CPhase, ChanOpt, TOUCH_POS, TOUCH_ROT, TOUCH_SCALE};
use crate::math::{lerp, Vec3};

/// Full bone channels: rotation added to rest (Euler degrees), pivot offset (blocks), scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chan {
    pub rot: Vec3,
    pub pos: Vec3,
    pub scale: Vec3,
}

impl Chan {
    pub const REST: Chan = Chan { rot: Vec3::ZERO, pos: Vec3::ZERO, scale: Vec3::ONE };

    fn with(self, p: &ChanOpt) -> Chan {
        Chan { rot: p.rot.unwrap_or(self.rot), pos: p.pos.unwrap_or(self.pos), scale: p.scale.unwrap_or(self.scale) }
    }
    fn lerp(&self, o: &Chan, t: f64) -> Chan {
        Chan { rot: self.rot.lerp(o.rot, t), pos: self.pos.lerp(o.pos, t), scale: self.scale.lerp(o.scale, t) }
    }
}

fn apply(from: &[Chan], partial: &[ChanOpt]) -> Vec<Chan> {
    from.iter().zip(partial).map(|(c, p)| c.with(p)).collect()
}

fn lerp_pose(a: &[Chan], b: &[Chan], t: f64) -> Vec<Chan> {
    a.iter().zip(b).map(|(x, y)| x.lerp(y, t)).collect()
}

#[derive(Clone, Debug)]
pub struct Span {
    pub phase: usize,
    pub name: String,
    pub start: f64,
    /// `f64::INFINITY` for an open hold. May be cut short; never changes the interpolation rate.
    pub end: f64,
    /// Authored phase length (`∞` for holds): the `to` interpolation always uses this,
    /// so cutting a span later can't rewrite frames before the cut.
    nominal: f64,
    from: Vec<Chan>,
    to: Option<(Vec<Chan>, Ease)>,
    keys: Vec<(f64, Vec<Chan>, Ease)>,
    loop_ticks: Option<f64>,
}

impl Span {
    fn new(phase: usize, p: &CPhase, start: f64, end: f64, from: Vec<Chan>) -> Span {
        let to = p.to.as_ref().map(|t| (apply(&from, t), p.ease));
        let mut prev = from.clone();
        let keys = p
            .keys
            .iter()
            .map(|k| {
                prev = apply(&prev, &k.pose);
                (k.at, prev.clone(), k.ease)
            })
            .collect();
        let nominal = p.ticks.map_or(f64::INFINITY, f64::from);
        Span { phase, name: p.name.clone(), start, end, nominal, from, to, keys, loop_ticks: p.loop_ticks }
    }

    pub fn eval(&self, t: f64) -> Vec<Chan> {
        if let Some((to, ease)) = &self.to {
            // Holds (`ticks: null`) with `to` snap to the target.
            let len = self.nominal;
            let u = if len.is_finite() && len > 0.0 { (t - self.start) / len } else { 1.0 };
            return lerp_pose(&self.from, to, ease.apply(u));
        }
        if self.keys.is_empty() {
            return self.from.clone();
        }
        let mut local = (t - self.start).max(0.0);
        let mut wrapped = false;
        if let Some(period) = self.loop_ticks {
            wrapped = local >= period;
            local = local.rem_euclid(period);
        }
        let next = self.keys.partition_point(|k| k.0 <= local);
        if next == self.keys.len() {
            return self.keys[next - 1].1.clone();
        }
        let (b_at, b, ease) = (&self.keys[next].0, &self.keys[next].1, self.keys[next].2);
        let (a_at, a) = if next > 0 {
            (self.keys[next - 1].0, &self.keys[next - 1].1)
        } else if wrapped {
            (0.0, &self.keys[self.keys.len() - 1].1)
        } else {
            (0.0, &self.from)
        };
        let u = if *b_at > a_at { (local - a_at) / (b_at - a_at) } else { 1.0 };
        lerp_pose(a, b, ease.apply(u))
    }
}

/// Inputs that shape a play's spans; every change rebuilds them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayControl {
    pub start: u32,
    pub release_at: Option<u32>,
    pub cut: Option<u32>,
    /// Replaced by a newer play on the same layer (hard end).
    pub superseded: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Built {
    pub spans: Vec<Span>,
    /// Weight is 0 from here on.
    pub end: f64,
    /// Weight ramps 1 → 0 across `[fade.0, fade.1]`.
    pub fade: (f64, f64),
    pub interrupted: bool,
}

pub fn build(action: &CAction, c: &PlayControl) -> Built {
    let n = action.bones.len();
    let mut from = vec![Chan::REST; n];
    let mut spans: Vec<Span> = Vec::new();
    let mut t = f64::from(c.start);
    let push_phases = |range: std::ops::Range<usize>, t: &mut f64, from: &mut Vec<Chan>, spans: &mut Vec<Span>, release: Option<u32>| {
        for i in range {
            let p = &action.phases[i];
            let dur = match p.ticks {
                Some(n) => f64::from(n),
                None => match release {
                    Some(r) => (f64::from(r) - *t).max(0.0),
                    None => f64::INFINITY,
                },
            };
            let s = Span::new(i, p, *t, *t + dur, std::mem::take(from));
            *from = if dur.is_finite() { s.eval(s.end) } else { Vec::new() };
            spans.push(s);
            *t += dur;
            if !dur.is_finite() {
                break;
            }
        }
    };
    push_phases(0..action.phases.len(), &mut t, &mut from, &mut spans, c.release_at);
    let mut end = t;
    let mut fade = (end - f64::from(action.blend_out), end);
    let mut interrupted = false;
    let mut hard = false;

    if let Some(cut) = c.cut.map(f64::from) {
        if cut < end {
            let current = spans.iter().rposition(|s| s.start <= cut).map(|i| spans[i].phase).unwrap_or(0);
            match action.recover {
                Some(r) if action.interrupt == Interrupt::Recover && current < r => {
                    interrupted = true;
                    let pose = sample_spans(&spans, cut).unwrap_or_else(|| vec![Chan::REST; n]);
                    spans.retain(|s| s.start < cut);
                    if let Some(last) = spans.last_mut() {
                        last.end = cut;
                    }
                    let mut t = cut;
                    let mut from = pose;
                    // Holds after the cut collapse to zero length.
                    push_phases(r..action.phases.len(), &mut t, &mut from, &mut spans, Some(cut as u32));
                    end = t;
                    fade = (end - f64::from(action.blend_out), end);
                }
                Some(r) if action.interrupt == Interrupt::Recover && current >= r => {}
                _ => {
                    interrupted = true;
                    hard = true;
                    end = cut + f64::from(action.blend_out);
                    fade = (cut, end);
                }
            }
        }
    }
    if let Some(sup) = c.superseded.map(f64::from) {
        if sup < end {
            hard = true;
            end = sup;
            fade = (fade.0.min(sup), fade.1.min(sup));
        }
    }
    spans.retain(|s| if hard { s.start < end } else { s.start <= end });
    Built { spans, end, fade, interrupted }
}

fn sample_spans(spans: &[Span], t: f64) -> Option<Vec<Chan>> {
    let i = spans.partition_point(|s| s.start <= t);
    if i == 0 {
        return None;
    }
    Some(spans[i - 1].eval(t))
}

/// Pose and weight of a play at `t`, or `None` when it contributes nothing.
pub fn sample(action: &CAction, start: u32, built: &Built, t: f64) -> Option<(f64, Vec<Chan>)> {
    let s = f64::from(start);
    if t < s || t >= built.end {
        return None;
    }
    let mut w = 1.0;
    if action.blend_in > 0 {
        w = ((t - s) / f64::from(action.blend_in)).min(1.0);
    }
    let (f0, f1) = built.fade;
    if t >= f0 && f1 > f0 {
        w *= ((f1 - t) / (f1 - f0)).clamp(0.0, 1.0);
    }
    if w <= 0.0 {
        return None;
    }
    sample_spans(&built.spans, t).map(|p| (w, p))
}

/// Blend one layer into the per-bone accumulator.
pub fn blend(acc: &mut [Chan], action: &CAction, bone_map: &[Option<usize>], weight: f64, pose: &[Chan]) {
    for (ai, rb) in bone_map.iter().enumerate() {
        let Some(rb) = *rb else { continue };
        let touched = action.touched[ai];
        let (dst, src) = (&mut acc[rb], &pose[ai]);
        match action.mode {
            LayerMode::Override => {
                if touched & TOUCH_ROT != 0 {
                    dst.rot = dst.rot.lerp(src.rot, weight);
                }
                if touched & TOUCH_POS != 0 {
                    dst.pos = dst.pos.lerp(src.pos, weight);
                }
                if touched & TOUCH_SCALE != 0 {
                    dst.scale = dst.scale.lerp(src.scale, weight);
                }
            }
            LayerMode::Additive => {
                if touched & TOUCH_ROT != 0 {
                    dst.rot = dst.rot + src.rot * weight;
                }
                if touched & TOUCH_POS != 0 {
                    dst.pos = dst.pos + src.pos * weight;
                }
                if touched & TOUCH_SCALE != 0 {
                    dst.scale = Vec3::new(
                        dst.scale.x * lerp(1.0, src.scale.x, weight),
                        dst.scale.y * lerp(1.0, src.scale.y, weight),
                        dst.scale.z * lerp(1.0, src.scale.z, weight),
                    );
                }
            }
        }
    }
}
