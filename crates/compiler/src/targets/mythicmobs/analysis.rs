use super::*;
use std::collections::BTreeSet;
macro_rules! features {
    ($($id:literal : $level:ident, $desc:literal;)+) => { &[$(FeatureSpec{id:concat!("mm.",$id),level:CapabilityLevel::$level,target:TargetId::MythicMobs,summary:$desc},)+] };
}
pub(super) const FEATURES: &[FeatureSpec] = features! {
    "native":Exact,"Native mob, condition, effect, boss bar or item";
    "meta":Baked,"Generated metaskill, cooldown, resources, aura or callback";
    "brain":Baked,"One ordered BrainTick with per-cast guard";
    "damage_vanilla_formula":Approximate,"Vanilla mitigation and immunity affect damage";
    "heal_modifier_scope":Approximate,"Healing modifiers only affect generated skills";
    "shield_fifo":Approximate,"Vanilla absorption rounds to hearts and shares one pool";
    "area_3d_distance":Approximate,"3D centers instead of horizontal distance to actor edges";
    "area_sector_snapshot":Approximate,"Cone follows current facing";
    "area_rect_as_line":Approximate,"Line uses a capsule and the current aim";
    "area_affects_faction":Approximate,"Players and mobs approximate team membership";
    "phase_scope_cancel":Approximate,"Stance gates callbacks but cannot remove in-flight visuals";
    "projectile_physics":Approximate,"Homing missile collision rather than fixed arrival";
    "move_velocity_impulse":Approximate,"Velocity cannot guarantee displacement";
    "effect_interrupt":Unsupported,"No shared player cast or lockout state";
    "player_resource":Unsupported,"No custom resource pool on players";
    "player_threat":Unsupported,"Players have no threat table";
    "status_stack_power":Approximate,"Static damage modifiers cannot exponentiate per stack";
    "status_damage_dealt":Approximate,"Strength and weakness are discrete and do not modify external skills";
    "status_move_speed":Approximate,"Discrete vanilla speed or slowness";
    "status_cc_semantics":Approximate,"Crowd control only gates exported skills and approximates player control";
    "cast_pipeline":Approximate,"Busy aura cannot reproduce exact interrupt or release checks";
    "ability_charge":Unsupported,"Omit charge stage, keeping base effects";
    "range_3d":Approximate,"3D target distance and line of sight";
    "threat_model":Approximate,"MM maintains its own threat table";
    "ai_vanilla_pathing":Approximate,"Vanilla navigation instead of arena positioning";
    "brain_dodge":Unsupported,"No telegraph avoidance";
    "brain_spread":Unsupported,"No allied separation steering";
    "external_ai_policy":Unsupported,"External policies are offline only";
    "selector":Approximate,"MM focus, radius, role and sorting approximate arena actors";
    "selector_casting_enemy":Unsupported,"Cannot observe enemy casting, omit rule";
    "selector_role":Unsupported,"No statically resolved target, omit rule";
    "condition_target_casting":Unsupported,"Cannot observe enemy casting, omit rule";
    "condition_allies_below":Unsupported,"Cannot count allies by HP, omit rule";
    "condition_world":Approximate,"Radius, age, summons or variable range depend on world state";
    "drop_attribution":Approximate,"Ground drops do not enforce contributor or inventory ownership";
    "drop_metadata":Unsupported,"Item components require a separate item definition";
    "model":Unsupported,"No selected model provider, use vanilla entity";
    "animation_fallback":Approximate,"Use the caster model action for a missing named stage animation";
    "animation":Unsupported,"No animation hook for this model or cast stage";
    "model_fx":Approximate,"One independent ME carrier per trigger at the actor position, fixed until expiry or owner death. No following, phase cancellation or interrupt cleanup";
    "model_fx_unsupported":Unsupported,"Cannot bind this model FX to a one-shot actor carrier";
    "fx":Unsupported,"Requires a model or scene playback bridge";
    "fx_binding":Approximate,"Vanilla effects use the mechanic target and immediate timing";
    "unmapped":Unsupported,"Source MM extensions were preserved only as diagnostics";
    "unknown":Unsupported,"Unrecognized track cannot be exported";
};

