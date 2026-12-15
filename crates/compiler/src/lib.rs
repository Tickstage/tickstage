//! CPU-only compiler for validated Tickstage projects.
mod artifact;
pub mod capability;
mod frontend;
pub mod importers {
    pub mod mythicmobs;
}
pub mod inventory;
mod model;
mod plan;
pub mod targets;
mod tool;
mod verify;

pub use artifact::ArtifactWriter;
pub use capability::*;
pub use frontend::*;
pub use model::PreparedModel;
pub use plan::*;
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
use tickstage_project::{LoadedProject, ProjectDiagnostics, ProjectIR};
pub use tool::*;
pub use verify::verify;

pub type Result<T> = std::result::Result<T, CompileError>;

#[derive(Debug, Serialize)]
pub struct CompileError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", flatten)]
    pub source: Option<tickstage_project::Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Box<Value>>,
}
impl CompileError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            source: None,
            details: None,
        }
    }
    pub fn source(mut self, file: &str, pointer: &str) -> Self {
        self.source = Some(tickstage_project::Source {
            file: file.into(),
            pointer: pointer.into(),
        });
        self
    }
    pub fn at(self, t: &Track) -> Self {
        self.source(&t.file, &t.pointer)
    }
    pub fn details(mut self, value: Value) -> Self {
        self.details = Some(Box::new(value));
        self
    }
}
impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for CompileError {}
impl From<std::io::Error> for CompileError {
    fn from(e: std::io::Error) -> Self {
        Self::new("io", e.to_string())
    }
}
impl From<serde_json::Error> for CompileError {
    fn from(e: serde_json::Error) -> Self {
        Self::new("json", e.to_string())
    }
}
impl From<ProjectDiagnostics> for CompileError {
    fn from(e: ProjectDiagnostics) -> Self {
        Self::new("project_invalid", "project validation failed").details(json!(e))
    }
}

fn entries(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}
fn array(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub struct CompileContext<'a> {
    pub project: &'a ProjectIR,
    pub loaded: &'a LoadedProject,
    pub frontend: &'a SharedFrontend,
    pub plan: &'a CompilePlan,
    pub config: &'a Value,
    pub tracks: &'a [Track],
}

#[derive(Default, Debug, Serialize)]
pub struct TargetOutput {
    pub metadata: Value,
}

pub trait TargetBackend: Send + Sync {
    fn id(&self) -> TargetId;
    fn capabilities(&self) -> &'static [FeatureSpec];
    fn analyze(&self, ctx: &CompileContext) -> TargetAnalysis;
    fn emit(
        &self,
        ctx: &CompileContext,
        accepted: &AcceptedSet,
        out: &mut ArtifactWriter,
    ) -> Result<TargetOutput>;
    fn implemented(&self) -> bool {
        true
    }
}

pub fn capabilities(target: TargetId) -> Value {
    let b = targets::backend(target);
    let features: Vec<_> = b
        .capabilities()
        .iter()
        .map(|s| {
            let mut feature = json!(s);
            if b.implemented() {
                feature["acceptAction"] = json!(s.level.action());
            }
            feature
        })
        .collect();
    json!({"target":b.id(),"implemented":b.implemented(),"features":features})
}

pub type Acceptances = BTreeMap<TargetId, Vec<Acceptance>>;

