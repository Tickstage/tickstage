//! CPU-only Tickstage v1 project frontend. All input paths are relative to the
//! project; materialization uses a snapshot and never executes project scripts.
mod schema;
pub use schema::{json_schema, SchemaTopic};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "tickstage.project.json";
pub type InputHashes = BTreeMap<String, String>;
pub type SourceMap = BTreeMap<String, Source>;
pub type Fields = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub file: String,
    pub pointer: String,
}
impl Source {
    fn new(file: &str, pointer: &str) -> Self {
        Self {
            file: file.into(),
            pointer: pointer.into(),
        }
    }
    fn child(&self, key: impl ToString) -> Self {
        Self {
            file: self.file.clone(),
            pointer: ptr(&self.pointer, &key.to_string()),
        }
    }
}
fn ptr(base: &str, key: &str) -> String {
    studio_delivery::jsonv::ptr(base, key)
}
fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn entries(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: String,
    pub message: String,
    #[serde(flatten)]
    pub source: Source,
}
#[derive(Default, Debug, Serialize)]
pub struct ProjectDiagnostics {
    pub errors: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
}
impl ProjectDiagnostics {
    fn error(&mut self, at: &Source, code: &str, msg: impl Into<String>) {
        let d = Diagnostic {
            source: at.clone(),
            code: code.into(),
            message: msg.into(),
        };
        if !self.errors.contains(&d) {
            self.errors.push(d)
        }
    }
    fn warn(&mut self, at: &Source, code: &str, msg: impl Into<String>) {
        self.warnings.push(Diagnostic {
            source: at.clone(),
            code: code.into(),
            message: msg.into(),
        });
    }
    fn single(at: &Source, code: &str, msg: impl Into<String>) -> Self {
        let mut ds = Self::default();
        ds.error(at, code, msg);
        ds
    }
}
impl std::fmt::Display for ProjectDiagnostics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", json!(self))
    }
}
impl std::error::Error for ProjectDiagnostics {}
#[derive(Debug, Serialize)]
pub struct ValidationReport {
    pub ok: bool,
    pub errors: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
}

