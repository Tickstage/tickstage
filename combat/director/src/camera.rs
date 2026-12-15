//! 镜头：世界视图（只读回放）、自动导演分镜、手动机位、遮挡规避、阻尼平滑后的连续机位路径。
//!
//! 机位路径在整段回放的固定网格上一次算好（与输出区间、慢放无关），
//! 因此任意时间片 / 慢放下同一 tick 的机位完全一致，可随机跳转。

use serde::Serialize;

use crate::math::{self, smooth, V3};
use crate::replay::ReplayIndex;
use crate::rig;
use crate::shot::CameraSpec;
use crate::stage::{ray_sphere, Stage};
use crate::visual::{Look, VisualsDoc};

pub const GRID: f64 = 0.25;
/// 第三人称肩位计划提前生效的 tick 数（抵消弹簧平滑的滞后）。
const TP_LEAD: f64 = 6.0;
/// 避障收臂（对数比例每 tick）/ 抬高（格每 tick）的最大速度：推拉提前且平缓，不在一个短镜头里来回呼吸。
const ARM_LN_RATE: f32 = 0.3;
const LIFT_RATE: f32 = 0.15;

mod framing;
pub use framing::{eye_in_solid, foreground_cover, TpOffset, COVER_MAX, NEAR_CLEAR, TP_CANDIDATES};

#[derive(Debug, Clone, Copy)]
pub struct View {
    pub pos: V3,
    pub center: V3,
    pub radius: f32,
    pub eye: V3,
    pub yaw: f32,
    pub alive: bool,
    /// 躺倒时的身体中心（不随存活切换跳变，供第三人称倒地 / 复活过渡用；倒下后与 `center` 相同）。
    pub lying: V3,
}

/// 只读世界：回放 + 外观（决定体型高度）+ 舞台。镜头不依赖渲染结果。
pub struct World<'a> {
    pub ix: &'a ReplayIndex,
    pub looks: &'a [Look],
    pub stage: &'a Stage,
    pub vis: &'a VisualsDoc,
}

impl<'a> World<'a> {
    pub fn view(&self, a: usize, t: f64) -> Option<View> {
        let s = self.ix.sample(a, t)?;
        if !s.present {
            return None;
        }
        let look = &self.looks[a];
        let sc = look.scale;
        let (cy, r) = match look.archetype.as_str() {
            "colossus" => {
                // 体型随阶段变化：取当前阶段的悬浮高度与缩放。
                let (ph, _) = self.ix.phase_of(&self.ix.actors()[a].id, t);
                let pl = look.phases.get((ph as usize).max(1) - 1).or(look.phases.last());
                let hover = pl.and_then(|p| p.hover).unwrap_or(look.hover.max(1.2));
                let k = pl.and_then(|p| p.scale).unwrap_or(1.0);
                ((hover + 3.1) * k, 3.9 * k)
            }
            "sentinel" => (1.0, 1.0),
            "wisp" => (look.hover.max(0.6) + 0.35, 0.7),
            "totem" => (1.5, 1.8),
            _ => (1.0, 1.1),
        };
        let fwd = math::yaw_forward(s.yaw);
        let standing = math::add(s.pos, [0.0, cy * sc, 0.0]);
        // 人形倒地动作把身体中心滑回回放位置、贴着地面；其它体型的取景中心不变。
        let lying = if look.archetype == "humanoid" { math::add(s.pos, [0.0, 0.4, 0.0]) } else { standing };
        let center = if s.alive { standing } else { lying };
        let eye = math::add(math::add(s.pos, [0.0, rig::eye_height(look), 0.0]), math::mul(fwd, 0.3 * sc));
        Some(View { pos: s.pos, center, radius: r * sc, eye, yaw: s.yaw, alive: s.alive, lying })
    }

    /// "主敌"：最大 maxHp 的演员（通用启发式，可被 CameraSpec.actor 覆盖）。
    pub fn principal(&self) -> Option<usize> {
        let mut best: Option<(usize, f64)> = None;
        for f in self.ix.replay.frames.iter().take(1) {
            for st in &f.actors {
                let i = self.ix.actor(&st.id)?;
                if best.is_none_or(|b| st.max_hp > b.1) {
                    best = Some((i, st.max_hp));
                }
            }
        }
        best.map(|b| b.0)
    }

    pub fn team_of(&self, a: usize) -> &str {
        &self.ix.actors()[a].team
    }

    /// 与主敌不同阵营、在场且存活的演员。
    /// 召唤物 / 中途生成的单位（回放演员表带 `owner` 或 `template`，或 role 为 summon）。
    pub fn is_summoned(&self, a: usize) -> bool {
        let d = &self.ix.actors()[a];
        d.extra.contains_key("owner") || d.extra.contains_key("template") || d.role == "summon"
    }

    pub fn party(&self, t: f64) -> Vec<usize> {
        let p = self.principal();
        let pteam = p.map(|i| self.team_of(i).to_string()).unwrap_or_default();
        (0..self.ix.actors().len())
            .filter(|&i| Some(i) != p && self.team_of(i) != pteam && !self.is_summoned(i))
            .filter(|&i| self.view(i, t).is_some_and(|v| v.alive))
            .collect()
    }

