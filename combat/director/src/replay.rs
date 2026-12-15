//! 中立战斗回放 `studio.replay` v1：解析、宽容校验、规范化（乱序/重复）、逐 tick 插值采样、技能实例配对。
//!
//! 本模块不依赖渲染，也不做任何战斗决策：它只读回放里记录的姿态与事件。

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
    /// 未知顶层字段原样保留（例如 `meta`、`yawConvention`）。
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
    /// 字段值作为键（字符串或数字都接受）。
    pub fn key(&self, key: &str) -> Option<String> {
        match self.extra.get(key)? {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }
    /// 子类型 `type.op` 或 `type.reason`（如 shield.gain、interrupt.interrupted），绑定与导演权重优先匹配它。
    pub fn sub_kind(&self) -> Option<String> {
        self.text("op").or_else(|| self.text("reason")).map(|v| format!("{}.{v}", self.kind))
    }
    /// 技能实例的显式配对键 `castId`（可选）。没有时按 (actor, ability) 配对。
    pub fn cast_key(&self) -> Option<String> {
        self.key("castId")
    }
    /// 合同中的"区域 / 投射物"对象：telegraph·area·projectile 带 `id`，cancel 用 `ref`（+ `kind`）指回。
    pub fn object_key(&self) -> Option<String> {
        let ns = |k: &str| if k == "projectile" { "projectile" } else { "zone" };
        match self.kind.as_str() {
            "telegraph" | "area" | "projectile" => self.key("id").map(|id| format!("{}:{id}", ns(&self.kind))),
            "cancel" => self.key("ref").map(|r| format!("{}:{r}", ns(self.text("kind").unwrap_or("telegraph")))),
            _ => None,
        }
    }
}

/// 已知事件类型。未知类型照常保留，走绑定层的通用兜底。
pub const KNOWN_EVENTS: &[&str] = &[
    "telegraph", "cast", "channel", "charge", "release", "recover", "interrupt", "cancel", "area", "projectile", "hit", "miss",
    "heal", "shield", "shield_break", "status", "phase", "death", "summon", "spawn", "despawn", "dissipate", "displace",
    "buff", "debuff", "move", "dash", "taunt", "revive", "cue", "control", "reject", "decision",
];

/// 起手 / 结束类事件，用于技能实例配对。
/// 带 `id` 而无 `castId` 的 telegraph 是合同里的独立"区域"对象（随 release 出现），不另起实例。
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

/// 一次技能施放（telegraph → cast → release / interrupt），由事件配对得到。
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
    /// release / interrupt 的 tick；`None` 表示回放里没有结束事件。
    pub end: Option<f64>,
    pub interrupted: bool,
    pub events: Vec<usize>,
}

impl Instance {
    /// 技能结束（或在缺少结束事件时的兜底）时刻。
    pub fn end_or(&self, fallback_len: f64) -> f64 {
        self.end.unwrap_or(self.start + fallback_len)
    }
}

/// 某演员在某时刻的插值状态。
#[derive(Debug, Clone)]
pub struct Sample<'a> {
    pub present: bool,
    pub pos: V3,
    pub yaw: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub alive: bool,
    pub action: &'a str,
    /// 当前 action 开始的 tick（用于动作内相位）。
    pub action_since: f64,
    /// 本段水平速度（格/tick）。
    pub vel: V3,
    /// 自首帧以来累计水平位移（格），用于步态相位。
    pub travel: f32,
    /// 死亡时刻（若已死亡）。
    pub died_at: Option<f64>,
    /// 已被移除多久（tick）；未移除为 None。
    pub gone_age: Option<f32>,
    pub extra: &'a Map<String, Value>,
}

struct Key {
    tick: f64,
    state: ActorState,
    travel: f64,
    action_since: f64,
}

/// 可选的逐快照显示状态。只影响已绑定演员的镜头、挂点回退和 HUD，不改回放内容。
pub(crate) struct DisplaySample {
    pub until: f64,
    pub pos: V3,
    pub yaw: f32,
    pub visible: bool,
}

struct Track {
    keys: Vec<Key>,
    display: Option<Vec<DisplaySample>>,
    /// 从帧中移除的 tick（合同：召唤物等被移除后不再出现在帧里）。
    gone: Option<f64>,
}

/// telegraph / projectile 对象的结束：由同 id 的 area（结算）或 cancel（取消）决定。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ObjectEnd {
    pub tick: f64,
    pub cancelled: bool,
    pub event: usize,
}

/// 被移除的演员在最后一帧之后仍保留的 tick 数（给消散效果留时间）。
pub const GONE_LINGER: f64 = 30.0;

