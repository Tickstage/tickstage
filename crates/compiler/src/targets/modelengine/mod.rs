//! Model Engine R4 consumes self-contained Blockbench blueprints. The shared
//! frontend owns parsing and source tracking. Never copy a texture path or
//! editor state into the distributable blueprint.
mod animation;
mod rig;

use crate::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use studio_model::{ChannelKind, Shape};
use tickstage_project::MANIFEST;

pub struct ModelEngine;

macro_rules! features {
    ($($id:literal : $level:ident, $summary:literal;)+) => { &[$(FeatureSpec {
        id: concat!("me.", $id), level: CapabilityLevel::$level,
        target: TargetId::ModelEngine, summary: $summary,
    },)+] };
}
const FEATURES: &[FeatureSpec] = features! {
    "skill_fx":Baked,"Dedicated skill blueprint for the MythicMobs carrier, playback governed by the MM binding";
    "blueprint":Baked,"Blockbench cubes, pivots, texture UVs, locators and scale in north-facing coordinates";
    "hitbox":Baked,"Square collision bounds and eye pivot in Blockbench pixels";
    "animation":Baked,"Bone clip, action binding or transformed keyframe";
    "playback":Approximate,"Keep start_delay, loop_delay and blend_weight in the blueprint, ME state timing and mixing may differ";
    "default_progress":Approximate,"Default idle, walk and death states have no external progress clock, use clip time";
    "animation_clock":Unsupported,"Omit custom animation time expressions, ME drives state time";
    "director":PreviewOnly,"Offline director binding, independent of Model Engine states";
    "mesh_unsupported":Unsupported,"Remove non-cuboid mesh elements from the blueprint";
    "material":Unsupported,"Omit dynamic color, opacity and UV channels including sidecar overrides";
    "pbr":Unsupported,"Omit normal and specular companion maps";
    "texture_frame_shape":Approximate,"ME packs assume square frames, non-square animated textures may be sampled differently";
    "texture_mode":Approximate,"Render non-default material modes as ordinary textured faces";
    "animator":Unsupported,"Remove effects, hitbox animation and unsupported or unbound animators";
    "channel":Unsupported,"Remove unrecognized or malformed animation keys";
    "bezier":Approximate,"Use linear segments for Bezier interpolation";
    "unknown":Unsupported,"Unrecognized model track";
};

fn assets<'a>(
    ctx: &'a CompileContext,
) -> impl Iterator<Item = (&'a str, &'a PreparedModel, &'a Value)> {
    let fields = &ctx.project.manifest.fields;
    let actors = ctx
        .frontend
        .models
        .iter()
        .map(|(id, m)| (id.as_str(), m.as_ref(), &fields["models"][id]));
    let effects = ctx.frontend.me_fx.iter().map(|(key, mid)| {
        (
            mid.as_str(),
            ctx.frontend.fx[key].models[&0].as_ref(),
            &fields["fx"][key],
        )
    });
    actors.chain(effects)
}

