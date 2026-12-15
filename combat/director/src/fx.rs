//! 事件 → 视觉基元实例（一次性预计算，可追溯）→ 逐帧几何。
//!
//! 基元词表（`kind`）：decal · projectile · beam · burst · ring · pillar · bubble · summon · shatter ·
//! model · choreography · sparks · flash · vanish · pose · shake · slowmo · caption。
//! 每个基元的生命周期只由回放事件（以及配对出的技能实例）决定，渲染任意时刻都是纯函数。

use std::collections::HashMap;

use serde::Serialize;
use studio_render::{Mat4, Particle, ParticleBlend};
use studio_spatial_fx::{self as sfx, DecalConfig};

use crate::diag::Diags;
use crate::geom::{align_y, trs, Blend, Bucket, Part, Unit};
use crate::math::{self, hash01, prog, smooth, V3};
use crate::replay::{Event, ReplayIndex};
use crate::rig::Anchors;
use crate::stage::Stage;
use crate::visual::{Prim, VisualsDoc};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxInst {
    pub event: usize,
    pub kind: String,
    pub source: String,
    pub start: f64,
    pub end: f64,
    #[serde(skip)]
    pub prim: Prim,
    #[serde(skip)]
    pub decal: Option<DecalConfig>,
    /// 解析时确定的固定点（事件 pos / 当时的目标位置）。
    #[serde(skip)]
    pub fixed: Option<V3>,
    /// 弹道/光束到达的命中事件下标。
    pub arrival: Option<usize>,
    /// 护盾被打破（而非自然到期）。
    pub broken: bool,
    pub seed: u64,
    /// 合同投射物被 `cancel` 结算：弹道按取消时刻 / 取消点终止，而不是飞到目标。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop: Option<FxStop>,
}

/// 被取消的合同对象的终止信息，全部取自回放（cancel 事件），导演不推断撞墙时刻。
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxStop {
    /// cancel 事件下标。
    pub event: usize,
    pub tick: f64,
    /// cancel 事件的 `pos`（脚底坐标）；没有时弹头按名义时长飞到取消时刻为止，停在半途。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos: Option<V3>,
    /// 名义到达 tick（`tick + duration`）。
    pub planned: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlowHint {
    pub tick: f64,
    pub rate: f32,
    pub before: f32,
    pub after: f32,
    pub event: usize,
}

#[derive(Debug, Clone)]
pub struct ActorMod {
    pub start: f64,
    pub end: f64,
    pub kind: String,
    pub clip: Option<String>,
}

pub struct FxPlan {
    pub insts: Vec<FxInst>,
    pub slow: Vec<SlowHint>,
    pub mods: HashMap<String, Vec<ActorMod>>,
    pub max_life: f64,
}

#[derive(Debug, Clone)]
pub struct ModelDraw {
    pub path: String,
    pub animation: Option<String>,
    pub local_tick: f64,
    pub root: Mat4,
    pub alpha: f32,
}

#[derive(Debug, Clone)]
pub struct ChoreoDraw {
    pub exclude: Vec<String>,
    pub path: String,
    pub local_tick: f64,
    pub origin: V3,
    pub yaw: f32,
}

#[derive(Default)]
pub struct FxOut {
    pub parts: Vec<Part>,
    pub alpha: Bucket,
    pub add: Bucket,
    pub particles: Vec<Particle>,
    pub models: Vec<ModelDraw>,
    pub choreo: Vec<ChoreoDraw>,
    pub active: Vec<usize>,
    pub shake: f32,
    pub captions: Vec<(String, f32)>,
}

impl FxOut {
    pub fn clear(&mut self) {
        self.parts.clear();
        self.alpha.clear();
        self.add.clear();
        self.particles.clear();
        self.models.clear();
        self.choreo.clear();
        self.active.clear();
        self.shake = 0.0;
        self.captions.clear();
    }
}

pub struct FxCtx<'a> {
    pub t: f64,
    pub index: &'a ReplayIndex,
    pub anchors: &'a HashMap<String, Anchors>,
    pub stage: &'a Stage,
    pub eye: V3,
    pub cam_right: V3,
    pub cam_up: V3,
    pub particles: bool,
    pub visuals: &'a VisualsDoc,
}

fn default_life(kind: &str) -> f64 {
    match kind {
        "burst" => 18.0,
        "ring" => 16.0,
        "pillar" => 26.0,
        "bubble" => 80.0,
        "summon" => 26.0,
        "shatter" => 20.0,
        "sparks" => 18.0,
        "flash" => 8.0,
        "vanish" => 30.0,
        "shake" => 10.0,
        "caption" => 36.0,
        "beam" => 14.0,
        "slash" => 10.0,
        "projectile" => 8.0,
        "model" => 60.0,
        "choreography" => 80.0,
        "pose" => 16.0,
        _ => 20.0,
    }
}

