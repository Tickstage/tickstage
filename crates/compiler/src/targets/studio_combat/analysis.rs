use crate::*;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
use studio_delivery::capability::{Level, FEATURES};
use studio_model::ChannelKind;

pub(crate) static CAPABILITIES: LazyLock<Vec<FeatureSpec>> = LazyLock::new(|| {
    use CapabilityLevel::*;
    let spec = |id, level, summary| FeatureSpec {
        id,
        target: TargetId::StudioCombat,
        level,
        summary,
    };
    let mut specs = vec![
        spec("studio.combat", Exact, "Native encounter and metadata"),
        spec("studio.fx", Exact, "Playback and bindings"),
        spec(
            "studio.mob_hooks",
            Unsupported,
            "StudioCombat cannot execute onSpawn or onDeath effect trees",
        ),
        spec(
            "studio.damage_profile",
            Unsupported,
            "StudioCombat applies mitigation at encounter level only",
        ),
        spec(
            "studio.layer_unexported",
            Unsupported,
            "Source explicitly contains an unexported layer",
        ),
        spec(
            "studio.fx_track",
            Unsupported,
            "Unrecognized model animation channel",
        ),
        spec(
            "studio.fx_pbr",
            Unsupported,
            "PBR companion maps cannot be baked into vanilla playback",
        ),
        spec(
            "studio.actor",
            Baked,
            "Per-part item models and sampled animation matrices",
        ),
        spec(
            "studio.actor_material",
            Unsupported,
            "Rig playback cannot change material channels",
        ),
        spec(
            "studio.director_animation",
            Unsupported,
            "Actor rigs cannot play director event or phase animation bindings",
        ),
        spec(
            "studio.actor_event",
            Unsupported,
            "Animation event tracks are not combat cues",
        ),
        spec(
            "studio.actor_pbr",
            Unsupported,
            "No PBR textures in the item display rig",
        ),
        spec(
            "studio.actor_approximation",
            Approximate,
            "Actor pack diagnostic changes the rendered result",
        ),
        spec(
            "studio.actor_loss",
            Unsupported,
            "Actor pack cannot represent this track",
        ),
        spec(
            "studio.particle_data",
            Unsupported,
            "Particle requires extra data or is absent from the player registry",
        ),
        spec(
            "studio.preview",
            PreviewOnly,
            "Not active in the exported encounters or playback",
        ),
    ];
    specs.extend(FEATURES.iter().map(|f| {
        spec(
            f.id,
            match f.level {
                Level::Exact => Exact,
                Level::Baked => Baked,
                Level::Approximate => Approximate,
                Level::Unsupported | Level::RequiresMod => Unsupported,
                Level::PreviewOnly => PreviewOnly,
            },
            f.summary,
        )
    }));
    specs
});

// A project which already opted out of all cues keeps that explicit choice.
// A standalone target without the opt-out proposes a separate sound fallback.
pub(crate) fn omit_aliases(ctx: &CompileContext) -> bool {
    let configured = |key: &str| array(&ctx.config["accept"]).any(|a| a["feature"] == key);
    configured("model.cues") && !configured("model.sound_alias")
}

fn fx_features(
    ctx: &CompileContext,
    prepared: &super::fx::Prepared,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut features: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let paths: BTreeSet<_> = ctx.tracks.iter().map(|t| t.logical.as_str()).collect();
    for (id, draft) in &prepared.drafts {
        let base = format!("/fx/{id}");
        let scene = ctx.frontend.fx[id].scene.kind == "scene";
        for f in &draft.features {
            for pointer in &f.occurrences {
                let mut path = pointer.clone();
                if scene {
                    for (from, to) in [
                        ("/layers/", "/x-layers/"),
                        ("/entities/", "/displays/"),
                        ("/particles/", "/emitters/"),
                    ] {
                        if let Some(tail) = pointer.strip_prefix(from) {
                            path = format!("{to}{tail}");
                        }
                    }
                }
                if let Some(tail) = path.strip_prefix("/particles/") {
                    if !draft.unsupported_particles.is_empty() {
                        let (idx, rest) = tail.split_once('/').unwrap_or((tail, ""));
                        if let Ok(idx) = idx.parse::<usize>() {
                            let original = (0..)
                                .filter(|i| !draft.unsupported_particles.contains(i))
                                .nth(idx)
                                .unwrap();
                            path = format!("/particles/{original}/{rest}");
                        }
                    }
                }
                let path = format!("{base}{path}");
                let mut p = path.as_str();
                while !paths.contains(p) {
                    let Some((parent, _)) = p.rsplit_once('/') else {
                        break;
                    };
                    p = parent;
                }
                let feature = if f.feature == "model.sound_alias" && omit_aliases(ctx) {
                    "model.cues"
                } else if f.feature.starts_with("layer.")
                    && matches!(f.level, Level::Baked | Level::Exact)
                    && f.decision == "blocked"
                {
                    "studio.layer_unexported"
                } else {
                    &f.feature
                };
                features
                    .entry(p.into())
                    .or_default()
                    .insert(feature.to_string());
            }
        }
        for i in &draft.unsupported_particles {
            features
                .entry(format!("{base}/particles/{i}"))
                .or_default()
                .insert("studio.particle_data".into());
        }
    }
    features
}

