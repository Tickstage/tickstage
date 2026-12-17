//! A one-shot skill presentation, not a general scene player. Keep the
//! reachability, approval and YAML paths on the same binding rules.
use super::*;
use tickstage_project::MANIFEST;

pub(super) const OPTION: &str = "x-model-fx";

pub(super) fn enabled(ir: &ProjectIR, plan: &CompilePlan) -> bool {
    plan.model_hook == ModelHookStrategy::ModelEngine
        && TargetId::MythicMobs.config(ir)[OPTION] == true
}

fn id(r: &Value) -> &str {
    r.as_str().unwrap_or_else(|| string(&r["ref"]))
}

pub(super) fn slot<'a>(combat: &'a Value, t: &'a Track) -> &'a str {
    if let Some(p) = t.logical.strip_suffix("/fx") {
        return string(&combat.pointer(p).unwrap_or(&Value::Null)["type"]);
    }
    t.logical.rsplit('/').next().unwrap_or_default()
}

pub(super) fn binding(
    ir: &ProjectIR,
    front: &SharedFrontend,
    r: &Value,
    slot: &str,
) -> std::result::Result<f64, &'static str> {
    if !matches!(slot, "cast" | "release" | "cue") {
        return Err("expected skill cast, release or cue");
    }
    let spec = &ir.manifest.fields["fx"][id(r)];
    if !spec["director"].is_null() {
        return Err("director events cannot be replayed by a one-shot carrier");
    }
    let get = |key: &str| {
        r.get(key)
            .or_else(|| spec["anchor"].get(key))
            .unwrap_or(&spec[key])
    };
    if get("at")
        .as_str()
        .unwrap_or(if slot == "cue" { "point" } else { "actor" })
        != "actor"
        || get("followYaw") == true
    {
        return Err("requires actor position without followYaw");
    }
    if !get("on").is_null()
        || !get("timeoutTicks").is_null()
        || !get("channel").is_null()
        || ticks(get("cooldownTicks")) != 0
    {
        return Err("event filters, timeout, channel and cooldown are not supported");
    }
    let play = &spec["play"][0];
    if array(&spec["play"]).count() != 1
        || play["mode"] != "once"
        || number(&play["startTick"], 0.) != 0.
        || !play["stopTick"].is_null()
        || number(&play["speed"], 1.) != 1.
        || number(&play["weight"], 1.) != 1.
        || !(1..=i32::MAX as u64).contains(&ticks(&spec["durationTicks"]))
    {
        return Err("requires one once clip at tick zero, unit speed and weight, and a positive 32-bit lifetime");
    }
    let clip = string(&play["animation"]);
    if !front
        .fx
        .get(id(r))
        .and_then(|f| f.models.get(&0))
        .is_some_and(|m| m.animations.contains(clip))
    {
        return Err("requested clip is missing from the effect blueprint");
    }
    Ok(number(get("yOffset"), 0.))
}

// Generate separate IDs even if the same bbmodel is an actor too: FX scale
// and default orientation belong to the effect, not the actor registration.
pub(crate) fn selected(
    ir: &ProjectIR,
    plan: &CompilePlan,
    front: &SharedFrontend,
) -> BTreeMap<String, String> {
    let mut selected = BTreeMap::new();
    if enabled(ir, plan) {
        let combat = json!({"combat":ir.combat});
        for t in front
            .scope(TargetId::MythicMobs)
            .iter()
            .filter(|t| t.asset_kind == "fx_ref")
        {
            let r = combat.pointer(&t.logical).unwrap_or(&Value::Null);
            let key = id(r);
            if ir
                .manifest
                .fields
                .get("fx")
                .is_some_and(|f| f[key]["kind"] == "model")
                && binding(ir, front, r, slot(&combat, t)).is_ok()
            {
                selected.insert(key.to_owned(), format!("tsfx_{}", resource_key(key)));
            }
        }
    }
    selected
}

pub(super) fn validate(ctx: &CompileContext, a: &mut TargetAnalysis) {
    if ctx.config.get(OPTION).is_some_and(|v| !v.is_boolean()) {
        a.errors.push(
            CompileError::new("invalid_value", "x-model-fx must be boolean")
                .source(MANIFEST, "/targets/mythicMobs/x-model-fx"),
        );
    }
}

fn carrier(ctx: &CompileContext, key: &str) -> String {
    format!("{}Fx_{}", prefix(ctx), resource_key(key))
}

pub(super) fn summon(ctx: &CompileContext, r: &Value, slot: &str) -> Option<String> {
    let key = id(r);
    ctx.frontend.me_fx.get(key)?;
    let y = binding(ctx.project, ctx.frontend, r, slot).ok()?;
    let name = carrier(ctx, key);
    Some(format!("summon{{type={name};a=1;r=0;yr=0;os=true;summonerIsParent=true}} @SelfLocation{{yOffset={y}}}"))
}

pub(super) fn emit(
    ctx: &CompileContext,
    mut write: impl FnMut(&str, &str, Value) -> Result<()>,
) -> Result<Value> {
    let mut report = json!({});
    for (key, mid) in &ctx.frontend.me_fx {
        let name = carrier(ctx, key);
        let expire = format!("{name}_Expire");
        let spec = &ctx.project.manifest.fields["fx"][key];
        let clip = string(&spec["play"][0]["animation"]);
        let life = ticks(&spec["durationTicks"]);
        let mut lines = vec![format!("model{{mid={mid};i=true;h=false}} @self ~onSpawn")];
        for part in crate::targets::modelengine::hidden_parts(&ctx.frontend.fx[key].models[&0]) {
            lines.push(format!(
                "partvisibility{{mid={mid};pid={part};v=false;child=true}} @self ~onSpawn"
            ));
        }
        lines.push(format!(
            "state{{mid={mid};s={clip};loop=ONCE}} @self ~onSpawn"
        ));
        lines.push(format!("skill{{s={expire}}} @self ~onSpawn"));
        // Marker armor stands suppress ME rendering. Let ME hide only the
        // base and keep its model hitbox disabled. Each timer owns one stand.
        write(
            "Mobs",
            &name,
            json!({(&name):{"Type":"ARMOR_STAND","Options":{
            "NoGravity":true,"NoAI":true,"Silent":true,"Invincible":true,
            "Collidable":false,"PreventOtherDrops":true},"Skills":lines}}),
        )?;
        write(
            "Skills",
            &expire,
            json!({(&expire):{"Skills":[format!("delay {life}"),"remove @self"]}}),
        )?;
        report[key] = json!({"carrier":name,"model":mid,"animation":clip,"durationTicks":life,
            "anchor":"actor_snapshot","cleanup":["expiry","owner_death"],"cancelOnInterrupt":false});
    }
    Ok(report)
}
