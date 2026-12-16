use super::*;
use std::path::Path;
use studio_delivery::{jsonv::ptr, png};
use studio_model::{ChannelKind, Shape};

fn bone<'a>(model: &'a PreparedModel, key: &str, track: &Value) -> Option<&'a studio_model::Bone> {
    model
        .model
        .bones
        .iter()
        .find(|b| b.uuid == key)
        .or_else(|| model.model.bones.iter().find(|b| track["name"] == b.name))
}

pub(super) fn animator(model: &PreparedModel, path: &str, track: &Value) -> Option<&'static str> {
    let key = path
        .rsplit('/')
        .next()?
        .replace("~1", "/")
        .replace("~0", "~");
    if key == "effects" || track["type"] == "effect" {
        return Some("effect");
    }
    if !matches!(track["type"].as_str(), None | Some("bone" | "group")) {
        return None;
    }
    bone(model, &key, track).map(|_| "bone")
}

fn channel(frame: &Value) -> Option<ChannelKind> {
    ChannelKind::from_name(string(&frame["channel"]))
}

pub(super) fn material_key(key: &Value) -> bool {
    channel(key).is_some_and(|c| c.is_material()) && supported("bone", key)
}

fn supported(kind: &str, key: &Value) -> bool {
    if !key["data_points"]
        .as_array()
        .is_some_and(|points| !points.is_empty() && points.iter().all(Value::is_object))
    {
        return false;
    }
    if kind == "effect" {
        return matches!(string(&key["channel"]), "sound" | "particle");
    }
    channel(key).is_some()
        && matches!(
            key["interpolation"].as_str(),
            None | Some("linear" | "step" | "catmullrom" | "bezier")
        )
}

pub(super) fn key_features(model: &PreparedModel, path: &str, key: &Value) -> Vec<&'static str> {
    let (track_path, _) = path.rsplit_once("/keyframes/").unwrap();
    let track = model.original.pointer(track_path).unwrap();
    let Some(kind) = animator(model, track_path, track).filter(|kind| supported(kind, key)) else {
        return vec!["ember.unknown"];
    };
    if kind == "effect" {
        return vec!["ember.event", "ember.event_binding"];
    }
    if !channel(key).is_some_and(|c| c.is_material()) {
        return vec!["ember.clip"];
    }
    let (animation_path, uuid) = track_path.rsplit_once("/animators/").unwrap();
    let name = string(&model.original.pointer(animation_path).unwrap()["name"]);
    let Some(target) = bone(model, uuid, track) else {
        return vec!["ember.unknown"];
    };
    if model.material_tracks.as_ref().is_some_and(|doc| {
        array(&doc["animations"][name][&target.name]).any(|k| channel(k) == channel(key))
    }) {
        return vec!["ember.replaced"];
    }
    vec!["ember.material"]
}

fn rewrite(model: &PreparedModel, doc: &mut Value) -> Result<()> {
    let mut clips = BTreeSet::new();
    for (i, anim) in doc["animations"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let name = string(&anim["name"]);
        if name.is_empty() || !clips.insert(name.to_ascii_lowercase()) {
            return Err(CompileError::new("ember.invalid_clip", name)
                .source(&model.file, &format!("/animations/{i}")));
        }
        let Some(tracks) = anim["animators"].as_object_mut() else {
            continue;
        };
        for (id, mut track) in std::mem::take(tracks) {
            let path = ptr(&format!("/animations/{i}/animators"), &id);
            let Some(kind) = animator(model, &path, &track) else {
                continue;
            };
            let uuid = if kind == "bone" {
                let target = bone(model, &id, &track).unwrap();
                track["name"] = json!(target.name);
                track["type"] = json!("bone");
                target.uuid.clone()
            } else {
                id.clone()
            };
            if let Some(keys) = track["keyframes"].as_array_mut() {
                keys.retain(|k| supported(kind, k));
                for key in keys {
                    let channel = match channel(key) {
                        Some(ChannelKind::Color) => "ember_color",
                        Some(ChannelKind::Opacity) => "ember_opacity",
                        Some(ChannelKind::Uv) => "ember_uv",
                        _ => continue,
                    };
                    key["channel"] = json!(channel);
                }
            }
            if tracks.insert(uuid, track).is_some() {
                return Err(
                    CompileError::new("ember.duplicate_animator", &id).source(&model.file, &path)
                );
            }
        }
    }
    Ok(())
}

