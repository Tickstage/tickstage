
use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::diag::Diags;
use crate::math::{self, V3};

pub mod terrain;

pub const FORMAT: &str = "studio.replay";
pub const VERSION: u32 = 1;

fn d_rate() -> u32 {
    20
}
fn d_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replay {
    pub format: String,
    pub version: u32,
    pub id: String,
    #[serde(default)]
    pub seed: Value,
    #[serde(default = "d_rate")]
    pub tick_rate: u32,
    pub duration_ticks: f64,
    pub actors: Vec<ActorDef>,
    pub frames: Vec<FrameRec>,
    #[serde(default)]
    pub events: Vec<Event>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorDef {
    pub id: String,
    #[serde(default)]
    pub team: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameRec {
    pub tick: f64,
    pub actors: Vec<ActorState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActorState {
    pub id: String,
    pub pos: [f64; 3],
    #[serde(default)]
    pub yaw: f64,
    #[serde(default)]
    pub hp: f64,
    #[serde(default)]
    pub max_hp: f64,
    #[serde(default)]
    pub action: String,
    #[serde(default = "d_true")]
    pub alive: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    pub tick: f64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ability: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Event {
    pub fn num(&self, key: &str) -> Option<f64> {
        self.extra.get(key).and_then(Value::as_f64).filter(|v| v.is_finite())
    }
    pub fn text(&self, key: &str) -> Option<&str> {
        self.extra.get(key).and_then(Value::as_str)
    }
    pub fn key(&self, key: &str) -> Option<String> {
        match self.extra.get(key)? {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }
    pub fn sub_kind(&self) -> Option<String> {
        self.text("op").or_else(|| self.text("reason")).map(|v| format!("{}.{v}", self.kind))
    }
    pub fn cast_key(&self) -> Option<String> {
        self.key("castId")
    }
    pub fn object_key(&self) -> Option<String> {
        let ns = |k: &str| if k == "projectile" { "projectile" } else { "zone" };
        match self.kind.as_str() {
            "telegraph" | "area" | "projectile" => self.key("id").map(|id| format!("{}:{id}", ns(&self.kind))),
            "cancel" => self.key("ref").map(|r| format!("{}:{r}", ns(self.text("kind").unwrap_or("telegraph")))),
            _ => None,
        }
    }
}

pub const KNOWN_EVENTS: &[&str] = &[
    "telegraph", "cast", "channel", "charge", "release", "recover", "interrupt", "cancel", "area", "projectile", "hit", "miss",
    "heal", "shield", "shield_break", "status", "phase", "death", "summon", "spawn", "despawn", "dissipate", "displace",
    "buff", "debuff", "move", "dash", "taunt", "revive", "cue", "control", "reject", "decision",
];

fn is_open(e: &Event) -> bool {
    match e.kind.as_str() {
        "cast" | "channel" => true,
        "telegraph" => e.cast_key().is_some() || e.key("id").is_none(),
        _ => false,
    }
}
fn is_close_kind(k: &str) -> bool {
    matches!(k, "release" | "interrupt" | "cancel")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub key: String,
    pub actor: String,
    pub ability: String,
    pub start: f64,
    pub telegraph: Option<f64>,
    pub cast: Option<f64>,
    pub release: Option<f64>,
    pub end: Option<f64>,
    pub interrupted: bool,
    pub events: Vec<usize>,
}

impl Instance {
    pub fn end_or(&self, fallback_len: f64) -> f64 {
        self.end.unwrap_or(self.start + fallback_len)
    }
}

#[derive(Debug, Clone)]
pub struct Sample<'a> {
    pub present: bool,
    pub pos: V3,
    pub yaw: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub alive: bool,
    pub action: &'a str,
    pub action_since: f64,
    pub vel: V3,
    pub travel: f32,
    pub died_at: Option<f64>,
    pub gone_age: Option<f32>,
    pub extra: &'a Map<String, Value>,
}

struct Key {
    tick: f64,
    state: ActorState,
    travel: f64,
    action_since: f64,
}

pub(crate) struct DisplaySample {
    pub until: f64,
    pub pos: V3,
    pub yaw: f32,
    pub visible: bool,
}

struct Track {
    keys: Vec<Key>,
    display: Option<Vec<DisplaySample>>,
    gone: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ObjectEnd {
    pub tick: f64,
    pub cancelled: bool,
    pub event: usize,
}

pub const GONE_LINGER: f64 = 30.0;

pub struct ReplayIndex {
    pub replay: Replay,
    pub diags: Diags,
    pub actor_ix: HashMap<String, usize>,
    tracks: Vec<Track>,
    pub instances: Vec<Instance>,
    pub event_instance: Vec<Option<usize>>,
    pub object_end: HashMap<usize, ObjectEnd>,
    pub teleport_speed: f64,
    yaw_sign: f64,
    pub terrain: Option<terrain::Terrain>,
}

pub fn load_str(src: &str) -> Result<ReplayIndex, String> {
    let replay: Replay = serde_json::from_str(src).map_err(|e| format!("replay JSON 无效：{e}"))?;
    Ok(ReplayIndex::build(replay))
}

pub fn load_file(path: &std::path::Path) -> Result<ReplayIndex, String> {
    let s = std::fs::read_to_string(path).map_err(|e| format!("读取 {}：{e}", path.display()))?;
    load_str(&s)
}

impl ReplayIndex {
    pub fn build(mut r: Replay) -> ReplayIndex {
        let mut d = Diags::default();
        if r.format != FORMAT {
            d.error("format", "format", format!("期望 \"{FORMAT}\"，实际 \"{}\"", r.format));
        }
        if r.version != VERSION {
            d.warn("version", "version", format!("仅验证过 v{VERSION}，实际 v{}", r.version));
        }
        if r.tick_rate == 0 {
            d.error("tickRate", "tickRate", "tickRate 必须 > 0，按 20 处理");
            r.tick_rate = 20;
        } else if r.tick_rate != 20 {
            d.info("tickRate", "tickRate", format!("tickRate={}（非 20），时间换算按实际值", r.tick_rate));
        }
        if !(r.duration_ticks.is_finite() && r.duration_ticks > 0.0) {
            d.error("durationTicks", "durationTicks", "durationTicks 必须为正数");
        }
        let conv_text = r.extra.get("conventions").and_then(|c| c.get("yaw")).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let yaw_sign = match r.extra.get("yawConvention").and_then(Value::as_str) {
            Some("minecraft") => -1.0,
            Some("studio") => 1.0,
            Some(o) => {
                d.warn("yawConvention", "yawConvention", format!("未知约定 \"{o}\"，按合同 minecraft 处理"));
                -1.0
            }
            None if conv_text.starts_with("studio") => 1.0,
            None => -1.0,
        };

        let mut actor_ix = HashMap::new();
        let mut actors = Vec::new();
        for (i, a) in std::mem::take(&mut r.actors).into_iter().enumerate() {
            if actor_ix.contains_key(&a.id) {
                d.warn("actor.dup", format!("actors[{i}]"), format!("演员 id \"{}\" 重复，保留第一个", a.id));
                continue;
            }
            actor_ix.insert(a.id.clone(), actors.len());
            actors.push(a);
        }
        r.actors = actors;

        let mut frames = std::mem::take(&mut r.frames);
        let was_sorted = frames.windows(2).all(|w| w[0].tick <= w[1].tick);
        if !was_sorted {
            d.info("frames.unsorted", "frames", "帧未按 tick 排序，已稳定排序");
        }
        frames.retain(|f| {
            let ok = f.tick.is_finite();
            if !ok {
                d.warn("frame.tick", "frames", "丢弃 tick 非有限的帧");
            }
            ok
        });
        frames.sort_by(|a, b| a.tick.total_cmp(&b.tick));
        let mut merged: Vec<FrameRec> = Vec::with_capacity(frames.len());
        for f in frames {
            match merged.last_mut() {
                Some(last) if last.tick == f.tick => {
                    d.info("frame.dup", format!("frames@{}", f.tick), "同一 tick 多帧，按出现顺序合并");
                    for s in f.actors {
                        if let Some(x) = last.actors.iter_mut().find(|x| x.id == s.id) {
                            *x = s;
                        } else {
                            last.actors.push(s);
                        }
                    }
                }
                _ => merged.push(f),
            }
        }
        for f in &mut merged {
            let tick = f.tick;
            f.actors.retain(|s| {
                let finite = s.pos.iter().all(|v| v.is_finite()) && s.yaw.is_finite() && s.hp.is_finite() && s.max_hp.is_finite();
                if !finite {
                    d.warn("state.nonfinite", format!("frames@{tick}/{}", s.id), "非有限数值，丢弃该条");
                } else if !actor_ix.contains_key(&s.id) {
                    d.warn("state.unknownActor", format!("frames@{tick}"), format!("未声明的演员 \"{}\"，忽略", s.id));
                }
                finite && actor_ix.contains_key(&s.id)
            });
            let mut seen = std::collections::HashSet::new();
            f.actors.reverse();
            f.actors.retain(|s| seen.insert(s.id.clone()));
            f.actors.sort_by_key(|s| actor_ix[&s.id]);
        }
        r.frames = merged;

        let mut events = std::mem::take(&mut r.events);
        events.retain(|e| {
            let ok = e.tick.is_finite();
            if !ok {
                d.warn("event.tick", "events", "丢弃 tick 非有限的事件");
            }
            ok
        });
        if !events.windows(2).all(|w| w[0].tick <= w[1].tick) {
            d.info("events.unsorted", "events", "事件未按 tick 排序，已稳定排序");
        }
        events.sort_by(|a, b| a.tick.total_cmp(&b.tick));
        for (i, e) in events.iter().enumerate() {
            if !KNOWN_EVENTS.contains(&e.kind.as_str()) {
                d.info("event.unknownType", format!("events[{i}]"), format!("未知事件类型 \"{}\"，走绑定兜底", e.kind));
            }
            for who in e.actor.iter().chain(e.target.iter()) {
                if !actor_ix.contains_key(who) {
                    d.warn("event.unknownActor", format!("events[{i}]"), format!("事件引用未声明演员 \"{who}\""));
                }
            }
        }
        r.events = events;

        let mut tracks: Vec<Track> = (0..r.actors.len()).map(|_| Track { keys: Vec::new(), gone: None, display: None }).collect();
        for f in &r.frames {
            for s in &f.actors {
                let ix = actor_ix[&s.id];
                let tr = &mut tracks[ix];
                let (travel, since) = match tr.keys.last() {
                    Some(prev) => {
                        let dx = s.pos[0] - prev.state.pos[0];
                        let dz = s.pos[2] - prev.state.pos[2];
                        let step = (dx * dx + dz * dz).sqrt();
                        let since = if prev.state.action == s.action { prev.action_since } else { f.tick };
                        (prev.travel + step, since)
                    }
                    None => (0.0, f.tick),
                };
                let since = s.extra.get("actionTick").and_then(Value::as_f64).filter(|v| v.is_finite() && *v <= f.tick).unwrap_or(since);
                tr.keys.push(Key { tick: f.tick, state: s.clone(), travel, action_since: since });
            }
        }
        let last_frame = r.frames.last().map(|f| f.tick).unwrap_or(0.0);
        for (i, tr) in tracks.iter_mut().enumerate() {
            if tr.keys.is_empty() {
                d.warn("actor.noFrames", format!("actors[{i}]"), format!("演员 \"{}\" 没有任何帧", r.actors[i].id));
                continue;
            }
            let removed = r.actors[i].extra.get("removedTick").and_then(Value::as_f64);
            let last = tr.keys.last().unwrap().tick;
            tr.gone = removed.or((last < last_frame).then_some(last));
        }

        let terrain = r.extra.get("terrain").and_then(|v| terrain::Terrain::parse(v, &mut d));
        let mut ix = ReplayIndex {
            replay: r,
            diags: d,
            actor_ix,
            tracks,
            instances: Vec::new(),
            event_instance: Vec::new(),
            object_end: HashMap::new(),
            teleport_speed: 1.2,
            yaw_sign,
            terrain,
        };
        ix.pair_instances();
        ix.pair_objects();
        ix.check_yaw_convention();
        ix.check_terrain();
        ix
    }

    pub fn actor_radius(&self, actor: usize) -> f64 {
        self.replay.actors[actor].extra.get("radius").and_then(Value::as_f64).filter(|r| r.is_finite() && *r > 0.0).unwrap_or(0.5)
    }

    fn check_terrain(&mut self) {
        let mut d = Diags::default();
        let Some(tr) = self.terrain.as_ref() else {
            let marks = self.replay.events.iter().filter(|e| ["blocked", "obstacle", "covered"].iter().any(|k| e.extra.contains_key(*k))).count();
            if marks > 0 {
                self.diags.warn("terrain.missing", "terrain", format!("{marks} 个事件带 blocked/obstacle/covered，但回放没有 terrain 块：场地只能按舞台绘制，无法核对"));
            }
            return;
        };
        let floor = tr.floor;
        let (mut off, mut first_off) = (0usize, None);
        let (mut inside, mut first_inside) = (0usize, None);
        for f in &self.replay.frames {
            for s in &f.actors {
                if (s.pos[1] - floor).abs() > 0.05 {
                    off += 1;
                    first_off.get_or_insert((f.tick, s.id.clone(), s.pos[1]));
                }
                if !s.alive {
                    continue;
                }
                if let Some(o) = tr.obstacles.iter().find(|o| o.active && o.blocks_move && o.contains_xz(s.pos[0], s.pos[2], 1e-3) && s.pos[1] + 0.1 > o.min[1] && s.pos[1] < o.max[1]) {
                    inside += 1;
                    first_inside.get_or_insert((f.tick, s.id.clone(), o.id.clone()));
                }
            }
        }
        if let Some((t, a, y)) = first_off {
            d.warn("terrain.floorMismatch", "frames", format!("{off} 个帧状态的 pos.y 与 terrain.floor={floor} 不一致（首个：tick {t} {a} y={y}）"));
        }
        if let Some((t, a, o)) = first_inside {
            d.warn("terrain.actorInside", "frames", format!("{inside} 个帧状态的演员中心落在挡移动的障碍里（首个：tick {t} {a} 在 \"{o}\" 内）"));
        }
        for (i, e) in self.replay.events.iter().enumerate() {
            for key in ["blocked", "obstacle"] {
                let Some(id) = e.text(key) else { continue };
                let Some(o) = tr.obstacle(id) else {
                    d.warn("terrain.unknownObstacle", format!("events[{i}].{key}"), format!("{} 事件引用了不存在的障碍 \"{id}\"", e.kind));
                    continue;
                };
                let p = if e.kind == "displace" { e.extra.get("to").and_then(Value::as_array).and_then(|a| Some([a.first()?.as_f64()?, a.get(2)?.as_f64()?])) } else { e.pos.map(|p| [p[0], p[2]]) };
                let who = if e.kind == "displace" { e.target.as_deref() } else { None };
                let r = who.and_then(|w| self.actor(w)).map(|a| self.actor_radius(a)).unwrap_or(0.0);
                if let Some(p) = p {
                    let gap = o.dist_xz(p[0], p[1]);
                    if gap > r + 0.1 {
                        d.warn("terrain.blockedMismatch", format!("events[{i}]"), format!("{} 的落点离障碍 \"{id}\" 还有 {:.2} 格（应贴墙，半径 {r}）", e.kind, gap - r));
                    }
                }
            }
        }
        let mut mism = Vec::new();
        for (i, e) in self.replay.events.iter().enumerate() {
            if e.kind != "area" || e.extra.get("cover").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(c) = e.pos else { continue };
            let list = |k: &str| -> Vec<String> { e.extra.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default() };
            for (who, expect) in list("covered").into_iter().map(|w| (w, false)).chain(list("hits").into_iter().map(|w| (w, true))) {
                let Some(a) = self.actor(&who) else { continue };
                let r = self.actor_radius(a);
                let seen = |t: f64| self.sample(a, t).map(|s| tr.visible_from([c[0], c[2]], [s.pos[0] as f64, s.pos[2] as f64], r));
                if seen(e.tick) != Some(expect) && seen(e.tick - 1.0) != Some(expect) {
                    mism.push(format!("events[{i}] {who} 期望{}", if expect { "可见" } else { "被挡" }));
                }
            }
        }
        if !mism.is_empty() {
            d.warn("terrain.coverMismatch", "events", format!("{} 处 cover 结果与地形重算不一致：{}", mism.len(), mism.iter().take(6).cloned().collect::<Vec<_>>().join("；")));
        }
        self.diags.extend(d);
    }

    fn pair_instances(&mut self) {
        let mut open: BTreeMap<String, usize> = BTreeMap::new();
        let mut counter: HashMap<String, usize> = HashMap::new();
        let mut inst: Vec<Instance> = Vec::new();
        let mut map = vec![None; self.replay.events.len()];
        for (ei, e) in self.replay.events.iter().enumerate() {
            let k = e.kind.as_str();
            if !(is_open(e) || is_close_kind(k)) {
                continue;
            }
            let (Some(actor), Some(ability)) = (e.actor.as_deref(), e.ability.as_deref()) else {
                continue;
            };
            let key = match e.cast_key() {
                Some(id) => format!("id:{id}"),
                None => format!("{actor}\u{1f}{ability}"),
            };
            if k == "cancel" && e.object_key().is_some() {
                continue;
            }
            let slot = match open.get(&key) {
                Some(&i) if is_open(e) && stage_rank(k) <= inst[i].stage() => None,
                Some(&i) => Some(i),
                None => None,
            };
            let i = match slot {
                Some(i) => i,
                None => {
                    let n = counter.entry(format!("{actor}/{ability}")).or_insert(0);
                    *n += 1;
                    inst.push(Instance {
                        key: format!("{actor}/{ability}#{n}"),
                        actor: actor.into(),
                        ability: ability.into(),
                        start: e.tick,
                        telegraph: None,
                        cast: None,
                        release: None,
                        end: None,
                        interrupted: false,
                        events: Vec::new(),
                    });
                    open.insert(key.clone(), inst.len() - 1);
                    inst.len() - 1
                }
            };
            let it = &mut inst[i];
            it.events.push(ei);
            map[ei] = Some(i);
            match k {
                "telegraph" => it.telegraph = Some(e.tick),
                "cast" | "channel" => {
                    it.cast.get_or_insert(e.tick);
                }
                "release" => {
                    it.release = Some(e.tick);
                    it.end = Some(e.tick);
                    open.remove(&key);
                }
                _ => {
                    it.interrupted = true;
                    it.end = Some(e.tick);
                    open.remove(&key);
                }
            }
        }
        for (ei, e) in self.replay.events.iter().enumerate() {
            if map[ei].is_some() {
                continue;
            }
            if let (Some(a), Some(ab)) = (e.actor.as_deref(), e.ability.as_deref()) {
                if let Some(i) = inst.iter().rposition(|x| x.actor == a && x.ability == ab && x.start <= e.tick) {
                    map[ei] = Some(i);
                    inst[i].events.push(ei);
                }
            }
        }
        self.instances = inst;
        self.event_instance = map;
    }

    fn pair_objects(&mut self) {
        let mut open: HashMap<String, usize> = HashMap::new();
        let mut ends = HashMap::new();
        for (ei, e) in self.replay.events.iter().enumerate() {
            let Some(k) = e.object_key() else { continue };
            match e.kind.as_str() {
                "telegraph" | "projectile" => {
                    open.insert(k, ei);
                }
                _ => {
                    if let Some(o) = open.remove(&k) {
                        ends.insert(o, ObjectEnd { tick: e.tick, cancelled: e.kind == "cancel", event: ei });
                    }
                }
            }
        }
        self.object_end = ends;
    }

    pub fn event_yaw(&self, e: &Event) -> Option<f32> {
        if let Some(d) = e.extra.get("dir").and_then(Value::as_array) {
            if let (Some(x), Some(z)) = (d.first().and_then(Value::as_f64), d.get(1).and_then(Value::as_f64)) {
                if x * x + z * z > 1e-9 {
                    return Some(math::yaw_of([x as f32, 0.0, z as f32]));
                }
            }
        }
        e.num("yaw").map(|y| math::wrap_deg((y * self.yaw_sign) as f32))
    }

    pub fn yaw_convention(&self) -> &'static str {
        if self.yaw_sign < 0.0 {
            "minecraft"
        } else {
            "studio"
        }
    }

    fn check_yaw_convention(&mut self) {
        let (mut agree, mut mirror) = (0u32, 0u32);
        for tr in &self.tracks {
            for w in tr.keys.windows(2) {
                let (a, b) = (&w[0].state, &w[1].state);
                let (dx, dz) = (b.pos[0] - a.pos[0], b.pos[2] - a.pos[2]);
                let step = (dx * dx + dz * dz).sqrt();
                if step < 0.05 * (w[1].tick - w[0].tick).max(1.0) {
                    continue;
                }
                let move_yaw = math::yaw_of([dx as f32, 0.0, dz as f32]);
                let face = (b.yaw * self.yaw_sign) as f32;
                let mir = (-b.yaw * self.yaw_sign) as f32;
                if math::wrap_deg(move_yaw - face).abs() < 35.0 {
                    agree += 1;
                } else if math::wrap_deg(move_yaw - mir).abs() < 35.0 {
                    mirror += 1;
                }
            }
        }
        if mirror > 8 && mirror > agree * 2 {
            self.diags.warn(
                "yaw.convention",
                "frames",
                format!("移动方向与朝向多数呈镜像（一致 {agree} / 镜像 {mirror}），yaw 约定可能不对；可设置顶层 yawConvention: minecraft|studio"),
            );
        }
    }

    pub fn tick_rate(&self) -> f64 {
        self.replay.tick_rate as f64
    }
    pub fn duration(&self) -> f64 {
        self.replay.duration_ticks
    }
    pub fn actors(&self) -> &[ActorDef] {
        &self.replay.actors
    }
    pub fn events(&self) -> &[Event] {
        &self.replay.events
    }
    pub fn actor(&self, id: &str) -> Option<usize> {
        self.actor_ix.get(id).copied()
    }
    pub fn first_tick(&self, actor: usize) -> Option<f64> {
        self.tracks[actor].keys.first().map(|k| k.tick)
    }
    pub fn last_tick(&self, actor: usize) -> Option<f64> {
        self.tracks[actor].keys.last().map(|k| k.tick)
    }

    pub fn canonical_json(&self) -> String {
        serde_json::to_string(&self.replay).unwrap_or_default()
    }

    pub fn death_tick(&self, actor: usize, at: f64) -> Option<f64> {
        let keys = &self.tracks[actor].keys;
        let mut died = None;
        for k in keys {
            if k.tick > at {
                break;
            }
            if !k.state.alive {
                died.get_or_insert(k.tick);
            } else {
                died = None;
            }
        }
        died
    }

    pub(crate) fn set_display(&mut self, actor: usize, display: Vec<DisplaySample>) {
        debug_assert_eq!(self.tracks[actor].keys.len(), display.len());
        self.tracks[actor].display = Some(display);
    }

    pub fn sample(&self, actor: usize, t: f64) -> Option<Sample<'_>> {
        let keys = &self.tracks[actor].keys;
        let first = keys.first()?;
        let n = keys.partition_point(|k| k.tick <= t);
        let (a, b, u) = if n == 0 {
            (first, first, 0.0)
        } else if n >= keys.len() {
            let l = keys.last().unwrap();
            (l, l, 0.0)
        } else {
            let a = &keys[n - 1];
            let b = &keys[n];
            let span = (b.tick - a.tick).max(1e-9);
            (a, b, ((t - a.tick) / span).clamp(0.0, 1.0))
        };
        let display = self.tracks[actor].display.as_ref().map(|states| &states[n.saturating_sub(1)]);
        let u = if display.is_some() { 0.0 } else { u };
        let sa = &a.state;
        let sb = &b.state;
        let span = (b.tick - a.tick).max(1e-9);
        let dx = sb.pos[0] - sa.pos[0];
        let dy = sb.pos[1] - sa.pos[1];
        let dz = sb.pos[2] - sa.pos[2];
        let step = (dx * dx + dy * dy + dz * dz).sqrt();
        let teleport = !std::ptr::eq(a, b) && step / span > self.teleport_speed;
        let lerp_ok = !teleport && sa.alive == sb.alive;
        let uu = if lerp_ok { u } else { 0.0 };
        let pos = [
            (sa.pos[0] + dx * uu) as f32,
            (sa.pos[1] + dy * uu) as f32,
            (sa.pos[2] + dz * uu) as f32,
        ];
        let ya = (sa.yaw * self.yaw_sign) as f32;
        let yb = (sb.yaw * self.yaw_sign) as f32;
        let yaw = if lerp_ok { math::lerp_yaw(ya, yb, uu as f32) } else { ya };
        let hp = (sa.hp + (sb.hp - sa.hp) * u) as f32;
        let max_hp = sa.max_hp.max(sb.max_hp) as f32;
        let vel = if teleport || std::ptr::eq(a, b) {
            [0.0; 3]
        } else {
            [(dx / span) as f32, 0.0, (dz / span) as f32]
        };
        let travel = if teleport { a.travel } else { a.travel + (b.travel - a.travel) * uu };
        let gone = self.tracks[actor].gone.filter(|_| display.is_none());
        let (pos, yaw, present) = match display {
            Some(s) => (s.pos, s.yaw, s.visible && n > 0 && t < s.until),
            None => (pos, yaw, t >= first.tick && gone.map_or(true, |g| t < g + GONE_LINGER)),
        };
        Some(Sample {
            present,
            gone_age: gone.filter(|g| t >= *g).map(|g| (t - g) as f32),
            pos,
            yaw: math::wrap_deg(yaw),
            hp,
            max_hp,
            alive: sa.alive,
            action: &sa.action,
            action_since: a.action_since,
            vel,
            travel: travel as f32,
            died_at: if sa.alive { None } else { self.death_tick(actor, t) },
            extra: &sa.extra,
        })
    }

    pub fn events_in(&self, a: f64, b: f64) -> std::ops::Range<usize> {
        let ev = &self.replay.events;
        let lo = ev.partition_point(|e| e.tick < a);
        let hi = ev.partition_point(|e| e.tick < b);
        lo..hi
    }

    pub fn phase_of(&self, actor: &str, t: f64) -> (u32, f64) {
        let mut phase = 0u32;
        let mut since = f64::NEG_INFINITY;
        for e in &self.replay.events {
            if e.tick > t {
                break;
            }
            if e.kind == "phase" && e.actor.as_deref() == Some(actor) {
                phase = e.num("phase").map(|p| p.max(0.0) as u32).unwrap_or(phase.max(1) + 1);
                since = e.tick;
            }
        }
        (phase, since)
    }

    pub fn phase_name(&self, actor: &str, t: f64) -> Option<String> {
        let e = self.replay.events.iter().take_while(|e| e.tick <= t).filter(|e| e.kind == "phase" && e.actor.as_deref() == Some(actor)).last()?;
        e.text("name").or(e.text("phase")).map(str::to_string)
    }

    pub fn event_anchor(&self, e: &Event, t: f64) -> Option<V3> {
        if let Some(p) = e.pos {
            return Some(math::f3(p));
        }
        for who in [e.target.as_deref(), e.actor.as_deref()].into_iter().flatten() {
            if let Some(s) = self.actor(who).and_then(|i| self.sample(i, t)) {
                return Some(s.pos);
            }
        }
        None
    }

    pub fn instance_of(&self, event: usize) -> Option<&Instance> {
        self.event_instance.get(event).copied().flatten().map(|i| &self.instances[i])
    }
}

fn stage_rank(k: &str) -> u8 {
    match k {
        "telegraph" => 1,
        "cast" | "channel" => 2,
        _ => 3,
    }
}

impl Instance {
    fn stage(&self) -> u8 {
        if self.cast.is_some() {
            2
        } else if self.telegraph.is_some() {
            1
        } else {
            0
        }
    }
}
