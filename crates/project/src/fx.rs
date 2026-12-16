use super::*;
use crate::load::{normalize, parent, Reader};
use std::collections::BTreeSet;
use std::fs;
use studio_model::{Model, Severity};

fn model(r: &mut Reader, v: &Value, at: &Source) -> Option<Model> {
    let path = v["bbmodel"].as_str()?;
    let file = Source::new(path, "");
    let raw = r.json(path, &at.child("bbmodel"))?;
    let mut model = match Model::from_bbmodel_value(&raw) {
        Ok(m) => m,
        Err(e) => {
            r.ds.error(&file, "invalid_model", e.to_string());
            return None;
        }
    };
    if let Some(tracks) = v["materialTracks"].as_str() {
        if let Some(doc) = r.json(tracks, &at.child("materialTracks")) {
            for (anim, bones) in entries(&doc["animations"]) {
                let loc = Source::new(tracks, "/animations").child(anim);
                if model.animation_index(anim).is_none() {
                    r.ds.error(&loc, "unknown_model_anim", anim);
                }
                for (bone, _) in entries(bones) {
                    if model.bone_index(bone).is_none() {
                        r.ds.error(&loc.child(bone), "unknown_model_bone", bone);
                    }
                }
            }
            if let Err(e) = model.apply_material_tracks_value(&doc) {
                r.ds.error(&Source::new(tracks, ""), "invalid_sidecar", e.to_string());
            }
        }
    }
    for d in model.diagnostics_at_least(Severity::Warning) {
        let loc = Source::new(
            if d.path.starts_with("sidecar.") {
                string(&v["materialTracks"])
            } else {
                path
            },
            &studio_core::error::path_to_pointer(d.path.trim_start_matches("sidecar.")),
        );
        if d.severity == Severity::Error {
            r.ds.error(&loc, d.code, &d.message);
        } else {
            r.ds.warn(&loc, d.code, &d.message);
        }
    }
    for (key, name) in entries(&v["director"]["locators"]) {
        if model.locator_index(string(name)).is_none() && model.bone_index(string(name)).is_none() {
            r.ds.error(
                &at.child("director").child("locators").child(key),
                "unknown_model_bone",
                string(name),
            );
        }
    }
    for (k, action) in entries(&v["actions"]) {
        if !matches!(
            k.as_str(),
            "idle"
                | "move"
                | "cast"
                | "charge"
                | "release"
                | "recover"
                | "stunned"
                | "transition"
                | "dead"
        ) {
            r.ds.error(&at.child("actions").child(k), "unknown_action", k);
        }
        let mut loc = at.child("actions").child(k);
        let anim = if let Some(a) = action.as_str() {
            a
        } else {
            loc = loc.child("anim");
            string(&action["anim"])
        };
        if model.animation_index(anim).is_none() {
            r.ds.error(&loc, "unknown_model_anim", anim);
        }
    }
    for section in ["events", "phases"] {
        for (key, a) in entries(&v["director"][section]) {
            if model.animation_index(string(a)).is_none() {
                r.ds.error(
                    &at.child("director").child(section).child(key),
                    "unknown_model_anim",
                    string(a),
                );
            }
        }
    }
    for (i, clip) in items(&v["play"]).enumerate() {
        let name = string(&clip["animation"]);
        if model.animation_index(name).is_none() {
            r.ds.error(
                &at.child("play").child(i).child("animation"),
                "unknown_model_anim",
                name,
            );
        }
    }
    for suffix in ["_n.png", "_s.png"] {
        if let Some(name) = path.strip_suffix(".bbmodel") {
            let file = format!("{name}{suffix}");
            if r.root.join(&file).exists() {
                r.read(&file, &at.child("bbmodel"));
            }
        }
    }
    if let Some(path) = v["director"]["events"].as_str() {
        use studio_model::prism_ward::{WardDirector, WardScript, WardTiming};
        if let Some(bytes) = r.read(path, &at.child("director").child("events")) {
            let parsed = WardScript::parse(&String::from_utf8_lossy(bytes))
                .and_then(|s| WardDirector::new(&model, s.events, WardTiming::default()));
            if let Err(error) = parsed {
                r.ds.error(&Source::new(path, ""), "invalid_director", error);
            }
        }
    }
    Some(model)
}

