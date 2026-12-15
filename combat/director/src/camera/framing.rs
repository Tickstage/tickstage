//! 地形感知取景（只在 [`CameraPath::build`] 的整段网格上运行，结果仍是 t 的纯函数、可随机跳转）：
//!
//! - **支点摇臂**：每个机位有一个支点（自动镜头 = 注视点，第三人称 = 角色头部，跟随/环绕 = 主体）。
//!   机位到主体的视线被墙挡住、机位贴进实体、或画面前景被近处的墙/柱/晶簇占满时，沿"支点 → 机位"收臂，必要时抬高。
//! - **前瞻 + 快收慢放**：期望臂长先在 `[t-6, t+10]` tick 窗口取最小值（遮挡到来之前就开始收），再做 ±4 tick 平均；
//!   平均窗口落在最小值窗口之内，所以平滑后的臂长不会比任何时刻需要的更长，也不会一帧跳变。
//! - **兜底**：弹簧平滑之后再检查一次，机位绝不落在方块或地形盒体里（贴着盒体留近裁面余量）。
//! - **第三人称肩位择优**：左右肩、抬高、拉远等少量候选，在整段上做动态规划（切换有代价），避开挡住主角的演员和墙。
//!
//! 无遮挡、无接触时以上全部不改变机位（与旧实现逐样本一致）。

use super::*;
use crate::replay::terrain::seg_aabb;
use crate::stage::Stage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClearMode {
    /// 沿支点收臂 / 抬高。
    Boom,
    /// 用户指定了机位（`fixed` + `eye`）：只做兜底，不主动挪动。
    SafetyOnly,
    /// 第一人称：机位就是眼睛，不处理。
    Off,
}

pub(super) struct Rig {
    pub pivot: V3,
    pub focus: Vec<V3>,
    pub mode: ClearMode,
    /// 收臂时是否用加宽视角补偿取景（支点就是注视点的群像/自动镜头）。
    pub widen: bool,
    /// 兜底时摇臂是否与地形盒体求交。支点是实体主体时为 true；自动镜头的支点只是质心，
    /// 可能正落在墙上（主体分在墙两侧），沿它收臂会来回翻转，这类镜头的盒体遮挡交给前瞻收臂处理。
    pub box_boom: bool,
}

