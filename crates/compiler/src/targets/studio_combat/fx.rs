use crate::{
    artifact::{relative, TempDir},
    *,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use studio_delivery::{bundle, capability::FeatureReport, particles, scene_import};
use tickstage_project::{ProjectIR, MANIFEST};

pub(crate) struct Prepared {
    _temp: TempDir,
    pub drafts: BTreeMap<String, Draft>,
}

pub(crate) struct Draft {
    pub path: PathBuf,
    pub effect_id: String,
    pub source_id: String,
    pub empty_after_omit: bool,
    pub features: Vec<FeatureReport>,
    pub unsupported_particles: BTreeSet<usize>,
    pub empty_layers: BTreeSet<usize>,
}

fn vanilla(spec: &Value, unsupported: &mut BTreeSet<usize>) -> Value {
    let mut particles = vec![];
    for (i, p) in array(&spec["particles"]).enumerate() {
        if particles::data_of(string(&p["particle"])) != Some(particles::Data::None) {
            unsupported.insert(i);
            continue;
        }
        let mut op = p.clone();
        op["start"] = json!(0);
        op["end"] = json!(1);
        particles.push(op);
    }
    let sounds: Vec<_> = array(&spec["sounds"])
        .cloned()
        .map(|mut sound| {
            sound["tick"] = json!(0);
            sound
        })
        .collect();
    json!({"format":"studio-fx-source","formatVersion":1,"durationTicks":1,
        "anchor":{"mode":"caster","followYaw":false},"models":[],"entities":[],"layers":[],
        "particles":particles,"sounds":sounds})
}

// The player registry is global. Hash the unmodified keys so projects sharing
// an asset namespace, punctuation variants and truncated slugs stay distinct.
pub(crate) fn effect_id(project: &str, namespace: &str, fx: &str) -> String {
    let slug = |s: &str, n| {
        s.chars()
            .take(n)
            .map(|c| match c {
                '.' | '-' => '_',
                _ => c,
            })
            .collect::<String>()
    };
    let hash =
        studio_actor_pack::pack::sha256_hex(format!("{project}\0{namespace}\0{fx}").as_bytes());
    format!(
        "ts_{}_{}_{}_{}",
        slug(namespace, 12),
        slug(project, 14),
        slug(fx.strip_prefix("fx.").unwrap_or(fx), 16),
        &hash[..16]
    )
}

pub(crate) fn prepare(ir: &ProjectIR, front: &SharedFrontend) -> Result<Prepared> {
    let temp = TempDir::new(&std::env::temp_dir())?;
    let dir = &temp.0;
    let assets = dir.join("assets");
    for (path, bytes) in &ir.assets {
        relative(path)?;
        let path = assets.join(path);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, bytes)?;
    }
    let mut drafts = BTreeMap::new();
    let mut used = BTreeSet::new();
    for (id, fx) in &front.fx {
        let spec = &ir.manifest.fields["fx"][id];
        let dst = dir.join("drafts").join(id);
        fs::create_dir_all(&dst)?;
        let mut path = dst.join("effect.fx.json");
        let mut unsupported_particles = BTreeSet::new();
        let mut source = match fx.scene.kind.as_str() {
            "vanilla" => vanilla(spec, &mut unsupported_particles),
            "source" => {
                path = assets
                    .join(string(&spec["source"]))
                    .parent()
                    .unwrap()
                    .join(format!(".tickstage-{id}.json"));
                if path.exists() {
                    return Err(CompileError::new("resource_conflict", id));
                }
                fx.scene.input.clone()
            }
            _ => {
                let mut scene = fx.scene.input.clone();
                for (i, model) in &fx.models {
                    if model.material_tracks.is_some() {
                        let name = format!(".tickstage-{id}-{i}.bbmodel");
                        let file = assets.join(&name);
                        if file.exists() {
                            return Err(CompileError::new("resource_conflict", &name));
                        }
                        fs::write(file, serde_json::to_vec(&model.standalone()?)?)?;
                        scene["x-layers"][*i]["model"] = json!(name);
                    }
                }
                for layer in array(&scene["x-layers"]) {
                    for field in [
                        "model",
                        "pack",
                        "timeline",
                        "choreography",
                        "script",
                        "scene",
                        "assets",
                        "events",
                        "inputs",
                    ] {
                        if let Some(s) = layer[field].as_str() {
                            relative(s)?;
                        }
                    }
                    if let Some(s) = layer["director"]["events"].as_str() {
                        relative(s)?;
                    }
                }
                let opts = scene_import::ImportOptions {
                    namespace: &ir.manifest.namespace,
                    accept: &[],
                    layer_base: None,
                };
                let import = scene_import::import_scene_json(
                    &serde_json::to_vec(&scene)?,
                    &assets,
                    &dst,
                    &opts,
                )
                .map_err(|e| {
                    CompileError::new("scene_import", format!("{e:?}"))
                        .source(MANIFEST, &format!("/fx/{id}"))
                })?;
                let mut src: Value = serde_json::from_slice(&fs::read(import.fx_path)?)?;
                if src["models"] == json!([]) && src.get("layers").is_none() {
                    src["layers"] = json!([]);
                }
                src
            }
        };
        let effect_id = effect_id(&ir.manifest.id, &ir.manifest.namespace, id);
        if fx.scene.kind != "source" {
            source["id"] = json!(effect_id);
            source["namespace"] = json!(ir.manifest.namespace);
            source["version"] = json!(ir.manifest.package_version);
        }
        // Native source IDs are also used in sound and model resource keys.
        let source_id = string(&source["id"]).to_string();
        if !used.insert(source_id.clone()) {
            return Err(CompileError::new("duplicate_effect_id", &source_id)
                .source(MANIFEST, &format!("/fx/{id}")));
        }
        let follows = front
            .encounters
            .values()
            .flat_map(|e| &e.fx_bindings.bindings)
            .any(|(key, b)| key.split('#').next() == Some(id) && follows_entity(b));
        if follows
            || string(&spec["anchor"]["at"]).starts_with("bone:")
            || matches!(
                spec["anchor"]["at"].as_str(),
                Some("bone" | "actor" | "target")
            )
        {
            source["anchor"]["mode"] = json!("caster");
        }
        if let Some(yaw) = spec["anchor"].get("followYaw") {
            source["anchor"]["followYaw"] = yaw.clone();
        }
        if let Some(timeout) = spec.get("timeoutTicks") {
            source["timeoutTicks"] = timeout.clone();
        }
        // A target must acknowledge its own losses even for pre-authored sources.
        source.as_object_mut().unwrap().shift_remove("degrade");
        fs::write(&path, serde_json::to_vec(&source)?)?;
        let empty_layers = array(&source["layers"])
            .enumerate()
            .filter(|(_, l)| l["status"] == "empty")
            .map(|(i, _)| i)
            .collect();
        let mut empty_after_omit = false;
        let features = match bundle::check(&path) {
            Ok((c, _)) => c.report.features,
            Err((issues, report)) => {
                empty_after_omit |= issues.errors.iter().any(|e| e.code == "nothing_to_export");
                if let Some(e) = issues
                    .errors
                    .iter()
                    .find(|e| e.code != "capability_blocked" && e.code != "nothing_to_export")
                {
                    let at = fx.source(&e.pointer);
                    return Err(CompileError::new("invalid_fx", &e.message)
                        .source(&at.file, &at.pointer)
                        .details(json!(issues)));
                }
                report.map(|r| r.features).unwrap_or_default()
            }
        };
        drafts.insert(
            id.into(),
            Draft {
                path,
                effect_id,
                source_id,
                empty_after_omit,
                features,
                unsupported_particles,
                empty_layers,
            },
        );
    }
    Ok(Prepared {
        _temp: temp,
        drafts,
    })
}

