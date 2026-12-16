use super::*;
use std::collections::BTreeSet;

fn take(v: &mut Value, key: &str) -> Option<Value> {
    v.as_object_mut()?.shift_remove(key)
}

fn lookup<'a>(data: &'a Value, table: &str, id: &str) -> Option<&'a Value> {
    items(&data[table]).find(|x| x["id"] == id)
}

fn merge(base: &mut Value, patch: &Value) {
    for (key, value) in entries(patch) {
        if value.is_object() && base[key].is_object() {
            merge(&mut base[key], value);
        } else {
            base[key] = value.clone();
        }
    }
}

fn actor(
    ir: &ProjectIR,
    data: &Value,
    v: &mut Value,
    template: bool,
    meta: &mut EncounterMeta,
) -> Result<(), ProjectDiagnostics> {
    let mob = if template {
        v.as_str()
    } else {
        v["mobRef"].as_str()
    };
    if let Some(name) = mob {
        let mut base = lookup(data, "mobs", name).cloned().ok_or_else(|| {
            ProjectDiagnostics::single(
                &Source::new(MANIFEST, "/combat/mobs"),
                "unknown_mob_ref",
                name,
            )
        })?;
        if !template {
            merge(&mut base, &v["overrides"]);
            for k in ["id", "team", "pos", "yaw", "control"] {
                if let Some(x) = v.get(k) {
                    base[k] = x.clone();
                }
            }
        }
        *v = base;
    }
    let id = string(&v["id"]).to_owned();
    if let Some(team) = take(v, "defaultTeam") {
        if v.get("team").is_none() {
            v["team"] = team;
        }
    }
    if v["kind"] == "player_slot" {
        meta.player_slots.insert(
            id.clone(),
            json!({"team":v["team"],"primaryAbility":v["primaryAbility"]}),
        );
    }
    if let Some(model) = v["model"].as_str() {
        if let Some(spec) = ir.manifest.fields.get("models").and_then(|m| m.get(model)) {
            if let Some(hitbox) = spec.get("hitbox").filter(|h| {
                h["mode"] == "explicit" && h["width"].is_number() && h["height"].is_number()
            }) {
                meta.mob_hitboxes.insert(id.clone(), hitbox.clone());
            }
            v["model"] = json!(ir.model_key(model));
        }
    } else {
        take(v, "model");
    }
    if let Some(drop) = take(v, "drops").as_ref().and_then(Value::as_str) {
        let table = lookup(data, "drops", drop).ok_or_else(|| {
            ProjectDiagnostics::single(
                &Source::new(MANIFEST, "/combat/drops"),
                "unknown_drop_ref",
                drop,
            )
        })?;
        meta.mob_drops.insert(id.clone(), table.clone());
    }
    if let Some(bar) = take(v, "bossBar") {
        meta.boss_bars.insert(id.clone(), bar);
    }
    if let Some(hooks) = take(v, "hooks") {
        meta.hooks.insert(id, hooks);
    }
    for k in ["kind", "primaryAbility", "vanillaBase"] {
        take(v, k);
    }
    if !template || v["lifetimeTicks"].is_null() {
        take(v, "lifetimeTicks");
    }
    if template {
        take(v, "phases");
    }
    Ok(())
}

/// Follow references until the fixed point, then filter the original tables.
/// Traversal order never reorders declarations (including mutually recursive statuses).
fn closure(
    ir: &ProjectIR,
    data: &Value,
    e: &mut Value,
    meta: &mut EncounterMeta,
) -> Result<(), ProjectDiagnostics> {
    let mut used = BTreeSet::<(&str, String)>::new();
    let mut queue = vec![];
    let mut templates = take(e, "templates").unwrap_or(json!([]));
    let template_ids: BTreeSet<_> = items(&templates)
        .map(|t| t.as_str().unwrap_or_else(|| string(&t["id"])).to_owned())
        .collect();
    for a in e["actors"].as_array_mut().into_iter().flatten() {
        actor(ir, data, a, false, meta)?;
    }
    for t in templates.as_array_mut().into_iter().flatten() {
        actor(ir, data, t, true, meta)?;
    }
    let push = |v: &Value, q: &mut Vec<(&'static str, String)>| {
        check::references(v, &Source::new("", ""), &mut |kind, id, _| {
            if matches!(kind, "skills" | "statuses" | "mobs") {
                q.push((kind, id.into()));
            }
        });
    };
    push(e, &mut queue);
    for t in items(&templates) {
        push(t, &mut queue);
    }
    while let Some((kind, id)) = queue.pop() {
        if kind == "mobs" && template_ids.contains(&id) {
            continue;
        }
        if !used.insert((kind, id.clone())) {
            continue;
        }
        let Some(x) = lookup(data, kind, &id) else {
            let code = match kind {
                "skills" => "unknown_skill_ref",
                "statuses" => "unknown_status_ref",
                _ => "unknown_mob_ref",
            };
            return Err(ProjectDiagnostics::single(
                &Source::new(MANIFEST, "/combat"),
                code,
                id,
            ));
        };
        push(x, &mut queue);
    }
    for (table, target) in [
        ("mobs", "templates"),
        ("skills", "abilities"),
        ("statuses", "statuses"),
    ] {
        let mut out = if target == "templates" {
            templates.take()
        } else {
            json!([])
        };
        for x in items(&data[table]) {
            let name = string(&x["id"]);
            if !used.contains(&(table, name.into())) {
                continue;
            }
            let mut item = x.clone();
            if table == "mobs" {
                item = json!(name);
                actor(ir, data, &mut item, true, meta)?;
            }
            if let Some(profile) = take(&mut item, "damageProfile") {
                meta.damage_profiles.insert(name.into(), profile);
            }
            out.as_array_mut().unwrap().push(item);
        }
        if items(&out).next().is_some() || target == "abilities" {
            e[target] = out;
        }
    }
    Ok(())
}

