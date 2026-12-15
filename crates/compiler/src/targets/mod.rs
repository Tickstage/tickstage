pub mod ember;
pub mod modelengine;
pub mod mythicmobs;
pub mod studio_combat;
pub mod vanilla_fx;
use crate::*;

pub fn backend(target: TargetId) -> &'static dyn TargetBackend {
    match target {
        TargetId::StudioCombat => &studio_combat::StudioCombat,
        TargetId::VanillaFx => &vanilla_fx::VanillaFx,
        TargetId::MythicMobs => &mythicmobs::MythicMobs,
        TargetId::ModelEngine => &modelengine::ModelEngine,
        TargetId::Ember => &ember::Ember,
    }
}
fn unavailable(backend: &dyn TargetBackend, ctx: &CompileContext) -> TargetAnalysis {
    let mut analysis = TargetAnalysis::default();
    analysis
        .errors
        .push(CompileError::new("not_implemented", backend.id().as_str()));
    for t in ctx.tracks {
        analysis.record(t, backend.capabilities()[0].id);
    }
    analysis
}
