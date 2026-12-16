use crate::{array, entries, string, SharedFrontend, Track};
use serde_json::{json, Value};
use studio_delivery::jsonv::ptr;
use tickstage_project::{LoadedProject, Source};

pub fn inventory(project: &LoadedProject, front: &SharedFrontend) -> Vec<Track> {
    let mut tracks = Vec::new();
    let data = json!(project.ir.combat);
    for (table, kind) in [
        ("encounters", "encounter"),
        ("mobs", "mob"),
        ("skills", "skill"),
        ("statuses", "status"),
        ("drops", "drop"),
    ] {
        for (i, node) in array(&data[table]).enumerate() {
            let p = format!("/combat/{table}/{i}");
            let id = string(&node["id"]);
            let mut add = |kind: &str, path: &str| {
                tracks.push(Track::new(kind, id, path, project.source(path).unwrap()));
            };
            add(kind, &p);
            combat_nodes(node, &p, &mut add);
        }
    }
    for (id, model) in &front.models {
        let p = ptr("/models", id);
        tracks.push(Track::new("model", id, &p, project.source(&p).unwrap()));
        let spec = &project.ir.manifest.fields["models"][id];
        for (action, _) in entries(&spec["actions"]) {
            let path = ptr(&format!("{p}/actions"), action);
            tracks.push(Track::new(
                "action",
                id,
                &path,
                project.source(&path).unwrap(),
            ));
        }
        for section in ["events", "phases"] {
            for (key, _) in entries(&spec["director"][section]) {
                let path = ptr(&format!("{p}/director/{section}"), key);
                tracks.push(Track::new(
                    "director_binding",
                    id,
                    &path,
                    project.source(&path).unwrap(),
                ));
            }
        }
        animation_tracks(&mut tracks, id, &p, model);
        material_tracks(&mut tracks, id, &p, spec, model.material_tracks.as_ref());
    }
    for (id, fx) in &front.fx {
        let p = ptr("/fx", id);
        let spec = &project.ir.manifest.fields["fx"][id];
        tracks.push(Track::new("fx", id, &p, project.source(&p).unwrap()));
        let input = &fx.scene.input;
        for (key, kind) in [
            ("x-layers", "x_layer"),
            ("layers", "x_layer"),
            ("emitters", "emitter"),
            ("displays", "display"),
            ("blocks", "block"),
            ("entities", "entity"),
            ("particles", "particle"),
            ("sounds", "sound"),
            ("customSounds", "custom_sound"),
            ("models", "item_model"),
            ("lights", "light"),
        ] {
            for (i, node) in array(&input[key]).enumerate() {
                let path = format!("/{key}/{i}");
                tracks.push(Track::new(
                    kind,
                    id,
                    &format!("{p}{path}"),
                    fx.source(&path),
                ));
                if kind == "x_layer" {
                    layer_tracks(&mut tracks, project, id, &format!("{p}{path}"), node, fx);
                }
                if kind == "entity" {
                    for field in ["skeleton", "bones", "shader", "blend"] {
                        if node.get(field).is_some() {
                            let child = format!("{path}/{field}");
                            tracks.push(Track::new(
                                "entity_channel",
                                id,
                                &format!("{p}{child}"),
                                fx.source(&child),
                            ));
                        }
                    }
                }
                if kind == "emitter" || kind == "particle" {
                    for field in ["colorEnd", "sizeEnd", "alphaEnd", "toColor"] {
                        if node.get(field).is_some() {
                            let child = format!("{path}/{field}");
                            tracks.push(Track::new(
                                "particle_curve",
                                id,
                                &format!("{p}{child}"),
                                fx.source(&child),
                            ));
                        }
                    }
                }
                for sub in ["keyframes", "play", "modelSwaps", "motion"] {
                    for (j, _) in array(&node[sub]).enumerate() {
                        let child = format!("{path}/{sub}/{j}");
                        tracks.push(Track::new(
                            sub,
                            id,
                            &format!("{p}{child}"),
                            fx.source(&child),
                        ));
                    }
                }
            }
        }
        if fx.scene.kind == "scene" {
            for ext in studio_delivery::scene_import::ignored_extensions(input) {
                let suffix = string(&ext["pointer"]);
                tracks.push(Track::new(
                    "scene_extension",
                    id,
                    &format!("{p}{suffix}"),
                    fx.source(suffix),
                ));
            }
        }
        for key in [
            "camera",
            "postEffects",
            "previewCamera",
            "previewEnvironment",
        ] {
            if spec["kind"] != "model" && input.get(key).is_some_and(|v| !v.is_null()) {
                let path = format!("/{key}");
                tracks.push(Track::new(key, id, &format!("{p}{path}"), fx.source(&path)));
                if key == "postEffects" {
                    for (i, _) in array(&input[key]).enumerate() {
                        let child = format!("{path}/{i}");
                        tracks.push(Track::new(
                            "post_effect",
                            id,
                            &format!("{p}{child}"),
                            fx.source(&child),
                        ));
                    }
                }
            }
        }
        for (i, _) in array(&input["camera"]["keyframes"]).enumerate() {
            let path = format!("/camera/keyframes/{i}");
            tracks.push(Track::new(
                "camera_keyframe",
                id,
                &format!("{p}{path}"),
                fx.source(&path),
            ));
        }
        for (index, model) in &fx.models {
            let key = if fx.scene.kind == "source" {
                "layers"
            } else {
                "x-layers"
            };
            animation_tracks(&mut tracks, id, &format!("{p}/{key}/{index}"), model);
        }
        if let Some(model) = fx.models.get(&0) {
            material_tracks(&mut tracks, id, &p, spec, model.material_tracks.as_ref());
        }
    }
    if project.ir.manifest.fields.contains_key("preview") {
        tracks.push(Track::new(
            "preview",
            &project.ir.manifest.id,
            "/preview",
            project.source("/preview").unwrap(),
        ));
    }
    tracks
}