fn apply(mut v: &mut Value, key: &str, value: &Value) -> Option<String> {
    let mut pointer = String::new();
    let mut path = key.trim().trim_start_matches("$.");
    if path.is_empty() {
        return None;
    }
    while !path.is_empty() {
        if let Some(rest) = path.strip_prefix('[') {
            let (index, tail) = rest.split_once(']')?;
            let a = v.as_array_mut()?;
            let i = if let Some(id) = index.strip_prefix("id=") {
                a.iter().position(|x| x["id"] == id)?
            } else {
                index.parse::<usize>().ok()?
            };
            v = a.get_mut(i)?;
            pointer = ptr(&pointer, &i.to_string());
            path = tail;
        } else {
            let n = path.find(['.', '[']).unwrap_or(path.len());
            if n == 0 {
                return None;
            }
            v = v.get_mut(&path[..n])?;
            pointer = ptr(&pointer, &path[..n]);
            path = &path[n..];
        }
        if let Some(rest) = path.strip_prefix('.') {
            if rest.is_empty() {
                return None;
            }
            path = rest;
        }
    }
    *v = value.clone();
    Some(pointer)
}

impl FxBindings {
    fn bind(&mut self, fx: &Value, slot: &str, v: &mut Value) -> Result<(), ProjectDiagnostics> {
        let at = Source::new(MANIFEST, "/fx");
        let reference: FxRef = serde_json::from_value(v.clone())
            .map_err(|e| ProjectDiagnostics::single(&at, "invalid_fx_ref", e.to_string()))?;
        let id = reference.id();
        let spec = fx
            .get(id)
            .ok_or_else(|| ProjectDiagnostics::single(&at, "unknown_fx_ref", id))?;
        let get = |key: &str, default: Value| {
            v.get(key)
                .or_else(|| spec["anchor"].get(key))
                .or_else(|| spec.get(key))
                .cloned()
                .unwrap_or(default)
        };
        let default_at = match slot {
            "area" | "cue" => "point",
            _ => "actor",
        };
        let anchor = get("at", json!(default_at));
        let bone = string(&anchor).strip_prefix("bone:");
        let effect = if spec["kind"] == "model" || spec["kind"] == "source" {
            id.strip_prefix("fx.").unwrap_or(id)
        } else {
            id
        };
        let binding = json!({"effectId":effect,"at":if bone.is_some(){"bone"}else{string(&anchor)},"bone":bone,
            "on":get("on",json!([slot])),"followYaw":get("followYaw",json!(false)),"yOffset":get("yOffset",json!(0)),
            "cooldownTicks":get("cooldownTicks",json!(0)),"timeoutTicks":get("timeoutTicks",Value::Null),"channel":get("channel",Value::Null)});
        let mut key = id.to_owned();
        let mut n = 0;
        while let Some(previous) = self.bindings.get(&key) {
            if previous == &binding {
                break;
            }
            n += 1;
            key = format!("{id}#{n}");
        }
        self.bindings.insert(key.clone(), binding);
        *v = json!(key);
        Ok(())
    }
    fn lower(&mut self, fx: &Value, v: &mut Value, slot: &str) -> Result<(), ProjectDiagnostics> {
        let event = match v["type"].as_str() {
            Some("damage") => "hit",
            Some("move") => "displace",
            Some(other) => other,
            None => slot,
        }
        .to_string();
        if let Some(x) = v.get_mut("fx") {
            if x.is_string() || x.get("ref").is_some() {
                self.bind(fx, &event, x)?;
            } else if let Some(m) = x.as_object_mut() {
                for (stage, value) in m {
                    if !stage.starts_with("x-") {
                        self.bind(fx, stage, value)?;
                    }
                }
            }
        }
        for (k, children) in v.as_object_mut().into_iter().flatten() {
            let kind = match k.as_str() {
                "phases" => "phase",
                "statuses" => "status",
                "inputs" => "cue",
                "actors" | "templates" | "abilities" | "effects" | "onTick" | "onEnter"
                | "onDeath" | "onSpawn" => "",
                _ => continue,
            };
            for x in children.as_array_mut().into_iter().flatten() {
                self.lower(fx, x, kind)?;
            }
        }
        Ok(())
    }
}

