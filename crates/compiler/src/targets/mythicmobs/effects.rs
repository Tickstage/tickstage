use super::{
    emit::{call, Generator},
    *,
};

impl Generator<'_> {
    pub(super) fn presentation(&self, r: &Value, anim: &Value, at: &str) -> Vec<String> {
        self.stage(r, anim, at, "", 0)
    }
    pub(super) fn stage(
        &self,
        r: &Value,
        anim: &Value,
        at: &str,
        stage: &str,
        duration: u64,
    ) -> Vec<String> {
        let mut lines = vec![];
        if let Some(model) = self.mob["model"].as_str() {
            if let Some(s) = hooks::state(self.ctx, model, anim, stage, duration) {
                lines.push(s);
            }
        }
        if r.is_null() {
            return lines;
        }
        let spec = fx(self.ctx, r);
        if spec["kind"] == "model" {
            lines.extend(model_fx::summon(self.ctx, r, stage));
            return lines;
        }
        if spec["kind"] != "vanilla" {
            return lines;
        }
        let at = match r["at"].as_str().or(spec["anchor"]["at"].as_str()) {
            Some("actor") => " @self",
            Some("point") => " @TargetLocation",
            Some("target") => "",
            _ => at,
        };
        for p in array(&spec["particles"]) {
            let name = string(&p["particle"]).trim_start_matches("minecraft:");
            let h = number(&p["spread"][0], 0.).max(number(&p["spread"][2], 0.));
            let v = number(&p["spread"][1], 0.);
            lines.push(format!(
                "particles{{p={name};amount={};hs={h};vs={v};speed={}}}{at}",
                p["count"],
                number(&p["speed"], 0.)
            ));
        }
        for s in array(&spec["sounds"]) {
            lines.push(format!(
                "sound{{s={};v={};p={}}}{at}",
                string(&s["sound"]).trim_start_matches("minecraft:"),
                number(&s["volume"], 1.),
                number(&s["pitch"], 1.)
            ));
        }
        lines
    }
    pub(super) fn resource(&self, id: &str, amount: impl std::fmt::Display, max: &Value) -> String {
        format!("setvariable{{var=caster.res_{id};type=FLOAT;value=\"min({max},max(0,<caster.var.res_{id}>+({amount})))\"}} @self")
    }
    fn area(&mut self, e: &Value, inner: Vec<String>) -> Vec<String> {
        let mut targets = vec![];
        if e["cover"] == true {
            targets.push("lineofsight true");
        }
        match string(&e["affects"]) {
            "all" => (),
            "allies" => targets.push("isplayer false"),
            _ => targets.push("isplayer true"),
        }
        let impact = self.sub("Hit", json!({"TargetConditions":targets,"Skills":inner}));
        let limit = e["maxTargets"]
            .as_u64()
            .map(|n| format!(";limit={n};sort=NEAREST"))
            .unwrap_or_default();
        let r = number(&e["radius"], 0.);
        let anchor = if e["at"] == "caster" {
            "@SelfLocation"
        } else {
            "@TargetLocation"
        };
        let selector = match string(&e["shape"]) {
            "ring" => format!(
                "@EntitiesInRing{{min={};max={r}{limit}}}",
                number(&e["innerRadius"], 0.)
            ),
            "sector" => format!(
                "@EntitiesInCone{{angle={};range={r}{limit}}}",
                number(&e["angleDeg"], 90.)
            ),
            "rect" => format!(
                "@EntitiesInLine{{r={};length={};fromorigin=true{limit}}}",
                number(&e["width"], 1.) / 2.,
                number(&e["length"], 1.)
            ),
            _ => format!("@ENO{{r={r}{limit}}}"),
        };
        let settle = self.sub(
            "Area",
            json!({"Skills":[format!("{} {selector}",call(&impact))]}),
        );
        let warn = ticks(&e["warnTicks"]);
        let mut visual = self.presentation(&e["fx"], &Value::Null, " @origin");
        if warn > 0 {
            if visual.is_empty() {
                visual.push(format!(
                    "particlering{{particle=flame;radius={r};points=24;amount=1}} @origin"
                ));
            }
            let draw = self.sub("Warn", json!({"Skills":visual}));
            vec![format!(
                "totem{{ch=1;md={warn};i=2;onTick={draw};onEnd={settle}}} {anchor}"
            )]
        } else {
            visual.push(call(&settle));
            let sub = self.sub("At", json!({"Skills":visual}));
            vec![format!("skill{{s={sub};origin=@target}} {anchor}")]
        }
    }
    fn status(&mut self, e: &Value, at: &str) -> Result<Vec<String>> {
        let id = string(&e["status"]);
        let status = self
            .ctx
            .project
            .combat
            .statuses
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| CompileError::new("unknown_status_ref", id))?;
        let s = json!(status);
        let name = format!("ts_{}", key(id));
        let mut lines = vec![];
        let mods = &s["modifiers"];
        if e["type"] == "cleanse" {
            lines.push(format!("auraremove{{aura={name}}}{at}"));
            for suffix in [
                "dt",
                "invulnerable",
                "stun",
                "silence",
                "root",
                "untargetable",
                "taunt",
            ] {
                lines.push(format!("auraremove{{aura={name}_{suffix}}}{at}"));
            }
            for flag in array(&s["flags"]) {
                lines.push(format!("auraremove{{aura=ts_{}}}{at}", string(flag)));
            }
            if mods.get("moveSpeed").is_some()
                || mods.get("damageDealt").is_some()
                || array(&s["flags"]).any(|f| f == "root")
            {
                lines.push(format!("potionclear{at}"));
            }
            return Ok(lines);
        }
        let d = e["durationTicks"]
            .as_u64()
            .unwrap_or(status.duration_ticks as u64);
        let max = s["maxStacks"].as_u64().unwrap_or(1);
        let mut aura = format!(
            "aura{{auraName={name};d={};maxStacks={max};refreshDuration=true",
            d.saturating_sub(1).max(1)
        );
        if array(&s["onTick"]).next().is_some() {
            let sub = format!("{}_Aura_{}", self.name, key(id));
            if !self.skills.contains_key(&sub) {
                // Reserve before expanding: an aura may refresh itself.
                self.skills.insert(sub.clone(), json!({}));
                let phase = std::mem::take(&mut self.phase);
                let mut body = self.effects(&s["onTick"], &s)?;
                // Snapshot once per pulse, before any delayed or re-targeted
                // descendant. A later pulse can see a different stack count.
                if max > 1 && !body.is_empty() {
                    let stacks = format!("<target.aura.{name}.stacks>");
                    body.insert(
                        0,
                        format!("setvariable{{var=skill.ts_stacks;type=INTEGER;value={stacks}}}"),
                    );
                }
                self.phase = phase;
                if body.is_empty() {
                    return Err(CompileError::new("nothing_to_export", &sub));
                }
                self.skills.insert(sub.clone(), json!({"Skills":body}));
            }
            aura.push_str(&format!(
                ";i={};onTick={sub}",
                s["tickEveryTicks"].as_u64().unwrap_or(20)
            ));
        }
        for _ in 0..e["stacks"].as_u64().unwrap_or(1).min(max) {
            lines.push(format!("{aura}}}{at}"));
        }
        if let Some(v) = mods.get("damageTaken") {
            lines.push(format!(
                "onDamaged{{auraName={name}_dt;damageMods=\"ALL {v}\";d={d}}}{at}"
            ));
        }
        for (k, pos, neg) in [
            ("moveSpeed", "SPEED", "SLOWNESS"),
            ("damageDealt", "STRENGTH", "WEAKNESS"),
        ] {
            if let Some(value) = mods[k].as_f64().filter(|v| *v != 1.) {
                let potion = if value > 1. { pos } else { neg };
                let level = (((value - 1.).abs() * 5.).round() - 1.).clamp(0., 254.);
                lines.push(format!("potion{{type={potion};d={d};level={level}}}{at}"));
            }
        }
        for flag in array(&s["flags"]).map(string) {
            match flag {
                "invulnerable" => lines.push(format!(
                    "onDamaged{{auraName={name}_invulnerable;d={d};cancelEvent=true}}{at}"
                )),
                "stun" => lines.push(format!("stun{{d={d}}}{at}")),
                "root" => lines.push(format!("potion{{type=SLOWNESS;d={d};level=10}}{at}")),
                "taunt" => lines.push(format!("threat{{mode=top}}{at}")),
                _ => (),
            }
            lines.push(format!("aura{{auraName=ts_{flag};d={d}}}{at}"));
        }
        if e.get("fx").is_none() {
            lines.extend(self.presentation(&s["fx"], &Value::Null, at));
        }
        Ok(lines)
    }

    pub(super) fn effects(&mut self, list: &Value, source: &Value) -> Result<Vec<String>> {
        let profile = &source["damageProfile"];
        let stacked = source["maxStacks"].as_u64().unwrap_or(1) > 1;
        let mut out = vec![];
        for e in array(list) {
            let kind = string(&e["type"]);
            let at = if e["on"] == "caster" { " @self" } else { "" };
            if !matches!(kind, "area" | "projectile" | "interrupt" | "damage") {
                let anim = if hooks::target_cue(self.ctx, e) {
                    &Value::Null
                } else {
                    &e["anim"]
                };
                out.extend(self.presentation(&e["fx"], anim, at));
                if kind == "cue" {
                    out.extend(model_fx::summon(self.ctx, &e["fx"], "cue"));
                }
            }
            match kind {
                "damage" | "heal" => {
                    let mut amount = e["amount"].to_string();
                    if stacked {
                        amount.push_str("*<skill.var.ts_stacks>");
                    }
                    let variance = number(&e["variance"], 0.);
                    if variance > 0. {
                        amount = format!("{amount}*(1+{variance}*(<random.float.0to1>*2-1))");
                    }
                    // Core multipliers compound per stack. Only generated
                    // mechanics can participate in this calculation.
                    let (modifier, scope) = if kind == "damage" {
                        ("damageDealt", "caster")
                    } else {
                        (
                            "healingTaken",
                            if e["on"] == "caster" {
                                "caster"
                            } else {
                                "target"
                            },
                        )
                    };
                    for status in &self.ctx.project.combat.statuses {
                        if !self.ctx.frontend.mob_closure.statuses.contains(&status.id) {
                            continue;
                        }
                        if let Some(mul) = status
                            .fields
                            .get("modifiers")
                            .and_then(|m| m[modifier].as_f64())
                            .filter(|m| *m != 1.)
                        {
                            amount = format!(
                                "({amount})*({mul}^<{scope}.aura.ts_{}.stacks>)",
                                key(&status.id)
                            );
                        }
                    }
                    let mut attrs = String::new();
                    if kind == "damage" {
                        let pure = profile["kind"] == "true";
                        for (k, p) in [
                            ("ia", "ignoreArmor"),
                            ("is", "ignoreShield"),
                            ("pi", "preventImmunity"),
                            ("pkb", "preventKnockback"),
                        ] {
                            attrs.push_str(&format!(
                                ";{k}={}",
                                (pure && k == "ia") || profile[p].as_bool().unwrap_or(pure)
                            ));
                        }
                        if pure {
                            attrs.push_str(";ie=true;ii=true;ir=true;ieff=true");
                        }
                        if profile["kind"] == "magic" {
                            attrs.push_str(";dc=MAGIC");
                        }
                    }
                    out.push(format!("{kind}{{a=\"{amount}\"{attrs}}}{at}"));
                    if kind == "damage" {
                        let fallback = if source.get("onTick").is_some() {
                            &source["fx"]
                        } else {
                            &source["fx"]["hit"]
                        };
                        out.extend(self.stage(
                            e.get("fx").unwrap_or(fallback),
                            &source["anim"]["hit"],
                            at,
                            "hit",
                            0,
                        ));
                    }
                }
                "shield" if stacked => {
                    let hp = format!("{}*<skill.var.ts_stacks>", e["amount"]);
                    let level = format!("max(0,min(254,ceil({hp}/4)-1))");
                    out.push(format!(
                        "potion{{type=ABSORPTION;level=\"{level}\";d={}}}{at}",
                        e["durationTicks"]
                    ));
                }
                "shield" => out.push(format!(
                    "potion{{type=ABSORPTION;level={};d={}}}{at}",
                    (number(&e["amount"], 1.) / 4.).ceil().clamp(1., 255.) - 1.,
                    e["durationTicks"]
                )),
                "status" | "cleanse" => out.extend(self.status(e, at)?),
                "delay" | "repeat" | "area" | "projectile" => {
                    let inner = self.effects(&e["effects"], source)?;
                    if inner.is_empty() {
                        continue;
                    }
                    if kind == "area" {
                        out.extend(self.area(e, inner));
                        continue;
                    }
                    let sub = self.sub("Effect", json!({"Skills":inner}));
                    match kind {
                        "delay" => {
                            let delay = self.sub(
                                "Delay",
                                json!({"Skills":[format!("delay {}",e["ticks"]),call(&sub)]}),
                            );
                            out.push(format!("skill{{s={delay};sync=false}}"));
                        }
                        "repeat" => out.push(format!(
                            "skill{{s={sub};repeat={};repeatInterval={}}}",
                            ticks(&e["count"]) - 1,
                            e["everyTicks"]
                        )),
                        _ => {
                            let draw = self.presentation(&e["fx"], &Value::Null, " @origin");
                            let on_tick = if draw.is_empty() {
                                String::new()
                            } else {
                                format!(";onTick={}", self.sub("Trail", json!({"Skills":draw})))
                            };
                            out.push(format!("missile{{v={};i=1;hR=0.75;vR=0.75;ho=true;onHit={sub};stopAtBlock={}{on_tick}}}",e["speed"],e["cover"]==true));
                        }
                    }
                }
                "spawn" => {
                    let id = string(&e["template"]);
                    if !self.ctx.project.combat.mobs.iter().any(|m| m.id == id) {
                        return Err(CompileError::new("unknown_mob_ref", id));
                    }
                    let mut name = format!("{}{}", prefix(self.ctx), key(id));
                    if let Some(life) = e["lifetimeTicks"].as_u64() {
                        self.lifetime_variants.insert((id.into(), life));
                        name.push_str(&format!("_Life{life}"));
                    }
                    let at = if matches!(string(&e["at"]), "point" | "target") {
                        "@TargetLocation"
                    } else {
                        "@SelfLocation"
                    };
                    out.push(format!(
                        "summon{{type={name};a={};r={};if=true;st=true;os=true}} {at}",
                        e["count"].as_u64().unwrap_or(1),
                        number(&e["spread"], 1.5)
                    ));
                }
                "move" => {
                    let v = number(&e["distance"], 0.) / number(&e["ticks"], 4.);
                    out.push(match (e["who"] == "target", e["mode"] == "away") {
                        (true, true) => format!("throw{{v={v};vy=0}}"),
                        (true, false) => format!("pull{{v={v}}}"),
                        (false, true) => format!("directionalvelocity{{z=-{v}}} @self"),
                        _ => format!("lunge{{v={v}}}"),
                    });
                }
                "resource" if e["on"] == "caster" => {
                    let id = string(&e["resource"]);
                    let max = &self.mob["resources"][id]["max"];
                    if max.is_null() {
                        return Err(CompileError::new("unknown_resource", id));
                    }
                    let mut amount = number(&e["amount"], 0.).to_string();
                    if stacked {
                        amount.push_str("*<skill.var.ts_stacks>");
                    }
                    out.push(self.resource(&resource_key(id), amount, max));
                }
                "threat" if e["on"] == "caster" => out.push(format!("threat{{a={}}}", e["amount"])),
                _ => (),
            }
        }
        Ok(out)
    }
}
