//! 关键帧烘焙：把源关键帧（欧拉角、linear/smooth/step 缓动）转换为原版客户端能精确执行的
//! “目标变换 + 插值时长”序列。
//!
//! 原版约束（docs/delivery.md §5）：
//! - 客户端只做线性插值：平移/缩放 lerp，旋转四元数最短弧 slerp；
//! - 生成或瞬切（时长 0）的同一 tick 不能再开始插值，否则客户端不会从旧值过渡；
//! - 因此 smooth 缓动、单段旋转过大、多轴欧拉插值都要拆成多段线性段。

use crate::source::{Ease, Keyframe};
use studio_core::math::{Mat3, Vec3};

pub const TOL_TRANSLATION: f64 = 0.02;
pub const TOL_SCALE: f64 = 0.02;
pub const TOL_ROTATION_DEG: f64 = 2.0;
/// 单段最大旋转角，远小于 180° 以保证最短弧方向与源一致。
pub const MAX_SEGMENT_ROTATION_DEG: f64 = 120.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub t: [f64; 3],
    /// `[x, y, z, w]`
    pub q: [f64; 4],
    pub s: [f64; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub tick: u32,
    pub to: Pose,
    /// 0 = 瞬切
    pub duration: u32,
}

#[derive(Debug, Clone, Default)]
pub struct BakeResult {
    pub spawn: Option<Pose>,
    pub segments: Vec<Segment>,
    pub max_t: f64,
    pub max_s: f64,
    pub max_r: f64,
    pub lag_t: f64,
    pub lag_r: f64,
    pub rotation_split: bool,
    pub start_delay: bool,
}

pub fn euler_quat(deg: [f64; 3]) -> [f64; 4] {
    Mat3::from_euler_deg(Vec3::from_array(deg)).to_quat()
}

