//! One schema graph for CLI, validator and generated standalone schemas.
//! Refresh core.schema.json with combat/core/combat schema encounter.
use serde_json::{json, Value};
use std::{collections::BTreeSet, sync::LazyLock};

#[derive(Copy, Clone, Debug)]
pub enum SchemaTopic {
    Project,
    Mob,
    Skill,
    Drop,
    Encounter,
    Status,
    FxRef,
}

impl SchemaTopic {
    pub fn name(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Mob => "Mob",
            Self::Skill => "Skill",
            Self::Drop => "Drop",
            Self::Encounter => "Encounter",
            Self::Status => "Status",
            Self::FxRef => "FxRef",
        }
    }
}

pub(crate) const ID: &str = "^[a-z0-9][a-z0-9_.-]*$";
pub(crate) const REASON: &str = "^[^<]";
pub(crate) const FEATURE: &str = r"^[a-z_]+\.[a-z_]+$";
pub(crate) const NS: &str = "^[a-z0-9_]{2,32}$";
pub(crate) const ANCHOR: &str = "^(actor|target|point|bone:.+)$";
pub(crate) const PATH: &str =
    r"^(?!\.{1,2}(?:/|$))[^/\\:\u0000]+(?:/(?!\.{1,2}(?:/|$))[^/\\:\u0000]+)*$";
pub(crate) const SIZE: &str = "^[0-9]+x[0-9]+$";
pub(crate) const KEY: &str = "^[a-z0-9_.-]+:[a-z0-9_./-]+$";
pub(crate) const SEMVER: &str = r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$";

fn obj(required: &[&str], properties: Value) -> Value {
    let mut schema = json!({"type":"object","properties":properties,"additionalProperties":false,"patternProperties":{"^x-":{}}});
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}
fn dict(value: Value) -> Value {
    json!({"type":"object","additionalProperties":value})
}
fn registry(value: Value) -> Value {
    json!({"type":"object","propertyNames":{"pattern":ID,"maxLength":64},"additionalProperties":value})
}
fn array(value: Value) -> Value {
    json!({"type":"array","items":value})
}
fn reference(name: &str) -> Value {
    json!({"$ref":format!("#/$defs/{name}")})
}
fn optional(value: Value) -> Value {
    json!({"oneOf":[value,{"type":"null"}]})
}
fn choices(names: &[&str]) -> Value {
    json!({"type":"string","enum":names})
}
fn text() -> Value {
    json!({"type":"string","minLength":1})
}
fn pattern(p: &str) -> Value {
    json!({"type":"string","pattern":p})
}
fn file() -> Value {
    pattern(PATH)
}
fn integer(min: i64) -> Value {
    json!({"type":"integer","minimum":min})
}
fn positive() -> Value {
    json!({"type":"number","exclusiveMinimum":0})
}
fn number() -> Value {
    json!({"type":"number"})
}
fn boolean() -> Value {
    json!({"type":"boolean"})
}
fn fraction() -> Value {
    json!({"type":"number","minimum":0,"maximum":1})
}
fn vec3() -> Value {
    json!({"type":"array","items":number(),"minItems":3,"maxItems":3})
}
fn id() -> Value {
    pattern(ID)
}
fn extend(schema: &mut Value, add: Value) {
    schema["properties"]
        .as_object_mut()
        .unwrap()
        .extend(add.as_object().unwrap().clone());
}
fn binding() -> Value {
    json!({"at":pattern(ANCHOR),"followYaw":boolean(),"yOffset":number(),"cooldownTicks":integer(0),
        "timeoutTicks":integer(1),"channel":text()})
}

