use super::{mechanics::Call, *};

fn num(n: &Node, k: &str, default: f64) -> Result<f64> {
    let Some(x) = n.get(k) else {
        return Ok(default);
    };
    x.value
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| x.invalid("expected finite numeric value"))
}
fn boolean(n: &Node, k: &str, default: bool) -> Result<bool> {
    let Some(x) = n.get(k) else {
        return Ok(default);
    };
    x.value
        .to_ascii_lowercase()
        .parse()
        .map_err(|_| x.invalid("expected boolean"))
}
fn limit(s: &str) -> Option<f64> {
    s.trim_start_matches(['<', '>', '='])
        .trim_end_matches('%')
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

impl Importer {
    fn condition(
        &mut self,
        n: &Node,
        target: bool,
        hp: f64,
        skill: &mut Value,
        when: &mut Value,
    ) -> Option<()> {
        let c = Call::parse(n)?;
        if !c.trigger.is_empty() || !c.target.is_empty() {
            return None;
        }
        let attrs = match c.name.as_str() {
            "health" | "healthpercent" => "h|health|p|percent|value|a|amount",
            "stance" => "s|stance",
            "hasaura" => "aura|auraname|name|a",
            "targetwithin" | "distance" => "d|distance|value",
            "lineofsight" => "",
            "chance" => "c|chance|value|p",
            "playersinradius" => "amount|a|r|radius",
            "mobsinradius" => "amount|a|r|radius|types",
            _ => return None,
        };
        if !c.only(attrs) {
            return None;
        }
        let yes = match c.extra.as_str() {
            "" | "true" => true,
            "false" => false,
            _ => return None,
        };
        let v = c.arg("amount|a|h|health|p|percent|d|distance|c|chance|value", "");
        match c.name.as_str() {
            "health" | "healthpercent" => {
                if !v.starts_with(['<', '>']) || target && c.name == "health" && !v.ends_with('%') {
                    return None;
                }
                let bound = if v.starts_with('<') == yes {
                    "Below"
                } else {
                    "Above"
                };
                let key = format!("{}Hp{bound}", if target { "target" } else { "self" });
                let raw = limit(v)?;
                let fraction = raw
                    / if v.ends_with('%') {
                        100.
                    } else if c.name == "health" {
                        hp
                    } else if raw > 1. {
                        100.
                    } else {
                        1.
                    };
                when[key] = json!(fraction);
            }
            "stance" if !target && yes => when["phase"] = json!(id(c.arg("s|stance", ""))),
            "hasaura" if !target || !yes => {
                let status = id(c.arg("aura|auraname|name|a", ""));
                if status.is_empty() {
                    return None;
                }
                self.ensure_status(&status);
                when[if target {
                    "targetLacksStatus"
                } else if yes {
                    "selfHasStatus"
                } else {
                    "selfLacksStatus"
                }] = json!(status);
            }
            "targetwithin" | "distance" if yes && !v.starts_with('>') => {
                let v = v.strip_prefix("0to").unwrap_or(v);
                let r = limit(v)?;
                skill["range"] = json!(r.min(skill["range"].as_f64().unwrap_or(256.)));
            }
            "lineofsight" if yes => skill["requiresSight"] = json!(true),
            "chance" => {
                let p = limit(v)?;
                when["chance"] = json!(if yes { p } else { 1. - p });
            }
            "playersinradius" if yes && !target && !v.starts_with('<') => {
                when["enemiesNear"] = json!({"count":(limit(v)? as u32).checked_add(u32::from(v.starts_with('>')))?,"radius":c.number("r|radius",10.)?});
            }
            "mobsinradius" if !target && (v.starts_with('<') == yes) => {
                when["summonsBelow"] = json!(limit(v)? as u32);
                self.approx(n, "summon_count_scope");
            }
            _ => return None,
        }
        Some(())
    }
    fn register(
        &mut self,
        mut a: Value,
        mut r: Value,
        ids: &mut Vec<String>,
        rules: &mut Vec<Value>,
    ) {
        let base = string(&a["id"]).to_owned();
        let mut key = base.clone();
        for i in 2.. {
            if self.abilities.get(&key).is_none_or(|old| old == &a) {
                break;
            }
            key = format!("{base}_{i}");
            a["id"] = json!(key);
        }
        self.abilities.insert(key.clone(), a);
        if !ids.contains(&key) {
            ids.push(key.clone());
        }
        r["ability"] = json!(key);
        rules.push(r);
    }
    pub(super) fn mob(&mut self, key: &str, n: &Node, boss: bool) -> Result<Value> {
        self.fields(
            n,
            &[
                "Type", "Display", "Health", "Damage", "Options", "BossBar", "Modules", "Faction",
                "Drops", "Skills",
            ],
        );
        let hp = num(n, "Health", 20.)?;
        let entity = n.text("Type").to_ascii_lowercase();
        if entity.is_empty() {
            return Err(n.invalid("missing mob Type"));
        }
        let mut base =
            json!({"entityType":format!("minecraft:{}",entity.trim_start_matches("minecraft:"))});
        let mut speed = 4.;
        if let Some(o) = n.get("Options") {
            self.fields(o, &["MovementSpeed", "KnockbackResistance", "Silent"]);
            speed = num(o, "MovementSpeed", 0.2)? * 20.;
            if o.get("MovementSpeed").is_some() && speed > 0. {
                self.approx(o, "movement_speed");
            }
            base["silent"] = json!(boolean(o, "Silent", false)?);
            base["knockbackResistance"] = json!(num(o, "KnockbackResistance", 0.)?);
        }
        let mut threat = false;
        if let Some(m) = n.get("Modules") {
            self.fields(m, &["ThreatTable"]);
            threat = boolean(m, "ThreatTable", false)?;
        }
        let mut mob = json!({"id":key,"name":n.get("Display").map_or(&n.key,|v|&v.value),"hp":hp,"moveSpeed":speed,
            "role":if boss{"boss"}else{"summon"},"vanillaBase":base,"defaultTeam":n.get("Faction").map_or("boss".into(),|v|id(&v.value))});
        if let Some(b) = n.get("BossBar") {
            self.fields(b, &["Enabled", "Title", "Range", "Color", "Style"]);
            mob["bossBar"] =
                json!({"enabled":boolean(b,"Enabled",true)?,"range":num(b,"Range",48.)?});
            for (k, f) in [("Title", "title"), ("Color", "color"), ("Style", "style")] {
                if let Some(v) = b.get(k) {
                    mob["bossBar"][f] = json!(if k == "Title" {
                        v.value.clone()
                    } else {
                        v.value.to_ascii_uppercase()
                    });
                }
            }
        }
        if let Some(drop) = self.drop_table(&format!("{key}_loot"), n)? {
            mob["drops"] = json!(drop);
        }
        let (mut rules, mut ids, mut phases) = (vec![], vec![], vec![]);
        let mut initial = "initial".to_owned();
        let mut guarded = vec![];
        for (i, line) in n.list("Skills").iter().enumerate() {
            let Some(c) = Call::parse(line) else {
                self.skip(line, "invalid_mechanic");
                continue;
            };
            let Some(selector) = c.selector() else {
                self.skip(line, "unknown_selector");
                continue;
            };
            let trigger = c.trigger.split(':').next().unwrap_or("");
            if !matches!(
                trigger,
                "onspawn" | "ondeath" | "oncombat" | "onattack" | "ondamaged" | "ontimer"
            ) {
                self.skip(line, "unknown_trigger");
                continue;
            }
            if trigger != "ontimer" && c.trigger != trigger {
                self.skip(line, "trigger_parameters");
                continue;
            }
            if matches!(c.name.as_str(), "model" | "embermodel") && trigger == "onspawn" {
                mob["x-mm-model"] = json!({"provider":c.name,"id":c.arg("mid|model|id","")});
                self.approx(line, "external_model_reference");
                continue;
            }
            let phase =
                trigger == "ondamaged" && c.extra.starts_with('<') && c.extra.ends_with('%');
            let mut named = id(c.arg("s|skill", ""));
            let def = if matches!(c.name.as_str(), "skill" | "meta") {
                self.skills.get(&named).cloned()
            } else {
                None
            };
            if def.is_none() {
                named = format!("{key}_action_{i}");
            }
            let mut stance = None;
            let effects = if c.name == "setstance" {
                stance = Some(id(c.arg("s|stance", "")));
                vec![]
            } else if (phase || trigger == "onspawn") && def.is_some() {
                let d = def.as_ref().unwrap();
                self.visited.insert(named.clone());
                self.fields(d, &["Skills"]);
                let mut body = vec![];
                for row in d.list("Skills") {
                    if let Some(set) = Call::parse(row).filter(|k| k.name == "setstance") {
                        stance = Some(id(set.arg("s|stance", "")));
                    } else {
                        body.push(row.clone());
                    }
                }
                self.effects(&body, 1)?
            } else {
                self.expand(line, &c, 0)?
            };
            if phase {
                let Some(p) = limit(&c.extra) else {
                    self.skip(line, "invalid_phase");
                    continue;
                };
                phases
                    .push(json!({"id":stance.unwrap_or(named),"hpBelow":p/100.,"onEnter":effects}));
                self.approx(line, "phase_threshold");
                continue;
            }
            if !c.extra.is_empty() {
                self.skip(line, "inline_condition");
                continue;
            }
            if let Some(st) = stance {
                if trigger == "onspawn" {
                    initial = st;
                } else {
                    self.skip(line, "unbound_stance");
                }
            }
            if effects.is_empty() {
                continue;
            }
            if matches!(trigger, "onspawn" | "ondeath") {
                let hook = if trigger == "onspawn" {
                    "onSpawn"
                } else {
                    "onDeath"
                };
                if mob["hooks"][hook].is_null() {
                    mob["hooks"][hook] = json!([]);
                }
                mob["hooks"][hook].as_array_mut().unwrap().extend(effects);
                self.approx(line, "hook_not_in_offline_core");
                continue;
            }
            let cd = match trigger {
                "ontimer" => match c
                    .trigger
                    .strip_prefix("ontimer:")
                    .and_then(|t| t.parse::<u32>().ok())
                {
                    Some(t) if t > 0 => t,
                    _ => {
                        self.skip(line, "invalid_timer");
                        continue;
                    }
                },
                "oncombat" => 72000,
                "onattack" => 20,
                _ => 40,
            };
            self.approx(
                line,
                if trigger == "ontimer" {
                    "timer_as_priority_rule"
                } else {
                    "event_as_priority_rule"
                },
            );
            let mut skill = json!({"id":named,"effects":effects,"cooldownTicks":cd,"range":if trigger=="onattack"{2}else{48},
                "target":match selector{"self"=>"self","selfPoint"|"focusPoint"=>"point",_=>"enemy"}});
            let mut when = json!({});
            if let Some(def) = def {
                let seconds = num(&def, "Cooldown", 0.)?;
                if !(0.0..=3600.0).contains(&seconds) {
                    return Err(def.invalid("cooldown outside core bounds"));
                }
                let ticks = (seconds * 20.).round() as u32;
                skill["cooldownTicks"] = json!(ticks.max(cd));
                for k in ["Conditions", "TargetConditions"] {
                    for cond in def.list(k) {
                        if self
                            .condition(cond, k == "TargetConditions", hp, &mut skill, &mut when)
                            .is_none()
                        {
                            self.skip(cond, "unsupported_condition");
                        } else if let Some(st) = when["phase"].as_str() {
                            if cond.value.to_ascii_lowercase().starts_with("stance") {
                                guarded.push((rules.len(), st.to_owned(), cond.clone()));
                            }
                        }
                    }
                }
            }
            self.register(
                skill,
                json!({"target":selector,"when":when}),
                &mut ids,
                &mut rules,
            );
        }
        let damage = num(n, "Damage", 0.)?;
        if damage > 0. {
            self.register(
                json!({"id":format!("{key}_melee"),"target":"enemy","range":2,"cooldownTicks":20,
                "effects":[{"type":"damage","amount":damage}]}),
                json!({"target":"focus"}),
                &mut ids,
                &mut rules,
            );
        }
        for (i, st, cond) in guarded {
            if !phases.iter().any(|p| p["id"] == st)
                && (st != initial || (initial == "initial" && phases.is_empty()))
            {
                self.skip(&cond, "unknown_stance");
                // Never turn a guard that cannot match into an unconditional cast.
                rules[i]["when"]
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("phase");
                rules[i]["when"]["chance"] = json!(0.);
            }
        }
        if !phases.is_empty() || initial != "initial" {
            phases.sort_by(|a, b| {
                b["hpBelow"]
                    .as_f64()
                    .partial_cmp(&a["hpBelow"].as_f64())
                    .unwrap()
            });
            if phases
                .windows(2)
                .any(|pair| pair[0]["hpBelow"] == pair[1]["hpBelow"])
            {
                return Err(n.invalid("duplicate phase threshold"));
            }
            phases.insert(0, json!({"id":initial}));
            mob["phases"] = json!(phases);
        }
        mob["abilities"] = json!(ids);
        mob["brain"] =
            json!({"dodge":false,"focus":if threat{"threat"}else{"nearest"},"rules":rules});
        Ok(mob)
    }
}