impl FxPlan {
    pub fn build(ix: &ReplayIndex, vis: &VisualsDoc, stage: &Stage, d: &mut Diags) -> (FxPlan, Vec<crate::visual::Resolved>) {
        let mut insts = Vec::new();
        let mut slow = Vec::new();
        let mut mods: HashMap<String, Vec<ActorMod>> = HashMap::new();
        let mut resolved = Vec::new();
        let events = ix.events();
        let mut unbound = std::collections::BTreeMap::new();
        let mut claimed = std::collections::HashSet::new();
        for (ei, e) in events.iter().enumerate() {
            let r = vis.resolve(e);
            // 合同投射物被取消：之后不允许出现任何"到达目标"的表现。
            let cancelled = (e.kind == "projectile" && e.object_key().is_some()).then(|| ix.object_end.get(&ei)).flatten().filter(|o| o.cancelled).copied();
            // 命中按对象（事件）认领一次，同一事件上的多个弹道基元共用。
            let mut arrival: Option<Option<usize>> = None;
            if r.source == "none" {
                *unbound.entry(format!("{}/{}", e.kind, e.ability.as_deref().unwrap_or("-"))).or_insert(0usize) += 1;
            }
            let slow_cfg = e.sub_kind().and_then(|k| vis.director.slowmo.get(&k).copied()).or_else(|| vis.director.slowmo.get(&e.kind).copied());
            if let Some([rate, before, after]) = slow_cfg {
                slow.push(SlowHint { tick: e.tick, rate, before, after, event: ei });
            }
            for (pi, p) in r.prims.iter().enumerate() {
                let delay = p.f("delay", 0.0) as f64;
                let start = e.tick + delay;
                let mut end = start + p.num("duration").map(|v| v as f64).or(e.duration).unwrap_or_else(|| default_life(&p.kind));
                let seed = math::hash_str(&format!("{}:{ei}:{pi}", ix.replay.id));
                let mut inst = FxInst {
                    event: ei,
                    kind: p.kind.clone(),
                    source: format!("{}[{pi}]", r.source),
                    start,
                    end,
                    prim: p.clone(),
                    decal: None,
                    fixed: e.pos.map(math::f3),
                    arrival: None,
                    broken: false,
                    seed,
                    stop: None,
                };
                if let Some(o) = cancelled.filter(|o| start >= o.tick && hits_target(p)) {
                    d.info("fx.cancelled", format!("events[{ei}]"), format!("{} 在 tick {} 被取消（events[{}]），跳过取消之后指向目标的 {}", r.source, o.tick, o.event, p.kind));
                    continue;
                }
                match p.kind.as_str() {
                    "decal" => match decal_config(ix, e, ei, p, stage) {
                        Some(cfg) => {
                            let s = sfx::decal::decal_schedule(&cfg);
                            inst.end = s.end;
                            inst.start = s.spawn;
                            inst.decal = Some(cfg);
                        }
                        None => {
                            d.warn("fx.decal", format!("events[{ei}]"), "decal 缺少位置，跳过");
                            continue;
                        }
                    },
                    "projectile" | "beam" if e.kind == "projectile" && e.object_key().is_some() => {
                        // 合同投射物：tick+duration 命中；被 cancel 则在取消时刻、取消点结束，没有命中。
                        let hit_at = e.tick + e.duration.unwrap_or(p.f("travel", 8.0) as f64);
                        match cancelled {
                            Some(o) => {
                                inst.end = o.tick.max(start + 1.0);
                                inst.stop = Some(FxStop { event: o.event, tick: o.tick, pos: events[o.event].pos.map(math::f3), planned: hit_at.max(start + 1.0) });
                            }
                            None => {
                                inst.arrival = *arrival.get_or_insert_with(|| find_object_arrival(events, ei, e.tick, hit_at, &mut claimed));
                                inst.end = if p.kind == "beam" { hit_at + 3.0 } else { hit_at.max(start + 1.0) };
                            }
                        }
                    }
                    "projectile" | "beam" => {
                        let hit = find_arrival(events, ei, start);
                        if let Some(h) = hit {
                            inst.arrival = Some(h);
                            if p.kind == "projectile" {
                                end = events[h].tick.max(start + 1.0);
                            } else {
                                end = end.max(events[h].tick + 3.0);
                            }
                        } else if p.kind == "projectile" {
                            end = start + p.f("travel", 8.0) as f64;
                        }
                        inst.end = end;
                    }
                    "bubble" => {
                        let target = e.target.as_deref().or(e.actor.as_deref());
                        if let Some(tg) = target {
                            // 护盾结束：shield_break，或合同里 shield 的 op=break/expire（同一目标）。
                            let close = events.iter().skip(ei + 1).find(|x| {
                                let tgt = x.target.as_deref().or(x.actor.as_deref());
                                tgt == Some(tg) && x.tick > start && (x.kind == "shield_break" || (x.kind == "shield" && matches!(x.text("op"), Some("break" | "expire"))))
                            });
                            if let Some(br) = close.filter(|x| x.tick < end || e.duration.is_none()) {
                                inst.broken = br.kind == "shield_break" || br.text("op") == Some("break");
                                inst.end = br.tick + if inst.broken { 10.0 } else { 8.0 };
                            }
                        }
                    }
                    "slowmo" => {
                        slow.push(SlowHint { tick: start, rate: p.f("rate", 0.35), before: p.f("before", 8.0), after: p.f("after", 16.0), event: ei });
                    }
                    "flash" | "vanish" | "pose" => {
                        let who = match p.s("who").unwrap_or(if p.kind == "flash" { "target" } else { "actor" }) {
                            "actor" => e.actor.clone(),
                            _ => e.target.clone().or(e.actor.clone()),
                        };
                        if let Some(w) = who {
                            mods.entry(w).or_default().push(ActorMod {
                                start,
                                end: if p.kind == "vanish" { f64::INFINITY } else { inst.end },
                                kind: format!("{}:{}", p.kind, p.s("tint").unwrap_or("hit")),
                                clip: p.s("clip").map(str::to_string),
                            });
                        }
                    }
                    _ => {}
                }
                if inst.fixed.is_none() {
                    inst.fixed = ix.event_anchor(e, e.tick);
                }
                insts.push(inst);
            }
            resolved.push(r);
        }
        for (k, n) in unbound {
            d.info("fx.unbound", "events", format!("{k} × {n} 没有任何绑定（显式写空列表 [] 可表示有意不画）"));
        }
        for v in mods.values_mut() {
            v.sort_by(|a, b| a.start.total_cmp(&b.start));
        }
        insts.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.event.cmp(&b.event)));
        let max_life = insts.iter().map(|i| i.end - i.start).fold(0.0, f64::max);
        (FxPlan { insts, slow, mods, max_life }, resolved)
    }

    /// 演员受击/治疗闪光与消散的时间（供骨架使用）。返回 (hit_age, heal_age, vanish_age, pose 覆盖)。
    pub fn actor_mods(&self, actor: &str, t: f64) -> (Option<f32>, Option<f32>, Option<f32>, Option<(String, f32)>) {
        let (mut hit, mut heal, mut vanish, mut pose) = (None, None, None, None);
        if let Some(v) = self.mods.get(actor) {
            for m in v {
                if m.start > t {
                    break;
                }
                let age = (t - m.start) as f32;
                match m.kind.as_str() {
                    k if k.starts_with("flash:heal") => heal = Some(age),
                    k if k.starts_with("flash") => hit = Some(age),
                    k if k.starts_with("vanish") => {
                        vanish.get_or_insert(age);
                    }
                    k if k.starts_with("pose") && t < m.end => {
                        if let Some(c) = &m.clip {
                            pose = Some((c.clone(), age));
                        }
                    }
                    _ => {}
                }
            }
        }
        (hit, heal, vanish, pose)
    }

    /// 某时刻活跃的实例下标。
    pub fn active_at(&self, t: f64) -> impl Iterator<Item = usize> + '_ {
        let hi = self.insts.partition_point(|i| i.start <= t);
        let lo = self.insts.partition_point(|i| i.start < t - self.max_life - 1.0);
        (lo..hi).filter(move |&i| t >= self.insts[i].start && t < self.insts[i].end)
    }

    pub fn render(&self, c: &FxCtx, out: &mut FxOut) {
        let ids: Vec<usize> = self.active_at(c.t).collect();
        for i in ids {
            let inst = &self.insts[i];
            let e = &c.index.events()[inst.event];
            out.active.push(i);
            let p0 = out.particles.len();
            draw_inst(inst, e, c, out);
            for q in &mut out.particles[p0..] {
                q.color[3] *= near_fade(c.eye, q.position, q.size * 0.5);
            }
        }
    }
}