fn project(d: &mut Value) {
    let mut override_fx = obj(&["ref"], binding());
    extend(
        &mut override_fx,
        json!({"ref":id(),"on":{"type":"array","items":text(),"minItems":1}}),
    );
    d["FxRef"] = json!({"oneOf":[id(),override_fx]});
    d["Model"] = obj(
        &["bbmodel"],
        json!({
            "bbmodel":file(),"legacyKey":pattern(KEY),"materialTracks":optional(file()),
            "forward":choices(&["+z","-z"]),"scale":positive(),
            "hitbox":obj(&["mode"],json!({"mode":choices(&["auto","explicit"]),"width":positive(),"height":positive(),"eyeHeight":positive()})),
            "actions":dict(json!({"oneOf":[text(),obj(&["anim"],json!({"anim":text(),"mode":choices(&["loop","once","hold","progress"])}))]})),
            "director":obj(&[],json!({"tagColor":vec3(),"events":dict(text()),"phases":dict(text()),"locators":dict(text()),"stride":number(),"blendTicks":integer(0),"eventWeight":number(),"fpHide":array(text()),"fallback":{"type":"object"}}))
        }),
    );
    let play = obj(
        &["animation"],
        json!({"animation":text(),"mode":choices(&["loop","once","hold"]),"startTick":number(),"speed":number(),"weight":number(),"stopTick":number()}),
    );
    let particle = obj(
        &["particle", "count"],
        json!({"particle":pattern(KEY),"count":integer(1),"spread":vec3(),"speed":{"type":"number","minimum":0}}),
    );
    let sound = obj(
        &["sound"],
        json!({"sound":pattern(KEY),"volume":{"type":"number","minimum":0},"pitch":positive()}),
    );
    let mut fx = vec![];
    for (kind, required, props) in [
        (
            "scene",
            vec!["base"],
            json!({"base":file(),"include":array(file())}),
        ),
        ("source", vec!["source"], json!({"source":file()})),
        (
            "script",
            vec!["script"],
            json!({"script":file(),"deps":array(file())}),
        ),
        (
            "vanilla",
            vec![],
            json!({"particles":array(particle),"sounds":array(sound)}),
        ),
        (
            "model",
            vec!["bbmodel", "durationTicks"],
            json!({"bbmodel":file(),"durationTicks":integer(1),"scale":positive(),"materialTracks":optional(file()),"play":array(play),"director":obj(&["kind","events"],json!({"kind":{"const":"prism-ward"},"events":file()}))}),
        ),
    ] {
        let mut req = vec!["kind"];
        req.extend(required);
        let mut shape = obj(&req, props);
        extend(
            &mut shape,
            json!({"kind":{"const":kind},"anchor":obj(&[],json!({"at":pattern(ANCHOR),"followYaw":boolean(),"yOffset":number()})),
            "cooldownTicks":integer(0),"timeoutTicks":integer(1),"channel":text()}),
        );
        if kind == "model" {
            shape["oneOf"] = json!([{"required":["play"]},{"required":["director"]}]);
        }
        if kind == "vanilla" {
            shape["anyOf"] = json!([{"required":["particles"]},{"required":["sounds"]}]);
        }
        fx.push(shape);
    }
    d["Fx"] = json!({"oneOf":fx});
    let mut targets = json!({});
    for name in [
        "studioCombat",
        "vanillaFx",
        "mythicMobs",
        "modelEngine",
        "ember",
    ] {
        let mut target = obj(
            &[],
            json!({"enabled":boolean(),"accept":array(obj(&["feature","action","reason"],json!({"feature":pattern(FEATURE),"action":choices(&["approximate","omit"]),"reason":pattern(REASON)})))}),
        );
        match name {
            "studioCombat" => extend(
                &mut target,
                json!({"limits":obj(&[],json!({"maxPartsPerActor":integer(1),"maxEntitiesPerSession":integer(1),"updateEveryTicks":integer(1)}))}),
            ),
            "mythicMobs" => extend(
                &mut target,
                json!({"prefix":text(),"exportMobs":array(id()),"modelProvider":choices(&["modelengine","ember"])}),
            ),
            "ember" => extend(&mut target, json!({"compiler":optional(file())})),
            _ => {}
        }
        targets[name] = target;
    }
    let variant = obj(
        &[],
        json!({"note":text(),"seed":integer(0),"durationTicks":integer(1),"include":array(file()),"set":{"type":"object"},"remove":array(text()),"params":{"type":"object"},"sdkVariant":text()}),
    );
    let output = obj(
        &[],
        json!({"size":pattern(SIZE),"fps":{"type":"integer","minimum":1,"maximum":240},"msaa":{"enum":[1,4]},"codec":choices(&["libx264","videotoolbox","mpeg4","auto"]),"bitrate":integer(100),"particles":boolean(),"particleBlend":choices(&["alpha","additive"]),"cover":{"oneOf":[text(),number()]},"stripCount":{"type":"integer","minimum":1,"maximum":24}}),
    );
    let policy = json!({"oneOf":[
        obj(&["kind"],json!({"kind":{"const":"builtin"},"note":text()})),
        obj(&["kind","profiles"],json!({"kind":{"const":"utility"},"profiles":registry(file()),"teams":registry(file()),"note":text()})),
        obj(&["kind"],json!({"kind":{"const":"studio-ai"},"config":file(),"note":text()}))
    ]});
    let mut transitional = file();
    transitional["description"]=json!("过渡字段，供 agent 读取和编辑完整 studio.encounter v1。U7 移除，届时 agent 改为直接编辑 combat.* 拆分文件");
    let preview = obj(
        &[],
        json!({
            "fxVariants":registry(variant),"shots":registry(json!({"oneOf":[file(),obj(&["camera"],json!({"camera":{"type":"object"},"note":text()}))]})),
            "outputs":registry(output),"encounter":transitional,"inputs":array(file()),
            "encounterVariants":registry(obj(&[],json!({"note":text(),"set":{"type":"object"},"inputs":array(file())}))),
            "policies":registry(policy),
            "director":optional(obj(&["visuals","stage","shots"],json!({"visuals":file(),"stage":file(),"shots":registry(file())}))),
            "defaults":obj(&[],json!({"shot":id(),"variant":id(),"policy":id(),"output":id(),"seed":integer(0)}))
        }),
    );
    d["Project"] = obj(
        &[
            "format",
            "version",
            "id",
            "packageVersion",
            "namespace",
            "minecraft",
        ],
        json!({
            "format":{"const":"tickstage.project"},"version":{"const":1},"id":{"type":"string","pattern":ID,"maxLength":64},
            "packageVersion":pattern(SEMVER),"namespace":{"type":"string","pattern":NS,"not":{"const":"minecraft"}},
            "minecraft":{"const":"1.21.11"},"title":text(),"description":{"type":"string"},
            "models":registry(reference("Model")),"fx":registry(reference("Fx")),
            "combat":obj(&[],json!({"skills":array(file()),"mobs":array(file()),"drops":array(file()),"encounters":array(file()),"statuses":array(file())})),
            "targets":obj(&[],targets),"preview":preview
        }),
    );
}

