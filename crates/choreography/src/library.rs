//! Parsing, validation and compilation of the static parts of a timeline
//! (models, rigs, poses, actions, scripts) into index-based tables.

use crate::doc::*;
use crate::issue::{Issue, Issues, Loc, Severity};
use crate::math::{Affine, Mat3, Vec3};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub mod limits {
    pub const INPUT_BYTES: usize = 8 * 1024 * 1024;
    pub const DURATION_TICKS: u32 = 72_000;
    pub const BONES_PER_RIG: usize = 256;
    pub const PARTS_PER_MODEL: usize = 4096;
    pub const DEFINITIONS: usize = 4096;
    pub const STEPS_TOTAL: usize = 65_536;
    pub const OBJECTS: usize = 4096;
    pub const WORK_PER_TICK: usize = 10_000;
    pub const WORK_TOTAL: usize = 1_000_000;
}

pub const BUILTIN_PREFIX: &str = "builtin:";
pub const BLOCKMAN: &str = "builtin:blockman";

#[derive(Clone, Debug)]
pub struct Parsed {
    pub timeline: Timeline,
    pub warnings: Vec<Issue>,
}

/// Parse and validate timeline JSON. Errors contain every problem found.
pub fn parse_timeline(text: &str) -> Result<Parsed, Vec<Issue>> {
    let mut issues = Issues::default();
    if text.len() > limits::INPUT_BYTES {
        issues.error("input_too_large", &Loc::root(), format!("input is {} bytes, limit {}", text.len(), limits::INPUT_BYTES));
        return Err(issues.list);
    }
    let raw: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            issues.error("invalid_json", &Loc::root(), e.to_string());
            return Err(issues.list);
        }
    };
    parse_timeline_value(raw)
}

pub fn parse_timeline_value(raw: Value) -> Result<Parsed, Vec<Issue>> {
    let mut issues = Issues::default();
    match raw.get("format").and_then(Value::as_str) {
        Some(FORMAT) => {}
        other => issues.error("invalid_value", &Loc::root().key("format"), format!("expected \"{FORMAT}\", got {other:?}")),
    }
    match raw.get("version").and_then(Value::as_u64) {
        Some(v) if v == u64::from(VERSION) => {}
        _ => issues.error("unsupported_version", &Loc::root().key("version"), format!("only version {VERSION} is supported")),
    }
    if issues.has_errors() {
        return Err(issues.list);
    }
    let timeline: Timeline = match serde_json::from_value(raw.clone()) {
        Ok(t) => t,
        Err(e) => {
            if !locate_schema_errors(&raw, &mut issues) {
                issues.error("schema", &Loc::root(), e.to_string());
            }
            return Err(issues.list);
        }
    };
    let round = serde_json::to_value(&timeline).unwrap_or(Value::Null);
    unknown_fields(&raw, &round, &Loc::root(), &mut issues);
    let _ = Library::compile_into(&timeline, &mut issues);
    if issues.has_errors() {
        return Err(issues.list);
    }
    Ok(Parsed { timeline, warnings: issues.list })
}

pub fn parse_inputs(text: &str) -> Result<Inputs, Vec<Issue>> {
    let mut issues = Issues::default();
    let inputs: Inputs = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            issues.error("invalid_json", &Loc::root(), e.to_string());
            return Err(issues.list);
        }
    };
    for (i, inp) in inputs.inputs.iter().enumerate() {
        check_input(inp, &Loc::root().key("inputs").index(i), &mut issues);
    }
    if issues.has_errors() {
        Err(issues.list)
    } else {
        Ok(inputs)
    }
}

/// Re-deserialize element by element so type errors carry a path (serde stops at the first).
fn locate_schema_errors(raw: &Value, issues: &mut Issues) -> bool {
    fn each<T: serde::de::DeserializeOwned>(raw: &Value, key: &str, issues: &mut Issues) -> bool {
        let mut found = false;
        for (i, v) in raw.get(key).and_then(Value::as_array).into_iter().flatten().enumerate() {
            if let Err(e) = serde_json::from_value::<T>(v.clone()) {
                issues.error("schema", &Loc::root().key(key).index(i), e.to_string());
                found = true;
            }
        }
        found
    }
    fn steps(list: &Value, loc: &Loc, issues: &mut Issues) -> bool {
        let mut found = false;
        for (j, st) in list.as_array().into_iter().flatten().enumerate() {
            if let Err(e) = serde_json::from_value::<Step>(st.clone()) {
                let sl = loc.index(j);
                let nested = ["then", "else"].iter().any(|k| st.get(*k).is_some_and(|l| steps(l, &sl.key(k), issues)));
                if !nested {
                    issues.error("schema", &sl, e.to_string());
                }
                found = true;
            }
        }
        found
    }
    let mut found = false;
    found |= each::<ModelDef>(raw, "models", issues);
    found |= each::<RigDef>(raw, "rigs", issues);
    found |= each::<NamedPose>(raw, "poses", issues);
    found |= each::<ActionDef>(raw, "actions", issues);
    found |= each::<SpawnSpec>(raw, "actors", issues);
    found |= each::<RunDef>(raw, "runs", issues);
    found |= each::<InputEvent>(raw, "inputs", issues);
    for (i, s) in raw.get("scripts").and_then(Value::as_array).into_iter().flatten().enumerate() {
        if let Err(e) = serde_json::from_value::<ScriptDef>(s.clone()) {
            let loc = Loc::root().key("scripts").index(i);
            if !s.get("steps").is_some_and(|l| steps(l, &loc.key("steps"), issues)) {
                issues.error("schema", &loc, e.to_string());
            }
            found = true;
        }
    }
    found
}

