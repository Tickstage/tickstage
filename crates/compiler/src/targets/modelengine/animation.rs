use super::*;
use studio_model::LoopMode;

const DEFAULTS: [(&str, &str); 3] = [("idle", "idle"), ("move", "walk"), ("dead", "death")];

fn actions_for<'a>(m: &'a PreparedModel, spec: &'a Value, slot: &str) -> Option<&'a str> {
    let binding = &spec["actions"][slot];
    binding
        .as_str()
        .or(binding["anim"].as_str())
        .or_else(|| m.animations.get(slot).map(String::as_str))
        .or_else(|| {
            DEFAULTS
                .iter()
                .find(|(action, _)| *action == slot)
                .and_then(|(_, alias)| m.animations.get(*alias))
                .map(String::as_str)
        })
}
pub(super) fn actions(m: &PreparedModel, spec: &Value) -> Value {
    let mut map = json!({});
    for slot in studio_actor_pack::compile::ACTIONS {
        if let Some(name) = actions_for(m, spec, slot) {
            map[slot] = json!(name);
        }
    }
    map
}

// Used by both capability analysis and YAML emission. Never fabricate a state
// name from a combat cue. A missing clip can only fall back to its own stage.
pub(crate) fn resolve(
    ctx: &CompileContext,
    model: &str,
    requested: &str,
    stage: &str,
) -> Option<(String, bool)> {
    let m = ctx.frontend.models.get(model)?;
    let spec = &ctx.project.manifest.fields["models"][model];
    if !requested.is_empty() {
        if let Some(name) = actions_for(m, spec, requested) {
            return Some((name.into(), false));
        }
    }
    actions_for(m, spec, stage).map(|s| (s.into(), !requested.is_empty()))
}

pub(super) fn validate(m: &PreparedModel, spec: &Value, a: &mut TargetAnalysis) -> Result<()> {
    let mut names = BTreeSet::new();
    for (i, clip) in m.model.animations.iter().enumerate() {
        if !valid_name(&clip.name) || !names.insert(&clip.name) {
            return Err(CompileError::new(
                "invalid_animation_name",
                format!("expected unique lowercase animation name: {}", clip.name),
            )
            .source(&m.file, &format!("/animations/{i}/name")));
        }
        let mut seen = BTreeSet::new();
        for (id, track) in entries(&m.original["animations"][i]["animators"]) {
            if bone(m, id, track).is_some_and(|b| !seen.insert(b)) {
                return Err(CompileError::new(
                    "resource_conflict",
                    "multiple animators target one bone",
                )
                .source(&m.file, &format!("/animations/{i}/animators")));
            }
        }
    }
    for (slot, alias) in DEFAULTS {
        if let Some(binding) = actions_for(m, spec, slot) {
            if alias != binding && m.animations.contains(alias) {
                return Err(CompileError::new(
                    "resource_conflict",
                    format!("{slot} binding would overwrite {alias}"),
                )
                .source(&m.file, "/animations"));
            }
        } else {
            a.warnings.push(json!({"code":"missing_default_animation","name":alias,"file":m.file,"pointer":"/animations"}));
        }
    }
    Ok(())
}
pub(super) fn bone(m: &PreparedModel, id: &str, t: &Value) -> Option<usize> {
    if id == "effects" || !matches!(string(&t["type"]), "" | "bone" | "group") {
        return None;
    }
    m.model
        .bones
        .iter()
        .position(|b| !id.is_empty() && b.uuid == id)
        .or_else(|| m.model.bone_index(string(&t["name"])))
        .filter(|&i| m.model.bones[i].name != "hitbox")
}

// studio-model accepts both JSON numbers and trimmed decimal strings.
// Reuse the same interpretation when classifying and emitting a key.
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| (*n as f32).is_finite())
}

pub(super) fn key_time(k: &Value) -> Option<f64> {
    k.get("time").map_or(Some(0.), number).filter(|t| *t >= 0.)
}

const PLAYBACK: [(&str, f64); 3] = [
    ("start_delay", 0.),
    ("loop_delay", 0.),
    ("blend_weight", 1.),
];

pub(super) fn playback_override(clip: &Value) -> bool {
    PLAYBACK.iter().any(|&(key, default)| {
        let value = &clip[key];
        !value.is_null()
            && !value.as_str().is_some_and(|s| s.trim().is_empty())
            && number(value) != Some(default)
    })
}

fn frame(k: &Value, tr: Transform) -> Option<Value> {
    let interpolation = match key_feature(k) {
        "me.animation" => k["interpolation"].as_str().unwrap_or("linear"),
        "me.bezier" => "linear",
        _ => return None,
    };
    let scale = k["channel"] == "scale";
    let mut points = vec![];
    for src in array(&k["data_points"]) {
        let mut point = json!({});
        for axis in ["x", "y", "z"] {
            let factor = if k["channel"] == "position" {
                tr.scale as f64
            } else {
                1.
            } * if tr.rotate && !scale && axis != "y" {
                -1.
            } else {
                1.
            };
            let mut v = &src[axis];
            if scale && v.is_null() {
                v = &src["x"];
            }
            point[axis] = if let Some(n) = number(v) {
                json!(n * factor)
            } else if let Some(expr) = v.as_str().filter(|s| !s.trim().is_empty()) {
                if factor == 1. {
                    json!(expr)
                } else {
                    json!(format!("{factor} * ({expr})"))
                }
            } else if scale {
                json!(1)
            } else {
                json!(0)
            };
        }
        points.push(point);
    }
    Some(json!({"channel":k["channel"],"time":key_time(k)?,
        "interpolation":interpolation,"data_points":points}))
}

pub(super) fn clips(m: &PreparedModel, spec: &Value, actions: &Value, tr: Transform) -> Value {
    let mut clips = vec![];
    for (i, src) in array(&m.original["animations"]).enumerate() {
        let Some(clip) = m.model.animations.get(i) else {
            continue;
        };
        let mut animators = json!({});
        for (id, t) in entries(&src["animators"]) {
            let Some(b) = bone(m, id, t) else { continue };
            let keys = array(&t["keyframes"])
                .filter_map(|k| frame(k, tr))
                .collect::<Vec<_>>();
            animators[uuid("bone", b)] =
                json!({"type":"bone","name":m.model.bones[b].name,"keyframes":keys});
        }
        let mode = match clip.loop_mode {
            LoopMode::Loop => "loop",
            LoopMode::Once => "once",
            LoopMode::Hold => "hold",
        };
        let mut value = json!({"name":clip.name,"uuid":uuid("clip",i),"length":clip.length,"loop":mode,
            "snapping":20,"override":src["override"]==true,"animators":animators});
        // Retain expressions as well as numbers, including on generated aliases.
        for (key, _) in PLAYBACK {
            if src[key].is_number() || src[key].is_string() {
                value[key] = src[key].clone();
            }
        }
        for (slot, alias) in DEFAULTS {
            if actions[slot] != clip.name {
                continue;
            }
            let default_mode = match string(&spec["actions"][slot]["mode"]) {
                explicit @ ("once" | "hold" | "loop") => explicit,
                _ if src.get("loop").is_some() => mode,
                _ if alias == "death" => "hold",
                _ => "loop",
            };
            if alias != clip.name {
                let mut copy = value.clone();
                copy["name"] = json!(alias);
                copy["uuid"] = json!(uuid(alias, i));
                copy["loop"] = json!(default_mode);
                clips.push(copy);
            } else {
                value["loop"] = json!(default_mode);
            }
        }
        clips.push(value);
    }
    json!(clips)
}