fn drops(d: &mut Value) {
    let range = |min| {
        obj(
            &["min", "max"],
            json!({"min":integer(min),"max":integer(min)}),
        )
    };
    let item = obj(
        &["material", "amount"],
        json!({"material":pattern(KEY),"amount":{"oneOf":[integer(1),range(1)]},"name":text(),"lore":array(text()),"itemModel":optional(pattern(KEY)),"customModelData":optional(integer(0)),"enchantments":dict(integer(1))}),
    );
    let entry = |mode: &str| {
        let key = if mode == "chance" { "chance" } else { "weight" };
        obj(
            &["mode", key, "item"],
            json!({"mode":{"const":mode},"item":item,
            "chance":if mode=="chance" {fraction()} else {json!({"type":"null"})},
            "weight":if mode=="weighted" {positive()} else {json!({"type":"null"})}}),
        )
    };
    d["Drop"] = obj(
        &["id", "attribution", "entries"],
        json!({
            "id":id(),"attribution":choices(&["killer","top_damage","all_contributors"]),"minDamageRatio":fraction(),"delivery":choices(&["inventory","ground"]),
            "xp":range(0),"rolls":range(0),"entries":array(json!({"oneOf":[entry("chance"),entry("weighted")]}))
        }),
    );
}

fn combat(d: &mut Value) {
    let fx = reference("FxRef");
    for name in ["Input", "Status", "Phase"] {
        d[name]["properties"]["fx"] = fx.clone();
    }
    for node in d["Effect"]["oneOf"].as_array_mut().unwrap() {
        if node["properties"].get("fx").is_some() {
            node["properties"]["fx"] = fx.clone();
        }
    }
    let mut skill = d["Ability"].clone();
    let mut stages = d["Bindings"].clone();
    for value in stages["properties"].as_object_mut().unwrap().values_mut() {
        *value = fx.clone();
    }
    extend(
        &mut skill,
        json!({"fx":stages,
        "damageProfile":obj(&["kind"],json!({"kind":choices(&["physical","magic","true"]),"ignoreArmor":boolean(),"ignoreShield":boolean(),"preventImmunity":boolean(),"preventKnockback":boolean()}))}),
    );
    d["Skill"] = skill;
    let mut mob = d["Template"].clone();
    mob["properties"].as_object_mut().unwrap().remove("team");
    let equipment = obj(
        &[],
        json!({"mainHand":optional(text()),"offHand":optional(text()),"helmet":optional(text()),"chestplate":optional(text()),"leggings":optional(text()),"boots":optional(text())}),
    );
    extend(
        &mut mob,
        json!({"defaultTeam":id(),"model":optional(id()),"lifetimeTicks":optional(d["Template"]["properties"]["lifetimeTicks"].clone()),
            "phases":array(reference("Phase")),"drops":optional(id()),
            "vanillaBase":obj(&["entityType"],json!({"entityType":pattern(KEY),"scale":positive(),"silent":boolean(),"knockbackResistance":fraction(),"equipment":equipment})),
            "bossBar":obj(&[],json!({"enabled":boolean(),"title":text(),"range":positive(),"color":choices(&["PINK","BLUE","RED","GREEN","YELLOW","PURPLE","WHITE"]),"style":choices(&["SOLID","SEGMENTED_6","SEGMENTED_10","SEGMENTED_12","SEGMENTED_20"])})),
            "hooks":obj(&[],json!({"onSpawn":array(reference("Effect")),"onDeath":array(reference("Effect"))}))
        }),
    );
    d["Mob"] = mob.clone();
    mob.as_object_mut().unwrap().remove("required");
    mob["properties"].as_object_mut().unwrap().remove("id");
    let mut actor = d["Actor"].clone();
    let p = &actor["properties"];
    let placed = obj(
        &["id", "kind", "mobRef", "pos"],
        json!({"id":id(),"kind":{"const":"mob"},"mobRef":id(),"team":id(),"pos":p["pos"],"yaw":p["yaw"],"control":p["control"],"overrides":mob}),
    );
    actor["required"]
        .as_array_mut()
        .unwrap()
        .push(json!("kind"));
    extend(
        &mut actor,
        json!({"kind":choices(&["player_slot","sim_actor"]),"primaryAbility":id()}),
    );
    d["ExpandedEncounter"] = d["Encounter"].clone();
    d["ExpandedEncounter"]["properties"]["abilities"]["items"] = reference("Skill");
    let mut encounter = d["Encounter"].clone();
    for k in ["format", "version", "abilities", "statuses"] {
        encounter["properties"].as_object_mut().unwrap().remove(k);
    }
    encounter["required"] = json!(["id", "seed", "maxTicks", "arena", "actors"]);
    extend(
        &mut encounter,
        json!({"actors":{"type":"array","minItems":2,"items":{"oneOf":[placed,actor]}},
            "terrain":optional(reference("Terrain")),
            "templates":array(json!({"oneOf":[id(),reference("Template")]})),
            "live":obj(&[],json!({"damageMode":choices(&["core","vanilla_armor"]),"allowVanillaWeaponDamage":boolean(),"vanillaDamageScale":{"type":"number","minimum":0},"maxVanillaHitDamage":positive(),"hpSyncMode":choices(&["scaled","direct"])}))
        }),
    );
    d["Encounter"] = encounter;
}

