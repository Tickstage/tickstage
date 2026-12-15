use crate::{array, CompileError, MobClosure, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeSet, str::FromStr};
use tickstage_project::{ProjectIR, MANIFEST};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TargetId {
    #[serde(rename = "studio-combat")]
    StudioCombat,
    #[serde(rename = "vanilla-fx")]
    VanillaFx,
    #[serde(rename = "mythicmobs")]
    MythicMobs,
    #[serde(rename = "modelengine")]
    ModelEngine,
    #[serde(rename = "ember")]
    Ember,
}
impl TargetId {
    pub const ALL: [Self; 5] = [
        Self::StudioCombat,
        Self::VanillaFx,
        Self::MythicMobs,
        Self::ModelEngine,
        Self::Ember,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StudioCombat => "studio-combat",
            Self::VanillaFx => "vanilla-fx",
            Self::MythicMobs => "mythicmobs",
            Self::ModelEngine => "modelengine",
            Self::Ember => "ember",
        }
    }
    pub fn config(self, ir: &ProjectIR) -> &Value {
        let key = match self {
            Self::StudioCombat => "studioCombat",
            Self::VanillaFx => "vanillaFx",
            Self::MythicMobs => "mythicMobs",
            Self::ModelEngine => "modelEngine",
            Self::Ember => "ember",
        };
        ir.manifest
            .fields
            .get("targets")
            .and_then(|t| t.get(key))
            .unwrap_or(&Value::Null)
    }
}
impl FromStr for TargetId {
    type Err = CompileError;
    fn from_str(id: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|t| t.as_str() == id.replace('_', "-"))
            .ok_or_else(|| CompileError::new("unknown_target", id))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelHookStrategy {
    VanillaBase,
    ModelEngine,
    EmberEngine,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FxHookStrategy {
    Vanilla,
    StudioFxPlayer,
    ModelEngine,
    EmberEngine,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompilePlan {
    pub targets: BTreeSet<TargetId>,
    pub export_mobs: BTreeSet<String>,
    #[serde(skip)]
    pub(crate) closure: MobClosure,
    pub model_hook: ModelHookStrategy,
    pub fx_hook: FxHookStrategy,
}

impl CompilePlan {
    pub fn new(
        ir: &ProjectIR,
        targets: BTreeSet<TargetId>,
        provider: Option<&str>,
    ) -> Result<Self> {
        use TargetId::*;
        if targets.is_empty() {
            return Err(CompileError::new("invalid_value", "no enabled targets"));
        }
        let mm = MythicMobs.config(ir);
        let export_mobs: BTreeSet<_> = if mm["exportMobs"].is_array() {
            array(&mm["exportMobs"])
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        } else {
            ir.combat.mobs.iter().map(|m| m.id.clone()).collect()
        };
        let closure = MobClosure::collect(ir, export_mobs.iter().cloned());
        let mut model_hook = ModelHookStrategy::VanillaBase;
        if targets.contains(&MythicMobs) {
            let binds = !closure.models.is_empty();
            let provider = provider.or_else(|| mm["modelProvider"].as_str());
            model_hook = match (
                targets.contains(&ModelEngine),
                targets.contains(&Ember),
                provider,
            ) {
                (true, _, Some("modelengine")) | (true, false, None) => {
                    ModelHookStrategy::ModelEngine
                }
                (_, true, Some("ember")) | (false, true, None) => ModelHookStrategy::EmberEngine,
                (true, true, None) if binds => {
                    return Err(CompileError::new(
                        "conflicting_model_targets",
                        "select --model-provider modelengine or ember",
                    )
                    .source(MANIFEST, "/targets/mythicMobs"))
                }
                (_, _, Some(p)) => {
                    return Err(CompileError::new(
                        "invalid_value",
                        format!("model provider not enabled: {p}"),
                    ))
                }
                _ => ModelHookStrategy::VanillaBase,
            }
        }
        let fx_hook = match model_hook {
            ModelHookStrategy::ModelEngine => FxHookStrategy::ModelEngine,
            ModelHookStrategy::EmberEngine => FxHookStrategy::EmberEngine,
            _ if targets.contains(&StudioCombat) => FxHookStrategy::StudioFxPlayer,
            _ => FxHookStrategy::Vanilla,
        };
        Ok(Self {
            targets,
            export_mobs,
            closure,
            model_hook,
            fx_hook,
        })
    }
}
