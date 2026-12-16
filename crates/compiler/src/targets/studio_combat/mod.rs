mod analysis;
mod fx;
use crate::{artifact::TempDir, *};
pub(crate) use fx::{effect_id, follows_entity};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
use studio_actor_pack::{
    bundle,
    compile::{self, CompileOptions, Compiled},
    manifest, pack,
};
use tickstage_project::{actor_pack_spec, ProjectIR, MANIFEST};

pub const EFFECTS: &str = "plugins/StudioFxPlayer/effects";
pub const BUNDLE_FORMAT: &str = "tickstage.studio-combat.bundle";
pub struct StudioCombat;

pub(crate) struct Prepared {
    _temp: TempDir,
    manifest: manifest::Manifest,
    actors: Vec<Compiled>,
    drafts: BTreeMap<String, fx::Draft>,
}

pub(crate) fn prepare(ir: &ProjectIR, front: &SharedFrontend) -> Result<Prepared> {
    let temp = TempDir::new(&std::env::temp_dir())?;
    let drafts = fx::prepare(ir, front, &temp.0)?;
    let mut spec = actor_pack_spec(ir);
    // The transient actor manifest accepts only [a-z0-9_]. The project and
    // item keys allow dots and hyphens, which must survive in the final rig.
    let ids: Vec<_> = spec
        .actors
        .iter_mut()
        .enumerate()
        .map(|(i, a)| std::mem::replace(&mut a["id"], json!(format!("actor_{i}"))))
        .collect();
    let mut manifest = manifest::parse(&serde_json::to_string(&spec)?, &ir.root)
        .map_err(|e| CompileError::new("actor_pack", e.join(", ")).source(MANIFEST, "/models"))?;
    let mut actors = vec![];
    for (actor, id) in manifest.actors.iter_mut().zip(ids) {
        actor.id = string(&id).into();
        let m = &front.models[&actor.id];
        let src = &ir.assets[&m.file];
        let opts = CompileOptions {
            id: actor.id.clone(),
            namespace: manifest.namespace.clone(),
            forward_neg_z: actor.forward_neg_z,
            scale: actor.scale,
            max_parts: manifest.limits.max_parts_per_actor,
            actions: actor.actions.clone(),
            source_name: Path::new(&m.file)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            source_sha256: pack::sha256_hex(src),
        };
        actors.push(compile::compile(&String::from_utf8_lossy(src), &opts));
    }
    Ok(Prepared {
        _temp: temp,
        manifest,
        actors,
        drafts,
    })
}

// Round only the serialized 3x4 matrices, after sampling and analysis.
fn round_rig_matrices(rig: &mut Value) {
    let rest = rig["rest"].as_array_mut().into_iter().flatten();
    for row in rest {
        round_track(row);
    }
    for clip in rig["clips"]
        .as_object_mut()
        .into_iter()
        .flat_map(|c| c.values_mut())
    {
        for track in clip["tracks"].as_array_mut().into_iter().flatten() {
            round_track(track);
        }
    }
}

fn round_track(track: &mut Value) {
    for value in track.as_array_mut().into_iter().flatten() {
        if value.is_f64() {
            let n = (value.as_f64().unwrap() * 1e4).round() / 1e4;
            *value = if n.fract() == 0.0 {
                json!(n as i64)
            } else {
                json!(n)
            };
        }
    }
}

impl TargetBackend for StudioCombat {
    fn id(&self) -> TargetId {
        TargetId::StudioCombat
    }
    fn capabilities(&self) -> &'static [FeatureSpec] {
        &analysis::CAPABILITIES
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
        let prepared = ctx
            .frontend
            .studio
            .as_ref()
            .ok_or_else(|| CompileError::new("invalid_plan", "studio-combat not prepared"))?;
        let m = &ctx.project.manifest;
        let root = format!("plugins/StudioCombat/projects/{}", m.id);
        let description = m.description.as_deref().unwrap_or(&m.id);
        let (base, playbacks) = fx::build(&prepared.drafts, accepted, description)?;
        let mut actors = ArtifactWriter::new();
        actors.write("pack.mcmeta", pack::mcmeta(description))?;
        for actor in &prepared.actors {
            for (path, data) in &actor.files {
                actors.write(path, data.clone())?;
            }
        }
        let merged = ArtifactWriter::merge_packs(&base, actors.files(), description)?;
        let hashes = out.zip("resourcepack.zip", &merged)?;
        let pair = json!({"sha1":hashes["sha1"],"sha256":hashes["sha256"]});
        for mut playback in playbacks {
            playback["resourcePack"] = pair.clone();
            let id = string(&playback["effect"]["id"]);
            out.write(
                &format!("{EFFECTS}/{id}.fxp.json"),
                studio_delivery::playback::to_bytes(&playback),
            )?;
        }

