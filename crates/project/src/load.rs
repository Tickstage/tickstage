use super::*;
use crate::{
    check::{cross, shape},
    schema::{DEFINITIONS, PATH},
};
use std::{collections::BTreeSet, fs, io};
use studio_delivery::hash::{hex, sha256};

pub(super) fn safe(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('/')
        && !s.contains(['\\', '\0'])
        && !s.contains(':')
        && !s.split('/').any(|p| p == ".." || p == "." || p.is_empty())
}

pub(super) fn normalize(base: &str, name: &str) -> Option<String> {
    if name.starts_with('/') || name.contains(['\\', ':', '\0']) || name.is_empty() {
        return None;
    }
    let mut out = PathBuf::from(base);
    for part in name.split('/') {
        match part {
            ".." => {
                if !out.pop() {
                    return None;
                }
            }
            "" | "." => {}
            piece => out.push(piece),
        }
    }
    let file = out.to_str()?;
    safe(file).then(|| file.to_owned())
}

#[derive(Default)]
pub(super) struct Reader {
    pub root: PathBuf,
    pub ds: ProjectDiagnostics,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub hashes: InputHashes,
    pub sources: SourceMap,
}
impl Reader {
    pub fn read(&mut self, path: &str, at: &Source) -> Option<&[u8]> {
        if !safe(path) {
            self.ds.error(at, "path_escape", path);
            return None;
        }
        if !self.assets.contains_key(path) {
            let file = match self.root.join(path).canonicalize() {
                Ok(f) if !f.starts_with(&self.root) => {
                    self.ds.error(at, "path_escape", path);
                    return None;
                }
                Ok(f) => f,
                Err(e) => {
                    self.ds.error(at, "file_missing", format!("{path}: {e}"));
                    return None;
                }
            };
            if !file.is_file() {
                self.ds.error(at, "not_file", path);
                return None;
            }
            match fs::read(file) {
                Ok(bytes) => {
                    self.hashes.insert(path.into(), hex(&sha256(&bytes)));
                    self.assets.insert(path.into(), bytes);
                }
                Err(e) => {
                    self.ds.error(at, "io", e.to_string());
                    return None;
                }
            }
        }
        self.assets.get(path).map(Vec::as_slice)
    }
    pub fn json(&mut self, path: &str, at: &Source) -> Option<Value> {
        match serde_json::from_slice(self.read(path, at)?) {
            Ok(v) => Some(v),
            Err(e) => {
                self.ds
                    .error(&Source::new(path, ""), "json_syntax", e.to_string());
                None
            }
        }
    }
    pub fn asset(&mut self, v: &Value, at: &Source) -> Value {
        if let Some(path) = v.as_str() {
            return self.json(path, at).unwrap_or_default();
        }
        Value::Null
    }
    /// Asset-local paths (e.g. director ../models) follow the existing
    /// format, but their resolved file must still be inside this project.
    pub fn relative(&mut self, base: &str, name: &str, at: &Source) -> Option<String> {
        let Some(file) = normalize(base, name) else {
            self.ds.error(at, "path_escape", name);
            return None;
        };
        if at.pointer.ends_with("/pack") && self.root.join(&file).is_dir() {
            self.read_tree(&file, at);
            return Some(file);
        }
        self.read(&file, at)?;
        Some(file)
    }
    fn nested(&mut self, v: &Value, at: &Source, base: &str, keys: &[&str]) {
        for (k, x) in entries(v) {
            let loc = at.child(k);
            if keys.contains(&k.as_str()) && x.is_string() {
                if let Some(file) = self.relative(base, string(x), &loc) {
                    self.json(&file, &loc);
                }
            } else {
                self.nested(x, &loc, base, keys);
            }
        }
        for (i, x) in items(v).enumerate() {
            self.nested(x, &at.child(i), base, keys);
        }
    }
    fn preview(&mut self, p: &Value) -> Value {
        let at = Source::new(MANIFEST, "/preview");
        self.asset(&p["encounter"], &at.child("encounter"));
        self.input_files(&p["inputs"], &at.child("inputs"));
        for (name, variant) in entries(&p["encounterVariants"]) {
            self.input_files(
                &variant["inputs"],
                &at.child("encounterVariants").child(name).child("inputs"),
            );
        }
        for (name, variant) in entries(&p["fxVariants"]) {
            for (i, path) in items(&variant["include"]).enumerate() {
                self.fragment(
                    path,
                    &at.child("fxVariants").child(name).child("include").child(i),
                );
            }
        }
        for (name, file) in entries(&p["shots"]) {
            if file != "source" {
                self.asset(file, &at.child("shots").child(name));
            }
        }
        let d = &p["director"];
        let dir = at.child("director");
        for (name, file) in entries(&d["shots"]) {
            self.asset(file, &dir.child("shots").child(name));
        }
        self.asset(&d["stage"], &dir.child("stage"));
        let visuals = self.asset(&d["visuals"], &dir.child("visuals"));
        let file = string(&d["visuals"]);
        self.nested(
            &visuals,
            &Source::new(file, ""),
            parent(file),
            &["model", "path", "sidecar"],
        );
        for (name, policy) in entries(&p["policies"]) {
            let loc = at.child("policies").child(name);
            for key in ["profiles", "teams"] {
                for (id, file) in entries(&policy[key]) {
                    self.asset(file, &loc.child(key).child(id));
                }
            }
            if let Some(file) = policy["config"].as_str() {
                if let Some(v) = self.json(file, &loc.child("config")) {
                    self.nested(
                        &v,
                        &Source::new(file, ""),
                        parent(file),
                        &["path", "profile", "coordinator"],
                    );
                }
            }
        }
        for (k, ok) in [
            (
                "variant",
                ["fxVariants", "encounterVariants"]
                    .iter()
                    .any(|key| p[key].get(string(&p["defaults"]["variant"])).is_some()),
            ),
            (
                "shot",
                p["shots"].get(string(&p["defaults"]["shot"])).is_some()
                    || d["shots"].get(string(&p["defaults"]["shot"])).is_some(),
            ),
            (
                "output",
                p["outputs"].get(string(&p["defaults"]["output"])).is_some(),
            ),
            (
                "policy",
                p["policies"]
                    .get(string(&p["defaults"]["policy"]))
                    .is_some(),
            ),
        ] {
            if !ok && p["defaults"].get(k).is_some() {
                self.ds.error(
                    &at.child("defaults").child(k),
                    "unknown_reference",
                    "unknown preview default",
                );
            }
        }
        visuals
    }
    fn input_files(&mut self, files: &Value, loc: &Source) {
        for (i, file) in items(files).enumerate() {
            if let Some(v) = self.json(string(file), &loc.child(i)) {
                shape(
                    &mut self.ds,
                    &Source::new(string(file), ""),
                    &v,
                    &json!({"type":"array","items":{"$ref":"#/$defs/Input"}}),
                );
            }
        }
    }
    fn definitions(&mut self, m: &Value) -> Value {
        let mut data = json!({});
        for (key, topic) in TABLES {
            let mut defs = Vec::new();
            let mut seen = BTreeSet::new();
            for (i, item) in items(&m["combat"][key]).enumerate() {
                let Some(path) = item.as_str() else {
                    continue;
                };
                let logical = format!("/combat/{key}");
                let at = Source::new(MANIFEST, &format!("{logical}/{i}"));
                let Some(doc) = self.json(path, &at) else {
                    continue;
                };
                let is_array = doc.is_array();
                let values = if let Value::Array(a) = doc {
                    a
                } else {
                    vec![doc]
                };
                for (j, value) in values.into_iter().enumerate() {
                    let mut loc = Source::new(path, "");
                    if is_array {
                        loc = loc.child(j);
                    }
                    shape(&mut self.ds, &loc, &value, &DEFINITIONS[topic.name()]);
                    if let Some(id) = value["id"].as_str() {
                        if !seen.insert(id.to_string()) {
                            self.ds.error(&loc.child("id"), "duplicate_id", id);
                        }
                    }
                    self.sources
                        .insert(format!("{logical}/{}", defs.len()), loc);
                    defs.push(value);
                }
            }
            data[key] = Value::Array(defs);
        }
        data
    }
}
pub(super) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