    pub fn centroid(&self, list: &[usize], t: f64) -> Option<V3> {
        let vs: Vec<V3> = list.iter().filter_map(|&i| self.view(i, t)).map(|v| v.center).collect();
        if vs.is_empty() {
            return None;
        }
        let mut c = [0.0; 3];
        for v in &vs {
            c = math::add(c, *v);
        }
        Some(math::mul(c, 1.0 / vs.len() as f32))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shot {
    pub kind: String,
    pub start: f64,
    pub end: f64,
    #[serde(skip)]
    pub subjects: Vec<usize>,
    pub subject_ids: Vec<String>,
    #[serde(skip)]
    pub points: Vec<(V3, f32)>,
    #[serde(skip)]
    pub primary: Option<usize>,
    pub azimuth: f32,
    pub pitch: f32,
    pub fov: f32,
    pub dist_scale: f32,
    pub drift: f32,
    pub push: f32,
    pub side: f32,
    pub event: Option<usize>,
    pub reason: String,
    /// 选择方位时的遮挡规避记录。
    pub occlusion: String,
    /// 与上一镜头之间是硬切（false = 平滑推移）。
    pub cut: bool,
    #[serde(skip)]
    pub spec: Option<CameraSpec>,
    /// 地形取景记录（收臂 / 抬高 / 兜底 / 肩位切换），由 [`CameraPath::build`] 填写；无处理时为空。
    #[serde(skip_serializing_if = "String::is_empty")]
    pub clearance: String,
}

#[derive(Debug, Clone, Copy)]
pub struct Cam {
    pub eye: V3,
    pub target: V3,
    pub fov: f32,
}

/// 整段回放的平滑机位路径 + 分镜表。
pub struct CameraPath {
    pub shots: Vec<Shot>,
    pub t0: f64,
    samples: Vec<Cam>,
    /// `cut_after[k]`：样本 k+1 是硬切后的第一个样本（两者之间不插值）。
    cut_after: Vec<bool>,
}

fn dir_from(az: f32, pitch: f32) -> V3 {
    let (sa, ca) = az.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    [sa * cp, sp, ca * cp]
}

/// 让所有主体（中心+半径）落进画面所需的距离。
fn fit_distance(target: V3, dir: V3, pts: &[(V3, f32)], fov: f32, aspect: f32, margin: f32) -> f32 {
    let fwd = math::mul(dir, -1.0);
    let right = math::norm(math::cross(fwd, [0.0, 1.0, 0.0]));
    let up = math::cross(right, fwd);
    let tv = (fov.to_radians() * 0.5).tan() * margin;
    let th = tv * aspect;
    let mut d: f32 = 2.5;
    for &(p, r) in pts {
        let o = math::sub(p, target);
        let along = math::dot(o, fwd);
        let x = math::dot(o, right).abs() + r;
        let y = math::dot(o, up).abs() + r;
        d = d.max(x / th - along).max(y / tv - along).max(r * 1.6 - along);
    }
    d
}

pub struct Planner<'w, 'a> {
    pub w: &'w World<'a>,
    pub aspect: f32,
}

#[derive(Debug, Clone)]
struct Beat {
    tick: f64,
    weight: f32,
    template: String,
    event: usize,
}

impl<'w, 'a> Planner<'w, 'a> {
    fn template_for(&self, ei: usize) -> String {
        let e = &self.w.ix.events()[ei];
        if let Some(t) = self.w.vis.director_shot(e) {
            return t.to_string();
        }
        let p = self.w.principal();
        let by_principal = e.actor.as_deref().and_then(|a| self.w.ix.actor(a)) == p && p.is_some();
        match e.kind.as_str() {
            "telegraph" => "threat",
            "cast" | "channel" | "charge" | "taunt" => {
                if by_principal {
                    "boss"
                } else {
                    "caster"
                }
            }
            "release" | "area" | "hit" | "interrupt" | "shield_break" => "impact",
            "heal" | "shield" | "revive" => "support",
            "phase" => "reveal",
            "summon" | "spawn" => "summon",
            "death" => "fall",
            _ => "group",
        }
        .into()
    }

    fn beats(&self, from: f64, to: f64) -> Vec<Beat> {
        let mut out = Vec::new();
        for (i, e) in self.w.ix.events().iter().enumerate() {
            if e.tick < from || e.tick > to {
                continue;
            }
            let mut w = self.w.vis.weight(e);
            // 召唤物的倒下 / 消失只算次要拍点。
            if matches!(e.kind.as_str(), "death" | "despawn") && e.actor.as_deref().and_then(|a| self.w.ix.actor(a)).is_some_and(|a| self.w.is_summoned(a)) {
                w *= 0.5;
            }
            if w < 0.25 {
                continue;
            }
            out.push(Beat { tick: e.tick, weight: w, template: self.template_for(i), event: i });
        }
        out
    }

    fn lead(t: &str) -> f64 {
        match t {
            "threat" => 6.0,
            "caster" => 5.0,
            "boss" => 6.0,
            "reveal" => 10.0,
            "fall" => 12.0,
            "summon" => 6.0,
            "support" => 6.0,
            "impact" => 10.0,
            _ => 4.0,
        }
    }

    fn hold(&self, b: &Beat) -> f64 {
        let ix = self.w.ix;
        let inst_end = match ix.object_end.get(&b.event) {
            Some(o) => Some(o.tick - b.tick),
            None => ix.instance_of(b.event).and_then(|i| i.end).map(|e| e - b.tick),
        };
        match b.template.as_str() {
            "threat" => inst_end.map(|d| d + 12.0).unwrap_or(46.0).min(64.0),
            "caster" => inst_end.map(|d| d + 14.0).unwrap_or(34.0),
            "boss" => inst_end.map(|d| d + 10.0).unwrap_or(40.0),
            "reveal" => 54.0,
            "fall" => 34.0,
            "summon" => 46.0,
            "support" => 34.0,
            "impact" => 30.0,
            _ => 40.0,
        }
    }

    const MIN_LEN: f64 = 34.0;
    const MAX_LEN: f64 = 90.0;

    /// 自动分镜：先为关键时刻（击倒簇）预留"提前量 + 停留"的镜头，空隙再按拍点贪心。
    pub fn plan_auto(&self, from: f64, to: f64) -> Vec<Shot> {
        self.plan_auto_with(from, to, true)
    }

    /// `keys = false` 退回旧的纯贪心分镜（请求里 `camera.keyMoments: false`）。
    pub fn plan_auto_with(&self, from: f64, to: f64, keys: bool) -> Vec<Shot> {
        let moments: Vec<KeyMoment> = if keys { key_moments(self.w).into_iter().filter(|m| m.end > from && m.start < to).collect() } else { Vec::new() };
        let mut shots = Vec::new();
        let mut side = 1.0f32;
        let mut cursor = from;
        for (mi, m) in moments.iter().enumerate() {
            let mut s = m.start.max(cursor).max(from);
            // 太短的空档不单独成镜：并进关键镜头的提前量 / 停留。
            if s - cursor < 12.0 {
                s = cursor;
            }
            let next = moments.get(mi + 1).map(|n| n.start.max(m.end)).unwrap_or(to);
            let absorb = if mi + 1 == moments.len() { 60.0 } else { 24.0 };
            let mut e = m.end.min(to);
            if next.min(to) - e < absorb {
                e = next.min(to);
            }
            if e <= s {
                continue;
            }
            if s > cursor {
                shots.extend(self.plan_greedy(cursor, s, shots.is_empty(), &mut side));
            }
            side = -side;
            shots.push(self.make_key(m, s, e, side));
            cursor = e;
        }
        if cursor < to - 1.0 {
            shots.extend(self.plan_greedy(cursor, to, shots.is_empty(), &mut side));
        }
        // 相邻同类、同主体的短镜头合并为推移（不切）。
        for i in 1..shots.len() {
            let same = shots[i].kind == shots[i - 1].kind && shots[i].subjects == shots[i - 1].subjects;
            shots[i].cut = !same;
        }
        shots
    }

    /// 区间内按拍点贪心分镜（旧算法）。`establish`：以开场全景起头。
    fn plan_greedy(&self, from: f64, to: f64, establish: bool, side_io: &mut f32) -> Vec<Shot> {
        let beats = self.beats(from, to);
        let mut shots = Vec::new();
        let mut side = *side_io;
        let mut cursor = from;
        if establish {
            let first = beats.first().map(|b| b.tick - Self::lead(&b.template)).unwrap_or(to);
            let est_end = (first).clamp(cursor + Self::MIN_LEN, cursor + 80.0).min(to);
            shots.push(self.make("establish", None, cursor, est_end, side));
            cursor = est_end;
        }
        let mut used = vec![false; beats.len()];
        while cursor < to - 1.0 {
            // 前瞻窗口内挑分最高的拍点。
            let mut best: Option<(usize, f32)> = None;
            for (bi, b) in beats.iter().enumerate() {
                if used[bi] || b.tick + 2.0 < cursor {
                    continue;
                }
                if b.tick > cursor + 60.0 {
                    break;
                }
                let s = b.weight - 0.006 * (b.tick - cursor).max(0.0) as f32;
                if best.is_none_or(|x| s > x.1) {
                    best = Some((bi, s));
                }
            }
            let Some((bi, _)) = best else {
                // 空档：下一拍点之前（或到结尾）放群像。
                let next = beats.iter().enumerate().find(|(i, b)| !used[*i] && b.tick >= cursor).map(|(_, b)| b.tick - Self::lead(&b.template));
                let mut end = next.unwrap_or(to).clamp(cursor + Self::MIN_LEN, cursor + Self::MAX_LEN).min(to);
                // 区间尾巴太短时并进本镜头，不留几 tick 的碎镜头。
                if to - end < 12.0 {
                    end = to;
                }
                side = -side;
                shots.push(self.make("group", None, cursor, end, side));
                cursor = end;
                continue;
            };
            let b = beats[bi].clone();
            // 同一窗口内被覆盖的低权重拍点标记为已用。
            let mut start = (b.tick - Self::lead(&b.template)).max(cursor);
            if start - cursor >= Self::MIN_LEN {
                side = -side;
                shots.push(self.make("group", None, cursor, start, side));
            } else {
                start = cursor;
            }
            let mut end = (b.tick + self.hold(&b)).clamp(start + Self::MIN_LEN, start + Self::MAX_LEN).min(to);
            // 更重要的拍点到来时提前切走（不短于最短镜头）。
            // 镜头内出现"新主体"的重要拍点：满足最短时长后切过去（不让长镜头吞掉别人的高光）。
            let cur = self.make(&b.template, Some(b.event), start, end, side);
            for (oi, o) in beats.iter().enumerate() {
                if oi == bi || used[oi] || o.tick <= b.tick || o.tick >= end {
                    continue;
                }
                let cut_at = o.tick - Self::lead(&o.template);
                // 至少让本拍点的事件本身在画面里演出来再切。
                if cut_at < start + Self::MIN_LEN || cut_at < b.tick + 8.0 {
                    continue;
                }
                let e = &self.w.ix.events()[o.event];
                let who = e.actor.as_deref().and_then(|a| self.w.ix.actor(a));
                let fresh = who.is_some_and(|w| !cur.subjects.contains(&w)) || o.template != b.template;
                if o.weight > b.weight * 1.35 || (fresh && o.weight >= 0.5) {
                    end = cut_at;
                    break;
                }
            }
            for (oi, o) in beats.iter().enumerate() {
                let twin = (o.tick - b.tick).abs() < 1.0 && o.template == b.template;
                if twin || (o.tick >= start && o.tick < end - 8.0 && (o.template == b.template || o.weight <= b.weight)) {
                    used[oi] = true;
                }
            }
            used[bi] = true;
            if to - end < 12.0 {
                end = to;
            }
            if matches!(b.template.as_str(), "impact" | "support" | "caster") {
                side = -side;
            }
            let shot = self.make(&b.template, Some(b.event), start, end, side);
            shots.push(shot);
            cursor = end;
        }
        *side_io = side;
        shots
    }

    /// 关键时刻镜头：同簇受害者与仍在场的来源同时入画，横向机位让双方在画面左右分开。
    fn make_key(&self, m: &KeyMoment, start: f64, end: f64, side: f32) -> Shot {
        let w = self.w;
        let mut subjects: Vec<usize> = m.cast_ix.iter().chain(&m.context_ix).copied().collect();
        let mid = m.tick;
        self.absorb_large(&mut subjects, &[], mid);
        subjects.sort();
        subjects.dedup();
        let at = |a: usize| w.view(a, m.tick).or_else(|| w.view(a, m.tick - 1.0));
        let pts: Vec<(usize, V3)> = m.cast_ix.iter().filter_map(|&a| at(a).map(|v| (a, v.pos))).collect();
        let mut pair: Option<(V3, V3)> = None;
        let mut best = -1.0f32;
        for i in 0..pts.len() {
            for j in i + 1..pts.len() {
                let d = math::dist_xz(pts[i].1, pts[j].1);
                if d > best {
                    best = d;
                    pair = Some((pts[i].1, pts[j].1));
                }
            }
        }
        let victim = m.falls.first().map(|f| f.victim_ix);
        let single = m.falls.len() == 1;
        let base_az = match pair {
            // 垂直于双方连线：两人分处画面左右，因果一目了然。
            Some((a, b)) if best > 1.0 => math::yaw_of(math::sub(b, a)) + 90.0,
            _ => victim.and_then(at).map(|v| v.yaw + 70.0).unwrap_or(0.0),
        };
        let subject_ids = subjects.iter().map(|&i| w.ix.actors()[i].id.clone()).collect();
        let victims: Vec<&str> = m.falls.iter().map(|f| f.victim.as_str()).collect();
        let mut shot = Shot {
            kind: if single { "fall" } else { "multi_fall" }.into(),
            start,
            end,
            subjects,
            subject_ids,
            points: Vec::new(),
            primary: if single { victim } else { None },
            azimuth: math::wrap_deg(base_az),
            pitch: 30.0,
            fov: 46.0,
            dist_scale: 1.0,
            drift: 6.0 * side,
            push: -0.08,
            side,
            event: m.falls.first().map(|f| f.event),
            reason: format!("death:{}@{}", victims.join("+"), m.tick),
            occlusion: String::new(),
            cut: true,
            spec: None,
            clearance: String::new(),
        };
        // 连线两侧各试一次，取遮挡更少的一侧（同分取交替侧）。
        let mut cands = Vec::new();
        for sgn in [side, -side] {
            let mut s2 = shot.clone();
            s2.azimuth = math::wrap_deg(base_az + if pair.is_some() && best > 1.0 { 90.0 - 90.0 * sgn } else { 0.0 });
            s2.side = sgn;
            s2.drift = 6.0 * sgn;
            self.avoid_occlusion(&mut s2);
            let sc = self.occlusion_score(&s2);
            cands.push((sc, s2));
        }
        cands.sort_by(|a, b| (a.0 .0, a.0 .1).partial_cmp(&(b.0 .0, b.0 .1)).unwrap_or(std::cmp::Ordering::Equal));
        shot = cands.swap_remove(0).1;
        shot
    }

    /// 体型很大的演员（Boss）若贴着取景区域，必须整体入画；否则机位可能落进它的身体里。
    fn absorb_large(&self, subjects: &mut Vec<usize>, points: &[(V3, f32)], mid: f64) {
        let w = self.w;
        let mut c = Vec::new();
        for &s in subjects.iter() {
            if let Some(v) = w.view(s, mid) {
                c.push((v.center, v.radius));
            }
        }
        c.extend(points.iter().copied());
        if c.is_empty() {
            return;
        }
        let n = c.len() as f32;
        let ctr = c.iter().fold([0.0; 3], |acc, (p, _)| math::add(acc, math::mul(*p, 1.0 / n)));
        let rad = c.iter().map(|(p, r)| math::dist(*p, ctr) + r).fold(0.0, f32::max);
        for a in 0..w.ix.actors().len() {
            if let Some(v) = w.view(a, mid) {
                if v.radius > 2.0 && !subjects.contains(&a) && math::dist(v.center, ctr) < rad + v.radius * 0.5 {
                    subjects.push(a);
                }
            }
        }
    }

    /// 单一手动机位覆盖整段。
    pub fn plan_manual(&self, spec: &CameraSpec, from: f64, to: f64) -> Shot {
        let mut s = self.make("manual", None, from, to, 1.0);
        s.kind = spec.mode.clone();
        s.reason = format!("manual:{}", spec.mode);
        s.spec = Some(spec.clone());
        if let Some(a) = spec.actor.as_deref().and_then(|a| self.w.ix.actor(a)) {
            s.subjects = vec![a];
            s.primary = Some(a);
            s.subject_ids = vec![self.w.ix.actors()[a].id.clone()];
        }
        s
    }

    fn make(&self, kind: &str, event: Option<usize>, start: f64, end: f64, side: f32) -> Shot {
        let w = self.w;
        let ix = w.ix;
        let boss = w.principal();
        let mid = (start + end) * 0.5;
        let mut subjects: Vec<usize> = Vec::new();
        let mut points: Vec<(V3, f32)> = Vec::new();
        let mut primary = None;
        let e = event.map(|i| &ix.events()[i]);
        let actor = e.and_then(|e| e.actor.as_deref()).and_then(|a| ix.actor(a));
        let target = e.and_then(|e| e.target.as_deref()).and_then(|a| ix.actor(a));
        let (mut az_rel, mut pitch, mut dist_scale, mut drift, mut push, mut fov) = (30.0f32, 28.0f32, 1.0f32, 10.0f32, 0.0f32, 50.0f32);
        let party = w.party(start);
        match kind {
            "establish" | "group" => {
                subjects.extend(party.iter().copied());
                subjects.extend(boss);
                // 小队全灭后的余波：倒下的角色仍是画面主体，不能只剩一个角落里的主敌。
                if party.is_empty() {
                    subjects.extend((0..ix.actors().len()).filter(|&a| !w.is_summoned(a) && w.view(a, start).is_some()));
                }
                az_rel = if kind == "establish" { 28.0 } else { 55.0 } * side;
                pitch = if kind == "establish" { 32.0 } else { 24.0 };
                drift = 18.0 * side;
                push = -0.08;
                dist_scale = 1.0;
                fov = 48.0;
            }
            "threat" => {
                let e = e.unwrap();
                let p0 = ix.event_anchor(e, e.tick).unwrap_or(w.stage.center());
                let fwd = math::yaw_forward(ix.event_yaw(e).unwrap_or(0.0));
                let r = e.radius.unwrap_or(2.0) as f32;
                // 取景圆：rect/line 从 pos 沿方向延伸，sector 偏向开口方向；超大的环只框住内圈附近（再大的人物会太小）。
                let (p, r) = match e.text("shape") {
                    Some("line" | "rect") => {
                        let half = e.num("length").unwrap_or(8.0) as f32 * 0.5;
                        (math::add(p0, math::mul(fwd, half)), half)
                    }
                    Some("sector" | "cone") => (math::add(p0, math::mul(fwd, r * 0.45)), r * 0.7),
                    _ => (p0, r),
                };
                let r = r.min(7.5);
                points.push((p, r));
                subjects.extend(actor);
                for a in 0..ix.actors().len() {
                    if let Some(v) = w.view(a, mid) {
                        let near = if party.contains(&a) { r + 2.5 } else { r.max(v.radius) };
                        if v.alive && math::dist_xz(v.pos, p) < near {
                            subjects.push(a);
                        }
                    }
                }
                az_rel = 150.0 + 30.0 * side;
                pitch = 40.0;
                fov = 50.0;
                drift = 8.0 * side;
            }
            "caster" => {
                subjects.extend(actor);
                subjects.extend(target);
                primary = actor;
                az_rel = 0.0;
                pitch = 12.0;
                fov = 52.0;
            }
            "boss" => {
                subjects.extend(actor);
                subjects.extend(target);
                primary = actor;
                az_rel = 35.0 * side;
                pitch = 6.0;
                fov = 50.0;
                drift = 10.0 * side;
            }
            "impact" => {
                let pos = e.and_then(|e| e.pos);
                if target.is_none() && pos.is_some() {
                    // 落点型释放：以落点为主，带上落点附近的人（含站在落点里的施法者）。
                    let p = math::f3(pos.unwrap());
                    let r = e.and_then(|e| e.radius).unwrap_or(1.5) as f32;
                    points.push((p, r));
                    for a in 0..ix.actors().len() {
                        if w.view(a, mid).is_some_and(|v| math::dist_xz(v.pos, p) < r + 2.0 + if v.radius > 2.0 { v.radius * 0.6 } else { 0.0 }) {
                            subjects.push(a);
                        }
                    }
                } else {
                    subjects.extend(target.or(actor));
                    if target.is_some() {
                        subjects.extend(actor);
                    }
                    primary = target.or(actor);
                    if let Some(p) = pos {
                        points.push((math::f3(p), e.and_then(|e| e.radius).unwrap_or(1.5) as f32));
                    }
                }
                az_rel = 90.0 * side;
                pitch = 16.0;
                dist_scale = 0.95;
                fov = 46.0;
                push = -0.1;
            }
            "support" => {
                subjects.extend(target);
                subjects.extend(actor);
                primary = target;
                az_rel = 80.0 * side;
                pitch = 18.0;
                fov = 46.0;
            }
            "reveal" => {
                subjects.extend(actor.or(boss));
                primary = actor.or(boss);
                az_rel = 20.0 * side;
                pitch = -4.0;
                dist_scale = 1.05;
                drift = 26.0 * side;
                push = -0.18;
                fov = 54.0;
            }
            "summon" => {
                let e0 = e.unwrap();
                subjects.extend(actor);
                let owner_of = |x: &crate::replay::Event| x.extra.get("owner").and_then(|o| o.as_str()).map(str::to_string);
                let owner = owner_of(e0).and_then(|o| ix.actor(&o));
                subjects.extend(owner);
                primary = owner.or(actor);
                // 同一批召唤（同类事件、同召唤者、8 tick 内）全部是主体，不只第一只。
                for x in ix.events() {
                    if x.kind == e0.kind && (x.tick - e0.tick).abs() < 8.0 && owner_of(x) == owner_of(e0) {
                        if let Some(p) = ix.event_anchor(x, x.tick) {
                            points.push((math::add(p, [0.0, 0.8, 0.0]), 1.4));
                        }
                        subjects.extend(x.actor.as_deref().and_then(|a| ix.actor(a)));
                    }
                }
                az_rel = 150.0 + 25.0 * side;
                pitch = 26.0;
                fov = 50.0;
                // 召唤物登场后会四散移动：留出余量，免得几 tick 后出框。
                dist_scale = 1.2;
            }
            "fall" => {
                subjects.extend(actor);
                primary = actor;
                az_rel = 70.0 * side;
                pitch = 32.0;
                dist_scale = 1.0;
                push = -0.2;
                fov = 44.0;
            }
            _ => {
                subjects.extend(party.iter().copied());
                subjects.extend(boss);
            }
        }
        if kind != "establish" && kind != "group" {
            self.absorb_large(&mut subjects, &points, mid);
        }
        subjects.sort();
        subjects.dedup();
        if subjects.is_empty() && points.is_empty() {
            subjects.extend(boss);
        }
        // 方位以"主敌 → 小队"轴为参考（0° = 站在小队一侧看向主敌）。
        let boss_c = boss.and_then(|b| w.view(b, start)).map(|v| v.center).unwrap_or(w.stage.center());
        let party_c = w.centroid(&party, start).unwrap_or(math::add(boss_c, [0.0, 0.0, 10.0]));
        let axis = math::yaw_of(math::sub(party_c, boss_c));
        let mut az = axis + az_rel;
        if kind == "reveal" || kind == "boss" {
            if let Some(v) = primary.and_then(|p| w.view(p, start)) {
                az = v.yaw + az_rel;
            }
        }
        if kind == "impact" || kind == "support" {
            if let (Some(a), Some(b)) = (actor.and_then(|a| w.view(a, start)), target.and_then(|b| w.view(b, start))) {
                az = math::yaw_of(math::sub(b.pos, a.pos)) + az_rel;
            }
        }
        if kind == "fall" {
            if let Some(v) = primary.and_then(|p| w.view(p, start)) {
                az = v.yaw + az_rel;
            }
        }
        let subject_ids = subjects.iter().map(|&i| ix.actors()[i].id.clone()).collect();
        let mut shot = Shot {
            kind: kind.into(),
            start,
            end,
            subjects,
            subject_ids,
            points,
            primary,
            azimuth: math::wrap_deg(az),
            pitch,
            fov,
            dist_scale,
            drift,
            push,
            side,
            event,
            reason: e.map(|e| format!("{}:{}@{}", e.kind, e.ability.as_deref().or(e.actor.as_deref()).unwrap_or("-"), e.tick)).unwrap_or_else(|| kind.to_string()),
            occlusion: String::new(),
            cut: true,
            spec: None,
            clearance: String::new(),
        };
        if kind != "caster" {
            self.avoid_occlusion(&mut shot);
        }
        shot
    }

    fn occlusion_score(&self, shot: &Shot) -> (u32, f32) {
        let mut blocked = 0u32;
        let mut tests = 0u32;
        let mut low = 0.0f32;
        for k in [0.05, 0.3, 0.55, 0.8, 0.98] {
            let t = shot.start + (shot.end - shot.start) * k;
            let cam = raw_camera(self.w, shot, t, self.aspect);
            let ground = self.w.stage.ground_y(cam.eye[0], cam.eye[2]);
            if cam.eye[1] < ground + 0.5 {
                low += ground + 0.5 - cam.eye[1];
            }
            for &s in &shot.subjects {
                if let Some(v) = subject_view(self.w, shot, s, t) {
                    tests += 1;
                    let top = math::add(v.center, [0.0, v.radius * 0.45, 0.0]);
                    // 召唤镜头里召唤物个头小，被同为主体的召唤者挡住也算遮挡。
                    let solo = [s];
                    let skip: &[usize] = if shot.kind == "summon" && self.w.is_summoned(s) { &solo } else { &shot.subjects };
                    if occluded_by_world(self.w, cam.eye, v.center, skip, t) || occluded_by_world(self.w, cam.eye, top, skip, t) {
                        blocked += 1;
                    }
                }
            }
            for &(p, _) in &shot.points {
                tests += 1;
                if self.w.stage.occluded(cam.eye, p, 0.8).is_some() {
                    blocked += 1;
                }
            }
            blocked += foreground_clutter(self.w, &cam, &shot.subjects, t, self.aspect);
            blocked += primary_overlap(self.w, &cam, shot.primary, t, self.aspect);
        }
        let _ = tests;
        (blocked, low)
    }

    fn avoid_occlusion(&self, shot: &mut Shot) {
        let base_az = shot.azimuth;
        let base_pitch = shot.pitch;
        let (b0, l0) = self.occlusion_score(shot);
        if b0 == 0 && l0 == 0.0 {
            shot.occlusion = "clear".into();
            return;
        }
        let mut best = (b0, l0, 0.0f32, 0.0f32);
        'search: for dp in [0.0f32, 12.0, 24.0] {
            for da in [0.0f32, 20.0, -20.0, 40.0, -40.0, 65.0, -65.0, 95.0, -95.0] {
                if dp == 0.0 && da == 0.0 {
                    continue;
                }
                shot.azimuth = math::wrap_deg(base_az + da * shot.side);
                shot.pitch = (base_pitch + dp).min(70.0);
                let (b, l) = self.occlusion_score(shot);
                if (b, l) < (best.0, best.1) {
                    best = (b, l, da, dp);
                }
                if b == 0 && l == 0.0 {
                    break 'search;
                }
            }
        }
        shot.azimuth = math::wrap_deg(base_az + best.2 * shot.side);
        shot.pitch = (base_pitch + best.3).min(70.0);
        shot.occlusion = format!("blocked {b0}→{} (Δaz {:+}°, Δpitch {:+}°)", best.0, best.2, best.3);
    }
}

/// 主角在画面上被更靠近镜头的其他演员压住（屏幕空间圆重叠）。
pub fn primary_overlap(w: &World, cam: &Cam, primary: Option<usize>, t: f64, aspect: f32) -> u32 {
    let Some(p) = primary.and_then(|p| w.view(p, t).map(|v| (p, v))) else { return 0 };
    let proj = |c: V3, r: f32| -> Option<(f32, f32, f32, f32)> {
        let f = math::norm(math::sub(cam.target, cam.eye));
        let rr = math::norm(math::cross(f, [0.0, 1.0, 0.0]));
        let u = math::cross(rr, f);
        let o = math::sub(c, cam.eye);
        let z = math::dot(o, f);
        let tv = (cam.fov.to_radians() * 0.5).tan();
        (z > 0.1).then(|| (math::dot(o, rr) / (z * tv), math::dot(o, u) / (z * tv), r / (z * tv), z))
    };
    let Some((px, py, pr, pz)) = proj(p.1.center, p.1.radius * 0.7) else { return 0 };
    let mut n = 0;
    for a in 0..w.ix.actors().len() {
        if a == p.0 {
            continue;
        }
        let Some(v) = w.view(a, t) else { continue };
        if let Some((x, y, r, z)) = proj(v.center, v.radius * 0.7) {
            let _ = aspect;
            if z < pz - 0.5 && ((x - px).powi(2) + (y - py).powi(2)).sqrt() < (r + pr) * 0.85 {
                n += 2;
            }
        }
    }
    n
}

/// 镜头前景里"抢戏"的非主体：离镜头很近且落在画面内的演员与晶簇。
pub fn foreground_clutter(w: &World, cam: &Cam, subjects: &[usize], t: f64, aspect: f32) -> u32 {
    let focus = math::dist(cam.eye, cam.target);
    let mut n = 0;
    let center = |p: V3| -> Option<(f32, f32, f32)> {
        let f = math::norm(math::sub(cam.target, cam.eye));
        let rr = math::norm(math::cross(f, [0.0, 1.0, 0.0]));
        let u = math::cross(rr, f);
        let o = math::sub(p, cam.eye);
        let z = math::dot(o, f);
        let tv = (cam.fov.to_radians() * 0.5).tan();
        (z > 0.1).then(|| (math::dot(o, rr) / (z * tv * aspect), math::dot(o, u) / (z * tv), z))
    };
    let nearest_subject = subjects.iter().filter_map(|&s| w.view(s, t)).map(|v| math::dist(cam.eye, v.center)).fold(f32::MAX, f32::min);
    let inside = |p: V3, r: f32| -> bool {
        let f = math::norm(math::sub(cam.target, cam.eye));
        let rr = math::norm(math::cross(f, [0.0, 1.0, 0.0]));
        let u = math::cross(rr, f);
        let o = math::sub(p, cam.eye);
        let z = math::dot(o, f);
        if z <= 0.1 {
            return false;
        }
        let tv = (cam.fov.to_radians() * 0.5).tan();
        let x = (math::dot(o, rr).abs() - r) / (z * tv * aspect);
        let y = (math::dot(o, u).abs() - r) / (z * tv);
        x < 0.95 && y < 0.95
    };
    for a in 0..w.ix.actors().len() {
        if subjects.contains(&a) {
            continue;
        }
        if let Some(v) = w.view(a, t).filter(|v| v.alive) {
            let d = math::dist(cam.eye, v.center);
            if d < (focus * 0.45).max(v.radius * 2.2) && inside(v.center, v.radius) {
                n += 1;
            } else if d < nearest_subject - 1.0 {
                // 比主体更靠近镜头、又处在画面中部的路人：抢画面。
                if let Some((x, y, _)) = center(v.center) {
                    if x.abs() < 0.55 && y.abs() < 0.75 {
                        n += 1;
                    }
                }
            }
        }
    }
    for c in &w.stage.crystals {
        let p = [c.at[0], c.at[1] + c.height * 0.5, c.at[2]];
        if math::dist(cam.eye, p) < focus * 0.35 && inside(p, c.height * 0.5) {
            n += 1;
        }
    }
    // 地形盒体（墙、柱）：前景比例超过阈值算一次抢画面。
    if !w.stage.boxes.is_empty() {
        let pts: Vec<V3> = subjects.iter().filter_map(|&s| w.view(s, t)).map(|v| v.center).collect();
        if foreground_cover(w.stage, cam.eye, cam.target, cam.fov, aspect, &pts) > COVER_MAX {
            n += 1;
        }
    }
    n
}

/// 视线 eye→p 是否被地形或非主体的大型演员挡住。
pub fn occluded_by_world(w: &World, eye: V3, p: V3, subjects: &[usize], t: f64) -> bool {
    if w.stage.occluded(eye, p, 0.9).is_some() {
        return true;
    }
    for a in 0..w.ix.actors().len() {
        if subjects.contains(&a) {
            continue;
        }
        // 倒地的演员贴着地面，不算遮挡。
        if let Some(v) = w.view(a, t).filter(|v| v.alive) {
            let r = if v.radius > 1.5 { v.radius * 0.7 } else { v.radius * 0.9 };
            if let Some(k) = ray_sphere(eye, p, v.center, r) {
                if k < 0.9 {
                    return true;
                }
            }
            // 演员贴脸（离镜头太近）同样视为遮挡。
            if math::dist(eye, v.center) < v.radius + 1.2 {
                return true;
            }
        }
    }
    false
}

/// 单镜头在 `t` 的原始（未平滑）机位。
pub fn raw_camera(w: &World, shot: &Shot, t: f64, aspect: f32) -> Cam {
    raw_camera_tp(w, shot, t, aspect, None)
}

fn raw_camera_tp(w: &World, shot: &Shot, t: f64, aspect: f32, tp: Option<TpOffset>) -> Cam {
    let k = if shot.end > shot.start { ((t - shot.start) / (shot.end - shot.start)).clamp(0.0, 1.0) as f32 } else { 0.0 };
    if let Some(spec) = &shot.spec {
        if let (Some(off), "third_person") = (tp, spec.mode.as_str()) {
            if let Some((a, v)) = spec.actor.as_deref().and_then(|a| w.ix.actor(a)).and_then(|a| w.view(a, t).map(|v| (a, v))) {
                return third_person_cam(w, spec, a, &v, t, off);
            }
        }
        return manual_camera(w, spec, t, aspect);
    }
    if shot.kind == "caster" {
        if let Some(c) = over_shoulder(w, shot, t) {
            return c;
        }
    }
    let mut pts: Vec<(V3, f32)> = Vec::new();
    let mut weights = Vec::new();
    for &s in &shot.subjects {
        if let Some(v) = subject_view(w, shot, s, t) {
            pts.push((v.center, v.radius));
            weights.push(if Some(s) == shot.primary { 2.0 } else { 1.0 });
        }
    }
    for &(p, r) in &shot.points {
        pts.push((p, r));
        weights.push(1.5);
    }
    if pts.is_empty() {
        let c = w.stage.center();
        return Cam { eye: math::add(c, [0.0, 14.0, 18.0]), target: c, fov: 50.0 };
    }
    let total: f32 = weights.iter().sum();
    let mut target = [0.0; 3];
    for (i, (p, _)) in pts.iter().enumerate() {
        target = math::add(target, math::mul(*p, weights[i] / total));
    }
    let az = shot.azimuth + shot.drift * smooth(k);
    let dir = dir_from(az, shot.pitch);
    let d = fit_distance(target, dir, &pts, shot.fov, aspect, 0.82) * shot.dist_scale * (1.0 + shot.push * smooth(k));
    let min_d = if matches!(shot.kind.as_str(), "fall" | "multi_fall") { 6.0 } else { 4.5 };
    let d = d.clamp(min_d, 48.0);
    let mut eye = math::add(target, math::mul(dir, d));
    let gy = w.stage.ground_y(eye[0], eye[2]) + 0.7;
    eye[1] = eye[1].max(gy);
    Cam { eye, target, fov: shot.fov }
}

/// 取景用的主体视图：镜头内稍后才登场的主体（召唤物）提前按登场位置取景，免得登场瞬间被裁。
fn subject_view(w: &World, shot: &Shot, s: usize, t: f64) -> Option<View> {
    w.view(s, t).or_else(|| {
        let first = w.ix.first_tick(s)?;
        (t < first && first <= shot.end).then(|| w.view(s, first)).flatten()
    })
}

/// 过肩：施法者身后偏侧，看向目标。
fn over_shoulder(w: &World, shot: &Shot, t: f64) -> Option<Cam> {
    let caster = w.view(shot.primary?, t)?;
    let tgt = shot.subjects.iter().find(|&&s| Some(s) != shot.primary).and_then(|&s| w.view(s, t));
    let look_at = tgt.map(|v| v.center).unwrap_or(math::add(caster.center, math::mul(math::yaw_forward(caster.yaw), 6.0)));
    let fwd = math::norm([look_at[0] - caster.pos[0], 0.0, look_at[2] - caster.pos[2]]);
    let right = math::cross(fwd, [0.0, 1.0, 0.0]);
    let span = math::dist(caster.center, look_at);
    let back = 3.2 + span * 0.08;
    let eye = math::add(math::add(math::add(caster.pos, [0.0, 2.6 + span * 0.04, 0.0]), math::mul(fwd, -back)), math::mul(right, 1.3 * shot.side));
    let target = math::lerp(caster.center, look_at, 0.62);
    Some(Cam { eye, target, fov: shot.fov.max(48.0) + (span / 2.0).min(10.0) })
}

pub fn manual_camera(w: &World, spec: &CameraSpec, t: f64, aspect: f32) -> Cam {
    let actor = spec.actor.as_deref().and_then(|a| w.ix.actor(a));
    let v = actor.and_then(|a| w.view(a, t));
    let fov = spec.fov;
    match spec.mode.as_str() {
        "first_person" => {
            let Some(v) = v else { return overview(w, spec, t, aspect) };
            let fp = first_person_view(w, spec, t).unwrap_or(FpView { eye: v.eye, pushed: 0.0, degraded: false });
            if fp.degraded {
                // 降级段是第一人称里短暂换到过肩：始终用站立肩位（倒下后也不切到俯看身体，否则会和第一人称视点来回跳）。
                let tp = CameraSpec { mode: "third_person".into(), fov: None, ..spec.clone() };
                return third_person_cam_at(w, &tp, actor.unwrap(), &v, t, TpOffset::BASE, 0.0);
            }
            let fwd = math::yaw_forward(v.yaw);
            let eye = fp.eye;
            // 施法期间视线略微指向目标。
            let aim = aim_point(w, actor.unwrap(), t).unwrap_or(math::add(eye, math::add(math::mul(fwd, 8.0), [0.0, -0.6, 0.0])));
            let mut dir = math::norm(math::sub(aim, eye));
            let flat = math::norm([dir[0], 0.0, dir[2]]);
            if math::dot(flat, fwd) < 0.2 {
                dir = math::norm(math::add(fwd, [0.0, -0.08, 0.0]));
            }
            Cam { eye, target: math::add(eye, math::mul(dir, 6.0)), fov: fov.unwrap_or(72.0) }
        }
        "third_person" => {
            let Some(v) = v else { return overview(w, spec, t, aspect) };
            third_person_cam(w, spec, actor.unwrap(), &v, t, TpOffset::BASE)
        }
        "follow" => {
            let Some(v) = v else { return overview(w, spec, t, aspect) };
            let fwd = math::yaw_forward(framing::heading(w, actor.unwrap(), t).unwrap_or(v.yaw));
            // 跟随：人物在前景，同时把它正在对付的目标（回放帧里的 target）带进画面。
            let foe = v_target(w, actor.unwrap(), t).filter(|f| math::dist(f.center, v.center) < 18.0);
            let big = foe.map(|f| f.radius).unwrap_or(0.0).max(v.radius);
            let dist = spec.distance.unwrap_or(7.5) * (big / 1.1).max(1.0).sqrt();
            let eye = math::add(math::add(v.center, math::mul(fwd, -dist)), [0.0, spec.height.unwrap_or(3.4), 0.0]);
            let target = match foe {
                Some(f) => math::lerp(v.center, f.center, 0.4),
                None => math::add(v.center, math::mul(fwd, 1.5)),
            };
            Cam { eye, target, fov: fov.unwrap_or(55.0) }
        }
        "orbit" => {
            let center = v.map(|v| v.center).or(spec.target).unwrap_or(w.stage.center());
            let az = spec.yaw.unwrap_or(0.0) + spec.orbit_speed.unwrap_or(12.0) * (t / w.ix.tick_rate()) as f32;
            let dir = dir_from(az, spec.height.unwrap_or(22.0));
            let d = spec.distance.unwrap_or(9.0) * v.map(|v| (v.radius / 1.1).max(1.0).sqrt()).unwrap_or(1.0);
            Cam { eye: math::add(center, math::mul(dir, d)), target: center, fov: fov.unwrap_or(50.0) }
        }
        "fixed" => {
            let target = v.map(|v| v.center).or(spec.target).unwrap_or(w.stage.center());
            Cam { eye: spec.eye.unwrap_or(math::add(target, [0.0, 10.0, 16.0])), target, fov: fov.unwrap_or(50.0) }
        }
        _ => overview(w, spec, t, aspect),
    }
}

/// 过肩第三人称。朝向取 ±8 tick 平滑朝向；`off` 选择肩位（见 [`TP_CANDIDATES`]）。
/// 角色倒下后（[`framing::fallen`]）平滑过渡到绕躺倒身体的机位（[`TpOffset::down`]，默认斜后方俯看），
/// 注视点从站立眼高前方 6 格移到身体上，身体保持在画面中部，而不是落出画面下沿。
fn third_person_cam(w: &World, spec: &CameraSpec, me: usize, v: &View, t: f64, off: TpOffset) -> Cam {
    third_person_cam_at(w, spec, me, v, t, off, framing::fallen(w, me, t))
}

/// [`third_person_cam`]，倒地权重由调用方给出。
fn third_person_cam_at(w: &World, spec: &CameraSpec, me: usize, v: &View, t: f64, off: TpOffset, fall: f32) -> Cam {
    let fwd = math::yaw_forward(framing::heading(w, me, t).unwrap_or(v.yaw));
    let right = math::cross(fwd, [0.0, 1.0, 0.0]);
    let side = spec.side.unwrap_or(0.85) * off.side;
    let dist = spec.distance.unwrap_or(3.8) * (v.radius / 1.1).max(1.0) * off.dist;
    let height = spec.height.unwrap_or(0.6);
    let mut eye = math::add(math::add(math::add(v.eye, [0.0, height + off.lift, 0.0]), math::mul(fwd, -dist)), math::mul(right, side));
    let mut target = math::add(math::add(v.eye, math::mul(fwd, 6.0)), math::mul(right, side * 0.4));
    if fall > 0.0 {
        // 倒下：按候选的方位摆角与俯角绕躺倒的身体取景（仍以角色朝向为参照，左右肩随 `side` 的符号），注视身体中心略偏前方。
        let (swing, elev) = off.down;
        let swing = (swing * spec.side.unwrap_or(0.85).signum()).to_radians();
        let elev = elev.to_radians();
        let range = spec.distance.unwrap_or(3.8) * (v.radius / 1.1).max(1.0) * 1.1;
        let back = math::add(math::mul(fwd, -swing.cos()), math::mul(right, swing.sin()));
        let dir = math::add(math::mul(back, elev.cos()), [0.0, elev.sin(), 0.0]);
        let down_eye = math::add(v.lying, math::mul(dir, range));
        let down_target = math::add(v.lying, math::mul(fwd, v.radius * 0.4));
        eye = math::lerp(eye, down_eye, fall);
        target = math::lerp(target, down_target, fall);
    }
    let eye = if spec.fp_intrusion.as_deref() == Some("off") { eye } else { clear_eye(w, me, eye, math::mul(fwd, -1.0), t) };
    Cam { eye, target, fov: spec.fov.unwrap_or(60.0) }
}

fn overview(w: &World, spec: &CameraSpec, t: f64, aspect: f32) -> Cam {
    let all: Vec<usize> = (0..w.ix.actors().len()).filter(|&i| w.view(i, t).is_some_and(|v| v.alive)).collect();
    let pts: Vec<(V3, f32)> = all.iter().filter_map(|&i| w.view(i, t)).map(|v| (v.center, v.radius)).collect();
    let target = if pts.is_empty() {
        w.stage.center()
    } else {
        let mut c = [0.0; 3];
        for (p, _) in &pts {
            c = math::add(c, *p);
        }
        math::mul(c, 1.0 / pts.len() as f32)
    };
    let az = spec.yaw.unwrap_or(20.0) + spec.orbit_speed.unwrap_or(2.5) * (t / w.ix.tick_rate()) as f32;
    let pitch = spec.height.unwrap_or(42.0);
    let dir = dir_from(az, pitch);
    let fov = spec.fov.unwrap_or(48.0);
    let d = (fit_distance(target, dir, &pts, fov, aspect, 0.78) * 1.08).max(spec.distance.unwrap_or(16.0));
    Cam { eye: math::add(target, math::mul(dir, d)), target, fov }
}

/// 回放帧里记录的当前目标（合同字段 `target`，可选）。
fn v_target(w: &World, actor: usize, t: f64) -> Option<View> {
    let s = w.ix.sample(actor, t)?;
    let id = s.extra.get("target")?.as_str()?;
    w.ix.actor(id).filter(|&i| i != actor).and_then(|i| w.view(i, t))
}

/// 施法中的瞄准点：该演员正在进行的技能实例的目标/落点。
fn aim_point(w: &World, actor: usize, t: f64) -> Option<V3> {
    let id = &w.ix.actors()[actor].id;
    let inst = w.ix.instances.iter().rev().find(|i| &i.actor == id && i.start <= t && i.end.unwrap_or(i.start + 20.0) + 6.0 >= t)?;
    for &ei in &inst.events {
        let e = &w.ix.events()[ei];
        if let Some(tg) = e.target.as_deref().and_then(|a| w.ix.actor(a)) {
            return w.view(tg, t).map(|v| v.center);
        }
        if let Some(p) = e.pos {
            return Some(math::f3(p));
        }
    }
    None
}

impl CameraPath {
    /// 在 [t0, t1] 上按分镜求原始机位，做地形取景（见 `framing`）与临界阻尼平滑（切镜处重置）。
    pub fn build(w: &World, mut shots: Vec<Shot>, t0: f64, t1: f64, aspect: f32, stiffness: f32) -> CameraPath {
        let n = ((t1 - t0) / GRID).ceil() as usize + 2;
        let dt = (GRID / w.ix.tick_rate()) as f32;
        // 1) 每个样本所属镜头。
        let mut seg = Vec::with_capacity(n);
        let mut si = 0usize;
        for k in 0..n {
            let t = t0 + k as f64 * GRID;
            while si + 1 < shots.len() && t >= shots[si + 1].start {
                si += 1;
            }
            seg.push(si);
        }
        // 2) 第三人称：整段肩位 DP。
        let mut tp_plan: Vec<Option<(f64, Vec<u8>)>> = vec![None; shots.len()];
        for (i, sh) in shots.iter().enumerate() {
            if let Some(spec) = sh.spec.as_ref().filter(|s| s.mode == "third_person") {
                let (a, b) = (sh.start.max(t0), sh.end.min(t1 + GRID));
                tp_plan[i] = Some(framing::plan_third_person(w, spec, a, b, aspect));
            }
        }
        let tp_at = |i: usize, t: f64| -> Option<TpOffset> {
            let (start, plan) = tp_plan[i].as_ref()?;
            let j = ((t - start).round().max(0.0) as usize).min(plan.len().saturating_sub(1));
            plan.get(j).map(|&c| TP_CANDIDATES[c as usize].0)
        };
        // 3) 原始机位 + 支点；每 tick 求一次期望收臂 / 抬高（其余样本取相邻两次的保守值）。
        let mut raws = Vec::with_capacity(n);
        let mut rigs = Vec::with_capacity(n);
        for k in 0..n {
            let t = t0 + k as f64 * GRID;
            let raw = raw_camera_tp(w, &shots[seg[k]], t, aspect, tp_at(seg[k], t + TP_LEAD));
            rigs.push(framing::rig_of(w, &shots[seg[k]], t, &raw));
            raws.push(raw);
        }
        const STRIDE: usize = 4;
        let mut frac = vec![1.0f32; n];
        let mut lift = vec![0.0f32; n];
        let mut solved: Vec<Option<(f32, f32)>> = vec![None; n];
        for k in 0..n {
            if k % STRIDE == 0 || k + 1 == n || (k > 0 && seg[k] != seg[k - 1]) || (k + 1 < n && seg[k] != seg[k + 1]) {
                solved[k] = Some(framing::solve(w.stage, &raws[k], &rigs[k], aspect));
            }
        }
        for k in 0..n {
            if let Some((f, l)) = solved[k] {
                (frac[k], lift[k]) = (f, l);
                continue;
            }
            let prev = (0..k).rev().take(STRIDE).find(|&j| seg[j] == seg[k] && solved[j].is_some()).and_then(|j| solved[j]);
            let next = (k + 1..n).take(STRIDE).find(|&j| seg[j] == seg[k] && solved[j].is_some()).and_then(|j| solved[j]);
            for (f, l) in prev.into_iter().chain(next) {
                frac[k] = frac[k].min(f);
                lift[k] = lift[k].max(l);
            }
        }
        let per_tick = (1.0 / GRID) as usize;
        let (mut frac, mut lift) = framing::filter(&frac, &lift, &seg, 6 * per_tick, 10 * per_tick, 4 * per_tick);
        framing::rate_limit(&mut frac, &mut lift, &seg, ARM_LN_RATE * GRID as f32, &vec![LIFT_RATE * GRID as f32; n]);
        // 4) 应用 → 弹簧平滑（盒体约束反馈进弹簧）→ 不钻地。
        let mut stats = vec![(0usize, 0usize, 1.0f32, 0.0f32, 0usize); shots.len()];
        let run = |squeeze: &[f32], constrain: bool, stats: &mut Vec<(usize, usize, f32, f32, usize)>| -> Vec<Cam> {
            let mut samples = Vec::with_capacity(n);
            let mut state: Option<(Cam, V3, V3)> = None;
            let mut cur_shot = usize::MAX;
            for k in 0..n {
                let si = seg[k];
                let shot = &shots[si];
                let rig = &rigs[k];
                let mut raw = raws[k];
                let st = &mut stats[si];
                st.0 += 1;
                if frac[k] < 0.999 || lift[k] > 0.001 || squeeze[k] < 0.999 {
                    raw.eye = framing::desired_eye(&raw, rig, frac[k], lift[k], squeeze[k]);
                    if rig.widen && frac[k] < 0.999 {
                        let tv = (raw.fov.to_radians() * 0.5).tan() / frac[k].max(0.2);
                        raw.fov = (2.0 * tv.atan().to_degrees()).clamp(raw.fov, raw.fov.max(78.0));
                    }
                    // 注视点在主体前方的机位（过肩、跟随）：收臂 / 抬高越多，注视点越往主体回拉，主体不掉出画面。
                    if let Some(&f0) = rig.focus.first().filter(|_| math::dist(raw.target, rig.pivot) > 0.5) {
                        let k2 = ((1.0 - frac[k] * squeeze[k]) * 0.8 + lift[k] / 2.4 * 0.5).clamp(0.0, 0.75);
                        raw.target = math::lerp(raw.target, f0, k2);
                    }
                    st.1 += 1;
                    st.2 = st.2.min(frac[k] * squeeze[k]);
                    st.3 = st.3.max(lift[k]);
                }
                let first_person = shot.spec.as_ref().is_some_and(|s| s.mode == "first_person");
                let omega = shot.spec.as_ref().and_then(|s| s.stiffness).unwrap_or(if first_person { 14.0 } else { stiffness });
                let reset = state.is_none() || (si != cur_shot && shot.cut);
                cur_shot = si;
                let cam = if reset {
                    let mut c = raw;
                    if constrain {
                        c.eye = framing::project(w.stage, rig, raw.eye, raw.eye);
                    }
                    state = Some((c, [0.0; 3], [0.0; 3]));
                    c
                } else {
                    let (mut c, mut ve, mut vt) = state.unwrap();
                    let prev = c.eye;
                    let goal = if constrain && rig.mode == framing::ClearMode::Boom { framing::route(w.stage, c.eye, raw.eye) } else { raw.eye };
                    spring(&mut c.eye, &mut ve, goal, omega, dt);
                    // 盒体约束反馈进弹簧：沿障碍滑动，并去掉朝障碍里冲的速度。
                    let fixed = if constrain { framing::project(w.stage, rig, prev, c.eye) } else { c.eye };
                    if math::dist(fixed, c.eye) > 1e-5 {
                        let nrm = math::norm(math::sub(fixed, c.eye));
                        let into = math::dot(ve, nrm).min(0.0);
                        ve = math::sub(ve, math::mul(nrm, into));
                        c.eye = fixed;
                    }
                    spring(&mut c.target, &mut vt, raw.target, omega * 1.25, dt);
                    if first_person {
                        c.eye = raw.eye;
                    }
                    c.fov += (raw.fov - c.fov) * (1.0 - (-omega * dt).exp());
                    state = Some((c, ve, vt));
                    c
                };
                let mut cam = cam;
                let gy = w.stage.ground_y(cam.eye[0], cam.eye[2]) + 0.35;
                if rig.mode != framing::ClearMode::Off {
                    cam.eye[1] = cam.eye[1].max(gy);
                }
                samples.push(cam);
            }
            samples
        };
        // 弹簧滞后的机位与支点之间隔着盒体（主体穿过门洞、越过门楣）时，局部投影只能贴墙卡住再瞬移。
        // 先空跑弹簧找出这些样本，把期望机位向支点收拢（提前、限速），再正式跑。
        let mut squeeze = framing::squeeze_through(w.stage, &raws, &rigs, &frac, &lift, &seg, ARM_LN_RATE * GRID as f32);
        if !w.stage.boxes.is_empty() {
            for _ in 0..4 {
                let dry = run(&squeeze, false, &mut vec![(0, 0, 1.0, 0.0, 0); shots.len()]);
                if !framing::squeeze_lagged(w.stage, &dry, &raws, &rigs, &frac, &lift, &seg, &mut squeeze, ARM_LN_RATE * GRID as f32) {
                    break;
                }
            }
        }
        let mut samples = run(&squeeze, true, &mut stats);
        // 5) 兜底：投影找不到合法点时仍落在实体里的样本。
        for k in 0..n {
            if rigs[k].mode == framing::ClearMode::Off {
                continue;
            }
            if !framing::eye_in_solid(w.stage, samples[k].eye) {
                continue;
            }
            let safe = framing::safety(w.stage, &rigs[k], samples[k].eye);
            if math::dist(safe, samples[k].eye) > 1e-4 {
                stats[seg[k]].4 += 1;
            }
            samples[k].eye = safe;
        }
        for (i, sh) in shots.iter_mut().enumerate() {
            let (total, adj, minf, maxl, safety) = stats[i];
            let switches = tp_plan[i].as_ref().map(|(_, p)| p.windows(2).filter(|w| w[0] != w[1]).count()).unwrap_or(0);
            if adj > 0 || safety > 0 || switches > 0 {
                sh.clearance = format!(
                    "boom {:.0}% (min ×{minf:.2}, lift {maxl:.1}), safety {safety}, shoulder switches {switches}",
                    100.0 * adj as f64 / total.max(1) as f64
                );
            }
        }
        let cut_after = (0..n).map(|k| k + 1 < n && seg[k + 1] != seg[k] && shots[seg[k + 1]].cut).collect();
        CameraPath { shots, t0, samples, cut_after }
    }

