//! Blockbench locators are skipped by the asset compiler. Keep the outliner
//! position (including its animated ancestors) by replacing each with a group.
use super::*;
use std::collections::BTreeSet;

const PREFIXES: &[&str] = &[
    "b_", "ob_", "hit_", "h_", "hi_", "seg_", "tag_", "p_", "phys_",
];

pub(super) fn reserved(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "hitbox" | "mount") || PREFIXES.iter().any(|p| name.starts_with(p))
}

fn unique(names: &mut BTreeSet<String>, wanted: &str) -> String {
    if !reserved(wanted) && names.insert(wanted.to_ascii_lowercase()) {
        return wanted.into();
    }
    let mut name = format!("ts_locator_{wanted}");
    while !names.insert(name.to_ascii_lowercase()) {
        name.push('_');
    }
    name
}

fn replace(nodes: &mut [Value], pending: &mut BTreeMap<String, Value>) {
    for node in nodes {
        if let Some(group) = node.as_str().and_then(|id| pending.remove(id)) {
            *node = group;
        } else if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
            replace(children, pending);
        }
    }
}

fn group(doc: &mut Value, node: Value) -> Value {
    // Since Blockbench 5 group data can live outside the tree.
    if let Some(groups) = doc.get_mut("groups").and_then(Value::as_array_mut) {
        let link = json!({"uuid":node["uuid"],"children":node["children"]});
        let mut group = node;
        group.as_object_mut().unwrap().remove("children");
        groups.push(group);
        link
    } else {
        node
    }
}

fn collect_bindings(value: &Value, path: &str, refs: &mut BTreeMap<String, Vec<String>>) {
    match value {
        Value::Object(obj) => {
            for (k, v) in obj {
                if k == "at" {
                    if let Some(name) = string(v).strip_prefix("bone:") {
                        refs.entry(name.into())
                            .or_default()
                            .push(format!("{path}/at"));
                    }
                } else if !k.starts_with("x-") {
                    collect_bindings(v, &format!("{path}/{k}"), refs);
                }
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                collect_bindings(v, &format!("{path}/{i}"), refs);
            }
        }
        _ => (),
    }
}

pub(super) fn prepare(
    ctx: &CompileContext,
    asset: &Asset,
    doc: &mut Value,
    warnings: &mut Vec<Value>,
) -> Result<Value> {
    let model = &asset.model.model;
    let error =
        |code, text: String| CompileError::new(code, text).source(&asset.model.file, "/outliner");
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for bone in &model.bones {
        let name = bone.name.to_ascii_lowercase();
        if name.trim().is_empty()
            || name != name.trim()
            || name.chars().any(char::is_control)
            || PREFIXES.contains(&name.as_str())
            || !names.insert(name)
            || bone.uuid.is_empty()
            || !ids.insert(&bone.uuid)
        {
            return Err(error("ember.invalid_bone", bone.name.clone()));
        }
        if reserved(&bone.name) {
            warnings.push(json!({"code":"ember.behavior_bone","model":asset.id,"bone":bone.name}));
        }
    }
    let mut refs = BTreeMap::<String, Vec<String>>::new();
    for (key, entry) in entries(&asset.spec["director"]["locators"]) {
        refs.entry(string(entry).into())
            .or_default()
            .push(format!("{}/director/locators/{key}", asset.root()));
    }
    if !asset.fx && !model.locators.is_empty() {
        // These selectors can be shared by several casters. The project loader
        // already checked each caster, record every matching selector here.
        collect_bindings(&json!(ctx.project.combat), "/combat", &mut refs);
        if let Some(fx) = ctx.project.manifest.fields.get("fx") {
            collect_bindings(fx, "/fx", &mut refs);
        }
    }
    let mut aliases = BTreeMap::new();
    let mut locator_names = BTreeSet::new();
    let mut pending = BTreeMap::new();
    for loc in &model.locators {
        if loc.name.trim().is_empty()
            || loc.name.trim() != loc.name
            || loc.name.chars().any(char::is_control)
            || loc.uuid.is_empty()
            || !ids.insert(&loc.uuid)
            || !locator_names.insert(loc.name.to_ascii_lowercase())
        {
            return Err(error("ember.invalid_locator", loc.name.clone()));
        }
        let name = unique(&mut names, &loc.name);
        let node = json!({"uuid":loc.uuid,"name":name,"origin":loc.position,"rotation":loc.rotation,
                        "children":[],"export":true,"visibility":true});
        pending.insert(loc.uuid.clone(), group(doc, node));
        aliases.insert(loc.name.clone(), name);
    }
    for (i, animation) in doc
        .get_mut("animations")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .enumerate()
    {
        for (key, animator) in animation
            .get_mut("animators")
            .and_then(Value::as_object_mut)
            .into_iter()
            .flatten()
        {
            for (j, frame) in animator
                .get_mut("keyframes")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
                .enumerate()
            {
                for point in frame
                    .get_mut("data_points")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    let name = string(&point["locator"]);
                    if name.is_empty() {
                        continue;
                    }
                    let path = format!("/animations/{i}/animators/{key}/keyframes/{j}");
                    if let Some(mapped) = aliases.get(name) {
                        refs.entry(name.into()).or_default().push(path);
                        point["locator"] = json!(mapped);
                    } else if model.bone_index(name).is_none() {
                        return Err(CompileError::new("ember.missing_locator", name)
                            .source(&asset.model.file, &path));
                    }
                }
            }
        }
    }
    for (name, mapped) in &aliases {
        let references = refs.remove(name).unwrap_or_default();
        warnings.push(
            json!({"code":"ember.locator_bone","model":asset.id,"file":asset.model.file,
            "locator":name,"bone":mapped,"references":references,"renamed":name!=mapped}),
        );
    }
    if let Some(elements) = doc["elements"].as_array_mut() {
        elements.retain(|e| !matches!(string(&e["type"]), "locator" | "null_object"));
    }
    let mut tree = doc["outliner"].take();
    let nodes = tree
        .as_array_mut()
        .ok_or_else(|| error("ember.invalid_outliner", asset.id.into()))?;
    replace(nodes, &mut pending);
    nodes.extend(pending.into_values()); // Unparented locators live at the origin of the model.
    let turn = asset.spec["forward"] != "-z";
    if turn {
        let mut uuid = "00000000-0000-4000-8000-000000000000".to_owned();
        let mut i = 0;
        while ids.contains(&uuid) {
            i += 1;
            uuid = format!("00000000-0000-4000-8000-{i:012x}");
        }
        let root = group(
            doc,
            json!({"name":unique(&mut names,"ts_facing"),"uuid":uuid,"origin":[0,0,0],
            "rotation":[0,180,0],"children":tree,"visibility":true,"export":true}),
        );
        tree = json!([root]);
    }
    doc["outliner"] = tree;
    Ok(
        json!({"locators":aliases,"yawCorrection":if turn {180} else {0},
        "bones":names.len(),"scale":asset.spec["scale"].as_f64().unwrap_or(1.0)}),
    )
}