/// 机位 `cam` 对应的支点与必须看见的点。
pub(super) fn rig_of(w: &World, shot: &Shot, t: f64, cam: &Cam) -> Rig {
    let target_rig = |mode| Rig { pivot: cam.target, focus: vec![cam.target], mode, widen: false, box_boom: true };
    if let Some(spec) = &shot.spec {
        let me = spec.actor.as_deref().and_then(|a| w.ix.actor(a));
        let v = me.and_then(|a| w.view(a, t));
        return match (spec.mode.as_str(), v) {
            ("first_person", _) => Rig { pivot: cam.eye, focus: Vec::new(), mode: ClearMode::Off, widen: false, box_boom: false },
            // 用户指定的固定机位不被墙"推"进来：只在落进实体时挪出，遮挡如实留给诊断。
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

/// 画面前景被遮挡的比例阈值（5×3 探测射线中命中近处高出地面实体的比例）。
pub const COVER_MAX: f32 = 0.2;
/// 机位离实体至少保留的距离（近裁面 0.08 + 余量）。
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
    /// 比较键：前景比例只在超过阈值时才参与，避免为了微小改善去收臂。
    fn key(&self) -> (u32, u32, u32, f32) {
        (self.inside, self.blocked, self.crowded, if self.crowded > 0 { self.cover } else { 0.0 })
    }
    fn better(&self, o: &Cost) -> bool {
        self.key() < o.key()
    }
}

/// 机位贴进实体（方块、盒体，含近裁面余量）。
pub fn eye_in_solid(stage: &Stage, eye: V3) -> bool {
    if stage.box_clearance(eye) < NEAR_CLEAR {
        return true;
    }
    let r = NEAR_CLEAR;
    [[0.0, 0.0, 0.0], [r, 0.0, 0.0], [-r, 0.0, 0.0], [0.0, 0.0, r], [0.0, 0.0, -r], [0.0, r, 0.0]].iter().any(|o| stage.blocked_point(math::add(eye, *o)))
}

/// 前景遮挡比例：从机位向画面内 5×3 个方向探测，到"最近主体之前 1 格"为止，命中高出地面的实体（地面本身不算）的比例。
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
    // 兜底会挪动的机位也算"贴进实体"：取景与兜底判据一致，兜底才不会在镜头中途瞬移。
    let inside = eye_in_solid(stage, eye) as u32 + (math::dist(boom_safe(stage, rig.pivot, eye, rig.box_boom, true), eye) > 0.05) as u32;
    let blocked = focus.iter().filter(|f| stage.occluded(eye, **f, 0.6).is_some()).count() as u32;
    let cover = foreground_cover(stage, eye, target, fov, aspect, focus);
    Cost { inside, blocked, crowded: (cover > COVER_MAX) as u32, cover }
}

/// 单个时刻需要的收臂比例与抬高量。无需处理时为 (1, 0)。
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
    // 支点自己可能在墙里（群像质心落在墙上）：最短臂长从走出这段实体算起。
    let exit = exit_distance(stage, rig.pivot, math::mul(d, 1.0 / l), l);
    // 群像机位（自动、跟随）不能为了"一个都不挡"钻进人群：臂长至少要装得下主体分布，宁可如实留一点遮挡。
    let spread = if rig.widen { rig.focus.iter().map(|f| math::dist(*f, rig.pivot)).fold(0.0f32, f32::max) * 0.9 + 2.0 } else { 0.0 };
    let min_f = ((1.2f32).max(exit + NEAR_CLEAR + 0.2).max(spread) / l).min(1.0);
    // 所有"收臂 × 抬高"组合里，先比代价，再比机位挪动量（收进的格数 + 抬高的格数）：矮墙优先抬过去，而不是大幅收臂。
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

/// 按段（同一镜头）对期望臂长做"前瞻最小值 + 平均"、对抬高做"前瞻最大值 + 平均"。`seg[k]` 是样本所属镜头。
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

/// 收臂比例按对数限速（每个样本最多变化 `ln_step`，远景推拉可快、近景必须慢），抬高量每个样本最多变化 `lift_step[k]` 格。
/// 只会多收、多抬（锥形滤波），所以不破坏 [`solve`] 的遮挡解；从未收臂的镜头不受影响。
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

/// 收臂 / 抬高 / 收拢之后的期望机位。
pub(super) fn desired_eye(raw: &Cam, rig: &Rig, frac: f32, lift: f32, squeeze: f32) -> V3 {
    let off = math::add(math::mul(math::sub(raw.eye, rig.pivot), frac), [0.0, lift, 0.0]);
    math::add(rig.pivot, math::mul(off, squeeze))
}

/// 期望机位相邻两点之间隔着盒体（主体穿过门洞、或换肩跨过墙）时，弹簧会把机位卡在墙的另一侧。
/// 这时把整个机位偏移向支点收拢（支点总在空地上，机位跟着它从门洞过去），收拢量按对数限速提前、平缓地铺开。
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

/// 空跑弹簧后：摇臂（支点→机位）被盒体隔断、或相邻两帧之间隔着盒体的样本，把期望机位向支点收拢。返回是否有改动。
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

/// 从支点沿 `dir` 走出支点所在实体段的距离（支点不在实体里为 0）。
fn exit_distance(stage: &Stage, pivot: V3, dir: V3, l: f32) -> f32 {
    let mut s0 = 0.0f32;
    while s0 < l && stage.blocked_point(math::add(pivot, math::mul(dir, s0))) {
        s0 += 0.2;
    }
    s0
}

/// 机位与期望位置之间隔着盒体（墙、柱、门楣）时的弹簧目标：先升到盒顶以上，再水平越过，之后自然落回期望位置。
/// 只靠就近投影的话，机位会贴着墙面滑、被困在墙的另一侧。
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

/// 弹簧每一步之后的就近投影：机位落进 / 贴近实体时，挪到离它最近（同距离时离上一帧最近）的合法点。
/// 只守这条硬约束；"支点被挡"由弹簧之前的收臂 / 抬高 / 收拢平滑处理，不在这里硬收，否则会瞬移。
/// 结果写回弹簧状态，机位会沿障碍表面 / 遮挡边界滑过去，而不是在障碍两侧之间跳（候选点与上一帧之间不能隔着盒体）。
/// 找不到就原样返回，交给 [`safety`]。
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

/// 兜底（弹簧之后）：从支点沿摇臂检查，跳过支点自己所在的实体段；碰到方块或盒体就收到它前面。
/// 最后保证机位不在实体里（含近裁面余量），必要时沿摇臂外推或上抬。
/// 支点就是注视点、且没有盒体、机位不贴实体时，与旧版 `boom_collide` 逐样本一致。
pub(super) fn safety(stage: &Stage, rig: &Rig, eye: V3) -> V3 {
    let pivot = rig.pivot;
    // 平滑之后只守硬约束（支点被挡、落进实体）；"贴着高处地形就再收"的美观收臂已由 solve 预先求好并滤波，
    // 在这里再做会产生不经平滑的单帧跳变。
    let out = boom_safe(stage, pivot, eye, rig.box_boom, false);
    if !eye_in_solid(stage, out) {
        return out;
    }
    let d = math::sub(out, pivot);
    let l = math::len(d);
    let dir = if l > 1e-3 { math::mul(d, 1.0 / l) } else { [0.0, 0.0, 1.0] };
    let floor = stage.ground_y(out[0], out[2]) + NEAR_CLEAR;
    // 候选点之间按"挪得少"优先；同一挪动量下先沿臂收、再向下（头顶有门楣 / 横梁时）、再向上；
    // 且候选点与支点之间不能隔着盒体，否则会翻到障碍另一侧隔墙看主体，并在两侧之间来回跳。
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

// ------------------------------------------------------------------ 第三人称肩位择优

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TpOffset {
    /// 乘到 `side` 上（负数 = 另一侧肩膀）。
    pub side: f32,
    /// 额外抬高（格）。
    pub lift: f32,
    /// 乘到距离上。
    pub dist: f32,
    /// 角色倒下后同一候选的机位：绕身体的方位摆角（度，0 = 朝向正后方，正 = 右手，随 `side` 的符号翻转）与俯角（度）。
    pub down: (f32, f32),
}

impl TpOffset {
    pub const BASE: TpOffset = TpOffset { side: 1.0, lift: 0.0, dist: 1.0, down: (25.0, 50.0) };
}

/// 候选肩位与偏离默认的代价。倒地机位：斜后方、更高的斜后方、近顶视、两侧低机位
/// （尸体背后是墙或站着别的演员时，侧面低机位和近顶视往往仍能看到身体）。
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

/// 第三人称整段肩位：每 tick 评估每个候选（主角被演员或墙挡住、机位需要收臂），DP 求总代价最小、切换最少的序列。
/// 返回 `(起始 tick, 每 tick 的候选下标)`。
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
            // 倒地机位贴着身体、四周常有墙：按收臂 / 抬高之后的实际机位判断演员遮挡（站在尸体旁的演员会贴脸）。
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

/// 倒地过渡时长（tick）。骨架倒地动作 12 tick，镜头略慢一些跟上。
const FALL_BLEND: f64 = 24.0;

/// 第三人称的"倒地"权重 0..1（t 的纯函数，可随机跳转）：倒下后从死亡时刻起平滑升到 1；
/// 复活后从复活时刻起平滑回到 0（起点取复活前那一刻的权重，全程连续）。从未倒下时恒为 0。
pub(super) fn fallen(w: &World, a: usize, t: f64) -> f32 {
    let ramp = |x: f64| smooth((x / FALL_BLEND) as f32);
    let Some(s) = w.ix.sample(a, t).filter(|s| s.present) else { return 0.0 };
    if !s.alive {
        return ramp(t - s.died_at.unwrap_or(t));
    }
    let dead_at = |x: f64| w.ix.sample(a, x).is_some_and(|s| s.present && !s.alive);
    let Some(x) = (1..=FALL_BLEND as i32).map(|j| t - j as f64).find(|&x| dead_at(x)) else { return 0.0 };
    // 二分出复活时刻：lo 仍倒地，hi 已站起。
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

/// 第三人称的支点与必须看见的点（站立：头部；倒下：身体）。
fn tp_rig(v: &View, fall: f32) -> Rig {
    Rig { pivot: tp_pivot(v, fall), focus: vec![v.center, math::lerp(v.eye, v.lying, fall)], mode: ClearMode::Boom, widen: false, box_boom: true }
}

/// 第三人称摇臂支点：站立时在头部上方，倒下后移到躺倒身体上方（收臂 / 抬高都绕着身体，而不是尸体上方的空气）。
pub(super) fn tp_pivot(v: &View, fall: f32) -> V3 {
    let standing = math::add(v.eye, [0.0, 0.25, 0.0]);
    if fall <= 0.0 {
        return standing;
    }
    math::lerp(standing, math::add(v.lying, [0.0, v.radius * 0.9, 0.0]), fall)
}

/// 角色在 t 附近的平滑朝向（±8 tick 三角加权）：转身时镜头提前、平缓地转过去，不跟着单帧朝向抖。
pub(super) fn heading(w: &World, a: usize, t: f64) -> Option<f32> {
    let mut acc = [0.0f32; 3];
    for k in (-8..=8).step_by(2) {
        let Some(s) = w.ix.sample(a, t + k as f64).filter(|s| s.present) else { continue };
        let wgt = 9.0 - (k as f32).abs();
        acc = math::add(acc, math::mul(math::yaw_forward(s.yaw), wgt));
    }
    (math::len(acc) > 1e-3).then(|| math::yaw_of(acc))
}
