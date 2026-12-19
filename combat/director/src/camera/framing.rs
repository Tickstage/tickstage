
use super::*;
use crate::replay::terrain::seg_aabb;
use crate::stage::Stage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClearMode {
    Boom,
    SafetyOnly,
    Off,
}

pub(super) struct Rig {
    pub pivot: V3,
    pub focus: Vec<V3>,
    pub mode: ClearMode,
    pub widen: bool,
    pub box_boom: bool,
}

pub(super) fn rig_of(w: &World, shot: &Shot, t: f64, cam: &Cam) -> Rig {
    let target_rig = |mode| Rig { pivot: cam.target, focus: vec![cam.target], mode, widen: false, box_boom: true };
    if let Some(spec) = &shot.spec {
        let me = spec.actor.as_deref().and_then(|a| w.ix.actor(a));
        let v = me.and_then(|a| w.view(a, t));
        return match (spec.mode.as_str(), v) {
            ("first_person", _) => Rig { pivot: cam.eye, focus: Vec::new(), mode: ClearMode::Off, widen: false, box_boom: false },
            ("fixed", _) if spec.eye.is_some() => Rig { box_boom: false, ..target_rig(ClearMode::SafetyOnly) },
            ("third_person", Some(v)) => tp_rig(&v, me.map_or(0.0, |a| fallen(w, a, t))),
            ("follow", Some(v)) => Rig { pivot: v.center, focus: vec![v.center, cam.target], mode: ClearMode::Boom, widen: true, box_boom: true },
            _ => target_rig(ClearMode::Boom),
        };
    }
    if shot.kind == "caster" {
        if let Some(c) = shot.primary.and_then(|p| w.view(p, t)) {
            let mut focus = vec![c.center];
            focus.extend(shot.subjects.iter().filter(|&&s| Some(s) != shot.primary).filter_map(|&s| w.view(s, t)).map(|v| v.center));
            return Rig { pivot: c.center, focus, mode: ClearMode::Boom, widen: false, box_boom: true };
        }
    }
    let mut focus: Vec<V3> = shot.subjects.iter().filter_map(|&s| subject_view(w, shot, s, t)).map(|v| v.center).collect();
    focus.extend(shot.points.iter().map(|p| p.0));
    if focus.is_empty() {
        focus.push(cam.target);
    }
    Rig { pivot: cam.target, focus, mode: ClearMode::Boom, widen: true, box_boom: false }
}

pub const COVER_MAX: f32 = 0.2;
pub const NEAR_CLEAR: f32 = 0.35;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Cost {
    pub inside: u32,
    pub blocked: u32,
    pub crowded: u32,
    pub cover: f32,
}

impl Cost {
    pub fn ok(&self) -> bool {
        self.inside == 0 && self.blocked == 0 && self.crowded == 0
    }
    fn key(&self) -> (u32, u32, u32, f32) {
        (self.inside, self.blocked, self.crowded, if self.crowded > 0 { self.cover } else { 0.0 })
    }
    fn better(&self, o: &Cost) -> bool {
        self.key() < o.key()
    }
}

pub fn eye_in_solid(stage: &Stage, eye: V3) -> bool {
    if stage.box_clearance(eye) < NEAR_CLEAR {
        return true;
    }
    let r = NEAR_CLEAR;
    [[0.0, 0.0, 0.0], [r, 0.0, 0.0], [-r, 0.0, 0.0], [0.0, 0.0, r], [0.0, 0.0, -r], [0.0, r, 0.0]].iter().any(|o| stage.blocked_point(math::add(eye, *o)))
}