/// Keys present in the input but dropped by the typed round trip are unknown.
fn unknown_fields(raw: &Value, round: &Value, loc: &Loc, issues: &mut Issues) {
    match (raw, round) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in a {
                if k.starts_with("x-") {
                    continue;
                }
                match b.get(k) {
                    None => issues.warn("unknown_field", &loc.key(k), format!("unknown field `{k}` is ignored")),
                    Some(rv) => {
                        if !matches!(k.as_str(), "meta" | "params" | "data" | "value" | "equals") {
                            unknown_fields(v, rv, &loc.key(k), issues);
                        }
                    }
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                unknown_fields(x, y, &loc.index(i), issues);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Compiled tables

#[derive(Clone, Debug)]
pub struct CPart {
    pub id: String,
    /// Blocks.
    pub size: Vec3,
    pub origin: Vec3,
    pub rotation: Mat3,
    pub color: [f64; 3],
    pub texture: Option<String>,
    pub emissive: bool,
    pub alpha: f64,
}

#[derive(Clone, Debug)]
pub struct CModel {
    pub id: String,
    pub parts: Vec<CPart>,
}

#[derive(Clone, Debug)]
pub struct CBone {
    pub name: String,
    pub parent: Option<usize>,
    /// Blocks.
    pub pivot: Vec3,
    pub rest: Vec3,
    pub first_person: bool,
}

#[derive(Clone, Debug)]
pub struct CSocket {
    pub name: String,
    pub bone: usize,
    pub local: Affine,
}

/// Bones are stored parents-first, so one forward pass computes world transforms.
#[derive(Clone, Debug)]
pub struct CRig {
    pub id: String,
    pub bones: Vec<CBone>,
    pub sockets: Vec<CSocket>,
    pub skin: Vec<Option<usize>>,
}

impl CRig {
    pub fn bone(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }
    pub fn socket(&self, name: &str) -> Option<usize> {
        self.sockets.iter().position(|s| s.name == name)
    }
}

/// Partial bone channels in blocks/degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChanOpt {
    pub rot: Option<Vec3>,
    pub pos: Option<Vec3>,
    pub scale: Option<Vec3>,
}

pub const TOUCH_ROT: u8 = 1;
pub const TOUCH_POS: u8 = 2;
pub const TOUCH_SCALE: u8 = 4;

#[derive(Clone, Debug)]
pub struct CKey {
    pub at: f64,
    pub pose: Vec<ChanOpt>,
    pub ease: Ease,
}

#[derive(Clone, Debug)]
pub struct CPhase {
    pub name: String,
    pub ticks: Option<u32>,
    pub to: Option<Vec<ChanOpt>>,
    pub ease: Ease,
    pub keys: Vec<CKey>,
    pub loop_ticks: Option<f64>,
}

/// An action over named bones (`bones[i]` ↔ pose index `i`); bound to a rig when played.
#[derive(Clone, Debug)]
pub struct CAction {
    pub id: String,
    pub mode: LayerMode,
    pub blend_in: u32,
    pub blend_out: u32,
    pub interrupt: Interrupt,
    pub bones: Vec<String>,
    pub touched: Vec<u8>,
    pub phases: Vec<CPhase>,
    pub recover: Option<usize>,
}

#[derive(Debug)]
pub struct Library {
    pub models: Vec<CModel>,
    pub rigs: Vec<CRig>,
    pub actions: Vec<CAction>,
    pub scripts: Vec<Arc<ScriptDef>>,
    model_ix: HashMap<String, usize>,
    rig_ix: HashMap<String, usize>,
    action_ix: HashMap<String, usize>,
    script_ix: HashMap<String, usize>,
    /// Single-bone rig synthesized for every model.
    model_rig: Vec<usize>,
}

impl Library {
    pub fn model(&self, id: &str) -> Option<usize> {
        self.model_ix.get(id).copied()
    }
    pub fn rig(&self, id: &str) -> Option<usize> {
        self.rig_ix.get(id).copied()
    }
    pub fn action(&self, id: &str) -> Option<usize> {
        self.action_ix.get(id).copied()
    }
    pub fn script(&self, id: &str) -> Option<usize> {
        self.script_ix.get(id).copied()
    }
    pub fn rig_for_model(&self, model: usize) -> usize {
        self.model_rig[model]
    }

    pub fn compile(t: &Timeline) -> Result<Library, Vec<Issue>> {
        let mut issues = Issues::default();
        let lib = Library::compile_into(t, &mut issues);
        if issues.has_errors() {
            Err(issues.list)
        } else {
            Ok(lib)
        }
    }

    pub(crate) fn compile_into(t: &Timeline, issues: &mut Issues) -> Library {
        let root = Loc::root();
        check_id(&t.id, &root.key("id"), issues);
        if !(1..=limits::DURATION_TICKS).contains(&t.duration_ticks) {
            issues.error("out_of_range", &root.key("durationTicks"), format!("must be 1..={}", limits::DURATION_TICKS));
        }
        finite(t.ground_y, &root.key("groundY"), issues);
        for (name, n) in [("models", t.models.len()), ("rigs", t.rigs.len()), ("poses", t.poses.len()), ("actions", t.actions.len()), ("scripts", t.scripts.len()), ("actors", t.actors.len())] {
            if n > limits::DEFINITIONS {
                issues.error("limit_exceeded", &root.key(name), format!("{n} entries, limit {}", limits::DEFINITIONS));
            }
        }

        let (b_models, b_rigs) = builtin();
        let mut lib = Library {
            models: Vec::new(),
            rigs: Vec::new(),
            actions: Vec::new(),
            scripts: Vec::new(),
            model_ix: HashMap::new(),
            rig_ix: HashMap::new(),
            action_ix: HashMap::new(),
            script_ix: HashMap::new(),
            model_rig: Vec::new(),
        };

        // Models.
        let all_models: Vec<(Loc, &ModelDef, bool)> = b_models
            .iter()
            .map(|m| (Loc::root().key("<builtin>"), m, true))
            .chain(t.models.iter().enumerate().map(|(i, m)| (root.key("models").index(i), m, false)))
            .collect();
        for (loc, m, builtin) in &all_models {
            if !builtin {
                check_user_id(&m.id, &loc.key("id"), issues);
            }
            if lib.model_ix.contains_key(&m.id) {
                issues.error("duplicate_id", &loc.key("id"), format!("model `{}` defined twice", m.id));
                continue;
            }
            if m.parts.len() > limits::PARTS_PER_MODEL {
                issues.error("limit_exceeded", &loc.key("parts"), "too many parts");
            }
            let f = m.unit.factor();
            let mut seen = HashSet::new();
            let mut parts = Vec::new();
            for (pi, p) in m.parts.iter().enumerate() {
                let pl = loc.key("parts").index(pi);
                if p.id.is_empty() || !seen.insert(p.id.clone()) {
                    issues.error("duplicate_id", &pl.key("id"), format!("part id `{}` empty or duplicated", p.id));
                }
                if p.size.iter().any(|v| !v.is_finite() || *v <= 0.0 || *v > 4096.0) {
                    issues.error("out_of_range", &pl.key("size"), "each axis must be in (0, 4096]");
                }
                vec3(p.origin, &pl.key("origin"), issues);
                vec3(p.rotation, &pl.key("rotation"), issues);
                color(p.color, &pl.key("color"), issues);
                if !(0.0..=1.0).contains(&p.alpha) {
                    issues.error("out_of_range", &pl.key("alpha"), "must be in [0, 1]");
                }
                parts.push(CPart {
                    id: p.id.clone(),
                    size: Vec3::from_array(p.size) * f,
                    origin: Vec3::from_array(p.origin) * f,
                    rotation: Mat3::from_euler_deg(Vec3::from_array(p.rotation)),
                    color: p.color,
                    texture: p.texture.clone(),
                    emissive: p.emissive,
                    alpha: p.alpha,
                });
            }
            lib.model_ix.insert(m.id.clone(), lib.models.len());
            lib.models.push(CModel { id: m.id.clone(), parts });
        }

        // Rigs.
        let all_rigs: Vec<(Loc, &RigDef, bool)> = b_rigs
            .iter()
            .map(|r| (Loc::root().key("<builtin>"), r, true))
            .chain(t.rigs.iter().enumerate().map(|(i, r)| (root.key("rigs").index(i), r, false)))
            .collect();
        for (loc, r, builtin) in &all_rigs {
            if !builtin {
                check_user_id(&r.id, &loc.key("id"), issues);
            }
            if lib.rig_ix.contains_key(&r.id) {
                issues.error("duplicate_id", &loc.key("id"), format!("rig `{}` defined twice", r.id));
                continue;
            }
            if let Some(rig) = compile_rig(r, loc, &lib, issues) {
                lib.rig_ix.insert(r.id.clone(), lib.rigs.len());
                lib.rigs.push(rig);
            }
        }
        for mi in 0..lib.models.len() {
            lib.model_rig.push(lib.rigs.len());
            lib.rigs.push(CRig {
                id: format!("model:{}", lib.models[mi].id),
                bones: vec![CBone { name: "root".into(), parent: None, pivot: Vec3::ZERO, rest: Vec3::ZERO, first_person: true }],
                sockets: Vec::new(),
                skin: vec![Some(mi)],
            });
        }

        // Poses.
        let mut poses: HashMap<&str, &Pose> = HashMap::new();
        for (i, p) in t.poses.iter().enumerate() {
            let loc = root.key("poses").index(i);
            check_user_id(&p.id, &loc.key("id"), issues);
            if poses.insert(&p.id, &p.bones).is_some() {
                issues.error("duplicate_id", &loc.key("id"), format!("pose `{}` defined twice", p.id));
            }
        }

        // Actions.
        for (i, a) in t.actions.iter().enumerate() {
            let loc = root.key("actions").index(i);
            check_user_id(&a.id, &loc.key("id"), issues);
            if lib.action_ix.contains_key(&a.id) {
                issues.error("duplicate_id", &loc.key("id"), format!("action `{}` defined twice", a.id));
                continue;
            }
            let ca = compile_action(a, &loc, &poses, issues);
            lib.action_ix.insert(a.id.clone(), lib.actions.len());
            lib.actions.push(ca);
        }

        // Scripts (ids first, so steps can reference later scripts).
        for (i, s) in t.scripts.iter().enumerate() {
            let loc = root.key("scripts").index(i);
            check_user_id(&s.id, &loc.key("id"), issues);
            if lib.script_ix.contains_key(&s.id) {
                issues.error("duplicate_id", &loc.key("id"), format!("script `{}` defined twice", s.id));
                continue;
            }
            lib.script_ix.insert(s.id.clone(), lib.scripts.len());
            lib.scripts.push(Arc::new(s.clone()));
        }
        let mut step_count = 0usize;
        for (i, s) in t.scripts.iter().enumerate() {
            check_steps(&s.steps, &root.key("scripts").index(i).key("steps"), &lib, issues, &mut step_count);
        }
        if step_count > limits::STEPS_TOTAL {
            issues.error("limit_exceeded", &root.key("scripts"), format!("{step_count} steps, limit {}", limits::STEPS_TOTAL));
        }

        let mut actor_ids = HashSet::new();
        for (i, a) in t.actors.iter().enumerate() {
            let loc = root.key("actors").index(i);
            if !actor_ids.insert(a.id.clone()) {
                issues.error("duplicate_id", &loc.key("id"), format!("actor `{}` defined twice", a.id));
            }
            check_spawn(a, &loc, &lib, issues);
        }
        for (i, r) in t.runs.iter().enumerate() {
            let loc = root.key("runs").index(i);
            if lib.script(&r.script).is_none() {
                issues.error("unknown_reference", &loc.key("script"), format!("unknown script `{}`", r.script));
            }
            if let Some(n) = &r.name {
                check_local_name(n, &loc.key("as"), issues);
            }
        }
        for (i, inp) in t.inputs.iter().enumerate() {
            check_input(inp, &root.key("inputs").index(i), issues);
        }
        lib
    }
}

fn compile_rig(r: &RigDef, loc: &Loc, lib: &Library, issues: &mut Issues) -> Option<CRig> {
    let f = r.unit.factor();
    if r.bones.is_empty() || r.bones.len() > limits::BONES_PER_RIG {
        issues.error("out_of_range", &loc.key("bones"), format!("1..={} bones required", limits::BONES_PER_RIG));
        return None;
    }
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for (i, b) in r.bones.iter().enumerate() {
        if b.name.is_empty() || by_name.insert(&b.name, i).is_some() {
            issues.error("duplicate_id", &loc.key("bones").index(i).key("name"), format!("bone `{}` empty or duplicated", b.name));
            return None;
        }
        vec3(b.pivot, &loc.key("bones").index(i).key("pivot"), issues);
        vec3(b.rotation, &loc.key("bones").index(i).key("rotation"), issues);
    }
    // Topological order, parents first.
    let mut order: Vec<usize> = Vec::new();
    let mut state = vec![0u8; r.bones.len()];
    for start in 0..r.bones.len() {
        let mut chain = Vec::new();
        let mut cur = Some(start);
        while let Some(c) = cur {
            match state[c] {
                2 => break,
                1 => {
                    issues.error("cycle", &loc.key("bones").index(c).key("parent"), format!("bone hierarchy has a cycle at `{}`", r.bones[c].name));
                    return None;
                }
                _ => {}
            }
            state[c] = 1;
            chain.push(c);
            cur = match &r.bones[c].parent {
                None => None,
                Some(p) => match by_name.get(p.as_str()) {
                    Some(&pi) => Some(pi),
                    None => {
                        issues.error("unknown_reference", &loc.key("bones").index(c).key("parent"), format!("unknown parent bone `{p}`"));
                        return None;
                    }
                },
            };
        }
        for &c in chain.iter().rev() {
            state[c] = 2;
            order.push(c);
        }
    }
    let new_index: HashMap<usize, usize> = order.iter().enumerate().map(|(n, &o)| (o, n)).collect();
    let bones: Vec<CBone> = order
        .iter()
        .map(|&o| {
            let b = &r.bones[o];
            CBone {
                name: b.name.clone(),
                parent: b.parent.as_ref().map(|p| new_index[&by_name[p.as_str()]]),
                pivot: Vec3::from_array(b.pivot) * f,
                rest: Vec3::from_array(b.rotation),
                first_person: b.first_person,
            }
        })
        .collect();
    let bone_of = |name: &str| bones.iter().position(|b| b.name == name);
    let mut sockets = Vec::new();
    for (i, s) in r.sockets.iter().enumerate() {
        let sl = loc.key("sockets").index(i);
        if bone_of(&s.name).is_some() || sockets.iter().any(|x: &CSocket| x.name == s.name) {
            issues.error("duplicate_id", &sl.key("name"), format!("socket `{}` clashes with a bone or socket", s.name));
        }
        vec3(s.offset, &sl.key("offset"), issues);
        vec3(s.rotation, &sl.key("rotation"), issues);
        match bone_of(&s.bone) {
            Some(b) => sockets.push(CSocket {
                name: s.name.clone(),
                bone: b,
                local: Affine::trs(Vec3::from_array(s.offset) * f, Mat3::from_euler_deg(Vec3::from_array(s.rotation)), Vec3::ONE),
            }),
            None => issues.error("unknown_reference", &sl.key("bone"), format!("unknown bone `{}`", s.bone)),
        }
    }
    let mut skin = vec![None; bones.len()];
    for (bone, model) in &r.skin {
        let sl = loc.key("skin").key(bone);
        match (bone_of(bone), lib.model(model)) {
            (Some(b), Some(m)) => skin[b] = Some(m),
            (None, _) => issues.error("unknown_reference", &sl, format!("unknown bone `{bone}`")),
            (_, None) => issues.error("unknown_reference", &sl, format!("unknown model `{model}`")),
        }
    }
    Some(CRig { id: r.id.clone(), bones, sockets, skin })
}

fn compile_action(a: &ActionDef, loc: &Loc, poses: &HashMap<&str, &Pose>, issues: &mut Issues) -> CAction {
    let f = a.unit.factor();
    let mut bones: Vec<String> = Vec::new();
    let mut touched: Vec<u8> = Vec::new();
    // Collect every bone the action touches, in first-seen order.
    let resolve = |r: &PoseRef, l: &Loc, issues: &mut Issues| -> Option<Pose> {
        match r {
            PoseRef::Inline(p) => Some(p.clone()),
            PoseRef::Named(n) => match poses.get(n.as_str()) {
                Some(p) => Some((*p).clone()),
                None => {
                    issues.error("unknown_reference", l, format!("unknown pose `{n}`"));
                    None
                }
            },
        }
    };
    type Resolved = (Option<Pose>, Vec<(f64, Pose, Ease)>);
    let mut resolved_phases: Vec<Resolved> = Vec::new();
    if a.phases.is_empty() {
        issues.error("missing_field", &loc.key("phases"), "at least one phase required");
    }
    let mut names = HashSet::new();
    for (pi, p) in a.phases.iter().enumerate() {
        let pl = loc.key("phases").index(pi);
        if p.name.is_empty() || !names.insert(p.name.clone()) {
            issues.error("duplicate_id", &pl.key("name"), format!("phase `{}` empty or duplicated", p.name));
        }
        if p.to.is_some() && !p.keys.is_empty() {
            issues.error("invalid_value", &pl, "use either `to` or `keys`, not both");
        }
        let to = p.to.as_ref().and_then(|r| resolve(r, &pl.key("to"), issues));
        let mut keys = Vec::new();
        let mut last = -1.0;
        for (ki, k) in p.keys.iter().enumerate() {
            if !k.at.is_finite() || k.at < 0.0 || k.at <= last {
                issues.error("invalid_order", &pl.key("keys").index(ki).key("at"), "key `at` must be >= 0 and strictly increasing");
            }
            last = k.at;
            if let Some(pose) = resolve(&k.pose, &pl.key("keys").index(ki).key("pose"), issues) {
                keys.push((k.at, pose, k.ease));
            }
        }
        if let Some(l) = p.loop_ticks {
            if !(l.is_finite() && l > 0.0) || p.keys.is_empty() {
                issues.error("out_of_range", &pl.key("loop"), "`loop` must be > 0 and needs `keys`");
            }
        }
        for pose in to.iter().chain(keys.iter().map(|(_, p, _)| p)) {
            for (bone, bp) in pose {
                let ix = match bones.iter().position(|b| b == bone) {
                    Some(ix) => ix,
                    None => {
                        bones.push(bone.clone());
                        touched.push(0);
                        bones.len() - 1
                    }
                };
                touched[ix] |= (bp.rot.is_some() as u8 * TOUCH_ROT) | (bp.pos.is_some() as u8 * TOUCH_POS) | (bp.scale.is_some() as u8 * TOUCH_SCALE);
                for v in [bp.rot, bp.pos, bp.scale].into_iter().flatten() {
                    vec3(v, &pl.key("pose").key(bone), issues);
                }
            }
        }
        resolved_phases.push((to, keys));
    }
    let to_chan = |pose: &Pose| -> Vec<ChanOpt> {
        bones
            .iter()
            .map(|b| match pose.get(b) {
                None => ChanOpt::default(),
                Some(bp) => ChanOpt {
                    rot: bp.rot.map(Vec3::from_array),
                    pos: bp.pos.map(|p| Vec3::from_array(p) * f),
                    scale: bp.scale.map(Vec3::from_array),
                },
            })
            .collect()
    };
    let phases: Vec<CPhase> = a
        .phases
        .iter()
        .zip(&resolved_phases)
        .map(|(p, (to, keys))| CPhase {
            name: p.name.clone(),
            ticks: p.ticks,
            to: to.as_ref().map(&to_chan),
            ease: p.ease,
            keys: keys.iter().map(|(at, pose, ease)| CKey { at: *at, pose: to_chan(pose), ease: *ease }).collect(),
            loop_ticks: p.loop_ticks,
        })
        .collect();
    let recover = phases.iter().position(|p| p.name == "recover");
    CAction {
        id: a.id.clone(),
        mode: a.mode,
        blend_in: a.blend_in,
        blend_out: a.blend_out,
        interrupt: a.interrupt,
        bones,
        touched,
        phases,
        recover,
    }
}

fn check_steps(steps: &[Step], loc: &Loc, lib: &Library, issues: &mut Issues, count: &mut usize) {
    for (i, s) in steps.iter().enumerate() {
        *count += 1;
        let sl = loc.index(i);
        if s.at.is_some() && s.on.is_some() {
            issues.error("invalid_value", &sl, "use either `at` or `on`, not both");
        }
        if s.on.is_none() && (s.every || s.delay > 0) {
            issues.warn("invalid_value", &sl, "`every`/`delay` only apply to `on` triggers");
        }
        match &s.op {
            Op::Spawn(spec) => check_spawn(spec, &sl, lib, issues),
            Op::Move { motion, .. } => check_motion(motion, &sl.key("motion"), issues),
            Op::Animate { action, id, .. } => {
                if lib.action(action).is_none() {
                    issues.error("unknown_reference", &sl.key("action"), format!("unknown action `{action}`"));
                }
                if let Some(id) = id {
                    check_local_name(id, &sl.key("id"), issues);
                }
            }
            Op::SwapPart { model, .. } => {
                if lib.model(model).is_none() {
                    issues.error("unknown_reference", &sl.key("model"), format!("unknown model `{model}`"));
                }
            }
            Op::RemapModel { model, skin, .. } => {
                if model.is_none() && skin.is_empty() {
                    issues.error("missing_field", &sl, "remap_model needs `model` or `skin`");
                }
                for m in model.iter().chain(skin.values()) {
                    if lib.model(m).is_none() {
                        issues.error("unknown_reference", &sl.key("model"), format!("unknown model `{m}`"));
                    }
                }
            }
            Op::Flipbook { frames, interval, .. } => {
                if frames.is_empty() || *interval == 0 {
                    issues.error("out_of_range", &sl, "flipbook needs frames and interval >= 1");
                }
                for (fi, m) in frames.iter().enumerate() {
                    if lib.model(m).is_none() {
                        issues.error("unknown_reference", &sl.key("frames").index(fi), format!("unknown model `{m}`"));
                    }
                }
            }
            Op::Visibility { visible, views, .. } => {
                if visible.is_none() && views.is_none() {
                    issues.error("missing_field", &sl, "visibility needs `visible` or `views`");
                }
            }
            Op::Run { script, name, .. } => {
                if lib.script(script).is_none() {
                    issues.error("unknown_reference", &sl.key("script"), format!("unknown script `{script}`"));
                }
                if let Some(n) = name {
                    check_local_name(n, &sl.key("as"), issues);
                }
            }
            Op::Branch { then, otherwise, .. } => {
                check_steps(then, &sl.key("then"), lib, issues, count);
                check_steps(otherwise, &sl.key("else"), lib, issues, count);
            }
            Op::Sound { volume, pitch, .. } => {
                if !(volume.is_finite() && *volume >= 0.0 && pitch.is_finite() && *pitch > 0.0) {
                    issues.error("out_of_range", &sl, "volume >= 0, pitch > 0");
                }
            }
            Op::Remove { .. } | Op::Release { .. } | Op::Interrupt { .. } | Op::Cancel { .. } | Op::Emit { .. } | Op::Camera { .. } | Op::Cue { .. } => {}
        }
    }
}

fn check_spawn(s: &SpawnSpec, loc: &Loc, lib: &Library, issues: &mut Issues) {
    check_local_name(&s.id, &loc.key("id"), issues);
    match (&s.rig, &s.model) {
        (Some(r), None) => {
            if lib.rig(r).is_none() {
                issues.error("unknown_reference", &loc.key("rig"), format!("unknown rig `{r}`"));
            }
        }
        (None, Some(m)) => {
            if lib.model(m).is_none() {
                issues.error("unknown_reference", &loc.key("model"), format!("unknown model `{m}`"));
            }
        }
        _ => issues.error("invalid_value", loc, "spawn needs exactly one of `rig` or `model`"),
    }
    for m in s.skin.values() {
        if lib.model(m).is_none() {
            issues.error("unknown_reference", &loc.key("skin"), format!("unknown model `{m}`"));
        }
    }
    if let Some(sc) = s.scale {
        vec3(sc, &loc.key("scale"), issues);
    }
    check_motion(&s.motion, &loc.key("motion"), issues);
}

fn check_motion(m: &Motion, loc: &Loc, issues: &mut Issues) {
    if let Some([amp, period]) = m.bob {
        if !(amp.is_finite() && period.is_finite() && period > 0.0) {
            issues.error("out_of_range", &loc.key("bob"), "bob = [amplitude, period > 0]");
        }
    }
    finite(m.spin, &loc.key("spin"), issues);
    match &m.kind {
        MotionKind::Fixed { position, rotation } => {
            vec3(*position, &loc.key("position"), issues);
            vec3(*rotation, &loc.key("rotation"), issues);
        }
        MotionKind::Follow { offset, rotation, .. } => {
            vec3(*offset, &loc.key("offset"), issues);
            vec3(*rotation, &loc.key("rotation"), issues);
        }
        MotionKind::Orbit { offset, radius, period_ticks, phase, axis, .. } => {
            vec3(*offset, &loc.key("offset"), issues);
            if !(period_ticks.is_finite() && *period_ticks != 0.0) {
                issues.error("out_of_range", &loc.key("periodTicks"), "must be non-zero (negative = reverse)");
            }
            finite(*radius, &loc.key("radius"), issues);
            finite(*phase, &loc.key("phase"), issues);
            if Vec3::from_array(*axis).length() < 1e-9 {
                issues.error("degenerate", &loc.key("axis"), "axis must be non-zero");
            }
        }
        MotionKind::Path { keys, loop_ticks, .. } => {
            if keys.is_empty() {
                issues.error("missing_field", &loc.key("keys"), "path needs at least one key");
            }
            let mut last = -1.0;
            for (i, k) in keys.iter().enumerate() {
                if !k.t.is_finite() || k.t < 0.0 || k.t <= last {
                    issues.error("invalid_order", &loc.key("keys").index(i).key("t"), "`t` must be >= 0 and strictly increasing");
                }
                last = k.t;
                vec3(k.position, &loc.key("keys").index(i).key("position"), issues);
                vec3(k.rotation, &loc.key("keys").index(i).key("rotation"), issues);
            }
            if let Some(l) = loop_ticks {
                if !(l.is_finite() && *l > 0.0) {
                    issues.error("out_of_range", &loc.key("loop"), "must be > 0");
                }
            }
        }
        MotionKind::Lock { offset, .. } => vec3(*offset, &loc.key("offset"), issues),
        MotionKind::Travel { from, to, ticks, arc, .. } => {
            for (name, t) in from.iter().map(|f| ("from", f)).chain(std::iter::once(("to", to))) {
                if t.anchor.is_some() == t.position.is_some() {
                    issues.error("invalid_value", &loc.key(name), "target needs exactly one of `anchor` or `position`");
                }
                if let Some(p) = t.position {
                    vec3(p, &loc.key(name).key("position"), issues);
                }
                vec3(t.offset, &loc.key(name).key("offset"), issues);
            }
            if *ticks == 0 {
                issues.error("out_of_range", &loc.key("ticks"), "must be >= 1");
            }
            finite(*arc, &loc.key("arc"), issues);
        }
    }
}

fn check_input(inp: &InputEvent, loc: &Loc, issues: &mut Issues) {
    let n = inp.signal.is_some() as u8 + inp.cancel.is_some() as u8 + inp.release.is_some() as u8;
    if n != 1 {
        issues.error("invalid_value", loc, "input needs exactly one of `signal`, `cancel`, `release`");
    }
}

fn check_id(id: &str, loc: &Loc, issues: &mut Issues) {
    let ok = !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'));
    if !ok {
        issues.error("invalid_value", loc, format!("id `{id}` must be 1..=128 chars of [A-Za-z0-9._:-]"));
    }
}

fn check_user_id(id: &str, loc: &Loc, issues: &mut Issues) {
    check_id(id, loc, issues);
    if id.starts_with(BUILTIN_PREFIX) {
        issues.error("invalid_value", loc, "the `builtin:` prefix is reserved");
    }
}

/// Object/scope/play names: no `/` or `#` (they are path and socket separators).
fn check_local_name(id: &str, loc: &Loc, issues: &mut Issues) {
    let ok = !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !ok {
        issues.error("invalid_value", loc, format!("name `{id}` must be 1..=64 chars of [A-Za-z0-9._-]"));
    }
}

fn finite(v: f64, loc: &Loc, issues: &mut Issues) {
    if !v.is_finite() || v.abs() > 1e6 {
        issues.error("out_of_range", loc, "must be finite with |v| <= 1e6");
    }
}

fn vec3(v: [f64; 3], loc: &Loc, issues: &mut Issues) {
    if v.iter().any(|x| !x.is_finite() || x.abs() > 1e6) {
        issues.error("out_of_range", loc, "components must be finite with |v| <= 1e6");
    }
}

fn color(c: [f64; 3], loc: &Loc, issues: &mut Issues) {
    if c.iter().any(|x| !(0.0..=1.0).contains(x)) {
        issues.error("out_of_range", loc, "color components must be in [0, 1]");
    }
}

pub fn has_errors(list: &[Issue]) -> bool {
    list.iter().any(|i| i.severity == Severity::Error)
}

// ---------------------------------------------------------------------------
// Built-in original block figure (px units, faces +Z, right side at -X).

fn part(id: &str, size: [f64; 3], origin: [f64; 3], color: [f64; 3]) -> PartDef {
    PartDef { id: id.into(), size, origin, rotation: [0.0; 3], color, texture: None, emissive: false, alpha: 1.0 }
}

fn model(id: &str, parts: Vec<PartDef>) -> ModelDef {
    ModelDef { id: format!("{BLOCKMAN}.{id}"), unit: Unit::Px, parts }
}

fn bone(name: &str, parent: Option<&str>, pivot: [f64; 3], first_person: bool) -> BoneDef {
    BoneDef { name: name.into(), parent: parent.map(Into::into), pivot, rotation: [0.0; 3], first_person }
}

fn socket(name: &str, bone: &str, offset: [f64; 3]) -> SocketDef {
    SocketDef { name: name.into(), bone: bone.into(), offset, rotation: [0.0; 3] }
}

/// The built-in `builtin:blockman` rig and its models.
pub fn builtin() -> (Vec<ModelDef>, Vec<RigDef>) {
    const SKIN: [f64; 3] = [0.86, 0.72, 0.58];
    const CLOTH: [f64; 3] = [0.24, 0.42, 0.58];
    const TRIM: [f64; 3] = [0.16, 0.62, 0.6];
    const DARK: [f64; 3] = [0.2, 0.21, 0.28];
    let models = vec![
        model("head", vec![part("head", [8.0, 8.0, 8.0], [0.0, 4.0, 0.0], SKIN), part("band", [8.6, 1.4, 8.6], [0.0, 6.2, 0.0], TRIM)]),
        model("body", vec![part("torso", [8.0, 12.0, 4.0], [0.0, 6.0, 0.0], CLOTH), part("belt", [8.4, 1.2, 4.4], [0.0, 0.8, 0.0], DARK)]),
        model("arm", vec![part("sleeve", [4.0, 11.0, 4.0], [0.0, -3.5, 0.0], CLOTH), part("cuff", [4.4, 1.2, 4.4], [0.0, -8.2, 0.0], TRIM)]),
        model("hand", vec![part("hand", [3.6, 3.0, 3.6], [0.0, -1.5, 0.0], SKIN)]),
        model("leg", vec![part("leg", [4.0, 12.0, 4.0], [0.0, -6.0, 0.0], DARK)]),
    ];
    let skin: BTreeMap<String, String> = [
        ("head", "head"),
        ("body", "body"),
        ("arm_r", "arm"),
        ("arm_l", "arm"),
        ("hand_r", "hand"),
        ("hand_l", "hand"),
        ("leg_r", "leg"),
        ("leg_l", "leg"),
    ]
    .into_iter()
    .map(|(b, m)| (b.to_string(), format!("{BLOCKMAN}.{m}")))
    .collect();
    let rig = RigDef {
        id: BLOCKMAN.into(),
        unit: Unit::Px,
        bones: vec![
            bone("root", None, [0.0, 0.0, 0.0], true),
            bone("body", Some("root"), [0.0, 12.0, 0.0], false),
            bone("head", Some("body"), [0.0, 12.0, 0.0], false),
            bone("arm_r", Some("body"), [-6.0, 10.0, 0.0], true),
            bone("hand_r", Some("arm_r"), [0.0, -9.0, 0.0], true),
            bone("arm_l", Some("body"), [6.0, 10.0, 0.0], true),
            bone("hand_l", Some("arm_l"), [0.0, -9.0, 0.0], true),
            bone("leg_r", Some("root"), [-2.0, 12.0, 0.0], true),
            bone("leg_l", Some("root"), [2.0, 12.0, 0.0], true),
        ],
        sockets: vec![
            socket("eye", "head", [0.0, 4.0, 0.0]),
            socket("head_top", "head", [0.0, 9.0, 0.0]),
            socket("hand_r_grip", "hand_r", [0.0, -2.0, 0.0]),
            socket("hand_l_grip", "hand_l", [0.0, -2.0, 0.0]),
            socket("chest", "body", [0.0, 8.0, 3.0]),
            socket("back", "body", [0.0, 8.0, -3.0]),
            socket("feet", "root", [0.0, 0.0, 0.0]),
            socket("overhead", "root", [0.0, 40.0, 0.0]),
        ],
        skin,
    };
    (models, vec![rig])
}