fn animation_tracks(tracks: &mut Vec<Track>, id: &str, p: &str, model: &crate::PreparedModel) {
    for (i, anim) in array(&model.original["animations"]).enumerate() {
        let mut add = |kind: &str, path: &str| {
            tracks.push(Track::new(
                kind,
                id,
                &format!("{p}{path}"),
                Source {
                    file: model.file.clone(),
                    pointer: path.into(),
                },
            ));
        };
        let path = format!("/animations/{i}");
        add("animation", &path);
        for (bone, track) in entries(&anim["animators"]) {
            let path = ptr(&format!("{path}/animators"), bone);
            add("animator", &path);
            for (j, _) in array(&track["keyframes"]).enumerate() {
                add("keyframe", &format!("{path}/keyframes/{j}"));
            }
        }
    }
    for path in model.pbr.values() {
        tracks.push(Track::new(
            "pbr",
            id,
            &format!("{p}/pbr/{path}"),
            Source {
                file: path.into(),
                pointer: String::new(),
            },
        ));
    }
}

fn material_tracks(
    tracks: &mut Vec<Track>,
    id: &str,
    base: &str,
    spec: &Value,
    sidecar: Option<&Value>,
) {
    let Some(doc) = sidecar else { return };
    for (anim, bones) in entries(&doc["animations"]) {
        for (bone, keys) in entries(bones) {
            let p = ptr(&ptr("/animations", anim), bone);
            for (i, _) in array(keys).enumerate() {
                let path = format!("{p}/{i}");
                tracks.push(Track::new(
                    "material",
                    id,
                    &format!("{base}/materialTracks{path}"),
                    Source {
                        file: string(&spec["materialTracks"]).into(),
                        pointer: path,
                    },
                ));
            }
        }
    }
}