pub fn foreground_cover(stage: &Stage, eye: V3, target: V3, fov: f32, aspect: f32, focus: &[V3]) -> f32 {
    let depth = focus.iter().map(|f| math::dist(eye, *f)).fold(f32::MAX, f32::min) - 1.0;
    if !(depth > 0.5) {
        return 0.0;
    }
    let depth = depth.min(16.0);
    let f = math::norm(math::sub(target, eye));
    let r = math::norm(math::cross(f, [0.0, 1.0, 0.0]));
    let u = math::cross(r, f);
    let tv = (fov.to_radians() * 0.5).tan();
    let th = tv * aspect;
    let (mut hits, mut n) = (0u32, 0u32);
    for sx in [-0.8f32, -0.4, 0.0, 0.4, 0.8] {
        for sy in [-0.6f32, 0.0, 0.6] {
            let d = math::norm(math::add(f, math::add(math::mul(r, sx * th), math::mul(u, sy * tv))));
            n += 1;
            if stage.raised_hit(eye, math::add(eye, math::mul(d, depth))).is_some() {
                hits += 1;
            }
        }
    }
    hits as f32 / n as f32
}

pub(super) fn cost(stage: &Stage, rig: &Rig, eye: V3, target: V3, fov: f32, aspect: f32) -> Cost {
    let focus = &rig.focus;
    let inside = eye_in_solid(stage, eye) as u32 + (math::dist(boom_safe(stage, rig.pivot, eye, rig.box_boom, true), eye) > 0.05) as u32;
    let blocked = focus.iter().filter(|f| stage.occluded(eye, **f, 0.6).is_some()).count() as u32;
    let cover = foreground_cover(stage, eye, target, fov, aspect, focus);
    Cost { inside, blocked, crowded: (cover > COVER_MAX) as u32, cover }
}

pub(super) fn solve(stage: &Stage, cam: &Cam, rig: &Rig, aspect: f32) -> (f32, f32) {
    if rig.mode != ClearMode::Boom {
        return (1.0, 0.0);
    }
    let base = cost(stage, rig, cam.eye, cam.target, cam.fov, aspect);
    if base.ok() {
        return (1.0, 0.0);
    }
    let d = math::sub(cam.eye, rig.pivot);
    let l = math::len(d);
    if l < 1.3 {
        return (1.0, 0.0);
    }
    let exit = exit_distance(stage, rig.pivot, math::mul(d, 1.0 / l), l);
    let spread = if rig.widen { rig.focus.iter().map(|f| math::dist(*f, rig.pivot)).fold(0.0f32, f32::max) * 0.9 + 2.0 } else { 0.0 };
    let min_f = ((1.2f32).max(exit + NEAR_CLEAR + 0.2).max(spread) / l).min(1.0);
    let mut best = (base, 1.0f32, 0.0f32, 0.0f32);
    for lift in [0.0f32, 1.2, 2.4, 3.6] {
        for f in [1.0f32, 0.85, 0.7, 0.55, 0.42, 0.3, 0.2, min_f] {
            if f < min_f - 1e-4 || (lift == 0.0 && f == 1.0) {
                continue;
            }
            let moved = (1.0 - f) * l + lift;
            if best.0.ok() && moved >= best.3 {
                continue;
            }
            let eye = math::add(math::add(rig.pivot, math::mul(d, f)), [0.0, lift, 0.0]);
            let c = cost(stage, rig, eye, cam.target, cam.fov, aspect);
            if c.better(&best.0) || (c.ok() && best.0.ok() && moved < best.3) {
                best = (c, f, lift, moved);
            }
        }
    }
    (best.1, best.2)
}