fn check_bones(r: &mut Reader, root: &Value, data: &Value, models: &BTreeMap<&str, Model>) {
    let mut seen = BTreeSet::new();
    let mut queue = vec![];
    for (i, mob) in items(&data["mobs"]).enumerate() {
        queue.push((
            mob,
            r.sources[&format!("/combat/mobs/{i}")].clone(),
            string(&mob["model"]),
        ));
    }
    for (i, e) in items(&data["encounters"]).enumerate() {
        let src = &r.sources[&format!("/combat/encounters/{i}")];
        for key in ["actors", "templates"] {
            for (j, a) in items(&e[key]).enumerate() {
                let mut actor = a;
                let mut loc = src.child(key).child(j);
                if a["kind"] == "mob" {
                    actor = &a["overrides"];
                    loc = loc.child("overrides");
                    if let Some((i, m)) = items(&data["mobs"])
                        .enumerate()
                        .find(|(_, m)| m["id"] == a["mobRef"])
                    {
                        let model = actor.get("model").unwrap_or(&m["model"]);
                        queue.push((actor, loc, string(model)));
                        if actor.get("model").is_some() {
                            queue.push((
                                m,
                                r.sources[&format!("/combat/mobs/{i}")].clone(),
                                string(model),
                            ));
                        }
                    }
                } else if a.is_object() {
                    queue.push((actor, loc, string(&actor["model"])));
                }
            }
        }
    }
    while let Some((v, src, caster)) = queue.pop() {
        if !seen.insert((src.file.clone(), src.pointer.clone(), caster)) {
            continue;
        }
        check::references(v, &src, &mut |kind, id, loc| {
            if matches!(kind, "skills" | "statuses") {
                if let Some((i, x)) = items(&data[kind]).enumerate().find(|(_, x)| x["id"] == id) {
                    queue.push((x, r.sources[&format!("/combat/{kind}/{i}")].clone(), caster));
                }
            } else if kind == "fx" {
                let mut anchor = &root["fx"][id]["anchor"]["at"];
                let mut source = Source::new(MANIFEST, "/fx")
                    .child(id)
                    .child("anchor")
                    .child("at");
                if let Some(p) = loc.pointer.strip_suffix("/ref") {
                    if let Some(value) = v
                        .pointer(p.strip_prefix(&src.pointer).unwrap_or(p))
                        .and_then(|x| x.get("at"))
                    {
                        anchor = value;
                        source = Source::new(&loc.file, p).child("at");
                    }
                }
                if let Some(bone) = string(anchor).strip_prefix("bone:") {
                    if !models.get(caster).is_some_and(|m| {
                        m.bone_index(bone).is_some() || m.locator_index(bone).is_some()
                    }) {
                        r.ds.error(
                            &source,
                            "unknown_model_bone",
                            format!("model {caster:?} has no bone or locator {bone}"),
                        );
                    }
                }
            }
        });
    }
}