fn combat_nodes(node: &Value, path: &str, add: &mut impl FnMut(&str, &str)) {
    for (key, value) in entries(node) {
        let p = ptr(path, key);
        let kind = match key.as_str() {
            "actors" => "actor",
            "templates" => "template",
            "phases" => "phase",
            "rules" => "rule",
            "effects" | "onTick" | "onEnter" | "onDeath" | "onSpawn" => "effect",
            "entries" => "drop_entry",
            "inputs" => "input",
            "abilities" => "ability_ref",
            "fx" => {
                if value.is_string() || value.get("ref").is_some() {
                    add("fx_ref", &p);
                } else {
                    for (slot, _) in entries(value) {
                        if !slot.starts_with("x-") {
                            add("fx_ref", &ptr(&p, slot));
                        }
                    }
                }
                continue;
            }
            "brain" | "hooks" | "overrides" | "when" | "modifiers" | "flags" | "bossBar"
            | "damageProfile" | "live" => {
                add(key, &p);
                combat_nodes(value, &p, add);
                continue;
            }
            _ => continue,
        };
        for (i, child) in array(value).enumerate() {
            let q = format!("{p}/{i}");
            add(kind, &q);
            combat_nodes(child, &q, add);
        }
    }
}

/// Inventory authored tracks from project inputs, including clocks and events
/// stored in external files. The packer has not run when this is computed.
fn layer_tracks(
    tracks: &mut Vec<Track>,
    project: &LoadedProject,
    id: &str,
    base: &str,
    layer: &Value,
    fx: &crate::PreparedFx,
) {
    let kind = string(&layer["kind"]);
    for (field, sections) in match kind {
        "spatial-fx" => vec![("scene", vec!["decals", "ribbons", "cameraEffects"])],
        "choreography" => vec![
            (
                "timeline",
                vec![
                    "actors", "runs", "models", "rigs", "poses", "actions", "scripts", "inputs",
                ],
            ),
            ("inputs", vec!["inputs"]),
        ],
        "item-fx" => vec![("timeline", vec!["entities"])],
        "model" => vec![("director/events", vec!["events", "owner_path"])],
        _ => vec![],
    } {
        let Some(file) = layer.pointer(&format!("/{field}")).and_then(Value::as_str) else {
            continue;
        };
        let file = fx.scene.base_dir.join(file);
        let Ok(file) = file.strip_prefix(&project.ir.root) else {
            continue;
        };
        let file = file.to_string_lossy().to_string();
        let Some(bytes) = project.ir.assets.get(&file) else {
            continue;
        };
        let Ok(doc) = serde_json::from_slice::<Value>(bytes) else {
            continue;
        };
        let mut add = |asset: &str, path: &str| {
            tracks.push(Track::new(
                asset,
                id,
                &format!("{base}/{field}{path}"),
                Source {
                    file: file.clone(),
                    pointer: path.into(),
                },
            ))
        };
        for section in sections {
            for (i, node) in array(&doc[section]).enumerate() {
                let path = format!("/{section}/{i}");
                let ty = match section {
                    "decals" => "decal",
                    "ribbons" => "ribbon",
                    "cameraEffects" => "screen_or_camera",
                    "entities" => "item_entity",
                    "events" | "owner_path" => "director_key",
                    "inputs" => "choreography_input",
                    _ => "choreography_track",
                };
                add(ty, &path);
                if kind == "choreography" || kind == "item-fx" || section == "ribbons" {
                    layer_children(node, &path, kind, &mut add);
                }
            }
        }
    }
}

fn layer_children(node: &Value, path: &str, kind: &str, add: &mut impl FnMut(&str, &str)) {
    for (key, value) in entries(node) {
        let p = ptr(path, key);
        if value.is_object() {
            layer_children(value, &p, kind, add);
        } else if matches!(
            key.as_str(),
            "keys"
                | "steps"
                | "phases"
                | "updates"
                | "then"
                | "else"
                | "parts"
                | "bones"
                | "path"
                | "points"
                | "keyframes"
                | "gradient"
        ) {
            for (j, child) in array(value).enumerate().filter(|(_, v)| v.is_object()) {
                let child_path = format!("{p}/{j}");
                let asset = match (kind, string(&child["op"])) {
                    ("item-fx", _) => "item_update",
                    ("spatial-fx", _) => "ribbon_key",
                    (_, "camera") => "choreography_camera",
                    (_, "cue") => "choreography_cue",
                    (_, "sound") => "choreography_sound",
                    _ => "choreography_track",
                };
                add(asset, &child_path);
                layer_children(child, &child_path, kind, add);
            }
        }
    }
}