    pub fn at(&self, t: f64) -> Cam {
        // A keyed camera owns its exact trajectory, including sub-tick cuts.
        if let Some(spec) = self.shot_at(t).and_then(|(_, s)| s.spec.as_ref()) {
            if spec.mode == "keyframed" && !spec.track.is_empty() {
                return keyed_camera(&spec.track, t);
            }
        }
        let x = ((t - self.t0) / GRID).max(0.0);
        let i = (x.floor() as usize).min(self.samples.len() - 1);
        // 硬切两侧不互相插值，否则切镜前后会出现两个机位之间的"中间画面"；切点之后直接取新镜头的首个样本。
        if self.cut_after[i] {
            let next_start = self.shot_at(self.t0 + (i + 1) as f64 * GRID).map_or(f64::INFINITY, |(_, s)| s.start);
            return self.samples[if t >= next_start { i + 1 } else { i }];
        }
        let j = (i + 1).min(self.samples.len() - 1);
        let u = (x - i as f64).clamp(0.0, 1.0) as f32;
        let (a, b) = (self.samples[i], self.samples[j]);
        Cam { eye: math::lerp(a.eye, b.eye, u), target: math::lerp(a.target, b.target, u), fov: math::lerpf(a.fov, b.fov, u) }
    }

    pub fn shot_at(&self, t: f64) -> Option<(usize, &Shot)> {
        let i = self.shots.partition_point(|s| s.start <= t);
        (i > 0).then(|| (i - 1, &self.shots[i - 1]))
    }
}

/// 机位周围约 2.4 格内有高出机位的方块（贴着崖壁、树冠）时继续往注视点收，避免前景被大块地形糊住。
fn clear_of_terrain(stage: &crate::stage::Stage, target: V3, dir: V3, mut s: f32) -> V3 {
    const OFF: [f32; 5] = [-2.4, -1.2, 0.0, 1.2, 2.4];
    let near = |p: V3| {
        OFF.iter().any(|dx| OFF.iter().any(|dz| [0.0f32, 0.8].iter().any(|dy| stage.solid((p[0] + dx).floor() as i32, (p[1] + dy).floor() as i32, (p[2] + dz).floor() as i32))))
            || stage.box_clearance(p) < NEAR_CLEAR
    };
    while s > 2.5 && near(math::add(target, math::mul(dir, s))) {
        s -= 0.25;
    }
    math::add(target, math::mul(dir, s))
}

fn spring(x: &mut V3, v: &mut V3, target: V3, omega: f32, dt: f32) {
    // 临界阻尼弹簧的解析步进（稳定、与步长无关的手感）。
    let exp = (-omega * dt).exp();
    for i in 0..3 {
        let change = x[i] - target[i];
        let temp = (v[i] + omega * change) * dt;
        v[i] = (v[i] - omega * temp) * exp;
        x[i] = target[i] + (change + temp) * exp;
    }
}

// ------------------------------------------------------------------ 关键时刻（击倒簇）

/// 一次击倒：受害者、来源、致命事件。全部来自回放事件与角色状态，不看技能名、角色名或种子。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyFall {
    pub victim: String,
    pub by: Option<String>,
    pub ability: Option<String>,
    pub tick: f64,
    pub event: usize,
    /// 同 tick 打在受害者身上、把血量打到 0 的事件。
    pub lethal_event: Option<usize>,
    /// 来源在这次击倒之前已经倒下：伤害来自它遗留的持续效果。
    pub source_fell_at: Option<f64>,
    /// 致命伤害所属技能实例的起点（预警 / 施法），决定提前量。
    pub cause_start: Option<f64>,
    #[serde(skip)]
    pub victim_ix: usize,
    #[serde(skip)]
    pub by_ix: Option<usize>,
}