        let mut index = vec![];
        for (actor, entry) in prepared.actors.iter().zip(&prepared.manifest.actors) {
            let path = format!("rigs/{}.rig.json", actor.id);
            let mut rig = actor.rig.clone();
            round_rig_matrices(&mut rig);
            rig["resourcePackSha1"] = hashes["sha1"].clone();
            out.json(&format!("{root}/actor-pack/{path}"), &rig)?;
            index.push(json!({"id":actor.id,"rig":path,"models":entry.models,"roles":entry.roles}));
        }
        let limits = &prepared.manifest.limits;
        out.json(&format!("{root}/actor-pack/actors.json"),&json!({
            "format":bundle::SERVER_FORMAT,"version":1,"namespace":m.namespace,"resourcePack":hashes,
            "limits":{"maxEntitiesPerSession":limits.max_entities_per_session,"updateEveryTicks":limits.update_every_ticks},"actors":index,
        }))?;

        let mut bindings = BTreeMap::new();
        for (id, e) in &ctx.frontend.encounters {
            let mut encounter = e.encounter.clone();
            let mut meta = json!(e.meta);
            if accepted.contains_key("studio.mob_hooks") {
                meta["hooks"] = json!({});
            }
            if accepted.contains_key("studio.damage_profile") {
                meta["damageProfiles"] = json!({});
            }
            let mut remap = BTreeMap::new();
            for (key, b) in &e.fx_bindings.bindings {
                let fx = key.split('#').next().unwrap();
                let mut binding = b.clone();
                binding["effectId"] = json!(prepared.drafts[fx].effect_id);
                let mut dest = key.clone();
                let mut n = 0;
                while bindings.get(&dest).is_some_and(|other| other != &binding) {
                    n += 1;
                    dest = format!("{fx}#{n}");
                }
                bindings.insert(dest.clone(), binding);
                if &dest != key {
                    remap.insert(key.clone(), dest);
                }
            }
            if !remap.is_empty() {
                remap_bindings(&mut encounter, &remap);
                remap_bindings(&mut meta["hooks"], &remap);
            }
            out.json(
                &format!("{root}/encounters/{id}.encounter.json"),
                &encounter,
            )?;
            out.json(&format!("{root}/encounters/{id}.meta.json"), &meta)?;
        }
        out.json(
            &format!("{root}/fx-bindings.json"),
            &json!({"format":"tickstage.fx-bindings","version":1,"bindings":bindings}),
        )?;
        let bundle = json!({"format":BUNDLE_FORMAT,"version":1,"projectId":m.id,"packageVersion":m.package_version,
            "minecraft":m.minecraft,"resourcePack":pair,"encounters":ctx.frontend.encounters.keys().collect::<Vec<_>>(),
            "fxBindingsFile":"fx-bindings.json","actorPackDir":"actor-pack"});
        out.json(&format!("{root}/project-bundle.json"), &bundle)?;
        Ok(TargetOutput {
            metadata: json!({"bundle":format!("{root}/project-bundle.json"),"resourcePack":hashes,
            "actors":index.len(),"effects":prepared.drafts.len(),"bindings":bindings.len()}),
        })
    }
}

fn remap_bindings(v: &mut Value, map: &BTreeMap<String, String>) {
    match v {
        Value::Object(obj) => {
            for (k, child) in obj {
                if k == "fx" {
                    let replace = |v: &mut Value| {
                        if let Some(to) = v.as_str().and_then(|s| map.get(s)) {
                            *v = json!(to);
                        }
                    };
                    if let Some(slots) = child.as_object_mut() {
                        for v in slots.values_mut() {
                            replace(v);
                        }
                    } else {
                        replace(child);
                    }
                } else {
                    remap_bindings(child, map);
                }
            }
        }
        Value::Array(arr) => {
            for child in arr {
                remap_bindings(child, map);
            }
        }
        _ => {}
    }
}
