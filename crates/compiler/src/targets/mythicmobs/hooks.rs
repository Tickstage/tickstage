//! Model hook boundary. Provider targets own asset ids and the Ember
//! animation bridge. Never set Options.Invisible on the underlying entity.
use super::*;
pub(super) fn spawn(strategy: ModelHookStrategy, model: &str, scale: f64) -> Option<String> {
    match strategy {
        ModelHookStrategy::VanillaBase => None,
        ModelHookStrategy::ModelEngine => {
            Some(format!("model{{mid={model};i=true;h=true}} @self ~onSpawn"))
        }
        ModelHookStrategy::EmberEngine => {
            let size = if scale == 1.0 {
                String::new()
            } else {
                format!(";scale={scale}")
            };
            Some(format!(
                "embermodel{{mid={model};i=true{size}}} @self ~onSpawn"
            ))
        }
    }
}
pub(super) fn animation(strategy: ModelHookStrategy, model: &str, slot: &str) -> Option<String> {
    match strategy {
        ModelHookStrategy::ModelEngine if identifier(slot) => {
            Some(format!("state{{mid={model};s={slot};loop=ONCE}} @self"))
        }
        ModelHookStrategy::EmberEngine if identifier(&key(slot)) => {
            Some(format!("emberstate{{mid={model};s={slot}}} @self"))
        }
        _ => None,
    }
}

// Use the same resolution in analysis and emission. In particular, never
// generate a state just because a skill's symbolic cue looks like a clip name.
pub(super) fn bound_animation(ctx: &CompileContext, model: &str, slot: &str) -> Option<String> {
    let strategy = ctx.plan.model_hook;
    if strategy != ModelHookStrategy::EmberEngine {
        return animation(strategy, model, slot);
    }
    let asset = ctx.frontend.models.get(model)?;
    let action = &ctx.project.manifest.fields["models"][model]["actions"][slot];
    let clip = action
        .as_str()
        .or_else(|| action["anim"].as_str())
        .unwrap_or(slot);
    if !asset.animations.contains(clip) {
        return None;
    }
    animation(strategy, model, clip)
}

pub(super) fn target_cue(ctx: &CompileContext, effect: &Value) -> bool {
    ctx.plan.model_hook == ModelHookStrategy::EmberEngine
        && effect["type"] == "cue"
        && effect["on"] != "caster"
}

pub(super) fn missing_ember_animation(ctx: &CompileContext, t: &Track, node: &Value) -> bool {
    // The model attached to a skill target is not statically known.
    if target_cue(ctx, node) {
        return true;
    }
    let anim = &node["anim"];
    if entries(anim).any(|(k, _)| !matches!(k.as_str(), "cast" | "release" | "hit")) {
        return true;
    }
    let mut found = false;
    for mob in &ctx.project.combat.mobs {
        if !ctx.frontend.mob_closure.mobs.contains(&mob.id) {
            continue;
        }
        let applies = if t.logical.starts_with("/combat/mobs/") {
            mob.id == t.asset_id
        } else if t.logical.starts_with("/combat/skills/") {
            mob.abilities.iter().flatten().any(|a| a == &t.asset_id)
                || mob
                    .phases
                    .iter()
                    .flatten()
                    .any(|p| array(&p["abilities"]).any(|id| id == &t.asset_id))
        } else {
            MobClosure::collect(ctx.project, std::iter::once(mob.id.clone()))
                .statuses
                .contains(&t.asset_id)
        };
        if !applies {
            continue;
        }
        found = true;
        let Some(model) = &mob.model else {
            return true;
        };
        if anim
            .as_str()
            .into_iter()
            .chain(entries(anim).map(|(_, v)| string(v)))
            .any(|slot| bound_animation(ctx, model, slot).is_none())
        {
            return true;
        }
    }
    !found
}

#[test]
fn providers_are_mutually_exclusive_and_vanilla_never_emits_hooks() {
    use ModelHookStrategy::*;
    assert!(spawn(VanillaBase, "lantern", 1.0).is_none());
    assert!(animation(VanillaBase, "lantern", "cast").is_none());
    assert_eq!(
        spawn(ModelEngine, "lantern", 1.0).unwrap(),
        "model{mid=lantern;i=true;h=true} @self ~onSpawn"
    );
    assert_eq!(
        animation(ModelEngine, "lantern", "cast").unwrap(),
        "state{mid=lantern;s=cast;loop=ONCE} @self"
    );
    assert_eq!(
        spawn(EmberEngine, "lantern", 1.0).unwrap(),
        "embermodel{mid=lantern;i=true} @self ~onSpawn"
    );
    assert_eq!(
        animation(EmberEngine, "lantern", "cast").unwrap(),
        "emberstate{mid=lantern;s=cast} @self"
    );
    assert!(animation(EmberEngine, "lantern", "cast;other=true").is_none());
}