pub(crate) fn follows_entity(binding: &Value) -> bool {
    matches!(binding["at"].as_str(), Some("bone" | "actor" | "target"))
        || binding["followYaw"] == true
}

pub(super) fn build(
    ctx: &CompileContext,
    drafts: &BTreeMap<String, Draft>,
    accepted: &AcceptedSet,
    description: &str,
) -> Result<(studio_delivery::pack::Files, Vec<Value>)> {
    if drafts.is_empty() {
        return Ok((
            BTreeMap::from([(
                "pack.mcmeta".into(),
                studio_delivery::pack::pack_mcmeta(description),
            )]),
            vec![],
        ));
    }
    let output = TempDir::new(&std::env::temp_dir())?;
    let dir = output.0.join("bundle");
    let manifest = build_bundle(ctx, drafts, accepted, description, &dir)?;
    let pack = studio_actor_pack::pack::read_zip(&fs::read(dir.join(bundle::PACK_FILE))?)
        .map_err(|e| CompileError::new("invalid_zip", e))?;
    let mut playbacks = vec![];
    for effect in array(&manifest["effects"]) {
        let file = string(&effect["playback"]["path"]);
        let playback: Value = serde_json::from_slice(&fs::read(dir.join(file))?)?;
        playbacks.push(playback);
    }
    Ok((pack, playbacks))
}

// Both backends use the same prepared inputs, but acknowledgements are local
// to each target. Always replace (or remove) the preceding target's list.
pub(crate) fn build_bundle(
    ctx: &CompileContext,
    drafts: &BTreeMap<String, Draft>,
    accepted: &AcceptedSet,
    description: &str,
    dir: &Path,
) -> Result<Value> {
    let mut paths = vec![];
    for draft in drafts.values() {
        let mut degrade: Vec<_> = draft
            .features
            .iter()
            .filter_map(|f| {
                if f.feature == "model.sound_alias" && super::analysis::omit_aliases(ctx) {
                    return None;
                }
                if f.feature.starts_with("layer.")
                    && f.decision == "blocked"
                    && matches!(
                        f.level,
                        studio_delivery::capability::Level::Exact
                            | studio_delivery::capability::Level::Baked
                    )
                {
                    let mut ack = accepted.get("studio.layer_unexported")?.clone();
                    ack.feature = f.feature.clone();
                    Some(ack)
                } else {
                    accepted.get(&f.feature).cloned()
                }
            })
            .collect();
        if draft
            .features
            .iter()
            .any(|f| f.feature == "model.sound_alias")
            && !degrade
                .iter()
                .any(|a| matches!(a.feature.as_str(), "model.sound_alias" | "model.cues"))
        {
            if let Some(a) = accepted.get("model.cues") {
                degrade.push(a.clone());
            }
        }
        let mut src: Value = serde_json::from_slice(&fs::read(&draft.path)?)?;
        if degrade.is_empty() {
            src.as_object_mut().unwrap().shift_remove("degrade");
        } else {
            src["degrade"] = json!(degrade);
        }
        fs::write(&draft.path, serde_json::to_vec(&src)?)?;
        paths.push(draft.path.clone());
    }
    let opts = bundle::BuildOptions {
        out: dir.to_owned(),
        description: Some(description.into()),
        vanilla: None,
    };
    let ids = drafts
        .values()
        .map(|d| (d.source_id.clone(), d.effect_id.clone()))
        .collect();
    let (manifest, _) = bundle::build_named(&paths, &opts, &ids).map_err(|(issues, _)| {
        CompileError::new("fx_build", "delivery packer rejected effects").details(json!(issues))
    })?;
    Ok(manifest)
}
