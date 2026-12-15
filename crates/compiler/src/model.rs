use crate::{array, entries, string, CompileError, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use studio_model::{ChannelKind, Mat4, Model, Playback};
use tickstage_project::ProjectIR;

pub struct PreparedModel {
    pub file: String,
    pub model: Model,
    pub original: Value,
    pub material_tracks: Option<Value>,
    pub materials: BTreeSet<&'static str>,
    pub animations: BTreeSet<String>,
    pub locators: BTreeSet<String>,
    pub bounds: Option<[[f32; 3]; 2]>,
    pub pbr: BTreeMap<String, String>,
}
pub(crate) type ModelCache = BTreeMap<(String, String), Arc<PreparedModel>>;

impl PreparedModel {
    pub(crate) fn load(
        cache: &mut ModelCache,
        ir: &ProjectIR,
        file: &str,
        sidecar: &str,
    ) -> Result<Arc<Self>> {
        let key = (file.to_string(), sidecar.to_string());
        if let Some(model) = cache.get(&key) {
            return Ok(model.clone());
        }
        let read = |path: &str| -> Result<Value> {
            let bytes = ir
                .assets
                .get(path)
                .ok_or_else(|| CompileError::new("untracked_dependency", path))?;
            Ok(serde_json::from_slice(bytes)?)
        };
        let original = read(file)?;
        let mut model = Model::from_bbmodel_value(&original)
            .map_err(|e| CompileError::new("invalid_model", e.to_string()).source(file, ""))?;
        let material_tracks = if !sidecar.is_empty() {
            let doc = read(sidecar)?;
            model.apply_material_tracks_value(&doc).map_err(|e| {
                CompileError::new("invalid_sidecar", e.to_string()).source(sidecar, "")
            })?;
            Some(doc)
        } else {
            None
        };
        let mut bounds = None;
        for vertex in model
            .frame(&Playback::default(), 0., Mat4::IDENTITY)
            .batches
            .iter()
            .flat_map(|b| &b.vertices)
        {
            let [lo, hi] = bounds.get_or_insert([vertex.position; 2]);
            for i in 0..3 {
                lo[i] = lo[i].min(vertex.position[i]);
                hi[i] = hi[i].max(vertex.position[i]);
            }
        }
        let mut pbr = BTreeMap::new();
        for suffix in ["_n", "_s"] {
            let name = format!("{}{suffix}.png", file.trim_end_matches(".bbmodel"));
            if ir.assets.contains_key(&name) {
                pbr.insert(suffix.into(), name);
            }
        }
        let prepared = Arc::new(Self {
            file: file.into(),
            original,
            material_tracks,
            bounds,
            pbr,
            animations: model.animations.iter().map(|a| a.name.clone()).collect(),
            locators: model.locators.iter().map(|l| l.name.clone()).collect(),
            materials: model
                .animations
                .iter()
                .flat_map(|a| &a.tracks)
                .flat_map(|t| &t.channels)
                .filter(|c| c.kind.is_material())
                .map(|c| c.kind.name())
                .collect(),
            model,
        });
        cache.insert(key, prepared.clone());
        Ok(prepared)
    }

    // The delivery packer takes a standalone bbmodel. Replace whole channels,
    // including aliases, just as studio_model's sidecar loader does.
    pub fn standalone(&self) -> Result<Value> {
        let mut doc = self.original.clone();
        let Some(sidecar) = &self.material_tracks else {
            return Ok(doc);
        };
        let channel =
            |v: &Value| ChannelKind::from_name(string(&v["channel"])).filter(|c| c.is_material());
        for animation in doc["animations"].as_array_mut().into_iter().flatten() {
            let name = string(&animation["name"]).to_string();
            for (bone, frames) in entries(&sidecar["animations"][&name]) {
                let Some(index) = self.model.bone_index(bone) else {
                    return Err(CompileError::new("unknown_model_bone", bone));
                };
                let uuid = &self.model.bones[index].uuid;
                let key = entries(&animation["animators"])
                    .find(|(key, track)| *key == uuid || track["name"] == *bone)
                    .map(|(key, _)| key.clone())
                    .unwrap_or_else(|| uuid.clone());
                let track = &mut animation["animators"][&key];
                if track.is_null() {
                    *track = json!({"name":bone,"type":"bone","keyframes":[]});
                }
                let replaced: BTreeSet<_> = array(frames).filter_map(channel).collect();
                let keys = track["keyframes"]
                    .as_array_mut()
                    .ok_or_else(|| CompileError::new("invalid_model", bone))?;
                keys.retain(|k| !channel(k).is_some_and(|c| replaced.contains(&c)));
                keys.extend(array(frames).filter(|k| channel(k).is_some()).cloned());
            }
        }
        Ok(doc)
    }
}
