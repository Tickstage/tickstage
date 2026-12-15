//! Scene v1 model, parsing and validation (docs/scene.md).
//!
//! Parsing works on `serde_json::Value` by hand so that every problem carries a
//! JSON path and a stable code, and all problems are reported at once.

use crate::error::{Issue, IssueCode, SceneError};
use crate::math::Vec3;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::Path;

pub mod limits {
    pub const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
    pub const MAX_DURATION_TICKS: u64 = 72_000;
    pub const MAX_BLOCKS: usize = 4096;
    pub const MAX_EMITTERS: usize = 4096;
    pub const MAX_DISPLAYS: usize = 256;
    pub const MAX_KEYFRAMES_PER_TRACK: usize = 1024;
    pub const MAX_KEYFRAMES_TOTAL: usize = 65_536;
    pub const MAX_PEAK_PARTICLES: f64 = 200_000.0;
    pub const MAX_PARTICLE_STEPS: f64 = 1e9;
    /// Colliding particle steps × `World::query_density`.
    pub const MAX_COLLISION_WORK: f64 = 2e10;
    pub const MAX_COORD: f64 = 1e6;
    pub const MAX_SEED: u64 = 9_007_199_254_740_991;
    pub const MAX_ID_LEN: usize = 128;
}

use limits::*;

pub type Color = [f64; 3];