/// 关键时刻：间隔不超过 `KEY_CLUSTER` tick 的一组击倒，带提前量和停留窗口。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyMoment {
    /// 第一 / 最后一次击倒的 tick。
    pub tick: f64,
    pub last: f64,
    /// 期望的镜头窗口：`[tick - 提前量, last + 停留]`。
    pub start: f64,
    pub end: f64,
    pub falls: Vec<KeyFall>,
    /// 必须同时入画：受害者 + 仍在场且就近的来源。
    pub cast: Vec<String>,
    /// 尽量入画：已倒下的来源（遗体）或离得较远的来源。
    pub context: Vec<String>,
    #[serde(skip)]
    pub cast_ix: Vec<usize>,
    #[serde(skip)]
    pub context_ix: Vec<usize>,
}

pub const KEY_CLUSTER: f64 = 8.0;
pub const KEY_LEAD_MIN: f64 = 14.0;
pub const KEY_LEAD_MAX: f64 = 40.0;
pub const KEY_LEAD_DEFAULT: f64 = 24.0;
pub const KEY_HOLD: f64 = 40.0;
pub const KEY_HOLD_MIN: f64 = 20.0;
/// 来源离受害者超过这个距离（格）时不强求同框，只做尽量入画 + HUD 指示。
const KEY_SOURCE_REACH: f32 = 22.0;

