
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const FORMAT: &str = "studio.choreography";
pub const VERSION: u32 = 1;
pub const TICKS_PER_SECOND: u32 = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub duration_ticks: u32,
    #[serde(default)]
    pub ground_y: f64,
    #[serde(default)]
    pub models: Vec<ModelDef>,
    #[serde(default)]
    pub rigs: Vec<RigDef>,
    #[serde(default)]
    pub poses: Vec<NamedPose>,
    #[serde(default)]
    pub actions: Vec<ActionDef>,
    #[serde(default)]
    pub scripts: Vec<ScriptDef>,
    #[serde(default)]
    pub actors: Vec<SpawnSpec>,
    #[serde(default)]
    pub runs: Vec<RunDef>,
    #[serde(default)]
    pub inputs: Vec<InputEvent>,
    #[serde(default)]
    pub meta: Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    #[default]
    Block,
    Px,
}

impl Unit {
    pub fn factor(self) -> f64 {
        match self {
            Unit::Block => 1.0,
            Unit::Px => 1.0 / 16.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDef {
    pub id: String,
    #[serde(default)]
    pub unit: Unit,
    pub parts: Vec<PartDef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartDef {
    pub id: String,
    pub size: [f64; 3],
    #[serde(default)]
    pub origin: [f64; 3],
    #[serde(default)]
    pub rotation: [f64; 3],
    pub color: [f64; 3],
    #[serde(default)]
    pub texture: Option<String>,
    #[serde(default)]
    pub emissive: bool,
    #[serde(default = "one")]
    pub alpha: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RigDef {
    pub id: String,
    #[serde(default)]
    pub unit: Unit,
    pub bones: Vec<BoneDef>,
    #[serde(default)]
    pub sockets: Vec<SocketDef>,
    #[serde(default)]
    pub skin: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoneDef {
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub pivot: [f64; 3],
    #[serde(default)]
    pub rotation: [f64; 3],
    #[serde(default = "yes")]
    pub first_person: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SocketDef {
    pub name: String,
    pub bone: String,
    #[serde(default)]
    pub offset: [f64; 3],
    #[serde(default)]
    pub rotation: [f64; 3],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BonePose {
    #[serde(default)]
    pub rot: Option<[f64; 3]>,
    #[serde(default)]
    pub pos: Option<[f64; 3]>,
    #[serde(default)]
    pub scale: Option<[f64; 3]>,
}

pub type Pose = BTreeMap<String, BonePose>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedPose {
    pub id: String,
    pub bones: Pose,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PoseRef {
    Named(String),
    Inline(Pose),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ease {
    #[default]
    Linear,
    Step,
    Smooth,
}

impl Ease {
    pub fn apply(self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Ease::Linear => u,
            Ease::Step => 0.0,
            Ease::Smooth => u * u * (3.0 - 2.0 * u),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayerMode {
    #[default]
    Override,
    Additive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Interrupt {
    #[default]
    Recover,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionDef {
    pub id: String,
    #[serde(default)]
    pub mode: LayerMode,
    #[serde(default)]
    pub unit: Unit,
    #[serde(default)]
    pub blend_in: u32,
    #[serde(default)]
    pub blend_out: u32,
    #[serde(default)]
    pub interrupt: Interrupt,
    pub phases: Vec<PhaseDef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseDef {
    pub name: String,
    #[serde(default)]
    pub ticks: Option<u32>,
    #[serde(default)]
    pub to: Option<PoseRef>,
    #[serde(default)]
    pub ease: Ease,
    #[serde(default)]
    pub keys: Vec<PoseKey>,
    #[serde(default, rename = "loop")]
    pub loop_ticks: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoseKey {
    pub at: f64,
    pub pose: PoseRef,
    #[serde(default)]
    pub ease: Ease,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDef {
    pub id: String,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    #[serde(default)]
    pub at: Option<u32>,
    #[serde(default)]
    pub on: Option<String>,
    #[serde(default)]
    pub delay: u32,
    #[serde(default)]
    pub every: bool,
    #[serde(flatten)]
    pub op: Op,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    First,
    Third,
    Spectator,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fade {
    pub ticks: u32,
    #[serde(default = "one")]
    pub scale: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnCancel {
    #[default]
    Remove,
    Keep,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnSpec {
    pub id: String,
    #[serde(default)]
    pub rig: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub skin: BTreeMap<String, String>,
    pub motion: Motion,
    #[serde(default)]
    pub scale: Option<[f64; 3]>,
    #[serde(default)]
    pub views: Option<Vec<View>>,
    #[serde(default)]
    pub fade_in: Option<Fade>,
    #[serde(default)]
    pub fade_out: Option<Fade>,
    #[serde(default)]
    pub lifetime: Option<u32>,
    #[serde(default)]
    pub on_cancel: OnCancel,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Motion {
    #[serde(flatten)]
    pub kind: MotionKind,
    #[serde(default)]
    pub bob: Option<[f64; 2]>,
    #[serde(default)]
    pub spin: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Face {
    #[default]
    None,
    Outward,
    Tangent,
    Velocity,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MotionKind {
    Fixed {
        position: [f64; 3],
        #[serde(default)]
        rotation: [f64; 3],
    },
    #[serde(rename_all = "camelCase")]
    Follow {
        anchor: String,
        #[serde(default)]
        offset: [f64; 3],
        #[serde(default)]
        rotation: [f64; 3],
        #[serde(default = "yes")]
        inherit_rotation: bool,
    },
    #[serde(rename_all = "camelCase")]
    Orbit {
        anchor: String,
        #[serde(default)]
        offset: [f64; 3],
        radius: f64,
        period_ticks: f64,
        #[serde(default)]
        phase: f64,
        #[serde(default = "up")]
        axis: [f64; 3],
        #[serde(default)]
        face: Face,
        #[serde(default)]
        anchor_space: bool,
    },
    Path {
        #[serde(default)]
        anchor: Option<String>,
        keys: Vec<PathKey>,
        #[serde(default, rename = "loop")]
        loop_ticks: Option<f64>,
    },
    Lock {
        anchor: String,
        #[serde(default)]
        offset: [f64; 3],
        #[serde(default)]
        ground: bool,
    },
    Travel {
        #[serde(default)]
        from: Option<Target>,
        to: Target,
        ticks: u32,
        #[serde(default)]
        arc: f64,
        #[serde(default)]
        ease: Ease,
        #[serde(default)]
        face: Face,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathKey {
    pub t: f64,
    pub position: [f64; 3],
    #[serde(default)]
    pub rotation: [f64; 3],
    #[serde(default)]
    pub ease: Ease,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    #[serde(default)]
    pub anchor: Option<String>,
    #[serde(default)]
    pub position: Option<[f64; 3]>,
    #[serde(default)]
    pub offset: [f64; 3],
    #[serde(default)]
    pub ground: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Cond {
    Input {
        input: String,
        #[serde(default = "json_true")]
        equals: Value,
    },
    Fired {
        fired: String,
    },
    All {
        all: Vec<Cond>,
    },
    Any {
        any: Vec<Cond>,
    },
    Not {
        not: Box<Cond>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Spawn(SpawnSpec),
    #[serde(rename_all = "camelCase")]
    Remove {
        target: String,
        #[serde(default)]
        fade_out: Option<Fade>,
    },
    Move {
        target: String,
        motion: Motion,
    },
    Animate {
        target: String,
        action: String,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        layer: i32,
    },
    Release { play: String },
    Interrupt { play: String },
    SwapPart {
        target: String,
        #[serde(default)]
        bone: Option<String>,
        model: String,
        #[serde(default)]
        parts: Option<Vec<String>>,
    },
    RemapModel {
        target: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        skin: BTreeMap<String, String>,
    },
    Flipbook {
        target: String,
        #[serde(default)]
        bone: Option<String>,
        #[serde(default)]
        parts: Option<Vec<String>>,
        frames: Vec<String>,
        interval: u32,
        #[serde(default = "one_u32")]
        cycles: u32,
    },
    Visibility {
        target: String,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        views: Option<Vec<View>>,
        #[serde(default)]
        bone: Option<String>,
    },
    Run {
        script: String,
        #[serde(default, rename = "as")]
        name: Option<String>,
        #[serde(default)]
        caster: Option<String>,
        #[serde(default)]
        bind: BTreeMap<String, String>,
        #[serde(default)]
        detached: bool,
    },
    Cancel {
        #[serde(default)]
        scope: Option<String>,
    },
    Emit { signal: String },
    Branch {
        when: Cond,
        #[serde(default)]
        then: Vec<Step>,
        #[serde(default, rename = "else")]
        otherwise: Vec<Step>,
    },
    Sound {
        sound: String,
        #[serde(default)]
        anchor: Option<String>,
        #[serde(default = "one")]
        volume: f64,
        #[serde(default = "one")]
        pitch: f64,
        #[serde(default)]
        views: Option<Vec<View>>,
    },
    Camera {
        effect: String,
        #[serde(default)]
        ticks: u32,
        #[serde(default)]
        params: Value,
        #[serde(default)]
        views: Option<Vec<View>>,
    },
    Cue {
        name: String,
        #[serde(default)]
        anchor: Option<String>,
        #[serde(default)]
        data: Value,
        #[serde(default)]
        views: Option<Vec<View>>,
    },
}

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Op::Spawn(_) => "spawn",
            Op::Remove { .. } => "remove",
            Op::Move { .. } => "move",
            Op::Animate { .. } => "animate",
            Op::Release { .. } => "release",
            Op::Interrupt { .. } => "interrupt",
            Op::SwapPart { .. } => "swap_part",
            Op::RemapModel { .. } => "remap_model",
            Op::Flipbook { .. } => "flipbook",
            Op::Visibility { .. } => "visibility",
            Op::Run { .. } => "run",
            Op::Cancel { .. } => "cancel",
            Op::Emit { .. } => "emit",
            Op::Branch { .. } => "branch",
            Op::Sound { .. } => "sound",
            Op::Camera { .. } => "camera",
            Op::Cue { .. } => "cue",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunDef {
    #[serde(default)]
    pub tick: u32,
    pub script: String,
    #[serde(default, rename = "as")]
    pub name: Option<String>,
    #[serde(default)]
    pub caster: Option<String>,
    #[serde(default)]
    pub bind: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputEvent {
    pub tick: u32,
    #[serde(default)]
    pub signal: Option<String>,
    #[serde(default)]
    pub value: Value,
    #[serde(default)]
    pub cancel: Option<String>,
    #[serde(default)]
    pub release: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inputs {
    pub inputs: Vec<InputEvent>,
}

fn one() -> f64 {
    1.0
}
fn one_u32() -> u32 {
    1
}
fn yes() -> bool {
    true
}
fn up() -> [f64; 3] {
    [0.0, 1.0, 0.0]
}
fn json_true() -> Value {
    Value::Bool(true)
}