/// 规范化后的回放及其查询索引。构建后只读，所有采样都是纯函数。
pub struct ReplayIndex {
    pub replay: Replay,
    pub diags: Diags,
    pub actor_ix: HashMap<String, usize>,
    tracks: Vec<Track>,
    pub instances: Vec<Instance>,
    pub event_instance: Vec<Option<usize>>,
    /// 事件下标 → 对象结束（只对带 id 的 telegraph / projectile）。
    pub object_end: HashMap<usize, ObjectEnd>,
    /// 瞬移阈值（格/tick）。超过则两帧之间不插值。
    pub teleport_speed: f64,
    yaw_sign: f64,
    /// 回放自带的场地（顶层 `terrain`，可选）。原始 JSON 仍留在 `replay.extra`，规范化输出不变。
    pub terrain: Option<terrain::Terrain>,
}

/// 解析并规范化。仅在 JSON 结构不合格时返回 Err；其余问题进诊断。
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
        // 合同约定 Minecraft yaw（0→+Z，90→−X）。内部统一为右手系（90→+X），即取反。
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

        // 演员表：去重。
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

        // 帧：按 tick 稳定排序，同 tick 合并（后者覆盖）。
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

        // 事件：稳定排序；未知类型保留。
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

        // 轨道。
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

    /// 演员体型半径（回放 `actors[].radius`，缺省 0.5）。
    pub fn actor_radius(&self, actor: usize) -> f64 {
        self.replay.actors[actor].extra.get("radius").and_then(Value::as_f64).filter(|r| r.is_finite() && *r > 0.0).unwrap_or(0.5)
    }

    /// 地形与回放其余部分的一致性：错位、穿墙、引用不存在的障碍、掩护结果对不上，全部进诊断（不静默带过）。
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
        // 1) 站立高度与 floor。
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
        // 2) 事件引用的障碍。
        for (i, e) in self.replay.events.iter().enumerate() {
            for key in ["blocked", "obstacle"] {
                let Some(id) = e.text(key) else { continue };
                let Some(o) = tr.obstacle(id) else {
                    d.warn("terrain.unknownObstacle", format!("events[{i}].{key}"), format!("{} 事件引用了不存在的障碍 \"{id}\"", e.kind));
                    continue;
                };
                // 截停点 / 撞墙点应贴着这面墙。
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
        // 3) cover 区域：按核心的三线规则从区域中心重算，与 covered / hits 对照（前后两帧都对不上才报）。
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
                // 同一实例再次出现更早阶段的起手 → 视为新一次施放。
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
        // hit/heal/shield 等带 ability 的后续事件挂到最近一次同施法者同技能实例上，便于追溯。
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

    /// 事件方向（内部右手系 yaw）：优先 `dir:[dx,dz]`，其次 `yaw`（按回放约定换算）。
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

    /// 回放的 yaw 约定名（报告用）。
    pub fn yaw_convention(&self) -> &'static str {
        if self.yaw_sign < 0.0 {
            "minecraft"
        } else {
            "studio"
        }
    }

    /// 用"移动方向≈朝向"做 yaw 约定一致性检查（只报诊断，不改数据）。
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

    /// 规范化后的回放 JSON（字节级可比较）。
    pub fn canonical_json(&self) -> String {
        serde_json::to_string(&self.replay).unwrap_or_default()
    }

    /// 首个 `alive=false` 的 tick（之后仍可能 revive）。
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

    /// 纯函数插值采样。`t` 可为小数 tick。演员首帧之前 `present=false`；末帧之后保持末帧。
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
        // 存活切换、瞬移不插值：在下一关键帧之前保持前一帧。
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

    /// 半开区间 `[a, b)` 内的事件下标。
    pub fn events_in(&self, a: f64, b: f64) -> std::ops::Range<usize> {
        let ev = &self.replay.events;
        let lo = ev.partition_point(|e| e.tick < a);
        let hi = ev.partition_point(|e| e.tick < b);
        lo..hi
    }

    /// 某演员在 `t` 时刻的"阶段"值：取 `t` 之前最近一次 `phase` 事件的 `phase` 字段（缺省按出现次数 +1），没有则 0。
    pub fn phase_of(&self, actor: &str, t: f64) -> (u32, f64) {
        let mut phase = 0u32;
        let mut since = f64::NEG_INFINITY;
        for e in &self.replay.events {
            if e.tick > t {
                break;
            }
            if e.kind == "phase" && e.actor.as_deref() == Some(actor) {
                // 数字阶段按值；字符串阶段（合同里的阶段 id）按出现次序，初始形态记为 1。
                phase = e.num("phase").map(|p| p.max(0.0) as u32).unwrap_or(phase.max(1) + 1);
                since = e.tick;
            }
        }
        (phase, since)
    }

    /// 当前阶段的显示名：最近一次 phase 事件的 `name`，其次 `phase` 字符串。
    pub fn phase_name(&self, actor: &str, t: f64) -> Option<String> {
        let e = self.replay.events.iter().take_while(|e| e.tick <= t).filter(|e| e.kind == "phase" && e.actor.as_deref() == Some(actor)).last()?;
        e.text("name").or(e.text("phase")).map(str::to_string)
    }

    /// 解析事件锚点：显式 `pos` → 目标位置 → 施法者位置。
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