fn source(r: &mut Reader, path: &str, at: &Source) {
    let Some(v) = r.json(path, at) else { return };
    let base = parent(path);
    let loaded = studio_delivery::source::parse_source(&v, r.root.join(base));
    let issues = match loaded {
        Ok((src, issues)) => {
            for (i, layer) in items(&v["layers"]).enumerate() {
                if layer["status"].as_str().unwrap_or("export") == "export" {
                    let at = Source::new(path, "/layers").child(i);
                    layer_paths(&mut layer.clone(), &at, &mut |name, loc| {
                        r.relative(base, name, loc)
                    });
                }
            }
            for m in src.models {
                let loc = Source::new(path, &m.pointer);
                if let Some(p) = r.relative(base, &m.model, &loc.child("model")) {
                    if let Some(asset) = r.json(&p, &loc.child("model")) {
                        for (key, x) in entries(&asset["textures"]) {
                            if let Some(t) = x.as_str().filter(|s| !s.starts_with('#')) {
                                r.relative(base, t, &Source::new(&p, "/textures").child(key));
                            }
                        }
                    }
                }
                for (key, t) in m.textures {
                    r.relative(base, &t, &loc.child("textures").child(key));
                }
            }
            for s in src.custom_sounds {
                for (i, f) in s.files.iter().enumerate() {
                    r.relative(
                        base,
                        f,
                        &Source::new(path, &s.pointer).child("files").child(i),
                    );
                }
            }
            issues
        }
        Err(issues) => issues,
    };
    for issue in issues.errors {
        r.ds.error(
            &Source::new(path, &issue.pointer),
            &issue.code,
            issue.message,
        );
    }
    for issue in issues.warnings {
        r.ds.warn(
            &Source::new(path, &issue.pointer),
            &issue.code,
            issue.message,
        );
    }
}
const ARRAYS: [&str; 4] = ["blocks", "emitters", "displays", "x-layers"];
fn layer_paths(v: &mut Value, at: &Source, f: &mut impl FnMut(&str, &Source) -> Option<String>) {
    for key in [
        "model",
        "timeline",
        "inputs",
        "scene",
        "pack",
        "script",
        "choreography",
        "events",
        "assets",
    ] {
        if let Some(path) = v[key].as_str() {
            if let Some(rel) = f(path, &at.child(key)) {
                v[key] = json!(rel);
            }
        }
    }
    if let Some(d) = v.get_mut("director") {
        layer_paths(d, &at.child("director"), f);
    }
}
impl Reader {
    pub(super) fn fragment(&mut self, path: &Value, at: &Source) {
        let Some(file) = path.as_str() else { return };
        let Some(mut doc) = self.json(file, at) else {
            return;
        };
        if !doc.is_object() {
            self.ds.error(
                &Source::new(file, ""),
                "wrong_type",
                "expected scene or fragment",
            );
            return;
        }
        if let Some(layers) = doc["x-layers"].as_array_mut() {
            for (i, layer) in layers.iter_mut().enumerate() {
                let loc = Source::new(file, "/x-layers").child(i);
                layer_paths(layer, &loc, &mut |name, l| {
                    self.relative(parent(file), name, l)
                });
                if layer["kind"] == "model" {
                    let mut spec = layer.clone();
                    spec["bbmodel"] = layer["model"].clone();
                    model(self, &spec, &loc);
                }
            }
        }
    }
    pub(super) fn read_tree(&mut self, path: &str, at: &Source) {
        if !load::safe(path) || self.root.join(path).is_symlink() {
            self.ds.error(at, "path_escape", path);
            return;
        }
        if self.root.join(path).is_dir() {
            if !self
                .root
                .join(path)
                .canonicalize()
                .is_ok_and(|p| p.starts_with(&self.root))
            {
                self.ds.error(at, "path_escape", path);
                return;
            }
            match fs::read_dir(self.root.join(path)) {
                Ok(dir) => {
                    for item in dir {
                        match item {
                            Ok(e) => self.read_tree(
                                &format!("{path}/{}", e.file_name().to_string_lossy()),
                                at,
                            ),
                            Err(e) => self.ds.error(at, "io", e.to_string()),
                        }
                    }
                }
                Err(e) => self.ds.error(at, "io", e.to_string()),
            }
        } else {
            self.read(path, at);
        }
    }
}
pub(super) fn assets(r: &mut Reader, root: &Value, data: &Value) {
    let mut models = BTreeMap::new();
    for (id, v) in entries(&root["models"]) {
        let loc = Source::new(MANIFEST, "/models").child(id);
        if let Some(m) = model(r, v, &loc) {
            models.insert(id.as_str(), m);
        }
        if v["hitbox"]["mode"] == "explicit" {
            for field in ["width", "height"] {
                if v["hitbox"].get(field).is_none() {
                    r.ds.error(&loc.child("hitbox").child(field), "missing_field", field);
                }
            }
        }
    }
    for (id, v) in entries(&root["fx"]) {
        let at = Source::new(MANIFEST, "/fx").child(id);
        match string(&v["kind"]) {
            "model" => {
                model(r, v, &at);
            }
            "scene" => {
                r.fragment(&v["base"], &at.child("base"));
                for (i, p) in items(&v["include"]).enumerate() {
                    r.fragment(p, &at.child("include").child(i));
                }
            }
            "source" => source(r, string(&v["source"]), &at.child("source")),
            "script" => {
                r.read(string(&v["script"]), &at.child("script"));
                for (i, p) in items(&v["deps"]).enumerate() {
                    r.read_tree(string(p), &at.child("deps").child(i));
                }
            }
            _ => {}
        }
    }
    check_bones(r, root, data, &models);
}