fn actor_feature(
    ctx: &CompileContext,
    t: &Track,
    actor: &studio_actor_pack::compile::Compiled,
) -> &'static str {
    let m = &ctx.frontend.models[&t.asset_id];
    match t.asset_kind.as_str() {
        "director_binding" => "studio.director_animation",
        "material" => "studio.actor_material",
        "pbr" => "studio.actor_pbr",
        "animation" | "animator" | "keyframe" => {
            let i = t
                .pointer
                .split('/')
                .nth(2)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap();
            let name = &m.original["animations"][i]["name"];
            if !entries(&actor.rig["clips"]).any(|(_, clip)| clip["anim"] == *name) {
                let director = &ctx.project.manifest.fields["models"][&t.asset_id]["director"];
                if ["events", "phases"]
                    .iter()
                    .any(|section| entries(&director[*section]).any(|(_, anim)| anim == name))
                {
                    return "studio.director_animation";
                }
                return "studio.preview";
            }
            let node = m.original.pointer(&t.pointer).unwrap();
            if node["type"] == "effect" || t.pointer.contains("/animators/effects") {
                return "studio.actor_event";
            }
            if t.asset_kind == "keyframe" {
                return match ChannelKind::from_name(string(&node["channel"])) {
                    Some(c) if c.is_material() => "studio.actor_material",
                    Some(_) => "studio.actor",
                    None => "studio.actor_loss",
                };
            }
            "studio.actor"
        }
        _ => "studio.actor",
    }
}

fn fx_model_feature(ctx: &CompileContext, t: &Track, index: usize) -> &'static str {
    let fx = &ctx.frontend.fx[&t.asset_id];
    let table = if fx.scene.kind == "source" {
        "layers"
    } else {
        "x-layers"
    };
    let layer = &fx.scene.input[table][index];
    let model = &fx.models[&index];
    if t.asset_kind == "pbr" {
        return "studio.fx_pbr";
    }
    let i = t
        .pointer
        .split('/')
        .nth(2)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap();
    let name = &model.original["animations"][i]["name"];
    if layer["play"].is_array() && !array(&layer["play"]).any(|p| p["animation"] == *name) {
        return "studio.preview";
    }
    let node = model.original.pointer(&t.pointer).unwrap();
    if node["type"] == "effect" || t.pointer.contains("/animators/effects") {
        if t.asset_kind == "animator" {
            return "layer.model";
        }
        if node["channel"] == "sound" {
            let dp = &node["data_points"][0];
            let key = string(&dp["effect"]);
            let locator = string(&dp["locator"]);
            if string(&dp["script"]).is_empty()
                && (locator.is_empty() || model.locators.contains(locator))
            {
                if key.starts_with("minecraft:")
                    && studio_delivery::jsonv::is_resource_location(key)
                {
                    return "model.sound";
                }
                if !omit_aliases(ctx) && !key.is_empty() && !key.contains(':') {
                    return "model.sound_alias";
                }
            }
        }
        return "model.cues";
    }
    if t.asset_kind == "keyframe" {
        return match ChannelKind::from_name(string(&node["channel"])) {
            Some(ChannelKind::Opacity) => "model.opacity",
            Some(ChannelKind::Color) => "model.color",
            Some(ChannelKind::Uv) => "model.uv_scroll",
            Some(_) => "model.pose",
            None => "studio.fx_track",
        };
    }
    "layer.model"
}

fn combat_used(ctx: &CompileContext, t: &Track) -> bool {
    let id = &t.asset_id;
    let table = t.logical.split('/').nth(2).unwrap_or("");
    match table {
        "encounters" => true,
        "mobs" => {
            ctx.project
                .combat
                .encounters
                .iter()
                .any(|e| e.actors.iter().any(|a| a["mobRef"] == *id))
                || ctx
                    .frontend
                    .encounters
                    .values()
                    .any(|e| array(&e.encounter["templates"]).any(|a| a["id"] == *id))
        }
        "drops" => ctx
            .frontend
            .encounters
            .values()
            .any(|e| e.meta.mob_drops.values().any(|d| d["id"] == *id)),
        _ => ctx.frontend.encounters.values().any(|e| {
            array(
                &e.encounter[if table == "skills" {
                    "abilities"
                } else {
                    table
                }],
            )
            .any(|a| a["id"] == *id)
        }),
    }
}