// Resolve against the same prepared models as the blueprint backend. Include
// phase-only abilities and shared skills, which can have different casters.
pub(super) fn analyze(
    ctx: &CompileContext,
    combat: &Value,
    t: &Track,
    v: &Value,
    add: &mut impl FnMut(&str),
) {
    fn has_damage(node: &Value) -> bool {
        node["type"] == "damage" || array(&node["effects"]).any(has_damage)
    }
    let mut check = |model: Option<&str>, requested: &str, stage: &str| match model
        .and_then(|id| crate::targets::modelengine::resolve(ctx, id, requested, stage))
    {
        Some((_, true)) => add("animation_fallback"),
        Some(_) => (),
        None => add("animation"),
    };
    for m in array(&combat["combat"]["mobs"])
        .filter(|m| ctx.frontend.mob_closure.mobs.contains(string(&m["id"])))
    {
        let applies = if t.logical.starts_with("/combat/skills/") {
            array(&m["abilities"])
                .chain(array(&m["phases"]).flat_map(|p| array(&p["abilities"])))
                .any(|id| id == &t.asset_id)
        } else {
            m["id"] == t.asset_id
        };
        if !applies {
            continue;
        }
        let model = m["model"].as_str();
        if let Some(name) = v["anim"].as_str() {
            check(
                model,
                name,
                if t.asset_kind == "phase" {
                    "transition"
                } else {
                    ""
                },
            );
        }
        for (stage, name) in entries(&v["anim"]) {
            if matches!(stage.as_str(), "cast" | "release") || stage == "hit" && has_damage(v) {
                check(model, string(name), stage);
            } else {
                check(None, "", "");
            }
        }
    }
}

pub(super) fn state(
    ctx: &CompileContext,
    model: &str,
    anim: &Value,
    stage: &str,
    duration: u64,
) -> Option<String> {
    if ctx.plan.model_hook != ModelHookStrategy::ModelEngine {
        return bound_animation(ctx, model, anim.as_str()?);
    }
    // A hit clip is opt-in: status ticks and plain damage must not gain
    // an animation just because the model happens to contain "hit".
    if anim.is_null() && (stage == "hit" || matches!(stage, "transition" | "cast") && duration == 0)
    {
        return None;
    }
    let (name, _) = crate::targets::modelengine::resolve(ctx, model, string(anim), stage)?;
    let m = &ctx.frontend.models[model];
    let actions = &ctx.project.manifest.fields["models"][model]["actions"];
    let action = actions.get(string(anim)).unwrap_or(&actions[stage]);
    let mut speed = String::new();
    if duration > 0
        && (action["mode"] == "progress" || (stage == "cast" && action.get("mode").is_none()))
    {
        let clip = &m.model.animations[m.model.animation_index(&name)?];
        if clip.length > 0. {
            speed = format!(";speed={}", clip.length as f64 * 20. / duration as f64);
        }
    }
    // Explicit action modes take precedence. Otherwise play a transient
    // skill once, even when the source clip holds its last frame offline.
    let mode = match string(&action["mode"]) {
        "hold" => "HOLD",
        "loop" => "LOOP",
        _ if speed.is_empty() && identifier(&name) => {
            return animation(ctx.plan.model_hook, model, &name);
        }
        _ => "ONCE",
    };
    Some(format!(
        "state{{mid={model};s={name};loop={mode}{speed}}} @self"
    ))
}

pub(super) fn visibility(ctx: &CompileContext, model: &str) -> Vec<String> {
    if ctx.plan.model_hook != ModelHookStrategy::ModelEngine {
        return vec![];
    }
    crate::targets::modelengine::hidden_parts(&ctx.frontend.models[model])
        .into_iter()
        .map(|part| {
            format!("partvisibility{{mid={model};pid={part};v=false;child=true}} @self ~onSpawn")
        })
        .collect()
}
