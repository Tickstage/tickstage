//! Standalone StudioFxPlayer bundle. Share FX preparation with StudioCombat,
//! without compiling actors or inheriting a combat target's acknowledgements.
use super::studio_combat::{analysis, fx};
use crate::{artifact::TempDir, *};
use std::{fs, sync::LazyLock};
use studio_delivery::bundle;

pub struct VanillaFx;

static CAPABILITIES: LazyLock<Vec<FeatureSpec>> = LazyLock::new(|| {
    analysis::CAPABILITIES
        .iter()
        .filter(|s| {
            !s.id.starts_with("studio.")
                || matches!(
                    s.id,
                    "studio.fx"
                        | "studio.fx_track"
                        | "studio.fx_pbr"
                        | "studio.particle_data"
                        | "studio.layer_unexported"
                        | "studio.preview"
                )
        })
        .map(|s| FeatureSpec {
            target: TargetId::VanillaFx,
            ..s.clone()
        })
        .collect()
});

impl TargetBackend for VanillaFx {
    fn id(&self) -> TargetId {
        TargetId::VanillaFx
    }
    fn capabilities(&self) -> &'static [FeatureSpec] {
        &CAPABILITIES
    }
    fn analyze(&self, ctx: &CompileContext) -> TargetAnalysis {
        analysis::analyze_tracks(ctx, None)
    }
    fn emit(
        &self,
        ctx: &CompileContext,
        accepted: &AcceptedSet,
        out: &mut ArtifactWriter,
    ) -> Result<TargetOutput> {
        let prepared = ctx
            .frontend
            .delivery
            .as_ref()
            .ok_or_else(|| CompileError::new("invalid_plan", "FX not prepared"))?;
        let m = &ctx.project.manifest;
        let tmp = TempDir::new(&std::env::temp_dir())?;
        let dir = tmp.0.join("bundle");
        let manifest = fx::build_bundle(
            ctx,
            &prepared.drafts,
            accepted,
            m.description.as_deref().unwrap_or(&m.id),
            &dir,
        )?;
        for path in [bundle::PACK_FILE, "manifest.json"] {
            out.write(path, fs::read(dir.join(path))?)?;
        }
        for effect in array(&manifest["effects"]) {
            for k in ["playback", "preview"] {
                let path = string(&effect[k]["path"]);
                out.write(path, fs::read(dir.join(path))?)?;
            }
        }
        let effects: BTreeMap<_, _> = prepared
            .drafts
            .iter()
            .map(|(key, d)| (key, &d.effect_id))
            .collect();
        Ok(TargetOutput {
            metadata: json!({"manifest":"manifest.json","namespace":m.namespace,"resourcePack":manifest["resourcePack"],"effects":effects}),
        })
    }
}