impl TargetBackend for ModelEngine {
    fn id(&self) -> TargetId {
        TargetId::ModelEngine
    }
    fn capabilities(&self) -> &'static [FeatureSpec] {
        FEATURES
    }
    fn analyze(&self, ctx: &CompileContext) -> TargetAnalysis {
        let mut a = TargetAnalysis::default();
        if assets(ctx).next().is_none() {
            a.errors.push(
                CompileError::new("nothing_to_export", "no registered models")
                    .source(MANIFEST, "/models"),
            );
        }
        for (id, m, spec) in assets(ctx) {
            if spec["kind"] == "model" && ctx.frontend.models.contains_key(id) {
                a.errors
                    .push(CompileError::new("resource_conflict", id).source(MANIFEST, "/models"));
            }
            if let Err(e) = rig::validate(m, spec, id) {
                a.errors.push(e);
            }
            if let Err(e) = animation::validate(m, spec, &mut a) {
                a.errors.push(e);
            }
        }
        for t in ctx.tracks {
            let m = if t.logical.starts_with("/fx/") {
                &ctx.frontend.fx[&t.asset_id].models[&0]
            } else {
                &ctx.frontend.models[&t.asset_id]
            };
            let codes = match t.asset_kind.as_str() {
                "fx" | "play" => vec!["me.skill_fx"],
                "model" | "x_layer" => {
                    let mut codes = vec!["me.blueprint", "me.hitbox"];
                    if m.model
                        .elements
                        .iter()
                        .any(|e| matches!(e.shape, Shape::Mesh(_)))
                    {
                        codes.push("me.mesh_unsupported");
                    }
                    if m.model
                        .textures
                        .iter()
                        .any(|t| t.frames > 1 && t.width.checked_mul(t.frames) != Some(t.height))
                    {
                        codes.push("me.texture_frame_shape");
                    }
                    if array(&m.original["textures"])
                        .any(|t| !matches!(string(&t["render_mode"]), "" | "default"))
                    {
                        codes.push("me.texture_mode");
                    }
                    codes
                }
                "director_binding" => vec!["me.director"],
                "animation" => {
                    let clip = m.original.pointer(&t.pointer).unwrap_or(&Value::Null);
                    let mut codes = vec!["me.animation"];
                    if animation::playback_override(clip) {
                        codes.push("me.playback");
                    }
                    if !string(&clip["anim_time_update"]).trim().is_empty() {
                        codes.push("me.animation_clock");
                    }
                    codes
                }
                "action" => {
                    let slot = t.logical.rsplit('/').next().unwrap();
                    let binding =
                        &ctx.project.manifest.fields["models"][&t.asset_id]["actions"][slot];
                    if matches!(slot, "idle" | "move" | "dead") && binding["mode"] == "progress" {
                        vec!["me.default_progress"]
                    } else {
                        vec!["me.animation"]
                    }
                }
                "material" => vec!["me.material"],
                "pbr" => vec!["me.pbr"],
                "animator" | "keyframe" => {
                    let p = t
                        .pointer
                        .rsplit_once("/keyframes/")
                        .map_or(t.pointer.as_str(), |(p, _)| p);
                    let node = m.original.pointer(p).unwrap_or(&Value::Null);
                    let key = p
                        .rsplit('/')
                        .next()
                        .unwrap()
                        .replace("~1", "/")
                        .replace("~0", "~");
                    let target = animation::bone(m, &key, node);
                    let feature = if target.is_none() {
                        "me.animator"
                    } else if t.asset_kind == "animator" {
                        "me.animation"
                    } else {
                        key_feature(m.original.pointer(&t.pointer).unwrap_or(&Value::Null))
                    };
                    vec![feature]
                }
                _ => vec!["me.unknown"],
            };
            for code in &codes {
                if FEATURES
                    .iter()
                    .any(|f| f.id == *code && f.level.action().is_some())
                {
                    a.warnings.push(
                        json!({"code":code,"file":t.file,"pointer":t.pointer,"model":t.asset_id}),
                    );
                }
            }
            a.dispositions.push(TrackDisposition {
                track: t.clone(),
                features: codes.into_iter().map(String::from).collect(),
                decision: Decision::Blocked,
                reason: None,
            });
        }
        a
    }

    fn emit(
        &self,
        ctx: &CompileContext,
        _: &AcceptedSet,
        out: &mut ArtifactWriter,
    ) -> Result<TargetOutput> {
        let mut models = json!({});
        for (id, m, spec) in assets(ctx) {
            let hitbox = rig::validate(m, spec, id)?;
            let transform = Transform::new(spec);
            let mut blueprint = rig::blueprint(m, id, transform, &hitbox);
            let actions = animation::actions(m, spec);
            blueprint["animations"] = animation::clips(m, spec, &actions, transform);
            let path = format!("plugins/ModelEngine/blueprints/{id}.bbmodel");
            out.json(&path, &blueprint)?;
            models[id] = json!({"path":path,"source":m.file,"scale":transform.scale,
                "yawDegrees":if transform.rotate {180} else {0},"forward":"-z",
                "hitbox":hitbox, "actions":actions,"hiddenParts":hidden_parts(m),
                "animations":array(&blueprint["animations"]).map(|a| &a["name"]).collect::<Vec<_>>(),
                "bones":bone_names(&blueprint["outliner"])});
        }
        let metadata = json!({"version":"R4.0.9","models":models});
        out.json("blueprints-report.json", &metadata)?;
        Ok(TargetOutput { metadata })
    }
}

fn bone_names(outliner: &Value) -> Vec<&str> {
    let mut names = vec![];
    for bone in array(outliner).filter(|b| b.is_object()) {
        names.push(string(&bone["name"]));
        names.extend(bone_names(&bone["children"]));
    }
    names
}

fn key_feature(key: &Value) -> &'static str {
    match ChannelKind::from_name(string(&key["channel"])) {
        None => "me.channel",
        Some(c) if c.is_material() => "me.material",
        _ if animation::key_time(key).is_none() => "me.channel",
        _ if !matches!(key["data_points"].as_array(),Some(v) if (1..=2).contains(&v.len()) && v.iter().all(Value::is_object)) => {
            "me.channel"
        }
        _ if key["interpolation"] == "bezier" => "me.bezier",
        _ if !matches!(
            string(&key["interpolation"]),
            "" | "linear" | "step" | "catmullrom"
        ) =>
        {
            "me.channel"
        }
        _ => "me.animation",
    }
}

fn valid_name(id: &str) -> bool {
    !matches!(id, "" | "." | "..")
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b))
}

// Stable IDs also make small hand-authored models with symbolic UUIDs usable.
fn uuid(kind: &str, index: usize) -> String {
    let h = studio_actor_pack::pack::sha256_hex(format!("tickstage/me/{kind}/{index}").as_bytes());
    format!(
        "{}-{}-4{}-8{}-{}",
        &h[..8],
        &h[8..12],
        &h[13..16],
        &h[17..20],
        &h[20..32]
    )
}

#[derive(Clone, Copy)]
struct Transform {
    rotate: bool,
    scale: f32,
}
impl Transform {
    fn new(spec: &Value) -> Self {
        Self {
            rotate: spec["forward"] != "-z",
            scale: spec["scale"].as_f64().unwrap_or(1.) as f32,
        }
    }
    fn rotation(self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        if self.rotate {
            [-x, y, -z]
        } else {
            [x, y, z]
        }
    }
    fn point(self, p: [f32; 3]) -> [f32; 3] {
        self.rotation(p).map(|v| v * self.scale)
    }
}

pub(super) use animation::resolve;
pub(super) use rig::hidden_parts;