pub(crate) static DEFINITIONS: LazyLock<Value> = LazyLock::new(|| {
    let mut core: Value = serde_json::from_str(include_str!("core.schema.json")).unwrap();
    let d = &mut core["$defs"];
    project(d);
    combat(d);
    drops(d);
    d.take()
});

/// Return a standalone schema, with only its transitive dependencies.
pub fn json_schema(topic: SchemaTopic) -> Value {
    fn collect(v: &Value, names: &mut BTreeSet<String>) {
        if let Some(name) = v
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix("#/$defs/"))
        {
            if names.insert(name.into()) {
                collect(&DEFINITIONS[name], names);
            }
        }
        match v {
            Value::Object(m) => {
                for x in m.values() {
                    collect(x, names)
                }
            }
            Value::Array(a) => {
                for x in a {
                    collect(x, names)
                }
            }
            _ => {}
        }
    }
    let mut result = DEFINITIONS[topic.name()].clone();
    let mut names = BTreeSet::new();
    collect(&result, &mut names);
    result["$id"] = json!(format!(
        "tickstage.{}.v1",
        topic.name().to_ascii_lowercase()
    ));
    if !names.is_empty() {
        result["$defs"] = json!({});
        for name in names {
            result["$defs"][&name] = DEFINITIONS[&name].clone();
        }
    }
    result
}