fn find_arrival(events: &[Event], ei: usize, start: f64) -> Option<usize> {
    let e = &events[ei];
    let tgt = e.target.as_deref()?;
    events.iter().enumerate().skip(ei + 1).find_map(|(j, x)| {
        let same_target = x.target.as_deref() == Some(tgt);
        let same_actor = x.actor == e.actor;
        let same_ability = e.ability.is_none() || x.ability == e.ability;
        (x.kind == "hit" && same_target && same_actor && same_ability && x.tick >= start && x.tick <= start + 60.0).then_some(j)
    })
}

/// 合同投射物的命中：同施法者 / 目标 / 技能、尚未被别的对象认领、最接近名义到达时刻的那次 hit。
fn find_object_arrival(events: &[Event], ei: usize, start: f64, hit_at: f64, claimed: &mut std::collections::HashSet<usize>) -> Option<usize> {
    let e = &events[ei];
    let tgt = e.target.as_deref()?;
    let best = events
        .iter()
        .enumerate()
        .skip(ei + 1)
        .filter(|(j, x)| {
            x.kind == "hit" && !claimed.contains(j) && x.target.as_deref() == Some(tgt) && x.actor == e.actor && (e.ability.is_none() || x.ability == e.ability) && x.tick >= start && x.tick <= start + 60.0
        })
        .min_by(|(i, a), (j, b)| (a.tick - hit_at).abs().total_cmp(&(b.tick - hit_at).abs()).then(i.cmp(j)))
        .map(|(j, _)| j)?;
    claimed.insert(best);
    Some(best)
}

fn default_anchor(kind: &str) -> &'static str {
    match kind {
        "shatter" | "slash" => "actorChest",
        "pillar" | "model" => "targetFeet",
        "bubble" => "targetCenter",
        "sparks" => "targetChest",
        _ => "pos",
    }
}

/// 基元是否落在目标身上（弹道、目标锚点、目标闪光 / 消散 / 姿态）。被取消的投射物在取消之后不再画这些。
fn hits_target(p: &Prim) -> bool {
    match p.kind.as_str() {
        "projectile" | "beam" => true,
        "flash" | "vanish" | "pose" => p.s("who").unwrap_or(if p.kind == "flash" { "target" } else { "actor" }) != "actor",
        "shake" | "slowmo" | "caption" | "decal" => false,
        k => {
            let a = p.s("anchor").unwrap_or(default_anchor(k));
            a.starts_with("target") || a == "to"
        }
    }
}

/// 弹道两端：通常是 `from` / `to` 锚点。被取消且 cancel 带 `pos` 时两端都按回放冻结——
/// 起点取发射点（事件 `pos`，施法者之后怎么走都不影响已发出的弹体），终点取撞墙点，
/// 高度沿原飞行线插值，再沿来向退回 `back`（弹头半径），弹头贴墙而不嵌进墙里。
fn flight_ends(inst: &FxInst, e: &Event, from: Option<V3>, to: Option<V3>, back: f32) -> Option<(V3, V3)> {
    let Some(stop) = inst.stop.and_then(|s| s.pos) else { return Some((from?, to?)) };
    let launch = e.pos.map(math::f3).or(from)?;
    let a = [launch[0], from.map_or(launch[1] + 1.1, |f| f[1]), launch[2]];
    let aim = event_to(e).or(to).unwrap_or(stop);
    let flat = |p: V3| [p[0] - launch[0], 0.0, p[2] - launch[2]];
    let total = math::len(flat(aim));
    let frac = if total > 1e-4 { (math::len(flat(stop)) / total).clamp(0.0, 1.0) } else { 1.0 };
    let b = [stop[0], math::lerpf(a[1], to.map_or(stop[1] + 1.1, |t| t[1]), frac), stop[2]];
    let ab = [b[0] - a[0], 0.0, b[2] - a[2]];
    let l = math::len(ab);
    let b = if l > 1e-4 { math::sub(b, math::mul(ab, back.min(l * 0.5) / l)) } else { b };
    Some((a, b))
}

/// 弹道进度 0..1。被取消但不知道取消点：按名义时长推进，到取消时刻停在半途。
fn flight_u(inst: &FxInst, age: f32, u: f32) -> f32 {
    match inst.stop {
        Some(s) if s.pos.is_none() => (age / (s.planned - inst.start).max(1e-3) as f32).clamp(0.0, 1.0),
        _ => u,
    }
}