pub(super) fn filter(frac: &[f32], lift: &[f32], seg: &[usize], before: usize, after: usize, avg: usize) -> (Vec<f32>, Vec<f32>) {
    let n = frac.len();
    let mut fmin = vec![1.0f32; n];
    let mut lmax = vec![0.0f32; n];
    let mut start = 0;
    while start < n {
        let mut end = start;
        while end < n && seg[end] == seg[start] {
            end += 1;
        }
        if frac[start..end].iter().all(|f| *f >= 1.0) && lift[start..end].iter().all(|l| *l <= 0.0) {
            start = end;
            continue;
        }
        for k in start..end {
            let lo = k.saturating_sub(before).max(start);
            let hi = (k + after).min(end - 1);
            fmin[k] = frac[lo..=hi].iter().cloned().fold(1.0, f32::min);
            lmax[k] = lift[lo..=hi].iter().cloned().fold(0.0, f32::max);
        }
        let (mut fo, mut lo_) = (fmin.clone(), lmax.clone());
        for k in start..end {
            let a = k.saturating_sub(avg).max(start);
            let b = (k + avg).min(end - 1);
            let m = (b - a + 1) as f32;
            fo[k] = fmin[a..=b].iter().sum::<f32>() / m;
            lo_[k] = lmax[a..=b].iter().sum::<f32>() / m;
        }
        fmin[start..end].copy_from_slice(&fo[start..end]);
        lmax[start..end].copy_from_slice(&lo_[start..end]);
        start = end;
    }
    (fmin, lmax)
}

pub(super) fn rate_limit(frac: &mut [f32], lift: &mut [f32], seg: &[usize], ln_step: f32, lift_step: &[f32]) {
    let n = frac.len();
    let grow = ln_step.exp();
    for k in 1..n {
        if seg[k] == seg[k - 1] {
            frac[k] = frac[k].min(frac[k - 1] * grow);
            lift[k] = lift[k].max(lift[k - 1] - lift_step[k]);
        }
    }
    for k in (0..n.saturating_sub(1)).rev() {
        if seg[k] == seg[k + 1] {
            frac[k] = frac[k].min(frac[k + 1] * grow);
            lift[k] = lift[k].max(lift[k + 1] - lift_step[k]);
        }
    }
}

pub(super) fn desired_eye(raw: &Cam, rig: &Rig, frac: f32, lift: f32, squeeze: f32) -> V3 {
    let off = math::add(math::mul(math::sub(raw.eye, rig.pivot), frac), [0.0, lift, 0.0]);
    math::add(rig.pivot, math::mul(off, squeeze))
}