impl KeyMoment {
    pub fn lead(&self) -> f64 {
        self.tick - self.start
    }
    pub fn hold(&self) -> f64 {
        self.end - self.last
    }
}

/// 整场回放的关键时刻：非召唤单位的 `death` 事件，按 tick 聚簇；相邻簇窗口冲突时让出停留 / 提前量，挤不下就合并。
pub fn key_moments(w: &World) -> Vec<KeyMoment> {
    let ix = w.ix;
    let evs = ix.events();
    let mut falls: Vec<KeyFall> = Vec::new();
    for (i, e) in evs.iter().enumerate() {
        if e.kind != "death" {
            continue;
        }
        let Some(v) = e.actor.as_deref().and_then(|a| ix.actor(a)) else { continue };
        if w.is_summoned(v) {
            continue;
        }
        let victim = ix.actors()[v].id.clone();
        let by_field = e.text("by").map(str::to_string);
        // 致命事件：同 tick、目标是受害者、血量归零（或带 overkill）；优先来源与 `by` 一致的那条。
        let same_tick = ix.events_in(e.tick - 0.5, e.tick + 0.5);
        let mut lethal: Option<usize> = None;
        for j in same_tick {
            let x = &evs[j];
            if x.target.as_deref() != Some(victim.as_str()) || j == i {
                continue;
            }
            let zero = x.num("hp").is_some_and(|h| h <= 0.0) || x.extra.contains_key("overkill");
            if !zero {
                continue;
            }
            let matches_by = by_field.is_some() && x.actor == by_field;
            if lethal.is_none() || matches_by {
                lethal = Some(j);
            }
            if matches_by {
                break;
            }
        }
        let by = by_field.or_else(|| lethal.and_then(|j| evs[j].actor.clone()));
        let by_ix = by.as_deref().and_then(|b| ix.actor(b)).filter(|&b| b != v);
        let ability = e.ability.clone().or_else(|| lethal.and_then(|j| evs[j].ability.clone()));
        let source_fell_at = by_ix.and_then(|b| ix.death_tick(b, e.tick - 0.5));
        // 起因：致命事件 / 同 tick 来源打到受害者的事件所属的技能实例起点，或以这些事件结算的预警对象的起点；取最早。
        let vpos = w.view(v, e.tick - 0.5).map(|x| x.pos);
        let hits_victim = |x: &crate::replay::Event| {
            x.target.as_deref() == Some(victim.as_str())
                || x.extra.get("hits").and_then(|h| h.as_array()).is_some_and(|h| h.iter().any(|y| y.as_str() == Some(victim.as_str())))
                || matches!((x.pos, vpos), (Some(p), Some(vp)) if math::dist_xz(math::f3(p), vp) <= x.radius.unwrap_or(1.0) as f32 + 1.0)
        };
        let mut causes: Vec<usize> = lethal.into_iter().chain([i]).collect();
        causes.extend(ix.events_in(e.tick - 0.5, e.tick + 0.5).filter(|&j| j != i && by.is_some() && evs[j].actor == by && evs[j].kind != "death" && hits_victim(&evs[j])));
        let mut cause_start: Option<f64> = None;
        for &j in &causes {
            let starts = ix.instance_of(j).map(|inst| inst.start).into_iter().chain(ix.object_end.iter().filter(|(_, o)| o.event == j).map(|(&k, _)| evs[k].tick));
            for st in starts.filter(|&st| st < e.tick) {
                cause_start = Some(cause_start.map_or(st, |c: f64| c.min(st)));
            }
        }
        falls.push(KeyFall { victim, by, ability, tick: e.tick, event: i, lethal_event: lethal, source_fell_at, cause_start, victim_ix: v, by_ix });
    }
    let lead_of = |f: &KeyFall| f.cause_start.map(|s| (f.tick - s + 6.0).clamp(KEY_LEAD_MIN, KEY_LEAD_MAX)).unwrap_or(KEY_LEAD_DEFAULT);
    // 聚簇。
    let mut groups: Vec<Vec<KeyFall>> = Vec::new();
    for f in falls {
        match groups.last_mut() {
            Some(g) if f.tick - g.last().unwrap().tick <= KEY_CLUSTER => g.push(f),
            _ => groups.push(vec![f]),
        }
    }
    let mut out: Vec<KeyMoment> = Vec::new();
    for g in groups {
        let tick = g.first().unwrap().tick;
        let last = g.last().unwrap().tick;
        let lead = g.iter().map(lead_of).fold(KEY_LEAD_MIN, f64::max);
        let mut m = KeyMoment { tick, last, start: tick - lead, end: last + KEY_HOLD, falls: g, cast: vec![], context: vec![], cast_ix: vec![], context_ix: vec![] };
        if let Some(prev) = out.last_mut() {
            if m.start < prev.end {
                let gap = m.tick - prev.last;
                if gap < KEY_LEAD_MIN + KEY_HOLD_MIN {
                    // 挤不下两个完整的"提前量 + 停留"：合并成一个连续镜头。
                    prev.falls.append(&mut m.falls);
                    prev.last = m.last;
                    prev.end = m.end;
                    continue;
                }
                let hold = (gap - lead).max(KEY_HOLD_MIN).min(KEY_HOLD);
                prev.end = prev.last + hold;
                m.start = prev.end.max(m.tick - lead);
            }
        }
        out.push(m);
    }
    for m in &mut out {
        fill_cast(w, m);
    }
    out
}