fn png_url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::from("data:image/png;base64,");
    out.reserve(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let mut word = [0; 4];
        word[1..=part.len()].copy_from_slice(part);
        let n = u32::from_be_bytes(word);
        for i in 0..4 {
            out.push(if i > part.len() {
                '='
            } else {
                ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}

// Ember pairs unused embedded textures by the *base texture's* name. A loose
// <model>_n.png next to the blueprint alone is not sufficient.
fn companions(ctx: &CompileContext, asset: &Asset, doc: &mut Value) -> Result<()> {
    let model = &asset.model.model;
    for (i, t) in model.textures.iter().enumerate() {
        if t.rgba.is_none() {
            return Err(CompileError::new("ember.missing_texture", &t.name)
                .source(&asset.model.file, &format!("/textures/{i}")));
        }
        for field in ["path", "relative_path", "folder"] {
            doc["textures"][i].as_object_mut().unwrap().remove(field);
        }
    }
    if asset.model.pbr.is_empty() {
        return Ok(());
    }
    let mut used = BTreeSet::new();
    for e in &model.elements {
        match &e.shape {
            Shape::Cube(c) => used.extend(c.faces.iter().flatten().filter_map(|f| f.texture)),
            Shape::Mesh(m) => used.extend(m.faces.iter().filter_map(|f| f.texture)),
        }
    }
    let stem = |s: &str| {
        Path::new(s)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let mut candidates = used.iter().map(|i| &model.textures[*i]).filter(|t| {
        used.len() == 1 || stem(&t.name) == stem(&asset.model.file) || stem(&t.name) == asset.id
    });
    let Some(base) = candidates.next().filter(|_| candidates.next().is_none()) else {
        return Err(CompileError::new("ember.ambiguous_pbr", asset.id)
            .source(&asset.model.file, "/textures"));
    };
    let textures = doc["textures"].as_array_mut().unwrap();
    for (suffix, path) in &asset.model.pbr {
        let name = format!("{}{suffix}.png", stem(&base.name));
        if textures
            .iter()
            .any(|t| stem(string(&t["name"])).eq_ignore_ascii_case(&stem(&name)))
        {
            return Err(CompileError::new("ember.duplicate_pbr", &name).source(path, ""));
        }
        let bytes = &ctx.project.assets[path];
        if bytes.get(16..20) != Some(&base.width.to_be_bytes()[..])
            || bytes.get(20..24) != Some(&base.height.to_be_bytes()[..])
        {
            return Err(CompileError::new(
                "ember.invalid_pbr",
                format!("expected {}x{} PNG", base.width, base.height),
            )
            .source(path, ""));
        }
        png::inspect(bytes)
            .map_err(|e| CompileError::new("ember.invalid_pbr", e).source(path, ""))?;
        textures.push(json!({"name":name,"id":textures.len().to_string(),"internal":true,
            "width":base.width,"height":base.height,"uv_width":base.uv_width,"uv_height":base.uv_height,
            "source":png_url(bytes)}));
    }
    Ok(())
}

pub(super) fn build(
    ctx: &CompileContext,
    asset: &Asset,
    warnings: &mut Vec<Value>,
) -> Result<(Value, Value)> {
    // A malformed channel must not shadow the existing keys and then be
    // silently filtered out by the sidecar merge.
    if let Some(sidecar) = &asset.model.material_tracks {
        for (animation, bones) in entries(&sidecar["animations"]) {
            for (bone, keys) in entries(bones) {
                if !keys.is_array()
                    || array(keys)
                        .any(|k| channel(k).is_some_and(|c| c.is_material()) && !material_key(k))
                {
                    return Err(CompileError::new("ember.invalid_material", bone).source(
                        string(&asset.spec["materialTracks"]),
                        &ptr(&ptr("/animations", animation), bone),
                    ));
                }
            }
        }
    }
    let mut doc = asset.model.standalone()?;
    let mut metadata = rig::prepare(ctx, asset, &mut doc, warnings)?;
    rewrite(asset.model, &mut doc)?;
    companions(ctx, asset, &mut doc)?;
    metadata["animations"] = json!(asset.model.animations);
    metadata["actions"] = asset.spec["actions"].clone();
    metadata["pbr"] = json!(asset.model.pbr);
    metadata["materials"] = json!(asset.model.materials);
    Ok((doc, metadata))
}