pub(super) fn read_json(ir: &ProjectIR, path: &str) -> Result<Value, ProjectDiagnostics> {
    let at = Source::new(path, "");
    let bytes = ir
        .assets
        .get(path)
        .ok_or_else(|| ProjectDiagnostics::single(&at, "file_missing", path))?;
    serde_json::from_slice(bytes)
        .map_err(|e| ProjectDiagnostics::single(&at, "json_syntax", e.to_string()))
}
fn resolve(scene: &Value, pointer: &str) -> Option<String> {
    let mut cur = scene;
    let mut path = String::new();
    for key in pointer.strip_prefix('/')?.split('/') {
        let mut key = key.replace("~1", "/").replace("~0", "~");
        if let Some(id) = key.strip_prefix('@').filter(|_| cur.is_array()) {
            key = items(cur).position(|x| x["id"] == id)?.to_string();
        }
        path = ptr(&path, &key);
        cur = scene.pointer(&path).unwrap_or(&Value::Null);
    }
    Some(path)
}
fn patch(scene: &mut Value, pointer: &str, value: Option<&Value>) -> Option<()> {
    let path = resolve(scene, pointer)?;
    let (base, last) = path.rsplit_once('/')?;
    let key = last.replace("~1", "/").replace("~0", "~");
    let parent = scene.pointer_mut(base)?;
    if let Some(array) = parent.as_array_mut() {
        if key == "-" {
            array.push(value?.clone());
        } else {
            let index = key.parse::<usize>().ok()?;
            let dst = array.get_mut(index)?;
            if let Some(v) = value {
                *dst = v.clone();
            } else {
                array.remove(index);
            }
        }
    } else {
        let m = parent.as_object_mut()?;
        if let Some(v) = value {
            m.insert(key, v.clone());
        } else {
            m.remove(&key)?;
        }
    }
    Some(())
}
fn scene(
    ir: &ProjectIR,
    id: &str,
    spec: &Value,
    preview: &Value,
    variant: Option<&str>,
) -> Result<Value, ProjectDiagnostics> {
    let name = variant.or_else(|| {
        preview["defaults"]["variant"]
            .as_str()
            .filter(|n| preview["fxVariants"].get(n).is_some())
    });
    let mut v = &Value::Null;
    let mut at = Source::new(MANIFEST, "/preview/fxVariants");
    if let Some(n) = name {
        at = at.child(n);
        v = preview["fxVariants"]
            .get(n)
            .ok_or_else(|| ProjectDiagnostics::single(&at, "unknown_variant", n))?;
    }
    let mut result = json!({"version":1,"id":name.map_or_else(||id.into(),|n|format!("{}.{n}",ir.manifest.id)),"blocks":[],"emitters":[]});
    let mut sources = SourceMap::new();
    let files = std::iter::once(&spec["base"])
        .chain(items(&spec["include"]))
        .chain(items(&v["include"]));
    for (n, file) in files.enumerate() {
        let file = string(file);
        let doc = read_json(ir, file)?;
        for (key, x) in entries(&doc) {
            let loc = Source::new(file, "").child(key);
            if key == "note" || key.starts_with('$') {
                continue;
            }
            if ARRAYS.contains(&key.as_str()) {
                let list = x.as_array().ok_or_else(|| {
                    ProjectDiagnostics::single(&loc, "wrong_type", "expected array")
                })?;
                if result.get(key).is_none() {
                    result[key] = json!([]);
                }
                let dest = result[key].as_array_mut().unwrap();
                for (i, item) in list.iter().enumerate() {
                    let mut item = item.clone();
                    if key == "x-layers" {
                        layer_paths(&mut item, &loc.child(i), &mut |p, _| {
                            normalize(parent(file), p)
                        });
                    }
                    sources.insert(format!("/{key}/{}", dest.len()), loc.child(i));
                    dest.push(item);
                }
            } else if n == 0 {
                if key != "id" {
                    result[key] = x.clone();
                }
            } else {
                return Err(ProjectDiagnostics::single(
                    &loc,
                    "fragment_unknown_key",
                    key,
                ));
            }
        }
    }
    for key in ["seed", "durationTicks"] {
        if let Some(x) = v.get(key) {
            result[key] = x.clone();
            sources.insert(format!("/{key}"), at.child(key));
        }
    }
    for (i, p) in items(&v["remove"]).enumerate() {
        if patch(&mut result, string(p), None).is_none() {
            return Err(ProjectDiagnostics::single(
                &at.child("remove").child(i),
                "bad_override",
                string(p),
            ));
        }
    }
    for (p, x) in entries(&v["set"]) {
        let loc = at.child("set").child(p);
        if patch(&mut result, p, Some(x)).is_none() {
            return Err(ProjectDiagnostics::single(&loc, "bad_override", p));
        }
        sources.insert(resolve(&result, p).unwrap_or_else(|| p.clone()), loc);
    }
    let shot = preview["defaults"]["shot"]
        .as_str()
        .and_then(|n| preview["shots"].get(n))
        .or_else(|| entries(&preview["shots"]).next().map(|(_, x)| x));
    if let Some(s) = shot {
        if let Some(path) = s.as_str() {
            if path != "source" {
                result["camera"] = read_json(ir, path)?;
                sources.insert("/camera".into(), Source::new(path, ""));
            }
        } else {
            result["camera"] = s["camera"].clone();
        }
    }
    if let Err(e) = studio_core::parse_scene_value(&result) {
        let mut ds = ProjectDiagnostics::default();
        for issue in e.errors {
            let mut src = Source::new(string(&spec["base"]), &issue.pointer);
            if let Some((prefix, base)) = sources
                .iter()
                .filter(|(k, _)| {
                    issue.pointer == **k || issue.pointer.starts_with(&format!("{k}/"))
                })
                .max_by_key(|(k, _)| k.len())
            {
                src = base.clone();
                src.pointer += &issue.pointer[prefix.len()..];
            }
            ds.error(&src, issue.code.as_str(), issue.message);
        }
        return Err(ds);
    }
    // Overrides must not turn a checked layer path into a new, untracked input.
    for layer in items(&result["x-layers"]) {
        let mut ds = ProjectDiagnostics::default();
        layer_paths(&mut layer.clone(), &at, &mut |name, loc| {
            let pack = loc.pointer.ends_with("/pack")
                && ir
                    .assets
                    .keys()
                    .any(|key| key.starts_with(&format!("{name}/")));
            if !load::safe(name) || (!ir.assets.contains_key(name) && !pack) {
                ds.error(loc, "untracked_dependency", name);
            }
            None
        });
        if !ds.errors.is_empty() {
            return Err(ds);
        }
    }
    Ok(result)
}
pub fn materialize_fx_scene(
    ir: &ProjectIR,
    fx_id: &str,
    variant: Option<&str>,
) -> Result<MaterializedFx, ProjectDiagnostics> {
    let m = &ir.manifest.fields;
    let loc = Source::new(MANIFEST, "/fx").child(fx_id);
    let spec = m
        .get("fx")
        .and_then(|m| m.get(fx_id))
        .ok_or_else(|| ProjectDiagnostics::single(&loc, "unknown_fx_ref", fx_id))?;
    let mut base_dir = ir.root.clone();
    let kind = string(&spec["kind"]);
    if variant.is_some() && kind != "scene" {
        return Err(ProjectDiagnostics::single(
            &loc,
            "unsupported_variant",
            "only scene variants can be materialized offline",
        ));
    }
    let (kind, input) = match kind {
        "source" => {
            let file = string(&spec["source"]);
            base_dir.push(parent(file));
            ("source", read_json(ir, file)?)
        }
        "vanilla" => ("vanilla", spec.clone()),
        "model" => {
            let mut layer = json!({"kind":"model","id":fx_id,"model":spec["bbmodel"]});
            for key in ["play", "director", "scale"] {
                if let Some(v) = spec.get(key) {
                    layer[key] = v.clone();
                }
            }
            (
                "scene",
                json!({"version":1,"id":fx_id,"seed":1,"durationTicks":spec["durationTicks"],
                "camera":{"eye":[0,3,6],"target":[0,1,0],"fov":50},
                "environment":{"sky":[0.1,0.13,0.24],"ground":[0.2,0.24,0.3],"groundY":0},
                "blocks":[],"emitters":[],"x-layers":[layer]}),
            )
        }
        "scene" => (
            "scene",
            scene(
                ir,
                fx_id,
                spec,
                m.get("preview").unwrap_or(&Value::Null),
                variant,
            )?,
        ),
        _ => {
            return Err(ProjectDiagnostics::single(
                &loc,
                "script_untrusted",
                "use the trusted SDK host to build scripts",
            ))
        }
    };
    Ok(MaterializedFx {
        kind: kind.into(),
        input,
        base_dir,
        material_tracks: spec["materialTracks"].as_str().map(|s| ir.root.join(s)),
    })
}

pub(super) fn validate_scenes(ir: &ProjectIR, ds: &mut ProjectDiagnostics) {
    let m = json!(ir.manifest);
    for (id, f) in entries(&m["fx"]) {
        if f["kind"] != "scene" {
            continue;
        }
        let mut variants = vec![None];
        variants.extend(entries(&m["preview"]["fxVariants"]).map(|(n, _)| Some(n.as_str())));
        for variant in variants {
            if let Err(e) = materialize_fx_scene(ir, id, variant) {
                for d in e.errors {
                    ds.error(&d.source, &d.code, d.message);
                }
            }
        }
    }
}