fn dot4(a: [f64; 4], b: [f64; 4]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

pub fn angle_deg(a: [f64; 4], b: [f64; 4]) -> f64 {
    2.0 * dot4(a, b).abs().min(1.0).acos().to_degrees()
}

/// 与客户端（JOML `Quaternionf.slerp`）一致的最短弧 slerp。
pub fn slerp(a: [f64; 4], b: [f64; 4], u: f64) -> [f64; 4] {
    let mut d = dot4(a, b);
    let mut b = b;
    if d < 0.0 {
        d = -d;
        b = [-b[0], -b[1], -b[2], -b[3]];
    }
    let (wa, wb) = if 1.0 - d > 1e-6 {
        let th = d.acos();
        let s = th.sin();
        (((1.0 - u) * th).sin() / s, (u * th).sin() / s)
    } else {
        (1.0 - u, u)
    };
    let q = [wa * a[0] + wb * b[0], wa * a[1] + wb * b[1], wa * a[2] + wb * b[2], wa * a[3] + wb * b[3]];
    let n = dot4(q, q).sqrt();
    [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
}

fn lerp3(a: [f64; 3], b: [f64; 3], u: f64) -> [f64; 3] {
    [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u]
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn max_abs(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f64::max)
}

/// 源曲线在整数 tick 的取值（与 studio-core 一致：欧拉角逐分量插值后转四元数）。
pub fn sample(keys: &[Keyframe], tick: u32) -> Pose {
    let pose = |k: &Keyframe| Pose { t: k.translation, q: euler_quat(k.rotation), s: k.scale };
    if tick <= keys[0].tick {
        return pose(&keys[0]);
    }
    let last = keys.last().unwrap();
    if tick >= last.tick {
        return pose(last);
    }
    let i = keys.partition_point(|k| k.tick <= tick) - 1;
    let (a, b) = (&keys[i], &keys[i + 1]);
    let u = a.ease.apply((tick - a.tick) as f64 / (b.tick - a.tick) as f64);
    let rot = lerp3(a.rotation, b.rotation, u);
    Pose { t: lerp3(a.translation, b.translation, u), q: euler_quat(rot), s: lerp3(a.scale, b.scale, u) }
}

fn interp(a: &Pose, b: &Pose, u: f64) -> Pose {
    Pose { t: lerp3(a.t, b.t, u), q: slerp(a.q, b.q, u), s: lerp3(a.s, b.s, u) }
}

fn same(a: &Pose, b: &Pose) -> bool {
    dist(a.t, b.t) < 1e-9 && max_abs(a.s, b.s) < 1e-9 && angle_deg(a.q, b.q) < 1e-6
}

pub fn bake(keys: &[Keyframe], spawn: u32, despawn: u32) -> BakeResult {
    let mut r = BakeResult::default();
    if keys.is_empty() {
        return r;
    }
    let end = keys.last().unwrap().tick.min(despawn).max(spawn);
    let v: Vec<Pose> = (spawn..=end).map(|t| sample(keys, t)).collect();
    let at = |t: u32| v[(t - spawn) as usize];
    r.spawn = Some(at(spawn));

    // 硬边界：step 缓动的跳变 tick（> spawn）。窗口 i 覆盖 [B_i, B_{i+1} - 1]，最后一个覆盖 [B_k, end]。
    let mut bounds = vec![spawn];
    for w in keys.windows(2) {
        if w[0].ease == Ease::Step && w[1].tick > spawn && w[1].tick <= end && bounds.last() != Some(&w[1].tick) {
            bounds.push(w[1].tick);
        }
    }

    for wi in 0..bounds.len() {
        let w0 = bounds[wi];
        let w1 = if wi + 1 < bounds.len() { bounds[wi + 1] - 1 } else { end };
        if wi > 0 {
            // 瞬切到跳变后的值
            r.segments.push(Segment { tick: w0, to: at(w0), duration: 0 });
        }
        let mut disp = at(w0);
        let mut cur = w0;
        let mut first = true;
        while cur < w1 {
            let a = if first { cur + 1 } else { cur };
            // 生成/瞬切后至少等 1 tick 才能开始插值，期间显示 disp；首段误差按线性衰减的“起步延迟”计
            let (lag_t, lag_s, lag_r) = if first {
                (dist(disp.t, at(a).t), max_abs(disp.s, at(a).s), angle_deg(disp.q, at(a).q))
            } else {
                (0.0, 0.0, 0.0)
            };
            if a == w1 {
                if !same(&disp, &at(w1)) {
                    // 窗口只剩 1 tick：直接瞬切（此后紧跟下一个硬边界或结束）
                    r.segments.push(Segment { tick: a, to: at(w1), duration: 0 });
                    r.lag_t = r.lag_t.max(lag_t);
                    r.lag_r = r.lag_r.max(lag_r);
                    r.start_delay = true;
                }
                break;
            }
            let excess = |e: u32, t: u32, rec: &Pose, want: &Pose| -> (f64, f64, f64) {
                let f = (e - t) as f64 / (e - a) as f64;
                (
                    (dist(rec.t, want.t) - f * lag_t).max(0.0),
                    (max_abs(rec.s, want.s) - f * lag_s).max(0.0),
                    (angle_deg(rec.q, want.q) - f * lag_r).max(0.0),
                )
            };
            let fits = |e: u32| -> bool {
                let target = at(e);
                if angle_deg(disp.q, target.q) > MAX_SEGMENT_ROTATION_DEG {
                    return false;
                }
                (a..e).all(|t| {
                    let rec = interp(&disp, &target, (t - a) as f64 / (e - a) as f64);
                    let (et, es, er) = excess(e, t, &rec, &at(t));
                    et <= TOL_TRANSLATION && es <= TOL_SCALE && er <= TOL_ROTATION_DEG
                })
            };
            let mut e = a + 1;
            while e < w1 && fits(e + 1) {
                e += 1;
            }
            let target = at(e);
            let moving = !same(&disp, &target) || (a..e).any(|t| !same(&disp, &at(t)));
            if moving {
                if first && (lag_t > 1e-9 || lag_s > 1e-9 || lag_r > 1e-6) {
                    r.start_delay = true;
                    r.lag_t = r.lag_t.max(lag_t);
                    r.lag_r = r.lag_r.max(lag_r);
                }
                r.segments.push(Segment { tick: a, to: target, duration: e - a });
                for t in a..=e {
                    let rec = interp(&disp, &target, (t - a) as f64 / (e - a) as f64);
                    let (et, es, er) = excess(e, t, &rec, &at(t));
                    r.max_t = r.max_t.max(et);
                    r.max_s = r.max_s.max(es);
                    r.max_r = r.max_r.max(er);
                }
            }
            disp = target;
            cur = e;
            first = false;
        }
    }
    // 是否发生了“为旋转而拆段”：任一源段（非 step）被拆成多于 1 段，且该源段含旋转
    for w in keys.windows(2) {
        if w[0].ease == Ease::Step {
            continue;
        }
        let rot_changes = w[0].rotation != w[1].rotation;
        let inside = r.segments.iter().filter(|s| s.duration > 0 && s.tick >= w[0].tick && s.tick < w[1].tick).count();
        if rot_changes && inside > 1 {
            r.rotation_split = true;
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(tick: u32, t: [f64; 3], r: [f64; 3], ease: Ease) -> Keyframe {
        Keyframe { tick, translation: t, rotation: r, scale: [1.0; 3], ease }
    }

    #[test]
    fn linear_translation_is_one_segment_after_spawn_tick() {
        let k = [key(0, [0.0; 3], [0.0; 3], Ease::Linear), key(20, [0.0, 2.0, 0.0], [0.0; 3], Ease::Linear)];
        let r = bake(&k, 0, 40);
        assert_eq!(r.segments.len(), 1);
        assert_eq!(r.segments[0].tick, 1, "生成当 tick 不能开始插值");
        assert_eq!(r.segments[0].duration, 19);
        assert!(r.max_t <= TOL_TRANSLATION);
        assert!(r.start_delay);
        assert!((r.lag_t - 0.1).abs() < 1e-9);
    }

    #[test]
    fn hold_before_motion_has_no_lag() {
        let k = [
            key(0, [0.0; 3], [0.0; 3], Ease::Linear),
            key(10, [0.0; 3], [0.0; 3], Ease::Linear),
            key(30, [4.0, 0.0, 0.0], [0.0; 3], Ease::Linear),
        ];
        let r = bake(&k, 0, 30);
        assert_eq!(r.segments, vec![Segment { tick: 10, to: sample(&k, 30), duration: 20 }]);
        assert_eq!(r.lag_t, 0.0);
        assert!(!r.start_delay);
    }

    #[test]
    fn full_turn_is_split_below_limit() {
        let k = [key(0, [0.0; 3], [0.0; 3], Ease::Linear), key(1, [0.0; 3], [0.0; 3], Ease::Linear), key(81, [0.0; 3], [0.0, 720.0, 0.0], Ease::Linear)];
        let r = bake(&k, 0, 81);
        assert!(r.segments.len() >= 6, "720° 至少 6 段 (≤120°/段)，实际 {}", r.segments.len());
        let mut prev = sample(&k, 1).q;
        for s in &r.segments {
            assert!(angle_deg(prev, s.to.q) <= MAX_SEGMENT_ROTATION_DEG + 1e-9);
            prev = s.to.q;
        }
        assert!(r.max_r <= TOL_ROTATION_DEG);
        assert!(r.rotation_split);
    }

    #[test]
    fn smooth_is_baked_within_tolerance() {
        let k = [key(0, [0.0; 3], [0.0; 3], Ease::Linear), key(2, [0.0; 3], [0.0; 3], Ease::Smooth), key(42, [0.0, 3.0, 0.0], [0.0; 3], Ease::Linear)];
        let r = bake(&k, 0, 42);
        assert!(r.segments.len() > 1);
        assert!(r.max_t <= TOL_TRANSLATION);
        let last = r.segments.last().unwrap();
        assert_eq!(last.tick + last.duration, 42);
    }

    #[test]
    fn step_emits_instant_jump_then_delayed_interpolation() {
        let k = [
            key(0, [0.0; 3], [0.0; 3], Ease::Step),
            key(10, [1.0, 0.0, 0.0], [0.0; 3], Ease::Linear),
            key(20, [2.0, 0.0, 0.0], [0.0; 3], Ease::Linear),
        ];
        let r = bake(&k, 0, 20);
        assert_eq!(r.segments[0], Segment { tick: 10, to: sample(&k, 10), duration: 0 });
        assert_eq!(r.segments[1].tick, 11, "瞬切当 tick 不能开始插值");
        assert_eq!(r.segments[1].tick + r.segments[1].duration, 20);
    }

    #[test]
    fn static_entity_has_no_segments() {
        let k = [key(0, [1.0, 2.0, 3.0], [0.0, 45.0, 0.0], Ease::Linear)];
        let r = bake(&k, 5, 50);
        assert!(r.segments.is_empty());
        assert_eq!(r.spawn.unwrap().t, [1.0, 2.0, 3.0]);
    }
}