fn fill_cast(w: &World, m: &mut KeyMoment) {
    let at = |a: usize, t: f64| w.view(a, t).or_else(|| w.view(a, t - 1.0));
    let mut cast: Vec<usize> = Vec::new();
    let mut context: Vec<usize> = Vec::new();
    for f in &m.falls {
        if !cast.contains(&f.victim_ix) {
            cast.push(f.victim_ix);
        }
    }
    for f in &m.falls {
        let Some(b) = f.by_ix else { continue };
        if cast.contains(&b) || context.contains(&b) {
            continue;
        }
        let Some(bv) = at(b, f.tick) else { continue };
        let near = at(f.victim_ix, f.tick).is_some_and(|vv| math::dist_xz(bv.pos, vv.pos) <= KEY_SOURCE_REACH);
        if near && f.source_fell_at.is_none() {
            cast.push(b);
        } else {
            context.push(b);
        }
    }
    m.cast = cast.iter().map(|&a| w.ix.actors()[a].id.clone()).collect();
    m.context = context.iter().map(|&a| w.ix.actors()[a].id.clone()).collect();
    m.cast_ix = cast;
    m.context_ix = context;
}

// ------------------------------------------------------------------ 第一人称防穿模

/// 第一人称视点在 `t` 的处理结果。
#[derive(Debug, Clone, Copy)]
pub struct FpView {
    pub eye: V3,
    /// 为避开其他角色被推开的距离（格）。
    pub pushed: f32,
    /// 是否已降级为过肩第三人称（`fpIntrusion: "third_person"`）。
    pub degraded: bool,
}

