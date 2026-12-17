//! Data-only MM 5.13 target. Shared frontend owns reachability, approvals,
//! prediction scope, file hashes and publication.
mod analysis;
mod effects;
mod emit;
mod hooks;
pub(crate) mod model_fx;
pub(crate) mod yaml;
use crate::*;

pub struct MythicMobs;
impl TargetBackend for MythicMobs {
    fn id(&self) -> TargetId {
        TargetId::MythicMobs
    }
    fn capabilities(&self) -> &'static [FeatureSpec] {
        analysis::FEATURES
    }
    fn analyze(&self, ctx: &CompileContext) -> TargetAnalysis {
        analysis::analyze(ctx)
    }
    fn emit(
        &self,
        ctx: &CompileContext,
        accepted: &AcceptedSet,
        out: &mut ArtifactWriter,
    ) -> Result<TargetOutput> {
        emit::export(ctx, accepted, out)
    }
}

fn number(v: &Value, default: f64) -> f64 {
    v.as_f64().unwrap_or(default)
}
fn ticks(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}
fn key(s: &str) -> String {
    s.replace('.', "_")
}
// Escape the escape character too. MM variable names are case insensitive
// and dots have special meaning, so simple character substitution aliases ids.
fn resource_key(s: &str) -> String {
    use std::fmt::Write;
    let mut key = String::new();
    for ch in s.bytes() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            key.push(char::from(ch));
        } else {
            write!(key, "_{ch:02x}").unwrap();
        }
    }
    key
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn prefix<'a>(ctx: &'a CompileContext) -> &'a str {
    ctx.config["prefix"].as_str().unwrap_or("TS_")
}
fn fx<'a>(ctx: &'a CompileContext, r: &Value) -> &'a Value {
    let id = r.as_str().unwrap_or_else(|| string(&r["ref"]));
    ctx.project
        .manifest
        .fields
        .get("fx")
        .and_then(|v| v.get(id))
        .unwrap_or(&Value::Null)
}
fn available_selector(ctx: &CompileContext, selector: &str) -> bool {
    if let Some(role) = selector.strip_prefix("role:") {
        return ctx
            .project
            .combat
            .mobs
            .iter()
            .any(|m| ctx.frontend.mob_closure.mobs.contains(&m.id) && m.role == role);
    }
    matches!(
        selector,
        "self"
            | "selfPoint"
            | "focus"
            | "focusPoint"
            | "nearestEnemy"
            | "randomEnemy"
            | "randomEnemyPoint"
            | "farthestEnemy"
            | "lowestEnemy"
            | "lowestAlly"
            | "lowestOtherAlly"
    )
}
