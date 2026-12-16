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