pub fn materialize_encounter(
    ir: &ProjectIR,
    encounter_id: &str,
    variant: Option<&str>,
) -> Result<MaterializedEncounter, ProjectDiagnostics> {
    let data = json!(ir.combat);
    let mut e = lookup(&data, "encounters", encounter_id)
        .cloned()
        .ok_or_else(|| {
            ProjectDiagnostics::single(
                &Source::new(MANIFEST, "/combat/encounters"),
                "unknown_encounter",
                encounter_id,
            )
        })?;
    let mut meta = EncounterMeta {
        live: take(&mut e, "live").unwrap_or(json!({})),
        ..Default::default()
    };
    if e["terrain"].is_null() {
        take(&mut e, "terrain");
    }
    let preview = ir.manifest.fields.get("preview").unwrap_or(&Value::Null);
    let mut loc = Source::new(MANIFEST, "/preview/encounterVariants");
    let mut changes = &Value::Null;
    if let Some(n) = variant {
        loc = loc.child(n);
        changes = preview["encounterVariants"]
            .get(n)
            .ok_or_else(|| ProjectDiagnostics::single(&loc, "unknown_variant", n))?;
    }
    for path in items(&preview["inputs"]).chain(items(&changes["inputs"])) {
        let input = fx::read_json(ir, string(path))?;
        if e.get("inputs").is_none() {
            e["inputs"] = json!([]);
        }
        e["inputs"]
            .as_array_mut()
            .unwrap()
            .extend(items(&input).cloned());
    }
    closure(ir, &data, &mut e, &mut meta)?;
    e["format"] = json!("studio.encounter");
    e["version"] = json!(1);
    let mut ds = ProjectDiagnostics::default();
    let mut overrides = SourceMap::new();
    for (k, value) in entries(&changes["set"]) {
        let at = loc.child("set").child(k);
        match apply(&mut e, k, value) {
            Some(pointer) => {
                overrides.insert(pointer, at);
            }
            None => ds.error(&at, "bad_override", k),
        }
    }
    // Revalidate replacements against the expanded schema. A bad patch must
    // point to its value in the manifest, not to the definition it replaced.
    let base = Source::new(MANIFEST, "");
    let mut expanded = ProjectDiagnostics::default();
    check::shape(
        &mut expanded,
        &base,
        &e,
        &schema::DEFINITIONS["ExpandedEncounter"],
    );
    let fx = ir.manifest.fields.get("fx").unwrap_or(&Value::Null);
    check::references(&e, &base, &mut |table, id, src| {
        let (target, code) = match table {
            "fx" if fx.get(id).is_none() => {
                expanded.error(src, "unknown_fx_ref", id);
                return;
            }
            "skills" => ("abilities", "unknown_skill_ref"),
            "statuses" => ("statuses", "unknown_status_ref"),
            "mobs" => ("templates", "unknown_mob_ref"),
            _ => return,
        };
        if lookup(&e, target, id).is_none() {
            expanded.error(src, code, id);
        }
    });
    for d in expanded.errors {
        if let Some((_, source)) = overrides
            .iter()
            .filter(|(p, _)| {
                d.source.pointer == **p || d.source.pointer.starts_with(&format!("{p}/"))
            })
            .max_by_key(|(p, _)| p.len())
        {
            ds.error(source, &d.code, d.message);
        } else {
            let index = ir
                .combat
                .encounters
                .iter()
                .position(|x| x.id == encounter_id)
                .unwrap();
            let path = ir
                .manifest
                .fields
                .get("combat")
                .and_then(|c| c["encounters"].get(index))
                .and_then(Value::as_str)
                .unwrap_or(MANIFEST);
            ds.error(&Source::new(path, &d.source.pointer), &d.code, d.message);
        }
    }
    if !ds.errors.is_empty() {
        return Err(ds);
    }
    let mut fx_bindings = FxBindings {
        format: "tickstage.fx-bindings".into(),
        version: 1,
        bindings: BTreeMap::new(),
    };
    fx_bindings.lower(fx, &mut e, "")?;
    for h in meta.hooks.values_mut() {
        fx_bindings.lower(fx, h, "")?;
    }
    Ok(MaterializedEncounter {
        encounter: e,
        meta,
        fx_bindings,
    })
}