/// When the schema rejects a path field, loading stops at that same value, so a
/// loader `path_escape` at that pointer repeats it. Files found inside a valid
/// directory keep their own reports, which name the file.
fn drop_repeated_escapes(ds: &mut ProjectDiagnostics) {
    let schema = format!("expected {PATH}");
    let rejected: BTreeSet<(String, String)> = ds
        .errors
        .iter()
        .filter(|d| d.code == "path_escape" && d.message == schema)
        .map(|d| (d.source.file.clone(), d.source.pointer.clone()))
        .collect();
    ds.errors.retain(|d| {
        d.code != "path_escape"
            || d.message == schema
            || !rejected.contains(&(d.source.file.clone(), d.source.pointer.clone()))
    });
}

pub fn load_project(root: &Path) -> Result<LoadedProject, ProjectDiagnostics> {
    let at = Source::new(MANIFEST, "");
    let mut r = Reader {
        root: root
            .canonicalize()
            .map_err(|e| ProjectDiagnostics::single(&at, "io", e.to_string()))?,
        ..Reader::default()
    };
    let Some(m) = r.json(MANIFEST, &at) else {
        return Err(r.ds);
    };
    shape(&mut r.ds, &at, &m, &DEFINITIONS["Project"]);
    if let Ok(keys) = serde_json::from_slice::<RegistryKeys>(&r.assets[MANIFEST]) {
        for (table, duplicates) in [("models", keys.models), ("fx", keys.fx)] {
            for id in duplicates {
                r.ds.error(&at.child(table).child(&id), "duplicate_id", id);
            }
        }
    }
    r.sources.insert("".into(), at);
    let data = r.definitions(&m);
    let visuals = r.preview(&m["preview"]);
    for path in items(&m["preview"]["inputs"])
        .chain(entries(&m["preview"]["encounterVariants"]).flat_map(|(_, v)| items(&v["inputs"])))
        .filter_map(Value::as_str)
    {
        let Some(doc) = r
            .assets
            .get(path)
            .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        else {
            continue;
        };
        for (i, input) in items(&doc).enumerate() {
            check::references(
                input,
                &Source::new(path, "").child(i),
                &mut |table, id, src| {
                    let known = match table {
                        "fx" => m["fx"].get(id).is_some(),
                        "mobs" => {
                            items(&data["mobs"]).any(|x| x["id"] == id)
                                || items(&data["encounters"])
                                    .any(|e| items(&e["templates"]).any(|t| t["id"] == id))
                        }
                        _ => items(&data[table]).any(|x| x["id"] == id),
                    };
                    if !known {
                        r.ds.error(
                            src,
                            match table {
                                "fx" => "unknown_fx_ref",
                                "mobs" => "unknown_mob_ref",
                                _ => "unknown_skill_ref",
                            },
                            id,
                        );
                    }
                },
            );
        }
    }
    cross(&mut r.ds, &m, &data, &r.sources, &visuals);
    fx::assets(&mut r, &m, &data);
    drop_repeated_escapes(&mut r.ds);
    if !r.ds.errors.is_empty() {
        return Err(r.ds);
    }
    r.assets.remove(MANIFEST);
    for (key, _) in TABLES {
        for path in items(&m["combat"][key]).filter_map(Value::as_str) {
            r.assets.remove(path);
        }
    }
    let parse_error = |e: serde_json::Error| {
        ProjectDiagnostics::single(&Source::new(MANIFEST, ""), "invalid_project", e.to_string())
    };
    let ir = ProjectIR {
        root: r.root,
        manifest: serde_json::from_value(m).map_err(parse_error)?,
        combat: serde_json::from_value(data).map_err(parse_error)?,
        assets: r.assets,
    };
    fx::validate_scenes(&ir, &mut r.ds);
    for encounter in &ir.combat.encounters {
        let mut variants = vec![None];
        let preview = ir.manifest.fields.get("preview").unwrap_or(&Value::Null);
        variants
            .extend(entries(&preview["encounterVariants"]).map(|(name, _)| Some(name.as_str())));
        for variant in variants {
            if let Err(errors) = materialize_encounter(&ir, &encounter.id, variant) {
                r.ds.errors.extend(errors.errors);
            }
        }
    }
    if !r.ds.errors.is_empty() {
        return Err(r.ds);
    }
    Ok(LoadedProject {
        ir,
        source_map: r.sources,
        input_hashes: r.hashes,
        warnings: r.ds.warnings,
    })
}

