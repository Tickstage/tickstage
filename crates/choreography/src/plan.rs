//! Resolution: a timeline plus run inputs is resolved once, in tick order, into
//! an immutable [`Plan`]. Every discrete decision (triggers, branches, cancels,
//! swaps) is made here; sampling the plan afterwards is a pure function of time,
//! so seeking can never replay or resurrect cancelled child events.

use crate::doc::*;
use crate::issue::{Issue, Issues, Loc};
use crate::library::{limits, Library};
use crate::math::{Affine, Mat3, Vec3};
use crate::pose::{self, Built, PlayControl};
use crate::sample::{Ctx, Point, PointRef};
use serde::Serialize;
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::sync::Arc;

pub const VIEW_FIRST: u8 = 1;
pub const VIEW_THIRD: u8 = 2;
pub const VIEW_SPECTATOR: u8 = 4;
pub const VIEW_ALL: u8 = 7;

pub fn view_mask(views: &[View]) -> u8 {
    views.iter().fold(0, |m, v| {
        m | match v {
            View::First => VIEW_FIRST,
            View::Third => VIEW_THIRD,
            View::Spectator => VIEW_SPECTATOR,
        }
    })
}

pub fn mask_views(mask: u8) -> Vec<View> {
    let mut v = Vec::new();
    if mask & VIEW_FIRST != 0 {
        v.push(View::First);
    }
    if mask & VIEW_THIRD != 0 {
        v.push(View::Third);
    }
    if mask & VIEW_SPECTATOR != 0 {
        v.push(View::Spectator);
    }
    v
}

/// One entry of the downstream event track. `tick` is integer; events at the same
/// tick keep resolution order (`seq`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceEvent {
    pub seq: u32,
    pub tick: u32,
    pub kind: &'static str,
    /// Scope that produced the event (`""` = root / external input).
    pub scope: String,
    /// Actor whose first/third views apply (`""` = none).
    pub owner: String,
    pub target: Option<String>,
    /// Audience; `null` = everyone.
    pub views: Option<Vec<View>>,
    /// World position (sound / cue / camera with an anchor), resolved from the plan.
    pub position: Option<[f64; 3]>,
    pub data: Value,
}

