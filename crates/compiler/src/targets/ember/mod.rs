//! Ember input data only. The optional, operator-supplied compiler owns the binary format.
mod blueprint;
mod bundle;
mod rig;

use crate::*;
use std::{collections::BTreeSet, sync::Arc};

pub struct Ember;

macro_rules! features {
    ($($id:literal : $level:ident, $description:literal;)+) => {
        &[$(FeatureSpec { target: TargetId::Ember, id: concat!("ember.", $id),
            level: CapabilityLevel::$level, summary: $description },)+]
    };
}

const FEATURES: &[FeatureSpec] = features! {
    "model":Baked,"Blockbench geometry and skeleton, with +Z models turned to face -Z";
    "clip":Exact,"Bone animation and transform keyframes";
    "material":Baked,"Material channels written as ember_color, ember_opacity and ember_uv";
    "replaced":Baked,"Source channel replaced in full by the authored material sidecar";
    "pbr":Baked,"PNG companion embedded in the model and paired by base texture name";
    "locator_bone":Baked,"Locator converted to a child bone with the same parent, pivot and rotation";
    "locator_scale":Approximate,"A locator requesting independent scale inherits parent scale";
    "behavior_bone":Approximate,"Reserved bone names activate Ember behavior, including invisible collision geometry";
    "event":Baked,"Animation event with its remapped attachment";
    "event_binding":Unsupported,"No particle or sound resource is supplied for this animation event";
    "action":Baked,"Named animation binding for the model bridge";
    "action_mode":Approximate,"The clip runs with its authored loop mode, without a progress clock or playback override";
    "director":PreviewOnly,"Director bindings only drive the offline preview";
    "playback":Unsupported,"Asset delivery does not schedule FX playback or apply scene bindings";
    "hitbox":Unsupported,"An explicit project hitbox is not a collision bone";
    "unknown":Unsupported,"Unrecognized animator or keyframe omitted from the blueprint";
};

struct Asset<'a> {
    id: &'a str,
    spec: &'a Value,
    model: &'a PreparedModel,
    fx: bool,
    source_id: &'a str,
}
impl Asset<'_> {
    fn root(&self) -> String {
        format!(
            "/{}/{}",
            if self.fx { "fx" } else { "models" },
            self.source_id
        )
    }
}

fn assets<'a>(ctx: &'a CompileContext) -> Vec<Asset<'a>> {
    let fields = &ctx.project.manifest.fields;
    let mut result = vec![];
    let mut shared = BTreeMap::new();
    for (id, model) in &ctx.frontend.models {
        let spec = &fields["models"][id];
        // The frontend cache key includes the sidecar. A deliberate -Z override
        // is a different transform from the default +Z model FX.
        if spec["forward"] != "-z" {
            shared.entry(Arc::as_ptr(model)).or_insert(id.as_str());
        }
        result.push(Asset {
            id,
            spec,
            model,
            fx: false,
            source_id: id,
        });
    }
    for (id, fx) in &ctx.frontend.fx {
        let spec = &fields["fx"][id];
        if spec["kind"] != "model" {
            continue;
        }
        let model = &fx.models[&0];
        let name = *shared.entry(Arc::as_ptr(model)).or_insert(id.as_str());
        result.push(Asset {
            id: name,
            spec,
            model,
            fx: true,
            source_id: id,
        });
    }
    result
}