fn decal_config(ix: &ReplayIndex, e: &Event, ei: usize, p: &Prim, stage: &Stage) -> Option<DecalConfig> {
    let pos = e.pos.map(math::f3).or_else(|| ix.event_anchor(e, e.tick))?;
    // 合同对象（带 id）：同 id 的 area 结算 / cancel 取消；否则按技能实例（cast→release/interrupt）。
    let (charge, cancel) = if e.object_key().is_some() {
        let dur = e.duration.unwrap_or(p.f("charge", 30.0) as f64);
        match ix.object_end.get(&ei) {
            Some(o) if o.cancelled => (dur, Some(o.tick)),
            Some(o) => ((o.tick - e.tick).max(1.0), None),
            None => (dur, None),
        }
    } else {
        let inst = ix.instance_of(ei);
        let charge = match inst {
            Some(it) if !it.interrupted && it.end.is_some() => (it.end.unwrap() - e.tick).max(1.0),
            _ => e.duration.unwrap_or(p.f("charge", 30.0) as f64),
        };
        (charge, inst.filter(|it| it.interrupted).and_then(|it| it.end))
    };
    let shape_name = e.text("shape").or(p.s("shape")).unwrap_or("circle");
    let r = e.radius.unwrap_or(p.f("radius", 2.0) as f64);
    let shape = match shape_name {
        "ring" | "donut" => sfx::DecalShape::Ring { inner_radius: e.num("innerRadius").unwrap_or(r * 0.5), outer_radius: r },
        "sector" | "cone" => sfx::DecalShape::Sector { radius: r, inner_radius: 0.0, angle_deg: e.num("angleDeg").or(e.num("angle")).unwrap_or(p.f("angle", 90.0) as f64) },
        "line" | "rect" => sfx::DecalShape::Rect {
            width: e.num("width").unwrap_or(p.f("width", 2.0) as f64),
            length: e.num("length").unwrap_or(p.f("length", 8.0) as f64),
            anchor: if p.s("rectAnchor") == Some("center") { sfx::decal::RectAnchor::Center } else { sfx::decal::RectAnchor::Start },
        },
        _ => sfx::DecalShape::Circle { radius: r },
    };
    let caster_yaw = e.actor.as_deref().and_then(|a| ix.actor(a)).and_then(|a| ix.sample(a, e.tick)).map(|s| s.yaw as f64).unwrap_or(0.0);
    let yaw = ix.event_yaw(e).map(|y| y as f64).unwrap_or(caster_yaw);
    let c = |k: &str, d: [f32; 4]| {
        let v = p.color(k, d);
        [v[0] as f64, v[1] as f64, v[2] as f64, v[3] as f64]
    };
    let mut style = sfx::decal::DecalStyle::default();
    style.fill_color = c("fill", [1.0, 0.35, 0.2, 0.2]);
    style.progress_color = c("progress", [1.0, 0.45, 0.25, 0.42]);
    style.outline_color = c("outline", [1.0, 0.7, 0.4, 0.95]);
    style.outline_width = p.f("outlineWidth", 0.14) as f64;
    style.cancel_color = Some({
        let v = p.color("cancel", [0.6, 0.6, 0.7, 1.0]);
        [v[0] as f64, v[1] as f64, v[2] as f64]
    });
    if matches!(shape, sfx::DecalShape::Rect { .. }) {
        style.progress_mode = sfx::decal::ProgressMode::Length;
    } else if p.s("progressMode") == Some("sweep") {
        style.progress_mode = sfx::decal::ProgressMode::Sweep;
    }
    let timing = sfx::decal::DecalTiming {
        fade_in_ticks: 3.0,
        charge_ticks: charge,
        hold_ticks: p.f("hold", 2.0) as f64,
        pulse_period_ticks: 8.0,
        pulse_strength: 0.5,
        fade_out_ticks: p.f("fadeOut", 8.0) as f64,
        cancel_fade_ticks: p.f("cancelFade", 14.0) as f64,
    };
    let mut projection = sfx::decal::DecalProjection::default();
    projection.max_rise = 4.0;
    projection.max_drop = 4.0;
    let _ = stage;
    let cfg = DecalConfig {
        id: format!("e{ei}"),
        spawn_tick: e.tick.max(0.0),
        cancel_tick: cancel,
        position: [pos[0] as f64, pos[1] as f64, pos[2] as f64],
        yaw_deg: yaw,
        shape,
        style,
        timing,
        projection,
        visible_to: None,
    };
    Some(cfg)
}

/// 锚点：`pos`/`actor`/`target` 前缀 + 可选 `Feet|Chest|Hand|Head|Overhead|Eye` 后缀。
fn anchor(spec: &str, inst: &FxInst, e: &Event, c: &FxCtx) -> Option<V3> {
    let (who, part) = if let Some(r) = spec.strip_prefix("actor") {
        (e.actor.as_deref(), r)
    } else if let Some(r) = spec.strip_prefix("target") {
        if e.target.is_none() {
            if let Some(to) = event_to(e) {
                return Some(if matches!(r, "Feet" | "") { to } else { math::add(to, [0.0, 1.0, 0.0]) });
            }
        }
        (e.target.as_deref().or(e.actor.as_deref()), r)
    } else if spec == "to" {
        return event_to(e).or(inst.fixed);
    } else {
        return inst.fixed;
    };
    let who = who?;
    if let Some(a) = c.anchors.get(who) {
        return Some(match part {
            "Chest" => a.chest,
            "Hand" => a.hand_r,
            "HandL" => a.hand_l,
            "Head" => a.head,
            "Eye" => a.eye,
            "Overhead" => a.overhead,
            "Center" => a.center,
            _ => a.feet,
        });
    }
    let i = c.index.actor(who)?;
    let s = c.index.sample(i, c.t)?;
    Some(match part {
        "Feet" | "" => s.pos,
        _ => math::add(s.pos, [0.0, 1.1, 0.0]),
    })
}

/// 合同里的终点字段 `to:[x,y,z]`（projectile / displace）。
fn event_to(e: &Event) -> Option<V3> {
    let a = e.extra.get("to")?.as_array()?;
    (a.len() == 3).then(|| [0, 1, 2].map(|i| a[i].as_f64().unwrap_or(0.0) as f32))
}

fn col(p: &Prim, k: &str, d: [f32; 4]) -> [f32; 4] {
    p.color(k, d)
}

fn vec3(p: &Prim, k: &str) -> V3 {
    match p.p.get(k).and_then(|v| v.as_array()) {
        Some(a) if a.len() == 3 => [0, 1, 2].map(|i| a[i].as_f64().unwrap_or(0.0) as f32),
        _ => [0.0; 3],
    }
}