/// 演员在 `t` 的骨架部件（只用于穿模判定，动作取 idle / dead，不依赖渲染结果）。
fn actor_parts(w: &World, a: usize, t: f64) -> Vec<crate::geom::Part> {
    let Some(s) = w.ix.sample(a, t).filter(|s| s.present) else { return Vec::new() };
    let id = &w.ix.actors()[a].id;
    let (phase, since) = w.ix.phase_of(id, t);
    let prev = if since.is_finite() { w.ix.phase_of(id, since - 0.01).0 } else { phase };
    let d = rig::Drive {
        id_seed: math::hash_str(id),
        t: t as f32,
        pos: s.pos,
        yaw: s.yaw,
        speed: 0.0,
        travel: s.travel,
        clip: if s.alive { "idle" } else { "dead" }.into(),
        clip_age: (t - s.action_since) as f32,
        hit_age: None,
        heal_age: None,
        death_age: s.died_at.map(|d| (t - d) as f32),
        vanish_age: None,
        spawn_age: None,
        phase,
        phase_age: if since.is_finite() { (t - since) as f32 } else { 1e6 },
        prev_phase: prev,
        aim: None,
    };
    rig::build(&w.looks[a], &d).parts.into_iter().filter(|p| p.blend == crate::geom::Blend::Opaque && p.color[3] > 0.5).collect()
}