fn track_features(t: &Track, asset: &Asset) -> Vec<&'static str> {
    let model = asset.model;
    let node = model.original.pointer(&t.pointer).unwrap_or(&Value::Null);
    match t.asset_kind.as_str() {
        "model" | "x_layer" => {
            let mut f = vec!["ember.model"];
            if !model.locators.is_empty() {
                f.push("ember.locator_bone");
            }
            if array(&model.original["elements"]).any(|v| {
                matches!(string(&v["type"]), "locator" | "null_object")
                    && v["ignore_inherited_scale"] == true
            }) {
                f.push("ember.locator_scale");
            }
            if model.model.bones.iter().any(|b| rig::reserved(&b.name)) {
                f.push("ember.behavior_bone");
            }
            if asset.spec["hitbox"]["mode"] == "explicit" {
                f.push("ember.hitbox");
            }
            f
        }
        "fx" | "play" => vec!["ember.playback"],
        "director_binding" => vec!["ember.director"],
        "action" => {
            let action = &asset.spec["actions"][t.logical.rsplit('/').next().unwrap()];
            let clip = array(&model.original["animations"]).find(|a| a["name"] == action["anim"]);
            let mut f = vec!["ember.action"];
            if let Some(mode) = action["mode"].as_str() {
                if mode == "progress" || !clip.is_some_and(|a| a["loop"] == mode) {
                    f.push("ember.action_mode");
                }
            }
            f
        }
        "pbr" => vec!["ember.pbr"],
        "material" => {
            let key = model
                .material_tracks
                .as_ref()
                .and_then(|s| s.pointer(&t.pointer));
            if key.is_some_and(blueprint::material_key) {
                vec!["ember.material"]
            } else {
                vec!["ember.unknown"]
            }
        }
        "animation" => vec!["ember.clip"],
        "animator" => match blueprint::animator(model, &t.pointer, node) {
            Some("bone") => vec!["ember.clip"],
            Some(_) => vec!["ember.event"],
            None => vec!["ember.unknown"],
        },
        "keyframe" => blueprint::key_features(model, &t.pointer, node),
        _ => vec!["ember.unknown"],
    }
}

impl TargetBackend for Ember {
    fn id(&self) -> TargetId {
        TargetId::Ember
    }
    fn capabilities(&self) -> &'static [FeatureSpec] {
        FEATURES
    }

    fn analyze(&self, ctx: &CompileContext) -> TargetAnalysis {
        let mut a = TargetAnalysis::default();
        let mut seen = BTreeMap::new();
        let assets = assets(ctx);
        if assets.is_empty() {
            a.errors.push(CompileError::new(
                "nothing_to_export",
                "no models or standalone model FX",
            ));
        }
        if bundle::compiler(ctx).is_none() {
            a.warnings.push(json!({"code":"ember.compiler_not_run","blueprintsOnly":true,
                "message":"Set TICKSTAGE_EMBER_COMPILER or EMBER_COMPILER_BIN to a trusted executable"}));
        }
        for asset in &assets {
            let root = asset.root();
            let prefix = format!("{root}/");
            for t in ctx
                .tracks
                .iter()
                .filter(|t| t.logical == root || t.logical.starts_with(&prefix))
            {
                let features = track_features(t, asset);
                a.dispositions.push(TrackDisposition {
                    track: t.clone(),
                    features: features.into_iter().map(String::from).collect(),
                    decision: Decision::Blocked,
                    reason: None,
                });
            }
            let variant = (
                asset.model as *const PreparedModel,
                asset.spec["forward"] == "-z",
            );
            if let Some(old) = seen.insert(asset.id, variant) {
                if old != variant {
                    a.errors
                        .push(CompileError::new("resource_conflict", asset.id));
                }
                continue;
            }
            if let Err(e) = blueprint::build(ctx, asset, &mut a.warnings) {
                a.errors.push(e);
            }
        }
        a
    }

    fn emit(
        &self,
        ctx: &CompileContext,
        _: &AcceptedSet,
        out: &mut ArtifactWriter,
    ) -> Result<TargetOutput> {
        let mut ids = BTreeSet::new();
        let mut models = BTreeMap::new();
        let mut fx = BTreeMap::new();
        for asset in assets(ctx) {
            if asset.fx {
                fx.insert(asset.source_id, asset.id);
            }
            if !ids.insert(asset.id.to_owned()) {
                continue;
            }
            let (doc, metadata) = blueprint::build(ctx, &asset, &mut vec![])?;
            out.json(&format!("blueprints/{}.bbmodel", asset.id), &doc)?;
            for (suffix, file) in &asset.model.pbr {
                out.write(
                    &format!("blueprints/{}{suffix}.png", asset.id),
                    ctx.project.assets[file].clone(),
                )?;
            }
            models.insert(asset.id, metadata);
        }
        let compilation = bundle::compile(ctx, out, &ids)?;
        Ok(TargetOutput {
            metadata: json!({"models":models,"fxModels":fx,"compiler":compilation}),
        })
    }
}