pub(super) fn analyze(ctx: &CompileContext) -> TargetAnalysis {
    let studio = ctx
        .frontend
        .studio
        .as_ref()
        .expect("prepared StudioCombat plan");
    analyze_tracks(ctx, Some(&studio.actors))
}

pub(crate) fn analyze_tracks(
    ctx: &CompileContext,
    actors: Option<&[studio_actor_pack::compile::Compiled]>,
) -> TargetAnalysis {
    let mut result = TargetAnalysis::default();
    let prepared = ctx.frontend.delivery.as_ref().expect("prepared effects");
    if actors.is_none_or(|a| a.is_empty() && ctx.frontend.encounters.is_empty())
        && prepared.drafts.is_empty()
    {
        result.errors.push(CompileError::new(
            "nothing_to_export",
            "no encounters, actors or effects",
        ));
    }
    for (id, draft) in &prepared.drafts {
        if draft.empty_after_omit {
            result.errors.push(
                CompileError::new(
                    "nothing_to_export",
                    format!("Effect {id} has no playable operations after omissions"),
                )
                .source(tickstage_project::MANIFEST, &format!("/fx/{id}")),
            );
        }
    }
    let mut features = fx_features(ctx, prepared);
    let actors = actors.unwrap_or_default();
    for actor in actors {
        let file = &ctx.frontend.models[&actor.id].file;
        for d in &actor.diagnostics {
            if d.severity == "error" {
                result.errors.push(
                    CompileError::new("actor_compile", d.to_string())
                        .source(file, &studio_core::error::path_to_pointer(&d.path)),
                );
            } else if d.severity == "warning" {
                result
                    .warnings
                    .push(json!({"file":file,"diagnostic":d.to_json()}));
                let feature = match d.code.as_str() {
                    "material_channel_dropped" => "studio.actor_material",
                    "face_without_texture" => "studio.actor_loss",
                    "no_idle" => continue,
                    _ => "studio.actor_approximation",
                };
                features
                    .entry(format!("/models/{}", actor.id))
                    .or_default()
                    .insert(feature.into());
            }
        }
    }
    let layer_features = features.clone();
    let mut docs = BTreeMap::new();
    for t in ctx.tracks {
        let mut fs = features.remove(&t.logical).unwrap_or_default();
        let feature = if t.logical.starts_with("/combat/") {
            if !combat_used(ctx, t) {
                "studio.preview"
            } else if t.logical.split('/').skip(3).any(|key| key == "hooks") {
                "studio.mob_hooks"
            } else if t.asset_kind == "damageProfile" {
                "studio.damage_profile"
            } else {
                "studio.combat"
            }
        } else if t.logical.starts_with("/models/") {
            let actor = actors.iter().find(|a| a.id == t.asset_id).unwrap();
            actor_feature(ctx, t, actor)
        } else if t.logical.starts_with("/fx/") {
            let fx = &ctx.frontend.fx[&t.asset_id];
            let input = &fx.scene.input;
            let local = &t.logical[format!("/fx/{}", t.asset_id).len()..];
            let mut parts = local.split('/').skip(1);
            let table = parts.next().unwrap_or_default();
            let index = parts.next().and_then(|s| s.parse::<usize>().ok());
            let parent = format!("/fx/{}/{table}/{}", t.asset_id, index.unwrap_or(0));
            let empty = matches!(table, "x-layers" | "layers")
                && index.is_some_and(|i| prepared.drafts[&t.asset_id].empty_layers.contains(&i));
            match t.asset_kind.as_str() {
                _ if empty => "studio.preview",
                "scene_extension" => "scene.extension",
                _ if table == "emitters"
                    && index
                        .is_some_and(|i| input["emitters"][i]["count"].as_f64() == Some(0.0)) =>
                {
                    "particle.inactive"
                }
                "keyframe"
                    if fs.iter().any(|f| {
                        matches!(
                            f.as_str(),
                            "model.sound"
                                | "model.sound_alias"
                                | "model.sound_outside"
                                | "model.cues"
                        )
                    }) =>
                {
                    ""
                }
                "keyframe" | "animator" | "animation" | "pbr" => {
                    let index = t.logical.split('/').nth(4).unwrap().parse().unwrap();
                    fx_model_feature(ctx, t, index)
                }
                "camera_keyframe" => "camera.control",
                "camera"
                    if fx.scene.kind == "scene"
                        && array(&input["camera"]["keyframes"]).next().is_none() =>
                {
                    "preview.camera"
                }
                "camera" => "camera.control",
                "post_effect" | "postEffects" => "post_effects",
                "previewCamera" => "preview.camera",
                "previewEnvironment" => "preview.environment",
                "choreography_input"
                    if local.contains("/timeline/inputs/")
                        && input[table][index.unwrap()]["inputs"].is_string() =>
                {
                    "studio.preview"
                }
                "choreography_input" => "choreography.input",
                "choreography_track"
                    if fs.contains("choreography.subtick_part")
                        || fs.contains("choreography.subtick_material") =>
                {
                    ""
                }
                "choreography_track" => {
                    if let Some(levels) = layer_features.get(&parent) {
                        fs.extend(
                            levels
                                .iter()
                                .filter(|k| {
                                    matches!(
                                        k.as_str(),
                                        "choreography.part_particles"
                                            | "choreography.material"
                                            | "choreography.sampling"
                                            | "choreography.viewer"
                                    )
                                })
                                .cloned(),
                        );
                    }
                    "choreography.pose"
                }
                "choreography_sound" => {
                    let doc = docs.entry(t.file.as_str()).or_insert_with(|| {
                        serde_json::from_slice::<Value>(&ctx.project.assets[&t.file])
                            .unwrap_or_default()
                    });
                    let op = doc.pointer(&t.pointer).unwrap_or(&Value::Null);
                    let sound = string(&op["sound"]);
                    if sound.starts_with("minecraft:")
                        && studio_delivery::jsonv::is_resource_location(sound)
                        && (0.0..=16.0).contains(&op["volume"].as_f64().unwrap_or(1.0))
                        && (0.5..=2.0).contains(&op["pitch"].as_f64().unwrap_or(1.0))
                    {
                        "sound.vanilla"
                    } else {
                        "choreography.cue"
                    }
                }
                "choreography_camera" => "camera.control",
                "choreography_cue" => "choreography.cue",
                "item_entity" | "item_update" => "item_fx.pose",
                "director_key" => "model.pose",
                "ribbon_key" => {
                    let track = t.logical.split("/ribbons/").next().unwrap_or("");
                    let i = t.pointer.split('/').nth(2).unwrap_or("");
                    if layer_features
                        .get(&format!("{track}/ribbons/{i}"))
                        .is_some_and(|f| f.contains("spatial_fx.unsampled"))
                    {
                        "spatial_fx.unsampled"
                    } else {
                        "spatial_fx.ribbon"
                    }
                }
                "motion" => "particle.emitter_motion",
                "particle_curve" if fs.is_empty() => "particle.vanilla",
                "keyframes" => "entity.transform",
                "custom_sound" => "sound.custom",
                "modelSwaps" => "entity.model_swap",
                "light" => "world.lights",
                "block" => "scene.blocks",
                "material" => {
                    let doc = &ctx.frontend.fx[&t.asset_id].models[&0]
                        .material_tracks
                        .as_ref()
                        .unwrap();
                    let channel = doc.pointer(&t.pointer).unwrap();
                    let f = match ChannelKind::from_name(string(&channel["channel"])) {
                        Some(ChannelKind::Opacity) => "model.opacity",
                        Some(ChannelKind::Color) => "model.color",
                        Some(ChannelKind::Uv) => "model.uv_scroll",
                        _ => "studio.fx_track",
                    };
                    let anim = t.pointer.split('/').nth(2).unwrap();
                    let layer = &ctx.frontend.fx[&t.asset_id].scene.input["x-layers"][0];
                    if layer["play"].is_array()
                        && !array(&layer["play"]).any(|p| p["animation"] == anim)
                    {
                        "studio.preview"
                    } else {
                        f
                    }
                }
                "play" => "layer.model",
                "fx" | "item_model" | "entity_channel" if fs.is_empty() => "studio.fx",
                _ if fs.is_empty() => {
                    result
                        .errors
                        .push(CompileError::new("unaccounted_track", &t.logical).at(t));
                    "studio.preview"
                }
                _ => "",
            }
        } else {
            "studio.preview"
        };
        if !feature.is_empty() {
            fs.insert(feature.into());
        }
        result.dispositions.push(TrackDisposition {
            track: t.clone(),
            features: fs.into_iter().collect(),
            decision: Decision::Blocked,
            reason: None,
        });
    }
    for (path, _) in features {
        result
            .errors
            .push(CompileError::new("unaccounted_track", path));
    }
    result
}