/// 点是否落在某个部件（单位立方体经 `m` 变换，按 `margin` 外扩）里。
fn inside_part(p: V3, part: &crate::geom::Part, margin: f32) -> bool {
    let c = part.m.cols;
    let o = math::sub(p, [c[3][0], c[3][1], c[3][2]]);
    (0..3).all(|i| {
        let ax = [c[i][0], c[i][1], c[i][2]];
        let l = math::len(ax);
        l > 1e-5 && (math::dot(o, ax) / l).abs() <= l * 0.5 + margin
    })
}

/// 视点贴进其他角色的实际骨架时（含近裁面余量），沿 `back` 后拉并略微上抬到骨架外；二分细化，推开量随时间连续变化。
fn clear_eye(w: &World, me: usize, eye: V3, back: V3, t: f64) -> V3 {
    const MARGIN: f32 = 0.22;
    let mut parts = Vec::new();
    for a in 0..w.ix.actors().len() {
        if a == me {
            continue;
        }
        // 粗筛：只看包围球附近的角色，避免逐帧为全场搭骨架。
        if w.view(a, t).is_some_and(|v| math::dist(v.center, eye) < v.radius * 1.6 + 3.5) {
            parts.extend(actor_parts(w, a, t));
        }
    }
    if parts.is_empty() {
        return eye;
    }
    let at = |s: f32| math::add(math::add(eye, math::mul(back, s)), [0.0, s * 0.35, 0.0]);
    let blocked = |q: V3| parts.iter().any(|p| inside_part(q, p, MARGIN));
    if !blocked(eye) {
        return eye;
    }
    let mut lo = 0.0f32;
    let mut hi = 0.1f32;
    while blocked(at(hi)) {
        lo = hi;
        hi += 0.1;
        if hi > 4.0 {
            return at(hi);
        }
    }
    for _ in 0..6 {
        let mid = (lo + hi) * 0.5;
        if blocked(at(mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(hi)
}

/// 点 `p` 是否落进除 `me` 以外任何角色的实际骨架（含近裁面余量）。供诊断与测试使用。
pub fn point_in_other_actor(w: &World, me: usize, p: V3, t: f64) -> bool {
    (0..w.ix.actors().len()).filter(|&a| a != me).any(|a| w.view(a, t).is_some_and(|v| math::dist(v.center, p) < v.radius * 1.6 + 3.5) && actor_parts(w, a, t).iter().any(|q| inside_part(p, q, 0.22)))
}

/// 第一人称视点在 `t` 被推开后的位置与推开距离。
fn fp_pushed(w: &World, me: usize, t: f64) -> Option<(V3, f32)> {
    let v = w.view(me, t)?;
    let back = math::mul(math::yaw_forward(v.yaw), -1.0);
    let e = clear_eye(w, me, v.eye, back, t);
    Some((e, math::dist(e, v.eye)))
}

/// 第一人称机位状态。降级判定对 ±6 tick 做膨胀（滞回），避免在边界上来回切；仍是 t 的纯函数，可随机跳转。
pub fn first_person_view(w: &World, spec: &CameraSpec, t: f64) -> Option<FpView> {
    let me = spec.actor.as_deref().and_then(|a| w.ix.actor(a))?;
    let v = w.view(me, t)?;
    let mode = spec.fp_intrusion.as_deref().unwrap_or("push");
    if mode == "off" {
        return Some(FpView { eye: v.eye, pushed: 0.0, degraded: false });
    }
    let (eye, pushed) = fp_pushed(w, me, t).unwrap_or((v.eye, 0.0));
    let near = |lim: f32| (-6..=6).step_by(2).any(|k| fp_pushed(w, me, t + k as f64).is_some_and(|(_, d)| d > lim));
    if mode == "third_person" {
        return Some(FpView { eye, pushed, degraded: near(0.05) });
    }
    Some(FpView { eye, pushed, degraded: false })
}

/// 第一人称是否隐藏自己的头部：推开时视点在自己头后，头仍隐藏以免挡住视线；降级为过肩时不再隐藏（不会出现无头角色 + 准星）。
pub fn fp_hides_self(w: &World, spec: &CameraSpec, t: f64) -> bool {
    spec.mode == "first_person" && first_person_view(w, spec, t).is_some_and(|f| !f.degraded)
}


fn keyed_camera(track: &[crate::shot::CameraKey], t: f64) -> Cam {
    let i = track.partition_point(|k| k.tick <= t);
    let a = &track[i.saturating_sub(1)];
    let b = &track[i.min(track.len() - 1)];
    let u = if a.tick == b.tick { 0. } else { ((t - a.tick) / (b.tick - a.tick)) as f32 };
    Cam { eye: math::lerp(a.eye,b.eye,u), target: math::lerp(a.target,b.target,u), fov: math::lerpf(a.fov,b.fov,u) }
}

#[cfg(test)]
mod camera_track_tests {
    use super::*;
    #[test]
    fn absolute_ticks_hold_outside_keys() {
        let doc = r#"{"format":"studio.director.shot","version":1,"camera":{"mode":"keyframed","track":[{"tick":2,"eye":[0,2,4],"target":[0,0,0],"fov":40},{"tick":4,"eye":[4,2,4],"target":[0,2,0],"fov":60}]}}"#;
        let track = crate::shot::load_str(doc).unwrap().camera.track;
        assert_eq!(keyed_camera(&track, 2.5).eye, [1.,2.,4.]);
        assert_eq!(keyed_camera(&track, 0.).fov, 40.);
        assert_eq!(keyed_camera(&track, 6.).target, [0.,2.,0.]);
        assert!(crate::shot::load_str(&doc.replace("tick\":4", "tick\":2")).is_err());
    }
}