#[derive(Clone, Debug)]
pub struct ScopeRec {
    pub id: String,
    pub script: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub caster: String,
    pub start: u32,
    pub detached: bool,
    pub cancelled_at: Option<u32>,
    bind: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartRef {
    pub model: usize,
    pub part: usize,
}

/// Parts drawn per bone (rig bone order).
pub type Skin = Vec<Vec<PartRef>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Vis {
    pub views: u8,
    pub hidden: bool,
    pub hidden_bones: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Endpoint {
    pub capture: Option<usize>,
    pub position: Vec3,
    pub offset: Vec3,
    pub ground: bool,
}

#[derive(Clone, Debug)]
pub enum CMotion {
    Fixed(Affine),
    Follow { anchor: PointRef, local: Affine, inherit: bool },
    Orbit { anchor: PointRef, offset: Vec3, radius: f64, period: f64, phase: f64, axis: Vec3, face: Face, anchor_space: bool },
    Path { origin: Option<usize>, keys: Vec<(f64, Vec3, Vec3, Ease)>, loop_ticks: Option<f64> },
    Lock { capture: usize, offset: Vec3, ground: bool },
    Travel { from: Endpoint, to: Endpoint, ticks: f64, arc: f64, ease: Ease, face: Face },
}

#[derive(Clone, Debug)]
pub struct MotionSeg {
    pub start: u32,
    pub kind: CMotion,
    pub bob: Option<[f64; 2]>,
    pub spin: f64,
}

#[derive(Clone, Debug)]
pub struct ObjectRec {
    pub id: String,
    pub scope: usize,
    pub owner: String,
    pub rig: usize,
    pub spawn: u32,
    /// Exclusive end tick; the fade-out runs after it.
    pub end: Option<u32>,
    pub fade_in: Option<Fade>,
    pub fade_out: Option<Fade>,
    pub scale: Vec3,
    pub on_cancel: OnCancel,
    pub motions: Vec<MotionSeg>,
    pub skins: Vec<(u32, Arc<Skin>)>,
    pub vis: Vec<(u32, Vis)>,
    pub plays: Vec<usize>,
}

impl ObjectRec {
    /// Last tick (exclusive) at which anything of this object is drawn.
    pub fn draw_end(&self) -> f64 {
        match self.end {
            None => f64::INFINITY,
            Some(e) => f64::from(e) + f64::from(self.fade_out.map_or(0, |f| f.ticks)),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlayRec {
    pub id: String,
    /// Requested name; phase signals are `<local>.<phase>`.
    pub local: String,
    pub object: usize,
    pub scope: usize,
    pub action: usize,
    pub layer: i32,
    pub control: PlayControl,
    pub bone_map: Vec<Option<usize>>,
    pub built: Built,
    version: u32,
    emitted: Vec<(String, u32)>,
}

#[derive(Clone, Debug)]
pub struct CaptureRec {
    pub at: PointRef,
    pub tick: u32,
    /// Self-capture: evaluate the object with only its first `n` motion segments.
    pub seg_limit: Option<usize>,
}

/// Resolved, immutable timeline run.
#[derive(Debug)]
pub struct Plan {
    pub id: String,
    pub duration_ticks: u32,
    pub ground_y: f64,
    pub lib: Arc<Library>,
    pub objects: Vec<ObjectRec>,
    pub scopes: Vec<ScopeRec>,
    pub plays: Vec<PlayRec>,
    pub events: Vec<TraceEvent>,
    // Separate from the public trace so source locations never change the
    // serialized replay or the event ordering.
    event_sources: BTreeMap<u32, Arc<str>>,
    /// Resolution warnings (unresolved references, conflicts, overflow).
    pub issues: Vec<Issue>,
    pub captures: Vec<CaptureRec>,
    pub capture_values: Vec<Affine>,
    pub(crate) play_order: Vec<Vec<usize>>,
    event_points: Vec<(usize, PointRef)>,
}

impl Plan {
    /// Validate, compile and resolve. `inputs` replaces the timeline's default inputs.
    pub fn build(timeline: &Timeline, inputs: Option<&Inputs>) -> Result<Plan, Vec<Issue>> {
        let lib = Arc::new(Library::compile(timeline)?);
        let inputs = inputs.map(|i| i.inputs.clone()).unwrap_or_else(|| timeline.inputs.clone());
        let mut issues = Issues::default();
        for (i, inp) in inputs.iter().enumerate() {
            let n = inp.signal.is_some() as u8 + inp.cancel.is_some() as u8 + inp.release.is_some() as u8;
            if n != 1 {
                issues.error("invalid_value", &Loc::root().key("inputs").index(i), "input needs exactly one of `signal`, `cancel`, `release`");
            }
        }
        if issues.has_errors() {
            return Err(issues.list);
        }
        Ok(Resolver::new(timeline, lib, inputs).run())
    }

    /// Timeline JSON Pointer of the actor or script step that produced an event.
    pub fn event_source(&self, event: &TraceEvent) -> Option<&str> {
        self.event_sources.get(&event.seq).map(AsRef::as_ref)
    }

    pub fn object_index(&self, id: &str) -> Option<usize> {
        self.objects.iter().rposition(|o| o.id == id)
    }
    pub fn object(&self, id: &str) -> Option<&ObjectRec> {
        self.object_index(id).map(|i| &self.objects[i])
    }
    pub fn scope(&self, id: &str) -> Option<&ScopeRec> {
        self.scopes.iter().find(|s| s.id == id)
    }
    pub fn play(&self, id: &str) -> Option<&PlayRec> {
        self.plays.iter().rev().find(|p| p.id == id)
    }

    /// Events with `from <= tick < to`, filtered for `viewer` when given.
    pub fn events_between(&self, from: u32, to: u32, viewer: Option<&crate::sample::Viewer>) -> Vec<&TraceEvent> {
        let a = self.events.partition_point(|e| e.tick < from);
        let b = self.events.partition_point(|e| e.tick < to);
        self.events[a..b].iter().filter(|e| viewer.map_or(true, |v| v.sees_event(e))).collect()
    }
}

// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Work {
    Input(usize),
    RootRun(usize),
    Step { scope: usize, step: Arc<Step>, source: Arc<str> },
    Phase { play: usize, version: u32, name: String },
    Flip { scope: usize, source: Arc<str>, object: usize, bone: usize, parts: Option<Vec<String>>, frames: Arc<Vec<usize>>, interval: u32, total: Option<u32>, index: u32 },
    Expire { object: usize },
}

impl Work {
    fn scope(&self) -> Option<usize> {
        match self {
            Work::Step { scope, .. } | Work::Flip { scope, .. } => Some(*scope),
            _ => None,
        }
    }
}

struct Listener {
    scope: usize,
    step: Arc<Step>,
    source: Arc<str>,
    done: bool,
}

struct Resolver<'t> {
    t: &'t Timeline,
    lib: Arc<Library>,
    inputs: Vec<InputEvent>,
    now: u32,
    seq: u64,
    queue: BinaryHeap<Reverse<(u32, u8, u64)>>,
    work: HashMap<u64, Work>,
    listeners: Vec<Listener>,
    scopes: Vec<ScopeRec>,
    scope_ix: HashMap<String, usize>,
    objects: Vec<ObjectRec>,
    object_ix: HashMap<String, usize>,
    plays: Vec<PlayRec>,
    play_ix: HashMap<String, usize>,
    events: Vec<TraceEvent>,
    event_sources: BTreeMap<u32, Arc<str>>,
    event_points: Vec<(usize, PointRef)>,
    captures: Vec<CaptureRec>,
    input_vars: HashMap<String, Value>,
    fired: Vec<(String, Option<usize>)>,
    issues: Issues,
}

fn join(scope: &str, name: &str) -> String {
    if scope.is_empty() {
        name.to_string()
    } else {
        format!("{scope}/{name}")
    }
}

impl<'t> Resolver<'t> {
    fn new(t: &'t Timeline, lib: Arc<Library>, inputs: Vec<InputEvent>) -> Self {
        let root = ScopeRec { id: String::new(), script: String::new(), parent: None, children: Vec::new(), caster: String::new(), start: 0, detached: false, cancelled_at: None, bind: BTreeMap::new() };
        let mut scope_ix = HashMap::new();
        scope_ix.insert(String::new(), 0);
        Resolver {
            t,
            lib,
            inputs,
            now: 0,
            seq: 0,
            queue: BinaryHeap::new(),
            work: HashMap::new(),
            listeners: Vec::new(),
            scopes: vec![root],
            scope_ix,
            objects: Vec::new(),
            object_ix: HashMap::new(),
            plays: Vec::new(),
            play_ix: HashMap::new(),
            events: Vec::new(),
            event_sources: BTreeMap::new(),
            event_points: Vec::new(),
            captures: Vec::new(),
            input_vars: HashMap::new(),
            fired: Vec::new(),
            issues: Issues::default(),
        }
    }

    fn warn(&mut self, code: &'static str, msg: impl Into<String>) {
        let loc = Loc::root().key(&format!("@tick {}", self.now));
        self.issues.warn(code, &loc, msg);
    }

    fn enqueue(&mut self, tick: u32, class: u8, w: Work) {
        if tick > self.t.duration_ticks {
            return;
        }
        self.seq += 1;
        self.queue.push(Reverse((tick, class, self.seq)));
        self.work.insert(self.seq, w);
    }

    fn trace(&mut self, kind: &'static str, scope: usize, target: Option<String>, views: Option<u8>, data: Value) -> usize {
        let owner = self.scopes[scope].caster.clone();
        self.trace_owned(kind, scope, owner, target, views, data)
    }

    fn trace_owned(&mut self, kind: &'static str, scope: usize, owner: String, target: Option<String>, views: Option<u8>, data: Value) -> usize {
        let seq = self.events.len() as u32;
        self.events.push(TraceEvent {
            seq,
            tick: self.now,
            kind,
            scope: self.scopes[scope].id.clone(),
            owner,
            target,
            views: views.map(mask_views),
            position: None,
            data,
        });
        self.events.len() - 1
    }

    fn run(mut self) -> Plan {
        // Actors exist from tick 0 in the root scope and own themselves.
        let actors = self.t.actors.clone();
        for (i, a) in actors.iter().enumerate() {
            let first = self.events.len();
            self.spawn(0, a, Some(a.id.clone()));
            self.locate(first, format!("/actors/{i}").into());
        }
        for i in 0..self.inputs.len() {
            let tick = self.inputs[i].tick;
            self.enqueue(tick, 0, Work::Input(i));
        }
        for i in 0..self.t.runs.len() {
            let tick = self.t.runs[i].tick;
            self.enqueue(tick, 1, Work::RootRun(i));
        }
        let mut total = 0usize;
        let mut per_tick = 0usize;
        let mut last_tick = u32::MAX;
        while let Some(Reverse((tick, _, seq))) = self.queue.pop() {
            let w = self.work.remove(&seq).expect("queued work");
            if tick != last_tick {
                last_tick = tick;
                per_tick = 0;
            }
            self.now = tick;
            total += 1;
            per_tick += 1;
            if per_tick > limits::WORK_PER_TICK || total > limits::WORK_TOTAL {
                if per_tick == limits::WORK_PER_TICK + 1 || total == limits::WORK_TOTAL + 1 {
                    self.warn("event_overflow", "too many events; the rest of this tick is dropped (check for signal loops)");
                }
                continue;
            }
            if let Some(s) = w.scope() {
                if self.scopes[s].cancelled_at.is_some() {
                    continue;
                }
            }
            self.dispatch(w);
        }
        self.finish()
    }

    fn finish(self) -> Plan {
        let mut play_order: Vec<Vec<usize>> = vec![Vec::new(); self.objects.len()];
        for (oi, o) in self.objects.iter().enumerate() {
            let mut v = o.plays.clone();
            v.sort_by_key(|&p| (self.plays[p].layer, p));
            play_order[oi] = v;
        }
        let mut plan = Plan {
            id: self.t.id.clone(),
            duration_ticks: self.t.duration_ticks,
            ground_y: self.t.ground_y,
            lib: self.lib,
            objects: self.objects,
            scopes: self.scopes,
            plays: self.plays,
            events: self.events,
            event_sources: self.event_sources,
            issues: self.issues.list,
            captures: self.captures,
            capture_values: Vec::new(),
            play_order,
            event_points: self.event_points,
        };
        // Locked points and event positions depend only on the final plan.
        let mut ctx = Ctx::new(&plan, true);
        for i in 0..plan.captures.len() {
            ctx.capture(i);
        }
        let mut positions = Vec::new();
        for (ei, p) in &plan.event_points {
            let tick = f64::from(plan.events[*ei].tick);
            positions.push((*ei, ctx.point(p, tick).translation.to_array()));
        }
        let (values, cycle) = ctx.into_captures();
        if cycle {
            plan.issues.push(Issue { severity: crate::issue::Severity::Warning, code: "cycle", path: String::new(), pointer: String::new(), message: "capture dependency cycle; affected locks fall back to the origin".into() });
        }
        plan.capture_values = values;
        for (ei, p) in positions {
            plan.events[ei].position = Some(p);
        }
        plan
    }

    // ----- lookups -----------------------------------------------------------

    fn chain(&self, scope: usize) -> Vec<usize> {
        let mut v = vec![scope];
        let mut c = scope;
        while let Some(p) = self.scopes[c].parent {
            v.push(p);
            c = p;
        }
        v
    }

    fn find_object(&self, scope: usize, name: &str) -> Option<usize> {
        if let Some(abs) = name.strip_prefix('/') {
            return self.object_ix.get(abs).copied();
        }
        for sc in self.chain(scope) {
            if let Some(abs) = self.scopes[sc].bind.get(name) {
                return self.object_ix.get(abs).copied();
            }
            if let Some(&o) = self.object_ix.get(&join(&self.scopes[sc].id, name)) {
                return Some(o);
            }
        }
        None
    }

    fn find_named(&self, map: &HashMap<String, usize>, scope: usize, name: &str) -> Option<usize> {
        if let Some(abs) = name.strip_prefix('/') {
            return map.get(abs).copied();
        }
        self.chain(scope).into_iter().find_map(|sc| map.get(&join(&self.scopes[sc].id, name)).copied())
    }

    fn find_point(&mut self, scope: usize, r: &str) -> Option<PointRef> {
        let (name, sub) = match r.split_once('#') {
            Some((a, b)) => (a, Some(b)),
            None => (r, None),
        };
        let Some(obj) = self.find_object(scope, name) else {
            self.warn("unresolved_reference", format!("no object `{name}` visible from scope `{}`", self.scopes[scope].id));
            return None;
        };
        let point = match sub {
            None => Point::Root,
            Some(s) => {
                let rig = &self.lib.rigs[self.objects[obj].rig];
                if let Some(k) = rig.socket(s) {
                    Point::Socket(k)
                } else if let Some(b) = rig.bone(s) {
                    Point::Bone(b)
                } else {
                    self.warn("unresolved_reference", format!("object `{}` has no socket or bone `{s}`", self.objects[obj].id));
                    return None;
                }
            }
        };
        Some(PointRef { obj, point })
    }

    fn live_target(&mut self, scope: usize, name: &str, op: &str) -> Option<usize> {
        match self.find_object(scope, name) {
            Some(o) if self.objects[o].end.map_or(true, |e| e > self.now) => Some(o),
            Some(_) => {
                self.warn("target_gone", format!("{op}: object `{name}` was already removed"));
                None
            }
            None => {
                self.warn("unresolved_reference", format!("{op}: no object `{name}` visible from scope `{}`", self.scopes[scope].id));
                None
            }
        }
    }

    fn related(&self, a: usize, b: usize) -> bool {
        self.is_ancestor(a, b) || self.is_ancestor(b, a)
    }

    fn is_ancestor(&self, anc: usize, mut s: usize) -> bool {
        loop {
            if s == anc {
                return true;
            }
            match self.scopes[s].parent {
                Some(p) => s = p,
                None => return false,
            }
        }
    }

    // ----- scopes, signals ---------------------------------------------------

    fn start_scope(&mut self, script: usize, name: &str, parent: usize, caster: String, bind: BTreeMap<String, String>, detached: bool) -> usize {
        let base = join(&self.scopes[parent].id, name);
        let mut id = base.clone();
        let mut n = 2;
        while self.scope_ix.contains_key(&id) {
            id = format!("{base}~{n}");
            n += 1;
        }
        let s = self.scopes.len();
        let script_def = self.lib.scripts[script].clone();
        self.scopes.push(ScopeRec { id: id.clone(), script: script_def.id.clone(), parent: Some(parent), children: Vec::new(), caster, start: self.now, detached, cancelled_at: None, bind });
        self.scopes[parent].children.push(s);
        self.scope_ix.insert(id, s);
        for (i, step) in script_def.steps.iter().enumerate() {
            self.schedule(s, step, format!("/scripts/{script}/steps/{i}").into());
        }
        s
    }

    fn locate(&mut self, first: usize, source: Arc<str>) {
        for event in &self.events[first..] {
            self.event_sources.insert(event.seq, source.clone());
        }
    }

    fn schedule(&mut self, scope: usize, step: &Step, source: Arc<str>) {
        if step.on.is_some() {
            self.listeners.push(Listener { scope, step: Arc::new(step.clone()), source, done: false });
        } else {
            let tick = self.now.saturating_add(step.at.unwrap_or(0));
            self.enqueue(tick, 1, Work::Step { scope, step: Arc::new(step.clone()), source });
        }
    }

    fn emit(&mut self, name: &str, from: Option<usize>, data: Value) {
        let scope = from.unwrap_or(0);
        self.trace("signal", scope, None, None, json!({ "signal": name, "external": from.is_none(), "value": data }));
        self.fired.push((name.to_string(), from));
        let n = self.listeners.len();
        for i in 0..n {
            let l = &self.listeners[i];
            if l.done || l.step.on.as_deref() != Some(name) || self.scopes[l.scope].cancelled_at.is_some() {
                continue;
            }
            if let Some(f) = from {
                if !self.related(l.scope, f) {
                    continue;
                }
            }
            let source = l.source.clone();
            let (scope, step, delay, every) = (l.scope, l.step.clone(), l.step.delay, l.step.every);
            if !every {
                self.listeners[i].done = true;
            }
            self.enqueue(self.now.saturating_add(delay), 1, Work::Step { scope, step, source });
        }
    }

    fn cancel(&mut self, scope: usize, by: usize) {
        if self.scopes[scope].cancelled_at.is_some() {
            return;
        }
        let mut set = vec![scope];
        let mut i = 0;
        while i < set.len() {
            let kids: Vec<usize> = self.scopes[set[i]].children.iter().copied().filter(|&c| !self.scopes[c].detached).collect();
            set.extend(kids);
            i += 1;
        }
        let now = self.now;
        for &s in &set {
            if self.scopes[s].cancelled_at.is_none() {
                self.scopes[s].cancelled_at = Some(now);
            }
        }
        let ids: Vec<String> = set.iter().map(|&s| self.scopes[s].id.clone()).collect();
        self.trace("cancel", by, Some(self.scopes[scope].id.clone()), None, json!({ "scopes": ids }));
        for o in 0..self.objects.len() {
            if set.contains(&self.objects[o].scope) && self.objects[o].on_cancel == OnCancel::Remove {
                self.end_object(o, None, "cancel");
            }
        }
        for p in 0..self.plays.len() {
            if set.contains(&self.plays[p].scope) {
                self.interrupt(p);
            }
        }
    }

    // ----- objects -----------------------------------------------------------

    fn spawn(&mut self, scope: usize, spec: &SpawnSpec, owner_override: Option<String>) -> Option<usize> {
        let id = join(&self.scopes[scope].id, &spec.id);
        if let Some(&prev) = self.object_ix.get(&id) {
            if self.objects[prev].end.map_or(true, |e| e > self.now) {
                self.warn("id_conflict", format!("object `{id}` already exists; spawn skipped"));
                return None;
            }
        }
        if self.objects.len() >= limits::OBJECTS {
            self.warn("limit_exceeded", "too many objects; spawn skipped");
            return None;
        }
        let rig = match (&spec.rig, &spec.model) {
            (Some(r), _) => self.lib.rig(r)?,
            (None, Some(m)) => self.lib.rig_for_model(self.lib.model(m)?),
            _ => return None,
        };
        let mut skin_map: Vec<Option<usize>> = self.lib.rigs[rig].skin.clone();
        for (bone, model) in &spec.skin {
            match (self.lib.rigs[rig].bone(bone), self.lib.model(model)) {
                (Some(b), Some(m)) => skin_map[b] = Some(m),
                _ => self.warn("unresolved_reference", format!("spawn `{id}`: skin bone `{bone}` not in rig")),
            }
        }
        let skin = self.skin_from_models(&skin_map);
        let o = self.objects.len();
        self.objects.push(ObjectRec {
            id: id.clone(),
            scope,
            owner: owner_override.unwrap_or_else(|| self.scopes[scope].caster.clone()),
            rig,
            spawn: self.now,
            end: None,
            fade_in: spec.fade_in,
            fade_out: spec.fade_out,
            scale: spec.scale.map(Vec3::from_array).unwrap_or(Vec3::ONE),
            on_cancel: spec.on_cancel,
            motions: Vec::new(),
            skins: vec![(self.now, Arc::new(skin))],
            vis: vec![(self.now, Vis { views: spec.views.as_deref().map(view_mask).unwrap_or(VIEW_ALL), hidden: false, hidden_bones: Vec::new() })],
            plays: Vec::new(),
        });
        self.object_ix.insert(id.clone(), o);
        let seg = match self.compile_motion(scope, o, &spec.motion) {
            Some(seg) => seg,
            None => {
                self.warn("unresolved_reference", format!("spawn `{id}`: motion could not be resolved; placed at the origin"));
                MotionSeg { start: self.now, kind: CMotion::Fixed(Affine::IDENTITY), bob: None, spin: 0.0 }
            }
        };
        self.objects[o].motions.push(seg);
        if let Some(l) = spec.lifetime {
            self.enqueue(self.now.saturating_add(l), 1, Work::Expire { object: o });
        }
        let what = match (&spec.rig, &spec.model) {
            (Some(r), _) => json!({ "rig": r }),
            (_, Some(m)) => json!({ "model": m }),
            _ => Value::Null,
        };
        let owner = self.objects[o].owner.clone();
        let views = self.objects[o].vis[0].1.views;
        self.trace_owned("spawn", scope, owner, Some(id), Some(views), what);
        Some(o)
    }

    fn skin_from_models(&self, per_bone: &[Option<usize>]) -> Skin {
        per_bone
            .iter()
            .map(|m| match m {
                Some(m) => (0..self.lib.models[*m].parts.len()).map(|p| PartRef { model: *m, part: p }).collect(),
                None => Vec::new(),
            })
            .collect()
    }

    fn end_object(&mut self, o: usize, fade: Option<Fade>, reason: &str) {
        let now = self.now;
        let obj = &mut self.objects[o];
        if obj.end.is_some_and(|e| e <= now) {
            return;
        }
        obj.end = Some(now);
        if fade.is_some() {
            obj.fade_out = fade;
        }
        let (scope, id, owner) = (obj.scope, obj.id.clone(), obj.owner.clone());
        let fade_ticks = obj.fade_out.map_or(0, |f| f.ticks);
        self.trace_owned("remove", scope, owner, Some(id), None, json!({ "reason": reason, "fadeTicks": fade_ticks }));
        let plays = self.objects[o].plays.clone();
        for p in plays {
            let end = self.plays[p].built.end;
            if f64::from(now) < end {
                self.plays[p].version += 1;
            }
        }
    }

    fn deps_reach(&self, from: usize, target: usize) -> bool {
        let mut stack = vec![from];
        let mut seen = vec![false; self.objects.len()];
        while let Some(o) = stack.pop() {
            if o == target {
                return true;
            }
            if std::mem::replace(&mut seen[o], true) {
                continue;
            }
            if let Some(seg) = self.objects[o].motions.last() {
                stack.extend(self.seg_deps(seg));
            }
        }
        false
    }

    fn seg_deps(&self, seg: &MotionSeg) -> Vec<usize> {
        let cap = |c: usize| self.captures[c].at.obj;
        match &seg.kind {
            CMotion::Fixed(_) => vec![],
            CMotion::Follow { anchor, .. } | CMotion::Orbit { anchor, .. } => vec![anchor.obj],
            CMotion::Path { origin, .. } => origin.iter().map(|&c| cap(c)).collect(),
            CMotion::Lock { capture, .. } => vec![cap(*capture)],
            CMotion::Travel { from, to, .. } => from.capture.iter().chain(to.capture.iter()).map(|&c| cap(c)).collect(),
        }
    }

    fn capture(&mut self, at: PointRef, seg_limit: Option<usize>) -> usize {
        self.captures.push(CaptureRec { at, tick: self.now, seg_limit });
        self.captures.len() - 1
    }

    fn endpoint(&mut self, scope: usize, obj: usize, t: &Target, self_seg: usize) -> Option<Endpoint> {
        let capture = match &t.anchor {
            Some(a) => {
                let p = self.find_point(scope, a)?;
                let limit = (p.obj == obj).then_some(self_seg);
                Some(self.capture(p, limit))
            }
            None => None,
        };
        Some(Endpoint { capture, position: Vec3::from_array(t.position.unwrap_or([0.0; 3])), offset: Vec3::from_array(t.offset), ground: t.ground })
    }

    fn compile_motion(&mut self, scope: usize, obj: usize, m: &Motion) -> Option<MotionSeg> {
        let seg_index = self.objects[obj].motions.len();
        let kind = match &m.kind {
            MotionKind::Fixed { position, rotation } => CMotion::Fixed(Affine::trs(Vec3::from_array(*position), Mat3::from_euler_deg(Vec3::from_array(*rotation)), Vec3::ONE)),
            MotionKind::Follow { anchor, offset, rotation, inherit_rotation } => CMotion::Follow {
                anchor: self.find_point(scope, anchor)?,
                local: Affine::trs(Vec3::from_array(*offset), Mat3::from_euler_deg(Vec3::from_array(*rotation)), Vec3::ONE),
                inherit: *inherit_rotation,
            },
            MotionKind::Orbit { anchor, offset, radius, period_ticks, phase, axis, face, anchor_space } => CMotion::Orbit {
                anchor: self.find_point(scope, anchor)?,
                offset: Vec3::from_array(*offset),
                radius: *radius,
                period: *period_ticks,
                phase: *phase,
                axis: Vec3::from_array(*axis).normalized_or(Vec3::Y),
                face: *face,
                anchor_space: *anchor_space,
            },
            MotionKind::Path { anchor, keys, loop_ticks } => {
                let origin = match anchor {
                    Some(a) => {
                        let p = self.find_point(scope, a)?;
                        let limit = (p.obj == obj).then_some(seg_index);
                        Some(self.capture(p, limit))
                    }
                    None => None,
                };
                CMotion::Path { origin, keys: keys.iter().map(|k| (k.t, Vec3::from_array(k.position), Vec3::from_array(k.rotation), k.ease)).collect(), loop_ticks: *loop_ticks }
            }
            MotionKind::Lock { anchor, offset, ground } => {
                let p = self.find_point(scope, anchor)?;
                let limit = (p.obj == obj).then_some(seg_index);
                CMotion::Lock { capture: self.capture(p, limit), offset: Vec3::from_array(*offset), ground: *ground }
            }
            MotionKind::Travel { from, to, ticks, arc, ease, face } => {
                let from = match from {
                    Some(f) => self.endpoint(scope, obj, f, seg_index)?,
                    None if seg_index == 0 => {
                        self.warn("invalid_value", format!("travel of `{}` at spawn needs `from`", self.objects[obj].id));
                        return None;
                    }
                    None => {
                        let c = self.capture(PointRef { obj, point: Point::Root }, Some(seg_index));
                        Endpoint { capture: Some(c), position: Vec3::ZERO, offset: Vec3::ZERO, ground: false }
                    }
                };
                let to = self.endpoint(scope, obj, to, seg_index)?;
                CMotion::Travel { from, to, ticks: f64::from(*ticks), arc: *arc, ease: *ease, face: *face }
            }
        };
        let seg = MotionSeg { start: self.now, kind, bob: m.bob, spin: m.spin };
        // Live anchors (follow/orbit) of another object must not lead back here.
        let live: Vec<usize> = match &seg.kind {
            CMotion::Follow { anchor, .. } | CMotion::Orbit { anchor, .. } => vec![anchor.obj],
            _ => self.seg_deps(&seg).into_iter().filter(|&d| d != obj).collect(),
        };
        if live.iter().any(|&d| self.deps_reach(d, obj)) {
            self.warn("cycle", format!("motion of `{}` would depend on itself; ignored", self.objects[obj].id));
            return None;
        }
        Some(seg)
    }

    // ----- plays -------------------------------------------------------------

    fn rebuild(&mut self, p: usize) {
        let action = &self.lib.actions[self.plays[p].action];
        let built = pose::build(action, &self.plays[p].control);
        let play = &mut self.plays[p];
        play.built = built;
        play.version += 1;
        let version = play.version;
        let now = self.now;
        let mut todo: Vec<(u32, String)> = Vec::new();
        for s in &play.built.spans {
            if s.start.is_finite() && s.start >= f64::from(now) {
                todo.push((s.start as u32, s.name.clone()));
            }
        }
        if play.built.end.is_finite() && play.built.end >= f64::from(now) {
            todo.push((play.built.end.ceil() as u32, "end".into()));
        }
        for (tick, name) in todo {
            self.enqueue(tick, 1, Work::Phase { play: p, version, name });
        }
    }

    fn interrupt(&mut self, p: usize) {
        let now = self.now;
        let play = &self.plays[p];
        if f64::from(now) >= play.built.end || play.control.cut.is_some() {
            return;
        }
        self.plays[p].control.cut = Some(now);
        self.rebuild(p);
        let (scope, id, interrupted) = (self.plays[p].scope, self.plays[p].id.clone(), self.plays[p].built.interrupted);
        if interrupted {
            self.trace("interrupt", scope, Some(id.clone()), None, Value::Null);
            let local = self.plays[p].local.clone();
            self.emit(&format!("{local}.interrupted"), Some(scope), Value::Null);
        }
    }

    fn animate(&mut self, scope: usize, obj: usize, action: usize, name: &str, layer: i32) {
        let base = join(&self.scopes[scope].id, name);
        let mut id = base.clone();
        let mut n = 2;
        while self.play_ix.contains_key(&id) {
            id = format!("{base}~{n}");
            n += 1;
        }
        let lib = self.lib.clone();
        let rig = &lib.rigs[self.objects[obj].rig];
        let act = &lib.actions[action];
        let bone_map: Vec<Option<usize>> = act.bones.iter().map(|b| rig.bone(b)).collect();
        let missing: Vec<&String> = act.bones.iter().zip(&bone_map).filter(|(_, m)| m.is_none()).map(|(b, _)| b).collect();
        if !missing.is_empty() {
            let msg = format!("action `{}` on `{}`: bones {:?} not in rig `{}`, ignored", act.id, self.objects[obj].id, missing, rig.id);
            self.warn("unknown_bone", msg);
        }
        let now = self.now;
        let blend_in = act.blend_in;
        // A newer play on the same layer takes over once it has blended in.
        for &old in &self.objects[obj].plays.clone() {
            if self.plays[old].layer == layer && f64::from(now) < self.plays[old].built.end && self.plays[old].control.superseded.is_none() {
                self.plays[old].control.superseded = Some(now + blend_in);
                self.rebuild(old);
            }
        }
        let control = PlayControl { start: now, ..Default::default() };
        let built = pose::build(act, &control);
        let p = self.plays.len();
        self.plays.push(PlayRec { id: id.clone(), local: name.to_string(), object: obj, scope, action, layer, control, bone_map, built, version: 0, emitted: Vec::new() });
        self.play_ix.insert(id.clone(), p);
        self.objects[obj].plays.push(p);
        let target = self.objects[obj].id.clone();
        self.trace("animate", scope, Some(target), None, json!({ "play": id, "action": act.id, "layer": layer }));
        self.rebuild(p);
    }

    // ----- skins / visibility ------------------------------------------------

    fn set_skin(&mut self, o: usize, skin: Skin) {
        let now = self.now;
        let skins = &mut self.objects[o].skins;
        if skins.last().is_some_and(|(t, _)| *t == now) {
            skins.pop();
        }
        skins.push((now, Arc::new(skin)));
    }

    fn swap_part(&mut self, o: usize, bone: usize, model: usize, parts: Option<&[String]>) -> Vec<String> {
        let mut skin: Skin = (*self.objects[o].skins.last().expect("skin").1).clone();
        let m = &self.lib.models[model];
        let mut missing = Vec::new();
        match parts {
            None => skin[bone] = (0..m.parts.len()).map(|p| PartRef { model, part: p }).collect(),
            Some(names) => {
                for name in names {
                    let new = m.parts.iter().position(|p| &p.id == name).map(|p| PartRef { model, part: p });
                    let list = &mut skin[bone];
                    let pos = list.iter().position(|r| &self.lib.models[r.model].parts[r.part].id == name);
                    match (pos, new) {
                        (Some(i), Some(n)) => list[i] = n,
                        (Some(i), None) => {
                            list.remove(i);
                            missing.push(name.clone());
                        }
                        (None, Some(n)) => list.push(n),
                        (None, None) => missing.push(name.clone()),
                    }
                }
            }
        }
        self.set_skin(o, skin);
        missing
    }

    fn bone_of(&mut self, o: usize, bone: Option<&str>, op: &str) -> Option<usize> {
        match bone {
            None => Some(0),
            Some(b) => {
                let r = self.lib.rigs[self.objects[o].rig].bone(b);
                if r.is_none() {
                    self.warn("unresolved_reference", format!("{op}: object `{}` has no bone `{b}`", self.objects[o].id));
                }
                r
            }
        }
    }

    // ----- dispatch ----------------------------------------------------------

    fn dispatch(&mut self, w: Work) {
        match w {
            Work::Input(i) => {
                let inp = self.inputs[i].clone();
                if let Some(sig) = &inp.signal {
                    self.input_vars.insert(sig.clone(), inp.value.clone());
                    self.emit(sig, None, inp.value.clone());
                } else if let Some(sc) = &inp.cancel {
                    match self.find_named(&self.scope_ix, 0, sc) {
                        Some(s) => self.cancel(s, 0),
                        None => self.warn("unresolved_reference", format!("input cancel: no scope `{sc}`")),
                    }
                } else if let Some(pl) = &inp.release {
                    match self.find_named(&self.play_ix, 0, pl) {
                        Some(p) => self.release(p),
                        None => self.warn("unresolved_reference", format!("input release: no play `{pl}`")),
                    }
                }
            }
            Work::RootRun(i) => {
                let r = self.t.runs[i].clone();
                let Some(script) = self.lib.script(&r.script) else { return };
                let caster = self.resolve_caster(0, r.caster.as_deref());
                let bind = self.resolve_bind(0, &r.bind);
                let name = r.name.clone().unwrap_or_else(|| r.script.clone());
                let s = self.start_scope(script, &name, 0, caster, bind, false);
                let id = self.scopes[s].id.clone();
                self.trace("run", s, Some(id), None, json!({ "script": r.script }));
            }
            Work::Phase { play, version, name } => {
                if self.plays[play].version != version {
                    return;
                }
                let now = self.now;
                if self.plays[play].emitted.iter().any(|(n, t)| *n == name && *t == now) {
                    return;
                }
                self.plays[play].emitted.push((name.clone(), now));
                let (scope, id, local) = (self.plays[play].scope, self.plays[play].id.clone(), self.plays[play].local.clone());
                self.trace("phase", scope, Some(id), None, json!({ "phase": name }));
                self.emit(&format!("{local}.{name}"), Some(scope), Value::Null);
            }
            Work::Flip { scope, source, object, bone, parts, frames, interval, total, index } => {
                if self.objects[object].end.is_some_and(|e| e <= self.now) {
                    return;
                }
                let model = frames[index as usize % frames.len()];
                self.swap_part(object, bone, model, parts.as_deref());
                let target = self.objects[object].id.clone();
                let bone_name = self.lib.rigs[self.objects[object].rig].bones[bone].name.clone();
                let model_id = self.lib.models[model].id.clone();
                let first = self.events.len();
                self.trace("swap_part", scope, Some(target), None, json!({ "bone": bone_name, "model": model_id, "parts": parts, "frame": index }));
                self.locate(first, source.clone());
                if total.map_or(true, |t| index + 1 < t) {
                    self.enqueue(self.now.saturating_add(interval), 1, Work::Flip { scope, source, object, bone, parts, frames, interval, total, index: index + 1 });
                }
            }
            Work::Expire { object } => self.end_object(object, None, "lifetime"),
            Work::Step { scope, step, source } => {
                let first = self.events.len();
                self.step(scope, &step, &source);
                self.locate(first, source);
            }
        }
    }

    fn resolve_caster(&mut self, scope: usize, caster: Option<&str>) -> String {
        match caster {
            None => self.scopes[scope].caster.clone(),
            Some(c) => match self.find_object(scope, c) {
                Some(o) => self.objects[o].id.clone(),
                None => {
                    self.warn("unresolved_reference", format!("caster `{c}` not found"));
                    self.scopes[scope].caster.clone()
                }
            },
        }
    }

    fn resolve_bind(&mut self, scope: usize, bind: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (alias, r) in bind {
            match self.find_object(scope, r) {
                Some(o) => {
                    out.insert(alias.clone(), self.objects[o].id.clone());
                }
                None => self.warn("unresolved_reference", format!("bind `{alias}`: no object `{r}`")),
            }
        }
        out
    }

    fn release(&mut self, p: usize) {
        if self.plays[p].control.release_at.is_some() || f64::from(self.now) >= self.plays[p].built.end {
            return;
        }
        self.plays[p].control.release_at = Some(self.now);
        self.rebuild(p);
        let (scope, id) = (self.plays[p].scope, self.plays[p].id.clone());
        self.trace("release", scope, Some(id), None, Value::Null);
    }

    fn eval_cond(&self, scope: usize, c: &Cond) -> bool {
        match c {
            Cond::Input { input, equals } => self.input_vars.get(input) == Some(equals),
            Cond::Fired { fired } => self.fired.iter().any(|(n, s)| n == fired && s.map_or(true, |s| self.related(scope, s))),
            Cond::All { all } => all.iter().all(|c| self.eval_cond(scope, c)),
            Cond::Any { any } => any.iter().any(|c| self.eval_cond(scope, c)),
            Cond::Not { not } => !self.eval_cond(scope, not),
        }
    }

    fn point_event(&mut self, kind: &'static str, scope: usize, at: Option<&str>, views: Option<u8>, data: Value) {
        let point = at.and_then(|a| self.find_point(scope, a));
        // Target = resolved absolute id (plus `#socket`), like every other event.
        let target = point.map(|p| {
            let id = self.objects[p.obj].id.clone();
            match at.and_then(|a| a.split_once('#')) {
                Some((_, sub)) => format!("{id}#{sub}"),
                None => id,
            }
        });
        let ei = self.trace(kind, scope, target, views, data);
        if let Some(p) = point {
            self.event_points.push((ei, p));
        }
    }

    fn step(&mut self, scope: usize, step: &Step, source: &Arc<str>) {
        match &step.op {
            Op::Spawn(spec) => {
                self.spawn(scope, spec, None);
            }
            Op::Remove { target, fade_out } => {
                if let Some(o) = self.live_target(scope, target, "remove") {
                    self.end_object(o, *fade_out, "remove");
                }
            }
            Op::Move { target, motion } => {
                let Some(o) = self.live_target(scope, target, "move") else { return };
                if let Some(seg) = self.compile_motion(scope, o, motion) {
                    let id = self.objects[o].id.clone();
                    self.objects[o].motions.push(seg);
                    self.trace("move", scope, Some(id), None, serde_json::to_value(motion).unwrap_or(Value::Null));
                }
            }
            Op::Animate { target, action, id, layer } => {
                let Some(o) = self.live_target(scope, target, "animate") else { return };
                let Some(a) = self.lib.action(action) else { return };
                self.animate(scope, o, a, id.as_deref().unwrap_or(action), *layer);
            }
            Op::Release { play } => match self.find_named(&self.play_ix, scope, play) {
                Some(p) => self.release(p),
                None => self.warn("unresolved_reference", format!("release: no play `{play}`")),
            },
            Op::Interrupt { play } => match self.find_named(&self.play_ix, scope, play) {
                Some(p) => self.interrupt(p),
                None => self.warn("unresolved_reference", format!("interrupt: no play `{play}`")),
            },
            Op::SwapPart { target, bone, model, parts } => {
                let Some(o) = self.live_target(scope, target, "swap_part") else { return };
                let Some(b) = self.bone_of(o, bone.as_deref(), "swap_part") else { return };
                let Some(m) = self.lib.model(model) else { return };
                let missing = self.swap_part(o, b, m, parts.as_deref());
                if !missing.is_empty() {
                    self.warn("unresolved_reference", format!("swap_part: parts {missing:?} not in model `{model}`; removed"));
                }
                let id = self.objects[o].id.clone();
                let bone_name = self.lib.rigs[self.objects[o].rig].bones[b].name.clone();
                self.trace("swap_part", scope, Some(id), None, json!({ "bone": bone_name, "model": model, "parts": parts }));
            }
            Op::RemapModel { target, model, skin } => {
                let Some(o) = self.live_target(scope, target, "remap_model") else { return };
                // Listed bones get the whole new model (dropping partial swaps); others keep their state.
                let rig = self.objects[o].rig;
                let mut map: Vec<Option<usize>> = vec![None; self.lib.rigs[rig].bones.len()];
                if let Some(m) = model.as_deref().and_then(|m| self.lib.model(m)) {
                    map[0] = Some(m);
                }
                for (bone, m) in skin {
                    match (self.lib.rigs[rig].bone(bone), self.lib.model(m)) {
                        (Some(b), Some(mi)) => map[b] = Some(mi),
                        _ => self.warn("unresolved_reference", format!("remap_model: bone `{bone}` not in rig")),
                    }
                }
                let fresh = self.skin_from_models(&map);
                let mut s: Skin = (*self.objects[o].skins.last().expect("skin").1).clone();
                for (b, m) in map.iter().enumerate() {
                    if m.is_some() {
                        s[b] = fresh[b].clone();
                    }
                }
                self.set_skin(o, s);
                let id = self.objects[o].id.clone();
                self.trace("remap_model", scope, Some(id), None, json!({ "model": model, "skin": skin }));
            }
            Op::Flipbook { target, bone, parts, frames, interval, cycles } => {
                let Some(o) = self.live_target(scope, target, "flipbook") else { return };
                let Some(b) = self.bone_of(o, bone.as_deref(), "flipbook") else { return };
                let frames: Vec<usize> = frames.iter().filter_map(|f| self.lib.model(f)).collect();
                if frames.is_empty() {
                    return;
                }
                let total = (*cycles > 0).then(|| cycles.saturating_mul(frames.len() as u32));
                let w = Work::Flip { scope, source: source.clone(), object: o, bone: b, parts: parts.clone(), frames: Arc::new(frames), interval: *interval, total, index: 0 };
                self.dispatch(w);
            }
            Op::Visibility { target, visible, views, bone } => {
                let Some(o) = self.live_target(scope, target, "visibility") else { return };
                let mut v = self.objects[o].vis.last().expect("vis").1.clone();
                match bone {
                    Some(b) => {
                        let Some(bi) = self.bone_of(o, Some(b), "visibility") else { return };
                        v.hidden_bones.retain(|&x| x != bi);
                        if *visible == Some(false) {
                            v.hidden_bones.push(bi);
                            v.hidden_bones.sort_unstable();
                        }
                    }
                    None => {
                        if let Some(vis) = visible {
                            v.hidden = !vis;
                        }
                        if let Some(vs) = views {
                            v.views = view_mask(vs);
                        }
                    }
                }
                let now = self.now;
                let list = &mut self.objects[o].vis;
                if list.last().is_some_and(|(t, _)| *t == now) {
                    list.pop();
                }
                list.push((now, v));
                let id = self.objects[o].id.clone();
                self.trace("visibility", scope, Some(id), None, json!({ "visible": visible, "views": views, "bone": bone }));
            }
            Op::Run { script, name, caster, bind, detached } => {
                let Some(si) = self.lib.script(script) else { return };
                let caster = self.resolve_caster(scope, caster.as_deref());
                let bind = self.resolve_bind(scope, bind);
                let s = self.start_scope(si, name.as_deref().unwrap_or(script), scope, caster, bind, *detached);
                let id = self.scopes[s].id.clone();
                self.trace("run", scope, Some(id), None, json!({ "script": script, "detached": detached }));
            }
            Op::Cancel { scope: target } => {
                let s = match target {
                    None => Some(scope),
                    Some(n) => self.find_named(&self.scope_ix, scope, n),
                };
                match s {
                    Some(s) => self.cancel(s, scope),
                    None => self.warn("unresolved_reference", format!("cancel: no scope `{}`", target.as_deref().unwrap_or(""))),
                }
            }
            Op::Emit { signal } => self.emit(signal, Some(scope), Value::Null),
            Op::Branch { when, then, otherwise } => {
                let taken = self.eval_cond(scope, when);
                self.trace("branch", scope, None, None, json!({ "taken": if taken { "then" } else { "else" } }));
                let (branch, steps) = if taken { ("then", then) } else { ("else", otherwise) };
                for (i, s) in steps.iter().enumerate() {
                    self.schedule(scope, s, format!("{source}/{branch}/{i}").into());
                }
            }
            Op::Sound { sound, anchor, volume, pitch, views } => {
                let data = json!({ "sound": sound, "volume": volume, "pitch": pitch });
                self.point_event("sound", scope, anchor.as_deref(), views.as_deref().map(view_mask), data);
            }
            Op::Camera { effect, ticks, params, views } => {
                let mask = views.as_deref().map(view_mask).unwrap_or(VIEW_FIRST | VIEW_THIRD);
                self.trace("camera", scope, None, Some(mask), json!({ "effect": effect, "ticks": ticks, "params": params }));
            }
            Op::Cue { name, anchor, data, views } => {
                let data = json!({ "name": name, "data": data });
                self.point_event("cue", scope, anchor.as_deref(), views.as_deref().map(view_mask), data);
            }
        }
    }
}