pub fn compile(
    project: &LoadedProject,
    plan: &CompilePlan,
    accept: &Acceptances,
    out: Option<&Path>,
) -> Result<Value> {
    if let Some(t) = accept.keys().find(|t| !plan.targets.contains(t)) {
        return Err(CompileError::new(
            "invalid_value",
            format!("unselected target {}", t.as_str()),
        ));
    }
    let ir = &project.ir;
    let front = SharedFrontend::prepare(project, plan)?;
    let mut reports = BTreeMap::new();
    let mut ready = Vec::new();
    let mut blocked = false;
    for &target in &plan.targets {
        let backend = targets::backend(target);
        let tracks = front.scope(target);
        let ctx = CompileContext {
            project: ir,
            loaded: project,
            frontend: &front,
            plan,
            config: target.config(ir),
            tracks: &tracks,
        };
        let mut analysis = backend.analyze(&ctx);
        let mut a: Vec<Acceptance> = array(&ctx.config["accept"])
            .map(|v| serde_json::from_value(v.clone()))
            .collect::<std::result::Result<_, _>>()?;
        a.extend(accept.get(&target).into_iter().flatten().cloned());
        let registry = CapabilityRegistry::new(target, backend.capabilities());
        let accepted = if backend.implemented() {
            registry.evaluate(&tracks, &mut analysis, &a)?
        } else {
            // Acknowledging an omission can never enable an absent backend.
            registry.evaluate(&tracks, &mut analysis, &[])?;
            analysis.accept_template.clear();
            AcceptedSet::new()
        };
        let failed = analysis.blocked();
        blocked |= failed;
        let mut report = json!({
            "format":"tickstage.compile-report","version":1,"projectId":ir.manifest.id,
            "target":target,"implemented":backend.implemented(),"status":if failed{"blocked"}else{"ok"},
            "plan":plan,"predictionScope":prediction_scope(target,&ctx,&analysis),
            "inputs":project.input_hashes,"accepted":accepted.values().collect::<Vec<_>>(),
        });
        if let Value::Object(fields) = serde_json::to_value(&analysis)? {
            report.as_object_mut().unwrap().extend(fields);
        }
        reports.insert(target, report);
        ready.push((target, tracks, accepted));
    }
    if let Some(out) = out.filter(|_| !blocked) {
        let mut staged = Vec::new();
        for (target, tracks, accepted) in ready {
            let ctx = CompileContext {
                project: ir,
                loaded: project,
                frontend: &front,
                plan,
                config: target.config(ir),
                tracks: &tracks,
            };
            let mut writer = ArtifactWriter::new();
            let output = targets::backend(target).emit(&ctx, &accepted, &mut writer)?;
            let report = reports.get_mut(&target).unwrap();
            let dispositions: Vec<TrackDisposition> =
                serde_json::from_value(report["dispositions"].clone())?;
            check_coverage(&front.scope(target), &dispositions)?;
            if writer.files().is_empty() {
                return Err(CompileError::new("nothing_to_export", target.as_str()));
            }
            report["output"] = output.metadata;
            report["inventory"] = json!(tracks);
            writer.finish(report.clone())?;
            verify::verify_files(writer.files())?;
            staged.push((target, writer));
        }
        let project_dir = out.join(&ir.manifest.id);
        if project_dir.is_symlink() {
            return Err(CompileError::new(
                "invalid_path",
                "project directory is a symlink",
            ));
        }
        for (target, writer) in staged {
            writer.publish(&project_dir.join(target.as_str()))?;
        }
    }
    let mut result = json!({"ok":!blocked,"status":if blocked{"blocked"}else{"ok"},"projectId":ir.manifest.id,"warnings":project.warnings,"targets":reports});
    if blocked {
        let error = reports.values().find_map(|r| array(&r["errors"]).next());
        result["code"] = json!(error
            .and_then(|e| e["code"].as_str())
            .unwrap_or("capability_blocked"));
        if let Some(e) = error {
            result["error"] = e.clone();
        }
        result["acceptTemplate"] = json!(reports
            .values()
            .flat_map(|r| array(&r["acceptTemplate"]))
            .collect::<Vec<_>>());
    }
    Ok(result)
}

fn prediction_scope(target: TargetId, ctx: &CompileContext, analysis: &TargetAnalysis) -> Value {
    let active: std::collections::BTreeSet<_> = analysis
        .occurrences
        .iter()
        .filter(|o| o.decision == Decision::Approximated)
        .map(|o| &o.feature)
        .collect();
    let parity = target == TargetId::StudioCombat
        && !ctx.project.combat.encounters.is_empty()
        && ctx.project.combat.encounters.iter().all(|e| {
            e.live
                .as_ref()
                .and_then(|v| v["damageMode"].as_str())
                .is_none_or(|m| m == "core")
        });
    if target == TargetId::MythicMobs {
        json!({"target":target,"a4ParityGuaranteed":false,"mode":"structural_and_pacing_estimate",
        "trustworthy":["ability_cooldown_and_gcd_pacing","phase_threshold_and_enrage_timing","telegraph_reaction_window_ticks","summon_cap_and_rule_reachability","relative_dps_hps_budget"],
        "nonPredictive":["vanilla_armor_enchant_shield_mitigation","vanilla_3d_pathfinding_and_knockback_physics","3d_area_and_line_hitbox_geometry","live_player_sprint_jump_and_latency"],"activeApproximations":active})
    } else {
        json!({"target":target,"a4ParityGuaranteed":parity,"mode":if parity{"authoritative_parity"}else{"no_parity_guarantee"},"activeApproximations":active})
    }
}