pub(super) fn squeeze_through(stage: &Stage, raws: &[Cam], rigs: &[Rig], frac: &[f32], lift: &[f32], seg: &[usize], ln_step: f32) -> Vec<f32> {
    const NEAR_ARM: f32 = 1.2;
    let n = raws.len();
    let mut g = vec![1.0f32; n];
    if stage.boxes.is_empty() {
        return g;
    }
    let boom = |k: usize| rigs[k].mode == ClearMode::Boom;
    for _ in 0..4 {
        let eyes: Vec<V3> = (0..n).map(|k| desired_eye(&raws[k], &rigs[k], frac[k], lift[k], g[k])).collect();
        let mut changed = false;
        for k in 0..n.saturating_sub(1) {
            if seg[k] != seg[k + 1] || !boom(k) || !boom(k + 1) {
                continue;
            }
            if stage.boxes.iter().any(|b| seg_aabb(eyes[k], eyes[k + 1], b.min, b.max).is_some()) {
                for j in [k, k + 1] {
                    let arm = math::dist(eyes[j], rigs[j].pivot) / g[j].max(1e-3);
                    let want = (NEAR_ARM / arm.max(1e-3)).min(1.0);
                    if want < g[j] - 1e-3 {
                        g[j] = want;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
        let (mut none, zero) = (vec![0.0f32; n], vec![0.0f32; n]);
        rate_limit(&mut g, &mut none, seg, ln_step, &zero);
    }
    g
}

#[allow(clippy::too_many_arguments)]
pub(super) fn squeeze_lagged(stage: &Stage, dry: &[Cam], raws: &[Cam], rigs: &[Rig], frac: &[f32], lift: &[f32], seg: &[usize], g: &mut [f32], ln_step: f32) -> bool {
    const NEAR_ARM: f32 = 1.2;
    let n = dry.len();
    let mut changed = false;
    let crosses = |a: V3, b: V3| stage.boxes.iter().any(|x| seg_aabb(a, b, x.min, x.max).is_some());
    for k in 0..n {
        let r = &rigs[k];
        if r.mode != ClearMode::Boom || !r.box_boom {
            continue;
        }
        let arm_cut = math::dist(dry[k].eye, r.pivot) > NEAR_ARM && crosses(r.pivot, dry[k].eye);
        let step_cut = k + 1 < n && seg[k + 1] == seg[k] && crosses(dry[k].eye, dry[k + 1].eye);
        if !(arm_cut || step_cut) {
            continue;
        }
        let full = math::dist(desired_eye(&raws[k], r, frac[k], lift[k], 1.0), r.pivot);
        let want = (NEAR_ARM / full.max(1e-3)).min(1.0);
        if want < g[k] - 1e-3 {
            g[k] = want;
            changed = true;
        }
    }
    if changed {
        let (mut none, zero) = (vec![0.0f32; n], vec![0.0f32; n]);
        rate_limit(g, &mut none, seg, ln_step, &zero);
    }
    changed
}

fn exit_distance(stage: &Stage, pivot: V3, dir: V3, l: f32) -> f32 {
    let mut s0 = 0.0f32;
    while s0 < l && stage.blocked_point(math::add(pivot, math::mul(dir, s0))) {
        s0 += 0.2;
    }
    s0
}

pub(super) fn route(stage: &Stage, from: V3, to: V3) -> V3 {
    let top = stage.boxes.iter().filter(|b| seg_aabb(from, to, b.min, b.max).is_some()).map(|b| b.max[1]).fold(f32::NEG_INFINITY, f32::max);
    if !top.is_finite() {
        return to;
    }
    let over = top + NEAR_CLEAR + 0.3;
    if from[1] < over - 0.1 {
        [from[0], over, from[2]]
    } else {
        [to[0], to[1].max(over), to[2]]
    }
}

pub(super) fn project(stage: &Stage, rig: &Rig, prev: V3, eye: V3) -> V3 {
    if rig.mode == ClearMode::Off || !eye_in_solid(stage, eye) {
        return eye;
    }
    let mut dirs: Vec<V3> = Vec::with_capacity(27);
    for x in [-1.0f32, 0.0, 1.0] {
        for y in [-1.0f32, 0.0, 1.0] {
            for z in [-1.0f32, 0.0, 1.0] {
                if x != 0.0 || y != 0.0 || z != 0.0 {
                    dirs.push(math::norm([x, y, z]));
                }
            }
        }
    }
    let to_pivot = math::sub(rig.pivot, eye);
    if math::len(to_pivot) > 1e-3 {
        dirs.push(math::norm(to_pivot));
    }
    let floor = stage.ground_y(eye[0], eye[2]) + NEAR_CLEAR;
    let radii = (1..=24).map(|k| 0.08 * k as f32).chain((1..=16).map(|k| 1.92 + 0.25 * k as f32));
    for r in radii {
        let best = dirs
            .iter()
            .map(|d| math::add(eye, math::mul(*d, r)))
            .filter(|c| c[1] >= floor && !eye_in_solid(stage, *c) && stage.boxes.iter().all(|b| seg_aabb(prev, *c, b.min, b.max).is_none()))
            .min_by(|a, b| math::dist(*a, prev).total_cmp(&math::dist(*b, prev)));
        if let Some(c) = best {
            return c;
        }
    }
    eye
}

pub(super) fn safety(stage: &Stage, rig: &Rig, eye: V3) -> V3 {
    let pivot = rig.pivot;
    let out = boom_safe(stage, pivot, eye, rig.box_boom, false);
    if !eye_in_solid(stage, out) {
        return out;
    }
    let d = math::sub(out, pivot);
    let l = math::len(d);
    let dir = if l > 1e-3 { math::mul(d, 1.0 / l) } else { [0.0, 0.0, 1.0] };
    let floor = stage.ground_y(out[0], out[2]) + NEAR_CLEAR;
    let sees_pivot = |c: V3| !rig.box_boom || stage.boxes.iter().all(|b| seg_aabb(pivot, c, b.min, b.max).is_none());
    let mut fallback = None;
    for k in 1..=32 {
        let s = 0.25 * k as f32;
        let inward = math::add(out, math::mul(dir, -s.min(l - 0.6).max(0.0)));
        let down = [out[0], (out[1] - s).max(floor), out[2]];
        for c in [inward, down, math::add(out, [0.0, s, 0.0])] {
            if !eye_in_solid(stage, c) {
                if sees_pivot(c) {
                    return c;
                }
                fallback.get_or_insert(c);
            }
        }
    }
    fallback.unwrap_or(out)
}

fn boom_safe(stage: &Stage, pivot: V3, eye: V3, boxes: bool, tidy: bool) -> V3 {
    let d = math::sub(eye, pivot);
    let l = math::len(d);
    if l < 1.0 {
        return eye;
    }
    let dir = math::mul(d, 1.0 / l);
    let s0 = exit_distance(stage, pivot, dir, l);
    if s0 >= l {
        return eye;
    }
    let steps = (l / 0.2).ceil() as i32;
    let mut hit: Option<f32> = None;
    for i in 1..=steps {
        let s = l * i as f32 / steps as f32;
        if s <= s0 {
            continue;
        }
        let p = math::add(pivot, math::mul(dir, s));
        if stage.solid(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32) {
            hit = Some((s - 0.7).max(1.0).max(s0));
            break;
        }
    }
    let from = math::add(pivot, math::mul(dir, s0));
    for b in stage.boxes.iter().filter(|_| boxes) {
        if let Some(t) = seg_aabb(from, eye, b.min, b.max) {
            let s = s0 + t * (l - s0);
            let s = (s - NEAR_CLEAR - 0.1).max(s0.max(0.6));
            hit = Some(hit.map_or(s, |h: f32| h.min(s)));
        }
    }
    let s = hit.unwrap_or(l);
    if tidy {
        clear_of_terrain(stage, pivot, dir, s)
    } else {
        math::add(pivot, math::mul(dir, s))
    }
}


#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TpOffset {
    pub side: f32,
    pub lift: f32,
    pub dist: f32,
    pub down: (f32, f32),
}

impl TpOffset {
    pub const BASE: TpOffset = TpOffset { side: 1.0, lift: 0.0, dist: 1.0, down: (25.0, 50.0) };
}

pub const TP_CANDIDATES: [(TpOffset, f32); 7] = [
    (TpOffset::BASE, 0.0),
    (TpOffset { side: -1.0, lift: 0.0, dist: 1.0, down: (-25.0, 50.0) }, 0.6),
    (TpOffset { side: 1.0, lift: 0.9, dist: 0.9, down: (45.0, 65.0) }, 0.9),
    (TpOffset { side: -1.0, lift: 0.9, dist: 0.9, down: (-45.0, 65.0) }, 1.2),
    (TpOffset { side: 0.35, lift: 1.9, dist: 0.85, down: (0.0, 75.0) }, 1.6),
    (TpOffset { side: 1.9, lift: 0.4, dist: 1.1, down: (90.0, 25.0) }, 1.4),
    (TpOffset { side: -1.9, lift: 0.4, dist: 1.1, down: (-90.0, 25.0) }, 1.7),
];
const TP_SWITCH: f32 = 14.0;

pub(super) fn plan_third_person(w: &World, spec: &CameraSpec, t0: f64, t1: f64, aspect: f32) -> (f64, Vec<u8>) {
    let start = t0.floor();
    let n = ((t1.ceil() - start) as usize).max(0) + 1;
    let Some(me) = spec.actor.as_deref().and_then(|a| w.ix.actor(a)) else { return (start, vec![0; n]) };
    let k = TP_CANDIDATES.len();
    let mut costs = vec![[0.0f32; TP_CANDIDATES.len()]; n];
    for (i, row) in costs.iter_mut().enumerate() {
        let t = start + i as f64;
        let Some(v) = w.view(me, t) else { continue };
        let fall = fallen(w, me, t);
        let rig = tp_rig(&v, fall);
        let pivot = rig.pivot;
        for (c, (off, pen)) in TP_CANDIDATES.iter().enumerate() {
            let cam = third_person_cam(w, spec, me, &v, t, *off);
            let mut x = *pen;
            let seen_from = if fall > 0.0 {
                let (f, l) = solve(w.stage, &cam, &rig, aspect);
                boom_safe(w.stage, pivot, desired_eye(&cam, &rig, f, l, 1.0), true, false)
            } else {
                cam.eye
            };
            if occluded_by_world(w, seen_from, v.center, &[me], t) {
                x += 10.0;
            }
            if eye_in_solid(w.stage, cam.eye) || w.stage.occluded(pivot, cam.eye, 0.0).is_some() {
                x += 4.0;
            }
            row[c] = x;
        }
    }
    let mut acc = costs[0].to_vec();
    let mut back = vec![vec![0u8; k]; n];
    for i in 1..n {
        let mut next = vec![0.0f32; k];
        for c in 0..k {
            let (mut bv, mut bp) = (f32::MAX, 0usize);
            for p in 0..k {
                let v = acc[p] + if p == c { 0.0 } else { TP_SWITCH };
                if v < bv {
                    bv = v;
                    bp = p;
                }
            }
            next[c] = bv + costs[i][c];
            back[i][c] = bp as u8;
        }
        acc = next;
    }
    let mut c = (0..k).min_by(|a, b| acc[*a].total_cmp(&acc[*b])).unwrap_or(0);
    let mut out = vec![0u8; n];
    for i in (0..n).rev() {
        out[i] = c as u8;
        c = back[i][c] as usize;
    }
    (start, out)
}

const FALL_BLEND: f64 = 24.0;

pub(super) fn fallen(w: &World, a: usize, t: f64) -> f32 {
    let ramp = |x: f64| smooth((x / FALL_BLEND) as f32);
    let Some(s) = w.ix.sample(a, t).filter(|s| s.present) else { return 0.0 };
    if !s.alive {
        return ramp(t - s.died_at.unwrap_or(t));
    }
    let dead_at = |x: f64| w.ix.sample(a, x).is_some_and(|s| s.present && !s.alive);
    let Some(x) = (1..=FALL_BLEND as i32).map(|j| t - j as f64).find(|&x| dead_at(x)) else { return 0.0 };
    let (mut lo, mut hi) = (x, x + 1.0);
    for _ in 0..10 {
        let m = (lo + hi) * 0.5;
        if dead_at(m) {
            lo = m;
        } else {
            hi = m;
        }
    }
    let died = w.ix.sample(a, lo).and_then(|s| s.died_at).unwrap_or(lo);
    ramp(hi - died) * (1.0 - ramp(t - hi))
}

fn tp_rig(v: &View, fall: f32) -> Rig {
    Rig { pivot: tp_pivot(v, fall), focus: vec![v.center, math::lerp(v.eye, v.lying, fall)], mode: ClearMode::Boom, widen: false, box_boom: true }
}

pub(super) fn tp_pivot(v: &View, fall: f32) -> V3 {
    let standing = math::add(v.eye, [0.0, 0.25, 0.0]);
    if fall <= 0.0 {
        return standing;
    }
    math::lerp(standing, math::add(v.lying, [0.0, v.radius * 0.9, 0.0]), fall)
}

pub(super) fn heading(w: &World, a: usize, t: f64) -> Option<f32> {
    let mut acc = [0.0f32; 3];
    for k in (-8..=8).step_by(2) {
        let Some(s) = w.ix.sample(a, t + k as f64).filter(|s| s.present) else { continue };
        let wgt = 9.0 - (k as f32).abs();
        acc = math::add(acc, math::mul(math::yaw_forward(s.yaw), wgt));
    }
    (math::len(acc) > 1e-3).then(|| math::yaw_of(acc))
}