// Preserve the core engine's JSON (including extensions and numeric representation)
// instead of cloning its effect/brain implementation. The schema validates fields
// before construction. Extra fields here are part of the public, writable IR.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectManifest {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub package_version: String,
    pub namespace: String,
    pub minecraft: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(flatten)]
    pub fields: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobDef {
    pub id: String,
    pub role: String,
    pub hp: serde_json::Number,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abilities: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phases: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brain: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vanilla_base: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boss_bar: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drops: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hooks: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lifetime_ticks: Option<u32>,
    #[serde(flatten)]
    pub fields: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillDef {
    pub id: String,
    pub target: String,
    pub effects: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fx: Option<Fields>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub damage_profile: Option<Value>,
    #[serde(flatten)]
    pub fields: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDef {
    pub id: String,
    pub duration_ticks: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fx: Option<FxRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_tick: Option<Vec<Value>>,
    #[serde(flatten)]
    pub fields: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropTableDef {
    pub id: String,
    pub attribution: String,
    pub entries: Vec<DropEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_damage_ratio: Option<serde_json::Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xp: Option<DropRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rolls: Option<DropRange>,
    #[serde(flatten)]
    pub fields: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncounterDef {
    pub id: String,
    pub seed: u64,
    pub max_ticks: u32,
    pub arena: Value,
    pub actors: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub templates: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terrain: Option<Value>,
    #[serde(flatten)]
    pub fields: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DropRange {
    pub min: u64,
    pub max: u64,
    #[serde(flatten)]
    pub fields: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum DropEntry {
    Chance {
        chance: serde_json::Number,
        item: Value,
        #[serde(flatten)]
        fields: Fields,
    },
    Weighted {
        weight: serde_json::Number,
        item: Value,
        #[serde(flatten)]
        fields: Fields,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FxRef {
    Id(String),
    Override {
        #[serde(rename = "ref")]
        id: String,
        #[serde(flatten)]
        binding: Fields,
    },
}
impl FxRef {
    pub fn id(&self) -> &str {
        match self {
            Self::Id(id) | Self::Override { id, .. } => id,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Combat {
    pub mobs: Vec<MobDef>,
    pub skills: Vec<SkillDef>,
    pub statuses: Vec<StatusDef>,
    pub drops: Vec<DropTableDef>,
    pub encounters: Vec<EncounterDef>,
}
#[derive(Debug, Clone)]
pub struct ProjectIR {
    pub root: PathBuf,
    pub manifest: ProjectManifest,
    pub combat: Combat,
    /// Non-combat inputs, keyed by normalized relative path. Also used for write_project.
    pub assets: BTreeMap<String, Vec<u8>>,
}
impl ProjectIR {
    pub fn new(manifest: ProjectManifest) -> Self {
        Self {
            manifest,
            combat: Combat::default(),
            assets: BTreeMap::new(),
            root: PathBuf::new(),
        }
    }
    pub fn model_key(&self, id: &str) -> String {
        self.manifest
            .fields
            .get("models")
            .and_then(|m| m.get(id))
            .and_then(|m| m["legacyKey"].as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{}:{id}", self.manifest.namespace))
    }
}
#[derive(Debug)]
pub struct LoadedProject {
    pub ir: ProjectIR,
    pub source_map: SourceMap,
    pub input_hashes: InputHashes,
    pub warnings: Vec<Diagnostic>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorPackSpec {
    pub format: String,
    pub version: u32,
    pub namespace: String,
    pub description: String,
    pub limits: Value,
    pub actors: Vec<Value>,
}
impl LoadedProject {
    /// Resolve a logical /combat/<table>/<index>/... pointer, or a root
    /// manifest pointer. An array entry maps to its original file-local index.
    pub fn source(&self, pointer: &str) -> Option<Source> {
        let mut prefix = pointer;
        loop {
            if let Some(src) = self.source_map.get(prefix) {
                return Some(Source::new(
                    &src.file,
                    &format!("{}{}", src.pointer, &pointer[prefix.len()..]),
                ));
            }
            prefix = prefix.rsplit_once('/')?.0;
        }
    }
}

/// Transient input to studio-actor-pack, never another authoring manifest.
/// Use absolute model paths because the caller may stage this in a temporary directory.
pub fn actor_pack_spec(ir: &ProjectIR) -> ActorPackSpec {
    let m = json!(ir.manifest);
    let actors = entries(&m["models"])
        .map(|(id, v)| {
            let mut actor = json!({
                "id": id,
                "bbmodel": ir.root.join(string(&v["bbmodel"])),
                "match": {"models": [ir.model_key(id)]}
            });
            for key in ["forward", "scale", "actions", "director"] {
                if let Some(x) = v.get(key) {
                    actor[key] = x.clone();
                }
            }
            actor
        })
        .collect();
    ActorPackSpec {
        format: "studio.actorpack".into(),
        version: 1,
        namespace: ir.manifest.namespace.clone(),
        description: string(&m["description"]).into(),
        limits: m["targets"]["studioCombat"]
            .get("limits")
            .cloned()
            .unwrap_or(json!({})),
        actors,
    }
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EncounterMeta {
    pub live: Value,
    pub player_slots: BTreeMap<String, Value>,
    pub mob_drops: BTreeMap<String, Value>,
    pub boss_bars: BTreeMap<String, Value>,
    pub mob_hitboxes: BTreeMap<String, Value>,
    pub hooks: BTreeMap<String, Value>,
    pub damage_profiles: BTreeMap<String, Value>,
}
#[derive(Clone, Debug, Serialize)]
pub struct FxBindings {
    pub format: String,
    pub version: u32,
    pub bindings: BTreeMap<String, Value>,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterializedEncounter {
    pub encounter: Value,
    pub meta: EncounterMeta,
    pub fx_bindings: FxBindings,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterializedFx {
    pub kind: String,
    pub input: Value,
    pub base_dir: PathBuf,
    pub material_tracks: Option<PathBuf>,
}

const TABLES: [(&str, SchemaTopic); 5] = [
    ("mobs", SchemaTopic::Mob),
    ("skills", SchemaTopic::Skill),
    ("statuses", SchemaTopic::Status),
    ("drops", SchemaTopic::Drop),
    ("encounters", SchemaTopic::Encounter),
];

pub fn validate_project(root: &Path, strict: bool) -> ValidationReport {
    let ProjectDiagnostics { errors, warnings } = match load_project(root) {
        Ok(project) => ProjectDiagnostics {
            errors: vec![],
            warnings: project.warnings,
        },
        Err(ds) => ds,
    };
    ValidationReport {
        ok: errors.is_empty() && (!strict || warnings.is_empty()),
        errors,
        warnings,
    }
}
mod check;
mod encounter;
mod fx;
mod load;
pub use encounter::materialize_encounter;
pub use fx::materialize_fx_scene;
pub use load::{load_project, write_project};