/// Write normalized tables in declaration order. Outputs must not traverse
/// symlinks, including preexisting intermediate directories.
pub fn write_project(ir: &ProjectIR, out_dir: &Path) -> io::Result<()> {
    fn put(out: &Path, rel: &str, bytes: &[u8]) -> io::Result<()> {
        if !safe(rel) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, rel));
        }
        let mut path = out.to_owned();
        for part in rel.split('/') {
            path.push(part);
            if path.is_symlink() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, rel));
            }
        }
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, bytes)
    }
    fs::create_dir_all(out_dir)?;
    let mut manifest = json!(ir.manifest);
    let combat = json!(ir.combat);
    let mut files = BTreeSet::new();
    if let Some(c) = manifest.get_mut("combat").and_then(Value::as_object_mut) {
        c.retain(|key, _| key.starts_with("x-"));
    }
    for (key, _) in TABLES {
        if items(&combat[key]).next().is_none() {
            continue;
        }
        let file = format!("combat/{key}/definitions.json");
        files.insert(file.clone());
        manifest["combat"][key] = json!([file]);
        put(out_dir, &file, format!("{:#}\n", combat[key]).as_bytes())?;
    }
    for (name, bytes) in &ir.assets {
        if name == MANIFEST || files.contains(name) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, name.clone()));
        }
        put(out_dir, name, bytes)?;
    }
    put(out_dir, MANIFEST, format!("{manifest:#}\n").as_bytes())
}

// serde_json::Value otherwise keeps only the final occurrence of a registry
// key. Inspect the keys while the original map is still a stream.
#[derive(Deserialize)]
struct RegistryKeys {
    #[serde(default, deserialize_with = "duplicate_keys")]
    models: Vec<String>,
    #[serde(default, deserialize_with = "duplicate_keys")]
    fx: Vec<String>,
}

fn duplicate_keys<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    use serde::de::{IgnoredAny, MapAccess, Visitor};
    struct Keys;
    impl<'de> Visitor<'de> for Keys {
        type Value = Vec<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an id registry")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Vec<String>, A::Error> {
            let mut seen = BTreeSet::new();
            let mut duplicates = vec![];
            while let Some((id, _)) = map.next_entry::<String, IgnoredAny>()? {
                if !seen.insert(id.clone()) {
                    duplicates.push(id);
                }
            }
            Ok(duplicates)
        }
    }
    deserializer.deserialize_map(Keys)
}