fn with_a(c: [f32; 4], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], c[3] * a]
}

/// 近视点碎片渐隐的角尺寸区间：投影半径 / 到视点距离（≈ 视角半径的正切）。
/// 低于起点原样绘制；到终点完全淡出。与视场角、观察者模式无关。
pub const NEAR_FADE_START: f32 = 0.25;
pub const NEAR_FADE_END: f32 = 0.5;

/// 碎片在视点附近的可见系数（0..1）。只依赖视点、中心、投影半径，是纯函数。
pub fn near_fade(eye: V3, center: V3, radius: f32) -> f32 {
    let ang = radius / math::dist(eye, center).max(1e-4);
    1.0 - smooth((ang - NEAR_FADE_START) / (NEAR_FADE_END - NEAR_FADE_START))
}

/// 部件的近似投影半径：最长两个半轴的几何平均（细长晶片不按长轴高估；只看轴长，与自转无关）。
pub fn part_radius(p: &Part) -> f32 {
    let c = &p.m.cols;
    let half = if p.unit == Unit::Cube { 0.5 } else { 1.0 };
    let mut ax = [0, 1, 2].map(|i| math::len([c[i][0], c[i][1], c[i][2]]) * half);
    ax.sort_by(|a, b| b.total_cmp(a));
    (ax[0] * ax[1]).sqrt()
}

/// 输出一块碎片：飞近视点、投影过大时转半透明并淡出，远处逐字节不变。
fn push_fragment(out: &mut FxOut, c: &FxCtx, p: Part) {
    let v = near_fade(c.eye, p.center(), part_radius(&p));
    if v >= 1.0 {
        out.parts.push(p);
    } else if v > 0.004 {
        out.parts.push(match p.blend {
            Blend::Opaque => p.alpha(v),
            _ => Part { color: with_a(p.color, v), ..p },
        });
    }
}