fn uses_hit_fallback(e: &Value) -> bool {
    e["type"] == "damage" && e.get("fx").is_none() || array(&e["effects"]).any(uses_hit_fallback)
}

pub(super) fn analyze(ctx: &CompileContext) -> TargetAnalysis {
    let mut a = TargetAnalysis::default();
    model_fx::validate(ctx, &mut a);
    let combat = json!({"combat":ctx.project.combat});
    let closure = &ctx.frontend.mob_closure;
    if closure.mobs.is_empty() {
        a.errors
            .push(CompileError::new("nothing_to_export", "no selected mobs"));
    }
    if !identifier(prefix(ctx)) {
        a.errors
            .push(CompileError::new("invalid_value", "invalid MM prefix"));
    }
    for group in [
        &closure.mobs,
        &closure.skills,
        &closure.drops,
        &closure.statuses,
    ] {
        let mut names = BTreeSet::new();
        for id in group {
            if !names.insert(key(id)) {
                a.errors.push(CompileError::new("resource_conflict", id));
            }
        }
    }
    for id in &closure.mobs {
        if !ctx.project.combat.mobs.iter().any(|m| &m.id == id) {
            a.errors.push(CompileError::new("unknown_mob_ref", id));
        }
    }
    let has_status = |modifier: &str| {
        ctx.project.combat.statuses.iter().any(|s| {
            closure.statuses.contains(&s.id)
                && s.fields
                    .get("modifiers")
                    .is_some_and(|m| m.get(modifier).is_some())
        })
    };
    let no_model = ctx.plan.model_hook == ModelHookStrategy::VanillaBase;
    let multi =
        ctx.project.combat.mobs.iter().any(|m| {
            closure.mobs.contains(&m.id) && m.phases.as_ref().is_some_and(|p| p.len() > 1)
        });
    for t in ctx.tracks {
        let v = combat.pointer(&t.logical).unwrap_or(&Value::Null);
        let root = combat
            .pointer(&t.logical.split('/').take(4).collect::<Vec<_>>().join("/"))
            .unwrap_or(&Value::Null);
        let mut features = vec![];
        let mut add = |f: &str| features.push(format!("mm.{f}"));
        if v.get("anim").is_some() {
            match ctx.plan.model_hook {
                ModelHookStrategy::ModelEngine => hooks::analyze(ctx, &combat, t, v, &mut add),
                ModelHookStrategy::EmberEngine => {
                    if hooks::missing_ember_animation(ctx, t, v) {
                        add("animation");
                        a.warnings.push(json!({"code":"ember.unbound_animation","file":t.file,"pointer":t.pointer,"anim":v["anim"]}));
                    }
                }
                ModelHookStrategy::VanillaBase => add("animation"),
            }
        }
        match t.asset_kind.as_str() {
            "mob" => {
                if v["model"].is_string() && no_model || v.get("x-mm-model").is_some() {
                    add("model");
                }
                if number(&v["moveSpeed"], 4.) > 0. {
                    add("ai_vanilla_pathing");
                }
                let mut names = BTreeSet::new();
                let mut previous = 1.;
                for (index, phase) in array(&v["phases"]).enumerate() {
                    if !names.insert(key(string(&phase["id"]))) {
                        a.errors.push(
                            CompileError::new("resource_conflict", "phase name collision").at(t),
                        );
                    }
                    let hp = phase["hpBelow"].as_f64();
                    if index == 0 && hp.is_some() || index > 0 && hp.is_none_or(|h| h >= previous) {
                        a.errors.push(
                            CompileError::new("invalid_value", "invalid phase threshold").at(t),
                        );
                    }
                    previous = hp.unwrap_or(1.);
                }
                if number(&v["threatMult"], 1.) != 1. {
                    add("threat_model");
                }
                if v["brain"].is_null() {
                    add("brain_dodge");
                }
                if array(
                    ctx.project
                        .manifest
                        .fields
                        .get("x-mm-unmapped")
                        .unwrap_or(&Value::Null),
                )
                .next()
                .is_some()
                {
                    add("unmapped");
                }
                if v["vanillaBase"]["entityType"]
                    .as_str()
                    .is_some_and(|s| !s.starts_with("minecraft:") || !identifier(&s[10..]))
                {
                    a.errors.push(
                        CompileError::new("invalid_value", "expected vanilla entity type").at(t),
                    );
                }
                for (k, _) in entries(&v["resources"]) {
                    if !identifier(&key(k)) {
                        a.errors
                            .push(CompileError::new("invalid_value", "invalid resource id").at(t));
                    }
                }
            }
            "brain" => {
                add("brain");
                if v["focus"] == "threat" {
                    add("threat_model");
                }
                if matches!(v["focus"].as_str(), Some("lowestHp" | "farthest")) {
                    add("selector");
                }
                if v["dodge"] != false && v["policy"] != "idle" {
                    add("brain_dodge");
                }
                if number(&v["spread"], 0.) > 0. {
                    add("brain_spread");
                }
                if v.get("x-policy").is_some() {
                    add("external_ai_policy");
                }
            }
            "rule" => {
                let sel = v["target"].as_str().unwrap_or("focus");
                if v["when"].get("targetCasting").is_some() {
                    add("condition_target_casting");
                }
                if v["when"].get("alliesBelow").is_some() {
                    add("condition_allies_below");
                }
                if sel == "castingEnemy" {
                    add("selector_casting_enemy");
                } else if !available_selector(ctx, sel) {
                    add("selector_role");
                } else if !matches!(sel, "self" | "selfPoint") {
                    add("selector");
                }
            }
            "when" => {
                if entries(&v["resourceAbove"]).any(|(k, _)| !identifier(&key(k))) {
                    a.errors
                        .push(CompileError::new("invalid_value", "invalid resource id").at(t));
                }
                if v.get("targetCasting").is_some() {
                    add("condition_target_casting");
                }
                if v.get("alliesBelow").is_some() {
                    add("condition_allies_below");
                }
                if ["summonsBelow", "enemiesNear", "resourceAbove", "afterTick"]
                    .iter()
                    .any(|k| v.get(k).is_some())
                {
                    add("condition_world");
                }
            }
            "skill" => {
                add("meta");
                if v.get("charge").is_some() {
                    add("ability_charge");
                }
                for (name, _) in entries(&v["cost"]) {
                    if !identifier(&key(name)) {
                        a.errors
                            .push(CompileError::new("invalid_value", "invalid resource id").at(t));
                    }
                }
                if ticks(&v["windupTicks"]) + ticks(&v["recoveryTicks"]) > 0 {
                    add("cast_pipeline");
                }
                if matches!(string(&v["target"]), "enemy" | "ally" | "point")
                    || v["requiresSight"] == true
                {
                    add("range_3d");
                }
            }
            "phase" => {
                if v.get("hpBelow").is_some() {
                    add("phase_scope_cancel");
                }
            }
            "effect" => match string(&v["type"]) {
                "damage" => {
                    if root["damageProfile"]["kind"] != "true"
                        || root["damageProfile"]["ignoreShield"] == false
                        || root["damageProfile"]["preventImmunity"] == false
                        || has_status("damageDealt")
                        || has_status("damageTaken")
                    {
                        add("damage_vanilla_formula");
                    }
                }
                "heal" => {
                    if has_status("healingTaken") {
                        add("heal_modifier_scope");
                    }
                }
                "area" => {
                    add("area_3d_distance");
                    add("area_affects_faction");
                    if v["shape"] == "sector" && (ticks(&v["warnTicks"]) > 0 || v["at"] != "caster")
                    {
                        add("area_sector_snapshot");
                    }
                    if v["shape"] == "rect" {
                        add("area_rect_as_line");
                    }
                    if multi && ticks(&v["warnTicks"]) > 0 {
                        add("phase_scope_cancel");
                    }
                }
                "shield" => add("shield_fifo"),
                "move" => add("move_velocity_impulse"),
                "interrupt" => add("effect_interrupt"),
                "projectile" => add("projectile_physics"),
                "delay" | "repeat" => add(if multi { "phase_scope_cancel" } else { "meta" }),
                "resource" => add(if v["on"] == "caster" {
                    "meta"
                } else {
                    "player_resource"
                }),
                "threat" => {
                    if v["on"] != "caster" {
                        add("player_threat");
                    }
                }
                "status" | "spawn" => add("meta"),
                "cleanse" | "cue" => (),
                _ => add("unknown"),
            },
            "fx_ref" => {
                let spec = fx(ctx, v);
                let parent = t
                    .logical
                    .strip_suffix("/fx")
                    .and_then(|p| combat.pointer(p));
                if parent.is_some_and(|v| v["type"] == "interrupt") {
                    // The omitted effect never fires, including any attached
                    // presentation. Do not ask to approximate an absent FX.
                    add("effect_interrupt");
                } else if spec["kind"] == "model" && model_fx::enabled(ctx.project, ctx.plan) {
                    match model_fx::binding(
                        ctx.project,
                        ctx.frontend,
                        v,
                        model_fx::slot(&combat, t),
                    ) {
                        Ok(_) => add("model_fx"),
                        Err(reason) => {
                            add("model_fx_unsupported");
                            a.warnings.push(json!({"code":"mm.model_fx_unsupported","file":t.file,"pointer":t.pointer,"reason":reason}));
                        }
                    }
                } else if spec["kind"] != "vanilla"
                    || t.logical.ends_with("/interrupt")
                    || t.logical.ends_with("/charge")
                    || t.logical.ends_with("/fx/hit") && !uses_hit_fallback(root)
                {
                    add("fx");
                } else if v.is_object()
                    || ["anchor", "timeoutTicks", "cooldownTicks", "channel"]
                        .iter()
                        .any(|k| spec.get(k).is_some())
                    || array(&spec["particles"]).any(|p| p["spread"][0] != p["spread"][2])
                {
                    add("fx_binding");
                }
            }
            "drop" => {
                if v["delivery"] == "inventory"
                    || v["attribution"] != "killer"
                    || number(&v["minDamageRatio"], 0.) > 0.
                {
                    add("drop_attribution");
                }
            }
            "drop_entry" => {
                if entries(&v["item"]).any(|(k, _)| !matches!(k.as_str(), "amount" | "material"))
                    || !string(&v["item"]["material"]).starts_with("minecraft:")
                {
                    add("drop_metadata");
                }
            }
            "modifiers" => {
                for (k, f) in [
                    ("moveSpeed", "status_move_speed"),
                    ("healingTaken", "heal_modifier_scope"),
                    ("damageDealt", "status_damage_dealt"),
                    ("damageTaken", "status_stack_power"),
                ] {
                    if v.get(k).is_some() {
                        add(f);
                    }
                }
            }
            "flags" => {
                if array(v).any(|flag| flag != "invulnerable") {
                    add("status_cc_semantics");
                }
            }
            "status" | "ability_ref" | "hooks" => add("meta"),
            "damageProfile" if v["kind"] == "true" && v["ignoreArmor"] == false => {
                add("meta");
                a.warnings.push(
                    json!({"code":"true_damage_forces_ignore_armor","file":t.file,
                    "pointer":format!("{}/ignoreArmor",t.pointer),"effective":true}),
                );
            }
            "damageProfile" | "bossBar" => (),
            _ => add("unknown"),
        }
        if features.is_empty() {
            features.push("mm.native".to_owned());
        }
        features.sort();
        features.dedup();
        a.dispositions.push(TrackDisposition {
            track: t.clone(),
            features,
            decision: Decision::Blocked,
            reason: None,
        });
    }
    a
}