impl Serialize for Vec3 {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_array().serialize(s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Ease {
    Linear,
    Step,
    Smooth,
}

impl Ease {
    pub fn apply(self, u: f64) -> f64 {
        match self {
            Ease::Linear => u,
            Ease::Step => 0.0,
            Ease::Smooth => u * u * (3.0 - 2.0 * u),
        }
    }
}

/// One keyframe of a track; `ease` shapes the segment towards the next key.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Key<T> {
    pub tick: f64,
    pub ease: Ease,
    #[serde(flatten)]
    pub value: T,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CameraPose {
    pub eye: Vec3,
    pub target: Vec3,
    pub fov: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Camera {
    #[serde(flatten)]
    pub pose: CameraPose,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<Key<CameraPose>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub sky: Color,
    pub ground: Color,
    pub ground_y: f64,
    #[serde(skip_serializing_if="Option::is_none")]
    pub time_of_day: Option<u32>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub clouds: Option<bool>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub gamma: Option<f64>,
    /// 仅用于取景，省略时保持无限地面，0 隐藏地面。碰撞平面独立。
    #[serde(skip_serializing_if="Option::is_none")]
    pub ground_half_extent: Option<f64>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub ground_material: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Block {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub position: Vec3,
    pub size: Vec3,
    pub color: Color,
    pub collide: bool,
    #[serde(rename="lightEmission", skip_serializing_if="Option::is_none")]
    pub light_emission: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EmitterKind {
    Ring,
    Burst,
    Spiral,
    Trail,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MotionValue {
    pub offset: Vec3,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Emitter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub kind: EmitterKind,
    pub start: u32,
    pub end: u32,
    pub position: Vec3,
    pub color: Color,
    pub count: f64,
    pub radius: f64,
    pub speed: f64,
    pub lifetime: u32,
    pub size: f64,
    pub gravity: f64,
    pub drag: f64,
    pub collide: bool,
    pub bounce: f64,
    pub friction: f64,
    /// Normalized.
    pub axis: Vec3,
    pub spin: f64,
    pub rise: f64,
    pub arms: u32,
    pub color_end: Color,
    pub size_end: f64,
    pub alpha_end: f64,
    /// Index into `Scene::displays`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attach: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub motion: Vec<Key<MotionValue>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DisplayPose {
    pub translation: Vec3,
    /// Euler degrees, `R = Rz·Ry·Rx`.
    pub rotation: Vec3,
    pub scale: Vec3,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Display {
    pub id: String,
    pub color: Color,
    pub size: Vec3,
    pub keyframes: Vec<Key<DisplayPose>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub version: u32,
    pub id: String,
    pub seed: u64,
    pub duration_ticks: u32,
    pub camera: Camera,
    pub environment: Environment,
    pub blocks: Vec<Block>,
    pub emitters: Vec<Emitter>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub displays: Vec<Display>,
}

impl Scene {
    /// Estimated peak live particles, `Σ count·min(lifetime+1, end−start)`.
    pub fn peak_particle_estimate(&self) -> f64 {
        self.emitters
            .iter()
            .map(|e| e.count * f64::from((e.lifetime + 1).min(e.end - e.start)))
            .sum()
    }
}

/// A valid scene plus non-fatal warnings (e.g. unknown fields).
#[derive(Clone, Debug)]
pub struct Parsed {
    pub scene: Scene,
    pub warnings: Vec<Issue>,
}

pub fn parse_scene(json: &str) -> Result<Parsed, SceneError> {
    if json.len() > MAX_INPUT_BYTES {
        return Err(SceneError::single(Issue::new(
            IssueCode::InputTooLarge,
            "",
            format!("input is {} bytes, limit is {MAX_INPUT_BYTES}", json.len()),
        )));
    }
    let value: Value = serde_json::from_str(json)
        .map_err(|e| SceneError::single(Issue::new(IssueCode::InvalidJson, "", e.to_string())))?;
    parse_scene_value(&value)
}

pub fn load_scene_file(path: impl AsRef<Path>) -> Result<Parsed, SceneError> {
    let path = path.as_ref();
    let io_err = |e: std::io::Error| {
        SceneError::single(Issue::new(
            IssueCode::Io,
            "",
            format!("{}: {e}", path.display()),
        ))
    };
    let meta = std::fs::metadata(path).map_err(io_err)?;
    if meta.len() > MAX_INPUT_BYTES as u64 {
        return Err(SceneError::single(Issue::new(
            IssueCode::InputTooLarge,
            "",
            format!("file is {} bytes, limit is {MAX_INPUT_BYTES}", meta.len()),
        )));
    }
    parse_scene(&std::fs::read_to_string(path).map_err(io_err)?)
}

pub fn parse_scene_value(value: &Value) -> Result<Parsed, SceneError> {
    let mut cx = Cx::default();
    let scene = cx.scene(value);
    match scene {
        Some(scene) if cx.errors.is_empty() => Ok(Parsed {
            scene,
            warnings: cx.warnings,
        }),
        _ => Err(SceneError {
            errors: cx.errors,
            warnings: cx.warnings,
        }),
    }
}

// ---------------------------------------------------------------------------

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID_LEN
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Numeric range with optional open ends.
#[derive(Clone, Copy)]
struct R {
    lo: f64,
    hi: f64,
    lo_open: bool,
    hi_open: bool,
}

const fn closed(lo: f64, hi: f64) -> R {
    R {
        lo,
        hi,
        lo_open: false,
        hi_open: false,
    }
}
const fn open_lo(lo: f64, hi: f64) -> R {
    R {
        lo,
        hi,
        lo_open: true,
        hi_open: false,
    }
}
const fn open_hi(lo: f64, hi: f64) -> R {
    R {
        lo,
        hi,
        lo_open: false,
        hi_open: true,
    }
}

impl R {
    fn contains(&self, v: f64) -> bool {
        let lo_ok = if self.lo_open {
            v > self.lo
        } else {
            v >= self.lo
        };
        let hi_ok = if self.hi_open {
            v < self.hi
        } else {
            v <= self.hi
        };
        lo_ok && hi_ok
    }
    fn describe(&self) -> String {
        format!(
            "{}{}, {}{}",
            if self.lo_open { "(" } else { "[" },
            self.lo,
            self.hi,
            if self.hi_open { ")" } else { "]" }
        )
    }
}

const COORD: R = closed(-MAX_COORD, MAX_COORD);
const UNIT: R = closed(0.0, 1.0);

struct Obj<'a> {
    map: &'a Map<String, Value>,
    path: String,
    seen: Vec<&'static str>,
}

impl<'a> Obj<'a> {
    fn get(&mut self, key: &'static str) -> Option<&'a Value> {
        self.seen.push(key);
        self.map.get(key)
    }
    fn at(&self, key: &str) -> String {
        join(&self.path, key)
    }
}

#[derive(Default)]
struct Cx {
    errors: Vec<Issue>,
    warnings: Vec<Issue>,
    keyframes_total: usize,
}

impl Cx {
    fn err(&mut self, code: IssueCode, path: impl Into<String>, msg: impl Into<String>) {
        self.errors.push(Issue::new(code, path, msg));
    }

    fn object<'a>(&mut self, v: &'a Value, path: String) -> Option<Obj<'a>> {
        match v {
            Value::Object(map) => Some(Obj {
                map,
                path,
                seen: Vec::new(),
            }),
            other => {
                self.err(
                    IssueCode::WrongType,
                    path,
                    format!("expected object, got {}", type_name(other)),
                );
                None
            }
        }
    }

    fn finish(&mut self, obj: Obj<'_>) {
        let mut unknown: Vec<&String> = obj
            .map
            .keys()
            .filter(|k| !k.starts_with("x-") && !obj.seen.contains(&k.as_str()))
            .collect();
        unknown.sort();
        for k in unknown {
            self.warnings.push(Issue::new(
                IssueCode::UnknownField,
                obj.at(k),
                format!("unknown field `{k}` ignored (prefix with `x-` to mark an intentional extension)"),
            ));
        }
    }

    fn req<'a>(&mut self, o: &mut Obj<'a>, key: &'static str) -> Option<&'a Value> {
        let v = o.get(key);
        if v.is_none() {
            self.err(
                IssueCode::MissingField,
                o.at(key),
                format!("required field `{key}` is missing"),
            );
        }
        v
    }

    fn num(&mut self, v: &Value, path: &str, range: R) -> Option<f64> {
        let Some(n) = v.as_f64() else {
            self.err(
                IssueCode::WrongType,
                path,
                format!("expected number, got {}", type_name(v)),
            );
            return None;
        };
        if !range.contains(n) {
            self.err(
                IssueCode::OutOfRange,
                path,
                format!("{n} is outside {}", range.describe()),
            );
            return None;
        }
        Some(n)
    }

    fn int(&mut self, v: &Value, path: &str, lo: u64, hi: u64) -> Option<u64> {
        let Some(n) = v.as_f64() else {
            self.err(
                IssueCode::WrongType,
                path,
                format!("expected integer, got {}", type_name(v)),
            );
            return None;
        };
        let exact = v.as_u64();
        if exact.is_none() && n.fract() != 0.0 {
            self.err(
                IssueCode::NotInteger,
                path,
                format!("{n} must be an integer"),
            );
            return None;
        }
        match exact.or(if n >= 0.0 && n <= hi as f64 {
            Some(n as u64)
        } else {
            None
        }) {
            Some(i) if i >= lo && i <= hi => Some(i),
            _ => {
                self.err(
                    IssueCode::OutOfRange,
                    path,
                    format!("{n} is outside [{lo}, {hi}]"),
                );
                None
            }
        }
    }

    fn boolean(&mut self, v: &Value, path: &str) -> Option<bool> {
        let b = v.as_bool();
        if b.is_none() {
            self.err(
                IssueCode::WrongType,
                path,
                format!("expected boolean, got {}", type_name(v)),
            );
        }
        b
    }

    fn string<'a>(&mut self, v: &'a Value, path: &str) -> Option<&'a str> {
        let s = v.as_str();
        if s.is_none() {
            self.err(
                IssueCode::WrongType,
                path,
                format!("expected string, got {}", type_name(v)),
            );
        }
        s
    }

    fn ident(&mut self, v: &Value, path: &str) -> Option<String> {
        let s = self.string(v, path)?;
        if !valid_id(s) {
            self.err(
                IssueCode::InvalidValue,
                path,
                format!("id {s:?} must be 1..={MAX_ID_LEN} chars of [A-Za-z0-9._-]"),
            );
            return None;
        }
        Some(s.to_string())
    }

    fn triple(&mut self, v: &Value, path: &str, range: R) -> Option<[f64; 3]> {
        let Some(arr) = v.as_array() else {
            self.err(
                IssueCode::WrongType,
                path,
                format!("expected [x, y, z] array, got {}", type_name(v)),
            );
            return None;
        };
        if arr.len() != 3 {
            self.err(
                IssueCode::WrongType,
                path,
                format!("expected 3 numbers, got {}", arr.len()),
            );
            return None;
        }
        let mut out = [0.0; 3];
        let mut ok = true;
        for (i, item) in arr.iter().enumerate() {
            match self.num(item, &format!("{path}[{i}]"), range) {
                Some(n) => out[i] = n,
                None => ok = false,
            }
        }
        ok.then_some(out)
    }

    fn vec3(&mut self, v: &Value, path: &str, range: R) -> Option<Vec3> {
        self.triple(v, path, range).map(Vec3::from_array)
    }

    fn color(&mut self, v: &Value, path: &str) -> Option<Color> {
        self.triple(v, path, UNIT)
    }

    fn array<'a>(&mut self, v: &'a Value, path: &str, max: usize) -> Option<&'a Vec<Value>> {
        let Some(arr) = v.as_array() else {
            self.err(
                IssueCode::WrongType,
                path,
                format!("expected array, got {}", type_name(v)),
            );
            return None;
        };
        if arr.len() > max {
            self.err(
                IssueCode::LimitExceeded,
                path,
                format!("{} items, limit is {max}", arr.len()),
            );
            return None;
        }
        Some(arr)
    }

    fn opt_num(&mut self, o: &mut Obj, key: &'static str, range: R, default: f64) -> f64 {
        match o.get(key) {
            Some(v) => self.num(v, &o.at(key), range).unwrap_or(default),
            None => default,
        }
    }

    fn opt_bool(&mut self, o: &mut Obj, key: &'static str, default: bool) -> bool {
        match o.get(key) {
            Some(v) => self.boolean(v, &o.at(key)).unwrap_or(default),
            None => default,
        }
    }

    fn ease(&mut self, o: &mut Obj) -> Ease {
        let Some(v) = o.get("ease") else {
            return Ease::Linear;
        };
        let path = o.at("ease");
        match self.string(v, &path) {
            Some("linear") => Ease::Linear,
            Some("step") => Ease::Step,
            Some("smooth") => Ease::Smooth,
            Some(other) => {
                self.err(
                    IssueCode::InvalidValue,
                    path,
                    format!("ease {other:?} must be linear|step|smooth"),
                );
                Ease::Linear
            }
            None => Ease::Linear,
        }
    }

    /// Parses a keyframe array; `one` reads the value fields of each key.
    fn keyframes<T>(
        &mut self,
        v: &Value,
        path: &str,
        mut one: impl FnMut(&mut Cx, &mut Obj) -> Option<T>,
    ) -> Option<Vec<Key<T>>> {
        let arr = self.array(v, path, MAX_KEYFRAMES_PER_TRACK)?;
        if arr.is_empty() {
            self.err(
                IssueCode::OutOfRange,
                path,
                "keyframe track needs at least one key",
            );
            return None;
        }
        self.keyframes_total += arr.len();
        let mut out = Vec::with_capacity(arr.len());
        let mut ok = true;
        let mut last: Option<f64> = None;
        for (i, item) in arr.iter().enumerate() {
            let kp = format!("{path}[{i}]");
            let Some(mut o) = self.object(item, kp) else {
                ok = false;
                continue;
            };
            let tick = self.req(&mut o, "tick").and_then(|t| {
                self.num(
                    t,
                    &o.at("tick"),
                    closed(0.0, MAX_DURATION_TICKS as f64 * 2.0),
                )
            });
            let ease = self.ease(&mut o);
            let value = one(self, &mut o);
            if let (Some(t), Some(prev)) = (tick, last) {
                if t <= prev {
                    self.err(
                        IssueCode::InvalidOrder,
                        o.at("tick"),
                        format!("tick {t} must be greater than previous key tick {prev}"),
                    );
                    ok = false;
                }
            }
            if tick.is_some() {
                last = tick;
            }
            self.finish(o);
            match (tick, value) {
                (Some(tick), Some(value)) => out.push(Key { tick, ease, value }),
                _ => ok = false,
            }
        }
        ok.then_some(out)
    }

    // -- sections -------------------------------------------------------------

    fn scene(&mut self, root: &Value) -> Option<Scene> {
        let mut o = self.object(root, String::new())?;

        let version = match self.req(&mut o, "version") {
            Some(v) if v.as_u64() == Some(1) => 1,
            Some(v) => {
                self.err(
                    IssueCode::UnsupportedVersion,
                    "version",
                    format!("version {v} is not supported; this core reads version 1"),
                );
                return None;
            }
            None => return None,
        };

        let id = self.req(&mut o, "id").and_then(|v| self.ident(v, "id"));
        let seed = self
            .req(&mut o, "seed")
            .and_then(|v| self.int(v, "seed", 0, MAX_SEED));
        let duration = self
            .req(&mut o, "durationTicks")
            .and_then(|v| self.int(v, "durationTicks", 1, MAX_DURATION_TICKS))
            .map(|d| d as u32);
        let camera = self.req(&mut o, "camera").and_then(|v| self.camera(v));
        let environment = self
            .req(&mut o, "environment")
            .and_then(|v| self.environment(v));

        let blocks = self.req(&mut o, "blocks").and_then(|v| {
            let arr = self.array(v, "blocks", MAX_BLOCKS)?;
            let parsed: Vec<_> = arr
                .iter()
                .enumerate()
                .map(|(i, b)| self.block(b, i))
                .collect();
            parsed.into_iter().collect::<Option<Vec<_>>>()
        });

        let displays = match o.get("displays") {
            Some(v) => self.displays(v),
            None => Some(Vec::new()),
        };
        let display_ids: HashMap<String, usize> = displays
            .iter()
            .flatten()
            .enumerate()
            .map(|(i, d)| (d.id.clone(), i))
            .collect();

        let emitters = self.req(&mut o, "emitters").and_then(|v| {
            let arr = self.array(v, "emitters", MAX_EMITTERS)?;
            let parsed: Vec<_> = arr
                .iter()
                .enumerate()
                .map(|(i, e)| self.emitter(e, i, duration, &display_ids, displays.is_some()))
                .collect();
            parsed.into_iter().collect::<Option<Vec<_>>>()
        });

        let _ = o.get("meta");
        self.finish(o);

        if let Some(ems) = &emitters {
            let mut seen: HashMap<&str, usize> = HashMap::new();
            for (i, e) in ems.iter().enumerate() {
                if let Some(id) = &e.id {
                    if let Some(first) = seen.insert(id, i) {
                        self.err(
                            IssueCode::DuplicateId,
                            format!("emitters[{i}].id"),
                            format!("id {id:?} already used by emitters[{first}]"),
                        );
                    }
                }
            }
        }

        if self.keyframes_total > MAX_KEYFRAMES_TOTAL {
            self.err(
                IssueCode::LimitExceeded,
                "",
                format!(
                    "{} keyframes in total, limit is {MAX_KEYFRAMES_TOTAL}",
                    self.keyframes_total
                ),
            );
        }

        let scene = Scene {
            version,
            id: id?,
            seed: seed?,
            duration_ticks: duration?,
            camera: camera?,
            environment: environment?,
            blocks: blocks?,
            emitters: emitters?,
            displays: displays?,
        };

        let peak = scene.peak_particle_estimate();
        if peak > MAX_PEAK_PARTICLES {
            self.err(
                IssueCode::LimitExceeded,
                "emitters",
                format!(
                    "estimated peak live particles {peak:.0} exceeds {MAX_PEAK_PARTICLES}; \
                     lower count or lifetime"
                ),
            );
        }
        let steps: f64 = scene
            .emitters
            .iter()
            .map(|e| e.count * f64::from(e.end - e.start) * f64::from(e.lifetime))
            .sum();
        if steps > MAX_PARTICLE_STEPS {
            self.err(
                IssueCode::LimitExceeded,
                "emitters",
                format!("estimated particle steps {steps:.3e} exceeds {MAX_PARTICLE_STEPS:e}"),
            );
        }
        let colliding_steps: f64 = scene
            .emitters
            .iter()
            .filter(|e| e.collide)
            .map(|e| e.count * f64::from(e.end - e.start) * f64::from(e.lifetime))
            .sum();
        if colliding_steps > 0.0 && steps <= MAX_PARTICLE_STEPS {
            let density = crate::collision::World::new(&scene).query_density().max(1) as f64;
            let work = colliding_steps * density;
            if work > MAX_COLLISION_WORK {
                self.err(
                    IssueCode::LimitExceeded,
                    "blocks",
                    format!(
                        "collision work {work:.3e} (colliding particle steps {colliding_steps:.3e} × \
                         {density} overlapping/large blocks) exceeds {MAX_COLLISION_WORK:e}; \
                         split large blocks, reduce overlap, or set collide=false"
                    ),
                );
            }
        }
        Some(scene)
    }

    fn pose(&mut self, o: &mut Obj) -> Option<CameraPose> {
        let eye = self
            .req(o, "eye")
            .and_then(|v| self.vec3(v, &o.at("eye"), COORD));
        let target = self
            .req(o, "target")
            .and_then(|v| self.vec3(v, &o.at("target"), COORD));
        let fov = self
            .req(o, "fov")
            .and_then(|v| self.num(v, &o.at("fov"), closed(1.0, 170.0)));
        let (eye, target, fov) = (eye?, target?, fov?);
        if (eye - target).length() < 1e-9 {
            self.err(
                IssueCode::Degenerate,
                o.at("target"),
                "camera eye and target coincide",
            );
            return None;
        }
        Some(CameraPose { eye, target, fov })
    }

    fn camera(&mut self, v: &Value) -> Option<Camera> {
        let mut o = self.object(v, "camera".into())?;
        let pose = self.pose(&mut o);
        let keyframes = match o.get("keyframes") {
            Some(k) => self.keyframes(k, "camera.keyframes", |cx, ko| cx.pose(ko)),
            None => Some(Vec::new()),
        };
        self.finish(o);
        Some(Camera {
            pose: pose?,
            keyframes: keyframes?,
        })
    }

    fn environment(&mut self, v: &Value) -> Option<Environment> {
        let mut o = self.object(v, "environment".into())?;
        let sky = self
            .req(&mut o, "sky")
            .and_then(|v| self.color(v, "environment.sky"));
        let ground = self
            .req(&mut o, "ground")
            .and_then(|v| self.color(v, "environment.ground"));
        let ground_y = self.opt_num(&mut o, "groundY", COORD, 0.0);
        let clouds = o.get("clouds").and_then(|v| self.boolean(v,"environment.clouds"));
        let ground_material = o.get("groundMaterial").and_then(|v| {
            match self.string(v, "environment.groundMaterial")? {
                name @ ("stone_bricks" | "deepslate_bricks" | "stone" | "solid") => Some(name.to_owned()),
                _ => {self.err(IssueCode::InvalidValue, "environment.groundMaterial", "expected stone_bricks, deepslate_bricks, stone or solid"); None}
            }
        });
        let time_of_day = o.get("timeOfDay").and_then(|v| self.int(v,"environment.timeOfDay",0,24000)).map(|v|v as u32);
        let gamma = o.get("gamma").and_then(|v| self.num(v, "environment.gamma", closed(0.,1.)));
        let ground_half_extent = o.get("groundHalfExtent").and_then(|v| self.num(v, "environment.groundHalfExtent", closed(0.,4096.)));
        self.finish(o);
        Some(Environment {
            time_of_day, clouds, gamma, ground_half_extent, ground_material,
            sky: sky?,
            ground: ground?,
            ground_y,
        })
    }

    fn block(&mut self, v: &Value, i: usize) -> Option<Block> {
        let mut o = self.object(v, format!("blocks[{i}]"))?;
        let position = self
            .req(&mut o, "position")
            .and_then(|v| self.vec3(v, &o.at("position"), COORD));
        let size = self
            .req(&mut o, "size")
            .and_then(|v| self.vec3(v, &o.at("size"), open_lo(0.0, 1024.0)));
        let color = self
            .req(&mut o, "color")
            .and_then(|v| self.color(v, &o.at("color")));
        let id = match o.get("id") {
            Some(v) => Some(self.string(v, &o.at("id")).map(str::to_string)),
            None => Some(None),
        };
        let collide = self.opt_bool(&mut o, "collide", true);
        let light_emission = o.get("lightEmission").and_then(|v|self.int(v,&o.at("lightEmission"),0,15)).map(|v|v as u8);
        self.finish(o);
        Some(Block {
            light_emission,
            id: id?,
            position: position?,
            size: size?,
            color: color?,
            collide,
        })
    }

    fn displays(&mut self, v: &Value) -> Option<Vec<Display>> {
        let arr = self.array(v, "displays", MAX_DISPLAYS)?;
        let mut out = Vec::new();
        let mut ok = true;
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (i, item) in arr.iter().enumerate() {
            let Some(mut o) = self.object(item, format!("displays[{i}]")) else {
                ok = false;
                continue;
            };
            let id = self
                .req(&mut o, "id")
                .and_then(|v| self.ident(v, &o.at("id")));
            if let Some(id) = &id {
                if let Some(first) = seen.insert(id.clone(), i) {
                    self.err(
                        IssueCode::DuplicateId,
                        o.at("id"),
                        format!("id {id:?} already used by displays[{first}]"),
                    );
                    ok = false;
                }
            }
            let color = self
                .req(&mut o, "color")
                .and_then(|v| self.color(v, &o.at("color")));
            let size = match o.get("size") {
                Some(v) => self.vec3(v, &o.at("size"), open_lo(0.0, 1024.0)),
                None => Some(Vec3::ONE),
            };
            let kpath = o.at("keyframes");
            let keyframes = self.req(&mut o, "keyframes").and_then(|v| {
                self.keyframes(v, &kpath, |cx, ko| {
                    let translation = cx
                        .req(ko, "translation")
                        .and_then(|v| cx.vec3(v, &ko.at("translation"), COORD));
                    let rotation = match ko.get("rotation") {
                        Some(v) => cx.vec3(v, &ko.at("rotation"), closed(-1e5, 1e5)),
                        None => Some(Vec3::ZERO),
                    };
                    let scale = match ko.get("scale") {
                        Some(v) => cx.vec3(v, &ko.at("scale"), closed(-1024.0, 1024.0)),
                        None => Some(Vec3::ONE),
                    };
                    Some(DisplayPose {
                        translation: translation?,
                        rotation: rotation?,
                        scale: scale?,
                    })
                })
            });
            self.finish(o);
            match (id, color, size, keyframes) {
                (Some(id), Some(color), Some(size), Some(keyframes)) => out.push(Display {
                    id,
                    color,
                    size,
                    keyframes,
                }),
                _ => ok = false,
            }
        }
        ok.then_some(out)
    }

    fn emitter(
        &mut self,
        v: &Value,
        i: usize,
        duration: Option<u32>,
        display_ids: &HashMap<String, usize>,
        displays_ok: bool,
    ) -> Option<Emitter> {
        let mut o = self.object(v, format!("emitters[{i}]"))?;

        let kind = self.req(&mut o, "kind").and_then(|v| {
            let path = o.at("kind");
            match self.string(v, &path)? {
                "ring" => Some(EmitterKind::Ring),
                "burst" => Some(EmitterKind::Burst),
                "spiral" => Some(EmitterKind::Spiral),
                "trail" => Some(EmitterKind::Trail),
                other => {
                    self.err(
                        IssueCode::InvalidValue,
                        path,
                        format!("kind {other:?} must be ring|burst|spiral|trail"),
                    );
                    None
                }
            }
        });
        let max_t = u64::from(duration.unwrap_or(MAX_DURATION_TICKS as u32));
        let start = self
            .req(&mut o, "start")
            .and_then(|v| self.int(v, &o.at("start"), 0, max_t));
        let end = self.req(&mut o, "end").and_then(|v| {
            let path = o.at("end");
            let n = self.int(v, &path, 1, MAX_DURATION_TICKS)?;
            if let Some(d) = duration {
                if n > u64::from(d) {
                    self.err(
                        IssueCode::OutOfRange,
                        path,
                        format!("end {n} exceeds durationTicks {d}"),
                    );
                    return None;
                }
            }
            Some(n)
        });
        if let (Some(s), Some(e)) = (start, end) {
            if s >= e {
                self.err(
                    IssueCode::InvalidOrder,
                    o.at("end"),
                    format!("end {e} must be greater than start {s} (end is exclusive)"),
                );
            }
        }
        let position = self
            .req(&mut o, "position")
            .and_then(|v| self.vec3(v, &o.at("position"), COORD));
        let color = self
            .req(&mut o, "color")
            .and_then(|v| self.color(v, &o.at("color")));
        let count = self
            .req(&mut o, "count")
            .and_then(|v| self.num(v, &o.at("count"), closed(0.0, 1000.0)));
        let radius = self
            .req(&mut o, "radius")
            .and_then(|v| self.num(v, &o.at("radius"), closed(0.0, 256.0)));
        let speed = self
            .req(&mut o, "speed")
            .and_then(|v| self.num(v, &o.at("speed"), closed(0.0, 8.0)));
        let lifetime = self
            .req(&mut o, "lifetime")
            .and_then(|v| self.int(v, &o.at("lifetime"), 1, 1200));
        let size = self
            .req(&mut o, "size")
            .and_then(|v| self.num(v, &o.at("size"), open_lo(0.0, 16.0)));
        let gravity = self
            .req(&mut o, "gravity")
            .and_then(|v| self.num(v, &o.at("gravity"), closed(-1.0, 1.0)));

        let id = match o.get("id") {
            Some(v) => Some(self.ident(v, &o.at("id"))),
            None => Some(None),
        };
        let drag = self.opt_num(&mut o, "drag", open_hi(0.0, 1.0), 0.02);
        let collide = self.opt_bool(&mut o, "collide", true);
        let bounce = self.opt_num(&mut o, "bounce", UNIT, 0.0);
        let friction = self.opt_num(&mut o, "friction", UNIT, 0.3);
        let axis = match o.get("axis") {
            Some(v) => self.vec3(v, &o.at("axis"), COORD).and_then(|a| {
                if a.length() < 1e-9 {
                    self.err(
                        IssueCode::Degenerate,
                        o.at("axis"),
                        "axis must be a non-zero vector",
                    );
                    None
                } else {
                    Some(a.normalize())
                }
            }),
            None => Some(Vec3::Y),
        };
        let default_spin = if kind == Some(EmitterKind::Spiral) {
            1.0
        } else {
            0.0
        };
        let spin = self.opt_num(&mut o, "spin", closed(-20.0, 20.0), default_spin);
        let rise = self.opt_num(&mut o, "rise", closed(-8.0, 8.0), 0.0);
        let arms = match o.get("arms") {
            Some(v) => self.int(v, &o.at("arms"), 1, 64).map(|a| a as u32),
            None => Some(1),
        };
        let color_end = match o.get("colorEnd") {
            Some(v) => self.color(v, &o.at("colorEnd")),
            None => color,
        };
        let size_end = match o.get("sizeEnd") {
            Some(v) => self.num(v, &o.at("sizeEnd"), open_lo(0.0, 16.0)),
            None => size,
        };
        let alpha_end = self.opt_num(&mut o, "alphaEnd", UNIT, 1.0);
        let attach = match o.get("attach") {
            Some(v) => {
                let path = o.at("attach");
                match self.string(v, &path) {
                    Some(name) => match display_ids.get(name) {
                        Some(&idx) => Some(Some(idx)),
                        None if displays_ok => {
                            self.err(
                                IssueCode::UnknownReference,
                                path,
                                format!("attach {name:?} does not match any displays[].id"),
                            );
                            None
                        }
                        None => None,
                    },
                    None => None,
                }
            }
            None => Some(None),
        };
        let mpath = o.at("motion");
        let motion = match o.get("motion") {
            Some(v) => self.keyframes(v, &mpath, |cx, ko| {
                let offset = cx
                    .req(ko, "offset")
                    .and_then(|v| cx.vec3(v, &ko.at("offset"), COORD))?;
                Some(MotionValue { offset })
            }),
            None => Some(Vec::new()),
        };
        self.finish(o);

        let (start, end) = (start? as u32, end? as u32);
        if start >= end {
            return None;
        }
        Some(Emitter {
            id: id?,
            kind: kind?,
            start,
            end,
            position: position?,
            color: color?,
            count: count?,
            radius: radius?,
            speed: speed?,
            lifetime: lifetime? as u32,
            size: size?,
            gravity: gravity?,
            drag,
            collide,
            bounce,
            friction,
            axis: axis?,
            spin,
            rise,
            arms: arms?,
            color_end: color_end?,
            size_end: size_end?,
            alpha_end,
            attach: attach?,
            motion: motion?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> Value {
        json!({
            "version": 1, "id": "t", "seed": 1, "durationTicks": 40,
            "camera": {"eye": [0, 5, 10], "target": [0, 0, 0], "fov": 60},
            "environment": {"sky": [0.5, 0.6, 0.9], "ground": [0.2, 0.3, 0.2]},
            "blocks": [{"position": [0, 0.5, 0], "size": [1, 1, 1], "color": [0.5, 0.5, 0.5]}],
            "emitters": [{"kind": "ring", "start": 0, "end": 10, "position": [0, 1, 0],
                "color": [1, 1, 1], "count": 4, "radius": 1, "speed": 0.1,
                "lifetime": 20, "size": 0.1, "gravity": 0.01}]
        })
    }

    fn errs(v: Value) -> SceneError {
        parse_scene_value(&v).expect_err("should fail")
    }

    #[test]
    fn minimal_contract_parses_with_defaults() {
        let p = parse_scene_value(&base()).unwrap();
        assert!(p.warnings.is_empty());
        let e = &p.scene.emitters[0];
        assert_eq!(e.drag, 0.02);
        assert_eq!(e.axis, Vec3::Y);
        assert_eq!(e.color_end, e.color);
        assert_eq!(p.scene.environment.ground_y, 0.0);
    }

    #[test]
    fn collects_multiple_errors_with_paths() {
        let mut v = base();
        v["emitters"][0]["lifetime"] = json!(0);
        v["emitters"][0]["kind"] = json!("cone");
        v["camera"]["fov"] = json!(200);
        let e = errs(v);
        let paths: Vec<_> = e.errors.iter().map(|i| (i.code, i.path.as_str())).collect();
        assert!(
            paths.contains(&(IssueCode::OutOfRange, "emitters[0].lifetime")),
            "{paths:?}"
        );
        assert!(
            paths.contains(&(IssueCode::InvalidValue, "emitters[0].kind")),
            "{paths:?}"
        );
        assert!(
            paths.contains(&(IssueCode::OutOfRange, "camera.fov")),
            "{paths:?}"
        );
    }

    #[test]
    fn seed_must_be_safe_integer() {
        let mut v = base();
        v["seed"] = json!(1.5);
        assert!(errs(v.clone()).has_code(IssueCode::NotInteger));
        v["seed"] = json!(-3);
        assert!(errs(v.clone()).has_code(IssueCode::OutOfRange));
        v["seed"] = json!(9007199254740992u64);
        assert!(errs(v).has_code(IssueCode::OutOfRange));
    }

    #[test]
    fn integral_floats_are_accepted_as_integers() {
        let mut v = base();
        v["durationTicks"] = json!(40.0);
        assert_eq!(parse_scene_value(&v).unwrap().scene.duration_ticks, 40);
    }

    #[test]
    fn end_exclusive_and_bounded_by_duration() {
        let mut v = base();
        v["emitters"][0]["start"] = json!(10);
        assert!(errs(v.clone()).has_code(IssueCode::InvalidOrder));
        v["emitters"][0]["start"] = json!(0);
        v["emitters"][0]["end"] = json!(41);
        assert!(errs(v).has_code(IssueCode::OutOfRange));
    }

    #[test]
    fn unknown_fields_warn_and_x_prefix_is_silent() {
        let mut v = base();
        v["emitters"][0]["gravty"] = json!(1);
        v["x-editor"] = json!({"any": true});
        v["meta"] = json!("note");
        let p = parse_scene_value(&v).unwrap();
        assert_eq!(p.warnings.len(), 1);
        assert_eq!(p.warnings[0].path, "emitters[0].gravty");
    }

    #[test]
    fn unsupported_version_stops_early() {
        let mut v = base();
        v["version"] = json!(2);
        let e = errs(v);
        assert_eq!(e.errors.len(), 1);
        assert_eq!(e.errors[0].code, IssueCode::UnsupportedVersion);
    }

    #[test]
    fn peak_particle_limit() {
        let mut v = base();
        v["durationTicks"] = json!(2000);
        v["emitters"][0]["end"] = json!(2000);
        v["emitters"][0]["count"] = json!(1000);
        v["emitters"][0]["lifetime"] = json!(1200);
        assert!(errs(v).has_code(IssueCode::LimitExceeded));
    }

    #[test]
    fn attach_reference_and_duplicate_display() {
        let mut v = base();
        v["emitters"][0]["attach"] = json!("nope");
        assert!(errs(v.clone()).has_code(IssueCode::UnknownReference));
        let key = json!([{"tick": 0, "translation": [0, 1, 0]}]);
        v["displays"] = json!([
            {"id": "a", "color": [1, 0, 0], "keyframes": key},
            {"id": "a", "color": [1, 0, 0], "keyframes": key}
        ]);
        v["emitters"][0]["attach"] = json!("a");
        assert!(errs(v).has_code(IssueCode::DuplicateId));
    }

    #[test]
    fn keyframes_must_increase() {
        let mut v = base();
        v["emitters"][0]["motion"] = json!([
            {"tick": 5, "offset": [0, 0, 0]}, {"tick": 5, "offset": [1, 0, 0]}
        ]);
        assert!(errs(v).has_code(IssueCode::InvalidOrder));
    }

    #[test]
    fn rejects_bad_json_and_oversize() {
        assert!(parse_scene("{")
            .unwrap_err()
            .has_code(IssueCode::InvalidJson));
        let big = " ".repeat(MAX_INPUT_BYTES + 1);
        assert!(parse_scene(&big)
            .unwrap_err()
            .has_code(IssueCode::InputTooLarge));
    }
}