fn draw_inst(inst: &FxInst, e: &Event, c: &FxCtx, out: &mut FxOut) {
    let p = &inst.prim;
    let t = c.t;
    let age = (t - inst.start) as f32;
    let life = (inst.end - inst.start).max(1e-3) as f32;
    let u = (age / life).clamp(0.0, 1.0);
    let color = col(p, "color", [0.7, 0.9, 1.0, 1.0]);
    let color2 = col(p, "color2", [1.0, 1.0, 1.0, 1.0]);
    let scale = p.f("scale", 1.0);
    match p.kind.as_str() {
        "decal" => {
            if let Some(cfg) = &inst.decal {
                let (meshes, _) = sfx::build_decal_meshes(cfg, t, c.stage, 1.0);
                for m in meshes {
                    let bucket = match m.hints.blend {
                        sfx::BlendMode::Additive => &mut out.add,
                        sfx::BlendMode::Alpha => &mut out.alpha,
                    };
                    let o = [m.origin[0] as f32, m.origin[1] as f32, m.origin[2] as f32];
                    for tri in m.indices.chunks(3) {
                        let v = |i: u32| {
                            let vv = &m.vertices[i as usize];
                            (math::add(o, vv.position), vv.color)
                        };
                        let (a, ca) = v(tri[0]);
                        let (b, cb) = v(tri[1]);
                        let (cc, ccc) = v(tri[2]);
                        bucket.tri(a, b, cc, ca, cb, ccc);
                    }
                }
                // 预警中心竖向光标：让远景也能看到落点。
                let st = sfx::decal_state(cfg, t);
                if st.is_visible() && p.b("beacon", true) {
                    let base = [cfg.position[0] as f32, c.stage.ground_y(cfg.position[0] as f32, cfg.position[2] as f32), cfg.position[2] as f32];
                    let oc = col(p, "outline", [1.0, 0.7, 0.4, 0.95]);
                    let a = st.alpha as f32 * if st.cancelled { 0.4 } else { 0.55 };
                    let r = 0.16 + 0.1 * st.progress as f32;
                    out.add.tube(base, r, base[1], base[1] + 1.6 + 1.6 * st.progress as f32, with_a(oc, a), with_a(oc, 0.0), 10);
                }
            }
        }
        "projectile" => {
            let from = anchor(p.s("from").unwrap_or("actorHand"), inst, e, c).map(|a| math::add(a, vec3(p, "fromOffset")));
            let to = anchor(p.s("to").unwrap_or("targetChest"), inst, e, c).map(|a| math::add(a, vec3(p, "toOffset")));
            let size = p.f("size", 0.28) * scale;
            let back = size * if matches!(p.s("style"), Some("arrow" | "shard")) { 1.8 } else { 1.2 };
            let Some((a, b)) = flight_ends(inst, e, from, to, back) else { return };
            let arc = p.f("arc", 0.6) * math::dist(a, b).min(12.0) / 12.0;
            let at = |k: f32| -> V3 {
                let k = k.clamp(0.0, 1.0);
                let q = math::lerp(a, b, k);
                [q[0], q[1] + arc * 4.0 * k * (1.0 - k), q[2]]
            };
            let fu = flight_u(inst, age, u);
            let k = smooth(fu * 0.85 + 0.15 * fu * fu);
            let head = at(k);
            match p.s("style").unwrap_or("orb") {
                "arrow" | "shard" => {
                    let dir = math::sub(at(k + 0.04), head);
                    let shard = p.s("style") == Some("shard");
                    push_fragment(out, c, Part::new(if shard { Unit::Bipyramid } else { Unit::Cube }, align_y(head, dir, if shard { [size * 0.5, size * 1.6, size * 0.5] } else { [0.05, size * 2.6, 0.05] }), [color[0], color[1], color[2]]).glow(0.9));
                    push_fragment(out, c, Part::new(Unit::Octa, align_y(math::add(head, math::mul(math::norm(dir), size * 1.3)), dir, [size * 0.22, size * 0.4, size * 0.22]), [color2[0], color2[1], color2[2]]).glow(1.0));
                }
                _ => {
                    push_fragment(out, c, Part::new(Unit::Sphere, trs(head, [age * 20.0, age * 31.0, 0.0], [size; 3]), [color2[0], color2[1], color2[2]]).glow(1.0));
                    push_fragment(out, c, Part::new(Unit::Sphere, trs(head, [0.0; 3], [size * 2.2; 3]), [color[0], color[1], color[2]]).additive(0.45));
                }
            }
            let n = 10;
            let tail = p.f("trail", 0.35);
            let pts: Vec<V3> = (0..=n).map(|i| at(k - tail * (1.0 - i as f32 / n as f32))).collect();
            let widths: Vec<f32> = (0..=n).map(|i| size * 1.4 * (i as f32 / n as f32)).collect();
            let cols: Vec<[f32; 4]> = (0..=n).map(|i| with_a(color, 0.85 * (i as f32 / n as f32))).collect();
            out.add.ribbon(&pts, &widths, &cols, c.eye);
            if c.particles {
                for j in 0..3 {
                    let h = hash01(inst.seed ^ (age as u64 * 7 + j));
                    let q = at(k - h * tail);
                    out.particles.push(Particle { blend: ParticleBlend::Additive, ..Particle::new([q[0], q[1] + (h - 0.5) * 0.3, q[2]], 0.07, with_a(color, 0.6)) });
                }
            }
        }
        "beam" => {
            let from = anchor(p.s("from").unwrap_or("actorHand"), inst, e, c).map(|a| math::add(a, vec3(p, "fromOffset")));
            let to = match p.num("toForward") {
                Some(len) => from.map(|a| {
                    let yaw = c.index.event_yaw(e).or_else(|| e.actor.as_deref().and_then(|w| c.anchors.get(w)).map(|an| math::yaw_of(an.forward))).unwrap_or(0.0);
                    math::add(a, math::mul(math::yaw_forward(yaw), len))
                }),
                None => anchor(p.s("to").unwrap_or("targetChest"), inst, e, c).map(|a| math::add(a, vec3(p, "toOffset"))),
            };
            let Some((a, b)) = flight_ends(inst, e, from, to, p.f("width", 0.35) * scale * 1.4) else { return };
            let grow = match inst.stop {
                Some(s) if s.pos.is_none() => smooth(age / 3.0).min(flight_u(inst, age, u)),
                _ => smooth(age / 3.0),
            };
            let tip = math::lerp(a, b, grow);
            // 镜头贴着光束轴线时，面向镜头的条带会糊满画面：按镜头到光束的距离淡出。
            let near = {
                let ab = math::sub(tip, a);
                let k = (math::dot(math::sub(c.eye, a), ab) / math::dot(ab, ab).max(1e-6)).clamp(0.0, 1.0);
                math::dist(c.eye, math::add(a, math::mul(ab, k)))
            };
            let fade = (1.0 - smooth((age - (life - 5.0)) / 5.0)) * smooth((near - 0.8) / 2.5);
            let w = p.f("width", 0.35) * scale * (1.0 + 0.15 * (age * 1.7).sin()) * fade;
            let n = 16;
            let pts: Vec<V3> = (0..=n)
                .map(|i| {
                    let k = i as f32 / n as f32;
                    let q = math::lerp(a, tip, k);
                    let wob = (k * 9.0 + age * 0.9).sin() * 0.06 * (1.0 - (2.0 * k - 1.0).abs());
                    [q[0], q[1] + wob, q[2]]
                })
                .collect();
            out.add.ribbon(&pts, &vec![w * 1.9; n + 1], &vec![with_a(color, 0.25 * fade); n + 1], c.eye);
            out.add.ribbon(&pts, &vec![w; n + 1], &vec![with_a(color2, 0.95 * fade); n + 1], c.eye);
            out.parts.push(Part::new(Unit::Sphere, trs(tip, [0.0; 3], [w * 1.4; 3]), [color[0], color[1], color[2]]).additive(0.4 * fade));
            out.parts.push(Part::new(Unit::Sphere, trs(a, [0.0; 3], [w * 1.0; 3]), [color2[0], color2[1], color2[2]]).additive(0.35 * fade));
        }
        "burst" | "ring" | "shatter" => {
            let Some(at) = anchor(p.s("anchor").unwrap_or(default_anchor(&p.kind)), inst, e, c) else { return };
            // 绑定里写了 radius 就用绑定的；没写才跟随事件半径（例如 area 的结算范围）。
            let r = p.num("radius").or(e.radius.map(|v| v as f32)).unwrap_or(1.6) * scale;
            let gy = if p.kind == "shatter" { at[1] } else { c.stage.ground_y(at[0], at[2]).max(at[1] - 0.5) + 0.06 };
            let k = smooth(u);
            let fade = 1.0 - smooth((u - 0.35) / 0.65);
            // 冲击环。
            let rr = r * (0.25 + 0.95 * k);
            let band = (0.18 + 0.25 * (1.0 - k)) * r.max(1.0) * 0.5;
            out.add.annulus([at[0], gy, at[2]], (rr - band).max(0.0), rr, gy, with_a(color, 0.0), with_a(color, 0.9 * fade), 0.0, std::f32::consts::TAU, 40);
            if p.kind != "ring" {
                // 中心闪光与晶片飞散。
                let flash = 1.0 - smooth(age / 6.0);
                let fr = (r * 0.6).min(p.f("flashMax", 1.6)) * (0.5 + k);
                out.parts.push(Part::new(Unit::Sphere, trs(math::add(at, [0.0, if p.kind == "shatter" { 0.0 } else { 0.5 }, 0.0]), [0.0; 3], [fr; 3]), [color2[0], color2[1], color2[2]]).additive(0.6 * flash));
                let n = p.f("shards", if p.kind == "shatter" { 8.0 } else { 10.0 }) as u64;
                for j in 0..n {
                    let h1 = hash01(inst.seed ^ (j * 3 + 1));
                    let h2 = hash01(inst.seed ^ (j * 3 + 2));
                    let ang = (j as f32 + h1 * 0.6) / n as f32 * std::f32::consts::TAU;
                    let out_v = [ang.sin(), 0.0, ang.cos()];
                    let up = if p.kind == "shatter" { 0.6 + h2 } else { 2.2 + h2 * 2.2 };
                    let dist = r * (0.4 + 0.9 * h2) * k;
                    let y = up * age * 0.12 - 0.5 * 0.012 * age * age;
                    let pos = [at[0] + out_v[0] * dist, (if p.kind == "shatter" { at[1] } else { gy }) + y.max(-0.2), at[2] + out_v[2] * dist];
                    let s = p.f("shardSize", 0.22) * (1.0 - u * 0.7) * scale;
                    let cc = if j % 2 == 0 { color } else { color2 };
                    push_fragment(out, c, Part::new(Unit::Bipyramid, trs(pos, [age * 15.0 + h1 * 360.0, h2 * 360.0, age * 9.0], [s * 0.5, s * 1.2, s * 0.5]), [cc[0], cc[1], cc[2]]).glow(0.8));
                }
                if p.kind == "shatter" {
                    // 打断：在施法者胸前画一个碎裂的叉。
                    let a = fade;
                    for s in [-1.0f32, 1.0] {
                        let dir = math::norm(math::add(math::mul(c.cam_right, s), c.cam_up));
                        let off = math::mul(dir, 0.0);
                        push_fragment(out, c, Part::new(Unit::Cube, align_y(math::add(at, off), dir, [0.12, 1.3 * (0.6 + 0.4 * k), 0.12]), [color[0], color[1], color[2]]).additive(0.9 * a));
                    }
                }
            }
            if c.particles && p.kind != "ring" {
                for j in 0..14u64 {
                    let h = hash01(inst.seed ^ (j + 100));
                    let ang = h * std::f32::consts::TAU * 3.0;
                    let dist = r * k * (0.3 + h);
                    out.particles.push(Particle { blend: ParticleBlend::Additive, ..Particle::new([at[0] + ang.sin() * dist, gy + 0.3 + h * 1.5 * k, at[2] + ang.cos() * dist], 0.07 * fade, with_a(color, 0.7 * fade)) });
                }
            }
        }
        "pillar" => {
            let Some(at) = anchor(p.s("anchor").unwrap_or(default_anchor(&p.kind)), inst, e, c) else { return };
            let r = p.f("radius", 0.7) * scale;
            let h = p.f("height", 3.2) * scale;
            let rise = smooth(age / 6.0);
            let fade = 1.0 - smooth((u - 0.55) / 0.45);
            out.add.tube(at, r, at[1], at[1] + h * rise, with_a(color, 0.55 * fade), with_a(color, 0.0), 24);
            out.add.tube(at, r * 0.55, at[1], at[1] + h * 1.2 * rise, with_a(color2, 0.5 * fade), with_a(color2, 0.0), 16);
            for j in 0..3 {
                let k = ((age * 0.05 + j as f32 / 3.0) % 1.0) * fade;
                let y = at[1] + 0.1 + k * h;
                out.add.annulus([at[0], y, at[2]], r * 0.9, r * 1.15, y, with_a(color2, 0.0), with_a(color2, 0.85 * (1.0 - k)), 0.0, std::f32::consts::TAU, 24);
            }
            out.add.annulus([at[0], at[1] + 0.05, at[2]], 0.0, r * 1.6, at[1] + 0.05, with_a(color, 0.5 * fade), with_a(color, 0.0), 0.0, std::f32::consts::TAU, 24);
            if c.particles {
                for j in 0..10u64 {
                    let h = hash01(inst.seed ^ j);
                    let k = (age * 0.04 + h) % 1.0;
                    let ang = h * 40.0;
                    out.particles.push(Particle { blend: ParticleBlend::Additive, ..Particle::new([at[0] + ang.sin() * r, at[1] + k * h * 3.0, at[2] + ang.cos() * r], 0.07, with_a(color2, 0.8 * fade)) });
                }
            }
        }
        "bubble" => {
            let Some(center) = anchor(p.s("anchor").unwrap_or(default_anchor(&p.kind)), inst, e, c) else { return };
            let who_r = e.target.as_deref().and_then(|w| c.anchors.get(w)).map(|a| a.radius).unwrap_or(1.2);
            let r = p.f("radius", who_r * 1.25) * scale;
            let appear = smooth(age / 6.0);
            let end_age = (inst.end - t) as f32;
            let out_k = if inst.broken { 1.0 - smooth((10.0 - end_age) / 10.0) } else { smooth(end_age / 8.0) };
            let k = appear * out_k;
            let pulse = 1.0 + 0.03 * (age * 0.4).sin();
            out.parts.push(Part::new(Unit::Sphere, trs(center, [0.0, age * 2.0, 0.0], [r * pulse * (0.6 + 0.4 * appear); 3]), [color[0], color[1], color[2]]).alpha(0.22 * k));
            for (j, tilt) in [(0, 0.0f32), (1, 60.0), (2, -60.0)] {
                let m = trs(center, [tilt, age * (3.0 + j as f32), 90.0 * j as f32], [r * 1.02 * pulse, 1.0, r * 1.02 * pulse]);
                out.parts.push(Part::new(Unit::Ring, m, [color2[0], color2[1], color2[2]]).additive(0.6 * k));
            }
            if inst.broken && end_age < 10.0 {
                let kk = 1.0 - end_age / 10.0;
                for j in 0..12u64 {
                    let h = hash01(inst.seed ^ j);
                    let dir = math::norm([(h - 0.5) * 2.0, hash01(inst.seed ^ (j + 50)) - 0.3, hash01(inst.seed ^ (j + 90)) - 0.5]);
                    let pos = math::add(center, math::mul(dir, r * (1.0 + kk * 1.5)));
                    push_fragment(out, c, Part::new(Unit::Octa, trs(pos, [h * 360.0, kk * 400.0, 0.0], [0.14 * (1.0 - kk); 3]), [color2[0], color2[1], color2[2]]).glow(1.0));
                }
            }
        }
        "summon" => {
            let Some(at) = anchor(p.s("anchor").unwrap_or(default_anchor(&p.kind)), inst, e, c) else { return };
            let gy = c.stage.ground_y(at[0], at[2]) + 0.05;
            let r = p.f("radius", 1.2) * scale;
            let k = smooth(age / 8.0);
            let fade = 1.0 - smooth((u - 0.6) / 0.4);
            out.add.annulus([at[0], gy, at[2]], r * 0.86, r, gy, with_a(color, 0.9 * fade), with_a(color, 0.9 * fade), age * 0.05, age * 0.05 + std::f32::consts::TAU * k, 36);
            out.add.annulus([at[0], gy, at[2]], r * 0.5, r * 0.58, gy, with_a(color2, 0.8 * fade), with_a(color2, 0.8 * fade), -age * 0.08, -age * 0.08 + std::f32::consts::TAU * k, 28);
            for j in 0..5u64 {
                let a = j as f32 / 5.0 * std::f32::consts::TAU + age * 0.03;
                let rise = smooth((age - 3.0 - j as f32) / 10.0) * fade;
                let pos = [at[0] + a.sin() * r * 0.75, gy - 1.0 + rise * 1.0, at[2] + a.cos() * r * 0.75];
                out.parts.push(Part::new(Unit::Crystal, trs(pos, [a.to_degrees() * 0.2, a.to_degrees(), 12.0], [0.16, 0.9 * rise, 0.16]), [color[0], color[1], color[2]]).glow(0.6));
            }
            out.add.tube([at[0], gy, at[2]], r * 0.7, gy, gy + 2.5 * k, with_a(color, 0.4 * fade), with_a(color, 0.0), 20);
        }
        "sparks" => {
            if !c.particles {
                return;
            }
            let Some(at) = anchor(p.s("anchor").unwrap_or(default_anchor(&p.kind)), inst, e, c) else { return };
            let n = p.f("count", 16.0) as u64;
            for j in 0..n {
                let h1 = hash01(inst.seed ^ j);
                let h2 = hash01(inst.seed ^ (j + 1000));
                let dir = math::norm([h1 - 0.5, h2 * 0.8, hash01(inst.seed ^ (j + 2000)) - 0.5]);
                let pos = math::add(at, [dir[0] * age * 0.15, dir[1] * age * 0.15 - 0.004 * age * age, dir[2] * age * 0.15]);
                out.particles.push(Particle { blend: ParticleBlend::Additive, ..Particle::new(pos, 0.06 * (1.0 - u), with_a(if j % 2 == 0 { color } else { color2 }, 0.8 * (1.0 - u))) });
            }
        }
        "model" => {
            let Some(path) = p.s("path") else { return };
            let Some(at) = anchor(p.s("anchor").unwrap_or(default_anchor(&p.kind)), inst, e, c) else { return };
            let yaw = p.f("yaw", 0.0);
            let root = Mat4::translation(math::add(at, [0.0, p.f("lift", 0.0), 0.0])) * Mat4::rotation_y(yaw) * Mat4::scale([scale; 3]);
            out.models.push(ModelDraw { path: path.into(), animation: p.s("animation").map(str::to_string), local_tick: age as f64, root, alpha: 1.0 });
        }
        "choreography" => {
            let Some(path) = p.s("path") else { return };
            let Some(at) = anchor(p.s("anchor").unwrap_or(default_anchor(&p.kind)), inst, e, c) else { return };
            let yaw = match p.s("yawFrom") {
                Some("actor") => e.actor.as_deref().and_then(|w| c.anchors.get(w)).map(|an| math::yaw_of(an.forward)).unwrap_or(0.0),
                _ => 0.0,
            } + p.f("yaw", 0.0);
            let exclude = p.p.get("exclude").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            out.choreo.push(ChoreoDraw { path: path.into(), local_tick: age as f64 * p.f("speed", 1.0) as f64, origin: math::add(at, vec3(p, "offset")), yaw, exclude });
        }
        "slash" => {
            let Some(at) = anchor(p.s("anchor").unwrap_or(default_anchor(&p.kind)), inst, e, c) else { return };
            let fwd = e.actor.as_deref().and_then(|w| c.anchors.get(w)).map(|an| an.forward).unwrap_or([0.0, 0.0, 1.0]);
            let base = math::yaw_of(fwd);
            let r = p.f("radius", 1.5) * scale;
            let arc = p.f("arc", 150.0);
            let sweep = smooth(age / 4.0);
            let fade = 1.0 - smooth((u - 0.3) / 0.7);
            let n = 18;
            let head = -arc * 0.5 + arc * sweep;
            let pts: Vec<V3> = (0..=n)
                .map(|i| {
                    let a = (base + head - arc * 0.6 * (1.0 - i as f32 / n as f32)).to_radians();
                    let tilt = p.f("tilt", -0.35) * (i as f32 / n as f32 - 0.5);
                    [at[0] + a.sin() * r, at[1] + tilt, at[2] + a.cos() * r]
                })
                .collect();
            let widths: Vec<f32> = (0..=n).map(|i| 0.5 * scale * (i as f32 / n as f32).powf(0.7)).collect();
            let cols: Vec<[f32; 4]> = (0..=n).map(|i| with_a(color, fade * (i as f32 / n as f32))).collect();
            out.add.ribbon(&pts, &widths, &cols, c.eye);
            let cols2: Vec<[f32; 4]> = (0..=n).map(|i| with_a(color2, 0.9 * fade * (i as f32 / n as f32).powi(2))).collect();
            let w2: Vec<f32> = widths.iter().map(|w| w * 0.35).collect();
            out.add.ribbon(&pts, &w2, &cols2, c.eye);
        }
        "shake" => {
            let amp = p.f("amplitude", 0.25);
            let at = inst.fixed.unwrap_or(c.eye);
            let falloff = 1.0 / (1.0 + math::dist(at, c.eye) / 18.0);
            out.shake += amp * (1.0 - u) * falloff;
        }
        "caption" => {
            let text = p
                .s("text")
                .map(str::to_string)
                .or_else(|| e.text("name").map(str::to_string))
                .unwrap_or_else(|| e.ability.as_deref().map(|a| c.visuals.ability_label(a).to_string()).unwrap_or_else(|| e.kind.clone()));
            let a = smooth(age / 4.0) * (1.0 - smooth((u - 0.75) / 0.25));
            out.captions.push((text, a));
        }
        _ => {}
    }
    let _ = (prog(0.0, 0.0, 1.0), Blend::Opaque);
}
