use crate::{
    array, entries, model::ModelCache, string, targets::studio_combat, CompileError, CompilePlan,
    ExternalToolRunner, PreparedModel, Result, TargetId, Track,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use studio_actor_pack::pack::sha256_hex;
use studio_delivery::jsonv::ptr;
use tickstage_project::{
    materialize_encounter, materialize_fx_scene, LoadedProject, MaterializedEncounter,
    MaterializedFx, ProjectIR, Source, MANIFEST,
};

#[derive(Clone, Default, Debug)]
pub struct MobClosure {
    pub mobs: BTreeSet<String>,
    pub skills: BTreeSet<String>,
    pub statuses: BTreeSet<String>,
    pub drops: BTreeSet<String>,
    pub models: BTreeSet<String>,
    pub fx: BTreeSet<String>,
}
impl MobClosure {
    pub(crate) fn collect(ir: &ProjectIR, roots: impl Iterator<Item = String>) -> Self {
        Self::walk(ir, roots, false)
    }

    fn walk(ir: &ProjectIR, roots: impl Iterator<Item = String>, playback: bool) -> Self {
        let data = json!(ir.combat);
        let mut closure = Self::default();
        let mut queue: Vec<_> = roots.map(|id| ("mobs", id)).collect();
        while let Some((table, id)) = queue.pop() {
            let set = match table {
                "mobs" => &mut closure.mobs,
                "skills" => &mut closure.skills,
                "statuses" => &mut closure.statuses,
                "drops" => &mut closure.drops,
                "models" => &mut closure.models,
                "fx" => &mut closure.fx,
                _ => unreachable!(),
            };
            if set.insert(id.clone()) {
                if let Some(node) = array(&data[table]).find(|m| m["id"] == id) {
                    references(node, &mut queue, playback);
                }
            }
        }
        closure
    }
}

fn references(v: &Value, q: &mut Vec<(&'static str, String)>, playback: bool) {
    for (key, x) in entries(v) {
        let table = match key.as_str() {
            "ability" | "primaryAbility" | "abilities" => "skills",
            // Conditions and cleanse reference an aura by name without
            // installing its onTick skill. Only application can trigger it.
            "status" if v["type"] == "status" => "statuses",
            "status" | "targetLacksStatus" | "selfLacksStatus" | "selfHasStatus" if playback => {
                continue
            }
            "status" | "targetLacksStatus" | "selfLacksStatus" | "selfHasStatus" => "statuses",
            "template" | "mobRef" => "mobs",
            "drops" => "drops",
            "model" => "models",
            "fx" => {
                let mut add = |r: &Value| {
                    if let Some(id) = r.as_str().or_else(|| r["ref"].as_str()) {
                        q.push(("fx", id.to_owned()));
                    }
                };
                if x.is_string() || x.get("ref").is_some() {
                    add(x);
                } else {
                    for (k, r) in entries(x) {
                        if !k.starts_with("x-") {
                            add(r);
                        }
                    }
                }
                continue;
            }
            k if k.starts_with("x-") => continue,
            _ => {
                references(x, q, playback);
                for node in array(x) {
                    references(node, q, playback);
                }
                continue;
            }
        };
        for id in x
            .as_str()
            .into_iter()
            .chain(array(x).filter_map(Value::as_str))
        {
            q.push((table, id.into()));
        }
    }
}

pub struct PreparedFx {
    pub id: String,
    pub scene: MaterializedFx,
    pub sha256: String,
    pub models: BTreeMap<usize, Arc<PreparedModel>>,
    pub sources: BTreeMap<String, Source>,
}

impl PreparedFx {
    pub fn source(&self, pointer: &str) -> Source {
        let mut p = pointer;
        loop {
            if let Some(s) = self.sources.get(p) {
                return Source {
                    file: s.file.clone(),
                    pointer: format!("{}{}", s.pointer, &pointer[p.len()..]),
                };
            }
            let Some((parent, _)) = p.rsplit_once('/') else {
                break;
            };
            p = parent;
        }
        self.sources[""].clone()
    }

    fn prepare(
        project: &LoadedProject,
        id: &str,
        spec: &Value,
        cache: &mut ModelCache,
    ) -> Result<Self> {
        let ir = &project.ir;
        let scene = if spec["kind"] == "script" {
            sdk_scene(ir, id, spec)?
        } else {
            materialize_fx_scene(ir, id, None)?
        };
        let mut models = BTreeMap::new();
        let mut sources = BTreeMap::new();
        let mut src = Source {
            file: MANIFEST.into(),
            pointer: ptr("/fx", id),
        };
        match string(&spec["kind"]) {
            "source" | "script" => {
                src = Source {
                    file: string(&spec[string(&spec["kind"])]).into(),
                    pointer: String::new(),
                }
            }
            "model" => {
                sources.insert("/x-layers/0".into(), src.clone());
            }
            "scene" => {
                let preview = ir.manifest.fields.get("preview").unwrap_or(&Value::Null);
                let variant = &preview["fxVariants"][string(&preview["defaults"]["variant"])];
                src = Source {
                    file: string(&spec["base"]).into(),
                    pointer: String::new(),
                };
                let shot = preview["defaults"]["shot"]
                    .as_str()
                    .and_then(|k| preview["shots"].get(k))
                    .or_else(|| entries(&preview["shots"]).next().map(|(_, v)| v));
                if let Some(file) = shot.and_then(Value::as_str).filter(|s| *s != "source") {
                    sources.insert(
                        "/camera".into(),
                        Source {
                            file: file.into(),
                            pointer: String::new(),
                        },
                    );
                }
                let mut offsets = BTreeMap::new();
                for f in std::iter::once(&spec["base"])
                    .chain(array(&spec["include"]))
                    .chain(array(&variant["include"]))
                {
                    let file = string(f);
                    let part: Value = serde_json::from_slice(&ir.assets[file])?;
                    for k in ["emitters", "displays", "blocks", "x-layers"] {
                        let n = offsets.entry(k).or_insert(0);
                        for (i, _) in array(&part[k]).enumerate() {
                            sources.insert(
                                format!("/{k}/{n}"),
                                Source {
                                    file: file.into(),
                                    pointer: format!("/{k}/{i}"),
                                },
                            );
                            *n += 1;
                        }
                    }
                }
            }
            _ => {}
        }
        sources.insert("".into(), src);
        let mut dependencies = BTreeSet::new();
        if scene.kind == "source" {
            let dir = Path::new(string(&spec["source"])).parent().unwrap();
            dependencies.extend(
                project
                    .input_hashes
                    .keys()
                    .filter(|file| Path::new(file).starts_with(dir)),
            );
        }
        for file in std::iter::once(&spec["script"])
            .chain(array(&spec["deps"]))
            .filter_map(Value::as_str)
        {
            dependencies.extend(
                project
                    .input_hashes
                    .keys()
                    .filter(|key| Path::new(key).starts_with(file)),
            );
        }
        for (i, layer) in array(&scene.input["x-layers"]).enumerate() {
            for file in [
                "model",
                "timeline",
                "pack",
                "inputs",
                "scene",
                "script",
                "events",
                "assets",
                "choreography",
            ]
            .iter()
            .map(|key| &layer[*key])
            .chain([&layer["director"]["events"]])
            .filter_map(Value::as_str)
            {
                dependencies.extend(
                    project
                        .input_hashes
                        .keys()
                        .filter(|key| Path::new(key).starts_with(file)),
                );
            }
            if layer["kind"] == "model" {
                let model = PreparedModel::load(
                    cache,
                    ir,
                    string(&layer["model"]),
                    string(&spec["materialTracks"]),
                )?;
                if let Some(sidecar) = spec["materialTracks"].as_str() {
                    if let Some((path, _)) = project.input_hashes.get_key_value(sidecar) {
                        dependencies.insert(path);
                    }
                }
                models.insert(i, model);
            }
        }
        if scene.kind == "source" {
            let dir = Path::new(string(&spec["source"])).parent().unwrap();
            for (i, layer) in array(&scene.input["layers"]).enumerate() {
                if layer["kind"] == "model"
                    && layer["status"].as_str().unwrap_or("export") == "export"
                {
                    let path = dir.join(string(&layer["model"]));
                    models.insert(
                        i,
                        PreparedModel::load(cache, ir, &path.to_string_lossy(), "")?,
                    );
                }
            }
        }
        let hashes: BTreeMap<_, _> = dependencies
            .into_iter()
            .map(|p| (p, &project.input_hashes[p]))
            .collect();
        let bytes = serde_json::to_vec(&(spec, &scene.input, hashes))?;
        Ok(Self {
            id: id.into(),
            scene,
            models,
            sources,
            sha256: sha256_hex(&bytes),
        })
    }
}

fn sdk_scene(ir: &ProjectIR, id: &str, spec: &Value) -> Result<MaterializedFx> {
    let sdk = std::env::var_os("TICKSTAGE_SDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk"))
        .canonicalize()?;
    let script = string(&spec["script"]);
    let mut args = vec![
        "--permission".into(),
        format!("--allow-fs-read={}", sdk.display()),
    ];
    for path in std::iter::once(&spec["script"]).chain(array(&spec["deps"])) {
        args.push(format!(
            "--allow-fs-read={}",
            ir.root.join(string(path)).display()
        ));
    }
    args.extend([
        sdk.join("src/cli.ts").display().to_string(),
        "build".into(),
        ir.root.join(script).display().to_string(),
        "--no-meta".into(),
        "--id".into(),
        id.into(),
    ]);
    let preview = ir.manifest.fields.get("preview").unwrap_or(&Value::Null);
    let variant = &preview["fxVariants"][string(&preview["defaults"]["variant"])];
    for (k, flag) in [
        ("seed", "--seed"),
        ("sdkVariant", "--variant"),
        ("params", "--params-json"),
    ] {
        if let Some(x) = variant.get(k) {
            args.extend([
                flag.into(),
                x.as_str()
                    .map(String::from)
                    .unwrap_or_else(|| x.to_string()),
            ]);
        }
    }
    let result = ExternalToolRunner {
        timeout: Duration::from_secs(15),
    }
    .run(Path::new("node"), &args, &ir.root)?;
    let input = result
        .json
        .filter(|_| result.code == Some(0))
        .ok_or_else(|| CompileError::new("sdk_error", result.stderr).source(script, ""))?;
    studio_core::parse_scene_value(&input)
        .map_err(|e| CompileError::new("invalid_scene", e.to_string()).source(script, ""))?;
    Ok(MaterializedFx {
        kind: "scene".into(),
        input,
        base_dir: ir.root.clone(),
        material_tracks: None,
    })
}

pub struct SharedFrontend {
    pub models: BTreeMap<String, Arc<PreparedModel>>,
    pub fx: BTreeMap<String, PreparedFx>,
    pub mob_closure: MobClosure,
    pub(crate) me_fx: BTreeMap<String, String>,
    mm_playback: Option<MobClosure>,
    pub encounters: BTreeMap<String, MaterializedEncounter>,
    pub tracks: Vec<Track>,
    pub(crate) studio: Option<studio_combat::Prepared>,
    pub(crate) delivery: Option<studio_combat::fx::Prepared>,
}
impl SharedFrontend {
    pub fn prepare(project: &LoadedProject, plan: &CompilePlan) -> Result<Self> {
        let ir = &project.ir;
        let mut cache = ModelCache::new();
        let mut models = BTreeMap::new();
        let mut fx = BTreeMap::new();
        let mut encounters = BTreeMap::new();
        let fields = &ir.manifest.fields;
        for (id, spec) in entries(fields.get("models").unwrap_or(&Value::Null)) {
            models.insert(
                id.clone(),
                PreparedModel::load(
                    &mut cache,
                    ir,
                    string(&spec["bbmodel"]),
                    string(&spec["materialTracks"]),
                )?,
            );
        }
        for (id, spec) in entries(fields.get("fx").unwrap_or(&Value::Null)) {
            fx.insert(
                id.clone(),
                PreparedFx::prepare(project, id, spec, &mut cache)?,
            );
        }
        for e in &ir.combat.encounters {
            encounters.insert(e.id.clone(), materialize_encounter(ir, &e.id, None)?);
        }
        let mob_closure = plan.closure.clone();
        let mut front = Self {
            models,
            fx,
            mob_closure,
            me_fx: BTreeMap::new(),
            mm_playback: crate::targets::mythicmobs::model_fx::enabled(ir, plan)
                .then(|| MobClosure::walk(ir, plan.export_mobs.iter().cloned(), true)),
            encounters,
            tracks: vec![],
            studio: None,
            delivery: None,
        };
        front.tracks = crate::inventory::inventory(project, &front);
        front.me_fx = crate::targets::mythicmobs::model_fx::selected(ir, plan, &front);
        if plan
            .targets
            .iter()
            .any(|t| matches!(t, TargetId::StudioCombat | TargetId::VanillaFx))
        {
            front.delivery = Some(studio_combat::fx::prepare(ir, &front)?);
        }
        if plan.targets.contains(&TargetId::StudioCombat) {
            front.studio = Some(studio_combat::prepare(ir, &front)?);
        }
        Ok(front)
    }

    pub fn scope(&self, target: TargetId) -> Vec<Track> {
        self.tracks
            .iter()
            .filter(|t| {
                let path = &t.logical;
                let c = &self.mob_closure;
                match target {
                    TargetId::StudioCombat => true,
                    TargetId::VanillaFx => path.starts_with("/fx/"),
                    TargetId::ModelEngine => {
                        path.starts_with("/models/")
                            || path.starts_with("/fx/") && self.me_fx.contains_key(&t.asset_id)
                    }
                    TargetId::Ember => {
                        // Only kind:model has a synthesized layer sourced directly
                        // from the manifest. Scene layers have their own source files.
                        path.starts_with("/models/")
                            || path.starts_with("/fx/")
                                && self.fx.get(&t.asset_id).is_some_and(|fx| {
                                    fx.models.contains_key(&0)
                                        && fx
                                            .sources
                                            .get("/x-layers/0")
                                            .is_some_and(|s| s.file == MANIFEST)
                                })
                    }
                    TargetId::MythicMobs => {
                        let c = self
                            .mm_playback
                            .as_ref()
                            .filter(|_| t.asset_kind == "fx_ref")
                            .unwrap_or(c);
                        let ids = match path.split('/').nth(2).unwrap_or_default() {
                            "mobs" => &c.mobs,
                            "skills" => &c.skills,
                            "statuses" => &c.statuses,
                            "drops" => &c.drops,
                            _ => return false,
                        };
                        path.starts_with("/combat/") && ids.contains(&t.asset_id)
                    }
                }
            })
            .cloned()
            .collect()
    }
}
