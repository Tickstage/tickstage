//! The small vocabulary used by schema.rs and the combat/core schema.
//! This is intentionally not a general JSON Schema interpreter.
use super::*;
use schema::{ANCHOR, DEFINITIONS, ID, KEY, NS, PATH, SEMVER, SIZE};
use std::collections::BTreeSet;

fn numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
fn semver(s: &str) -> bool {
    fn parts(s: &str, pre: bool) -> bool {
        s.split('.').all(|p| {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && (!pre || !numeric(p) || p == "0" || !p.starts_with('0'))
        })
    }
    let (v, build) = s.split_once('+').map_or((s, None), |(v, b)| (v, Some(b)));
    let (v, pre) = v.split_once('-').map_or((v, None), |(v, p)| (v, Some(p)));
    v.split('.').count() == 3
        && v.split('.')
            .all(|n| numeric(n) && (n == "0" || !n.starts_with('0')))
        && build.is_none_or(|b| parts(b, false))
        && pre.is_none_or(|p| parts(p, true))
}
fn matches_pattern(p: &str, s: &str) -> bool {
    let lower = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let ident = |c: char| lower(c) || "_.-".contains(c);
    match p {
        ID => s.chars().next().is_some_and(lower) && s.chars().all(ident),
        schema::REASON => !s.is_empty() && !s.starts_with('<'),
        schema::FEATURE => s.split_once('.').is_some_and(|(a, b)| {
            let letter = |c: char| c.is_ascii_lowercase() || c == '_';
            !a.is_empty()
                && a.chars().all(letter)
                && b.starts_with(letter)
                && b.chars().all(|c| letter(c) || c.is_ascii_digit())
        }),
        NS => (2..=32).contains(&s.len()) && s.chars().all(|c| lower(c) || c == '_'),
        KEY => s.split_once(':').is_some_and(|(a, b)| {
            !a.is_empty()
                && !b.is_empty()
                && a.chars().all(ident)
                && b.chars().all(|c| ident(c) || c == '/')
        }),
        ANCHOR => {
            matches!(s, "actor" | "point" | "target")
                || s.strip_prefix("bone:").is_some_and(|name| !name.is_empty())
        }
        SIZE => s
            .split_once('x')
            .is_some_and(|(w, h)| numeric(w) && numeric(h)),
        PATH => load::safe(s),
        SEMVER => semver(s),
        other => panic!("unhandled schema pattern {other}"),
    }
}

pub(super) fn shape(ds: &mut ProjectDiagnostics, at: &Source, v: &Value, s: &Value) {
    if let Some(name) = s["$ref"].as_str().and_then(|r| r.strip_prefix("#/$defs/")) {
        return shape(ds, at, v, &DEFINITIONS[name]);
    }
    if let Some(ty) = s["type"].as_str() {
        let ok = match ty {
            "string" => v.is_string(),
            "integer" => v.is_i64() || v.is_u64(),
            "number" => v.is_number(),
            "object" => v.is_object(),
            "array" => v.is_array(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            _ => false,
        };
        if !ok {
            ds.error(at, "wrong_type", format!("expected {ty}"));
            return;
        }
    }
    if s.get("const").is_some_and(|c| c != v)
        || s["enum"].as_array().is_some_and(|a| !a.contains(v))
        || s["not"].get("const") == Some(v)
    {
        ds.error(at, "invalid_value", format!("unexpected {v}"));
    }
    if let Some(n) = v.as_f64() {
        if s["minimum"].as_f64().is_some_and(|m| n < m)
            || s["maximum"].as_f64().is_some_and(|m| n > m)
            || s["exclusiveMinimum"].as_f64().is_some_and(|m| n <= m)
        {
            ds.error(at, "out_of_range", format!("out of range: {n}"));
        }
    }
    if let Some(text) = v.as_str() {
        if let Some(p) = s["pattern"].as_str() {
            if !matches_pattern(p, text) {
                ds.error(
                    at,
                    if p == PATH {
                        "path_escape"
                    } else {
                        "invalid_value"
                    },
                    format!("expected {p}"),
                );
            }
        }
        let n = text.chars().count() as u64;
        if s["minLength"].as_u64().is_some_and(|m| n < m)
            || s["maxLength"].as_u64().is_some_and(|m| n > m)
        {
            ds.error(at, "invalid_length", "invalid string length");
        }
    }
    if let Some(a) = v.as_array() {
        if s["minItems"].as_u64().is_some_and(|m| (a.len() as u64) < m)
            || s["maxItems"].as_u64().is_some_and(|m| (a.len() as u64) > m)
        {
            ds.error(at, "invalid_length", "invalid number of items");
        }
        if let Some(item) = s.get("items") {
            for (i, x) in a.iter().enumerate() {
                shape(ds, &at.child(i), x, item);
            }
        }
    }
    for keyword in ["oneOf", "anyOf"] {
        let Some(branches) = s[keyword].as_array() else {
            continue;
        };
        // Prefer a branch selected by the discriminator, even when several
        // fields in that branch are invalid. Keep their original pointers.
        // Each Effect variant has a distinct tag. Only visit its own children.
        // Trying every recursive effects[] branch would be exponential in depth.
        if branches
            .iter()
            .all(|b| b["properties"]["type"].get("const").is_some())
        {
            if let Some(branch) = branches
                .iter()
                .find(|b| b["properties"]["type"]["const"] == v["type"])
            {
                shape(ds, at, v, branch);
            } else {
                ds.error(&at.child("type"), "invalid_value", "unknown effect type");
            }
            continue;
        }
        let mut best = None;
        let mut count = 0;
        for branch in branches {
            let mut candidate = ProjectDiagnostics::default();
            shape(&mut candidate, at, v, branch);
            let discriminator = entries(&branch["properties"])
                .any(|(key, field)| field.get("const").is_some_and(|c| c == &v[key]));
            let same_type = branch["type"] == "object" && v.is_object()
                || branch["type"] == "string" && v.is_string()
                || branch["type"] == "integer" && v.is_number()
                || branch.get("$ref").is_some() && v.is_object();
            if candidate.errors.is_empty() {
                count += 1;
            }
            let rank = (
                !candidate.errors.is_empty(),
                !discriminator,
                !same_type,
                candidate.errors.len(),
            );
            if best.as_ref().is_none_or(|(prev, _)| rank < *prev) {
                best = Some((rank, candidate));
            }
        }
        if count > 1 && keyword == "oneOf" {
            ds.error(at, "invalid_value", "mutually exclusive fields");
        }
        if let Some((_, chosen)) = best {
            ds.errors.extend(chosen.errors);
            ds.warnings.extend(chosen.warnings);
        }
    }
    if let Some(m) = v.as_object() {
        for key in items(&s["required"]).filter_map(Value::as_str) {
            if !m.contains_key(key) {
                ds.error(&at.child(key), "missing_field", format!("missing {key}"));
            }
        }
        for (key, x) in m {
            let loc = at.child(key);
            if let Some(names) = s.get("propertyNames") {
                shape(ds, &loc, &json!(key), names);
            }
            if let Some(field) = s["properties"].get(key) {
                shape(ds, &loc, x, field);
            } else if key.starts_with("x-") && s["patternProperties"].get("^x-").is_some() {
                ds.warn(&loc, "extension", format!("preserving extension {key}"));
            } else if s["additionalProperties"] == false {
                ds.error(&loc, "unknown_field", format!("unknown {key}"));
            } else if s["additionalProperties"].is_object() {
                shape(ds, &loc, x, &s["additionalProperties"]);
            }
        }
    }
}

// Use the same reference walk for validation and for the reachability closure.
// Do not walk user-defined resource names, metadata, animation bindings or x-*.
pub(super) fn references(v: &Value, at: &Source, f: &mut impl FnMut(&'static str, &str, &Source)) {
    for (k, x) in entries(v) {
        let loc = at.child(k);
        let table = match k.as_str() {
            "ability" | "primaryAbility" => "skills",
            "status" | "targetLacksStatus" | "selfLacksStatus" | "selfHasStatus" => "statuses",
            "template" | "mobRef" => "mobs",
            "drops" => "drops",
            "model" => "models",
            "abilities" | "templates" => {
                for (i, y) in items(x).enumerate() {
                    if let Some(id) = y.as_str() {
                        f(
                            if k == "abilities" { "skills" } else { "mobs" },
                            id,
                            &loc.child(i),
                        );
                    } else {
                        references(y, &loc.child(i), f);
                    }
                }
                continue;
            }
            "fx" => {
                visit_fx(x, &loc, &mut |_, v, source| {
                    if let Some(id) = v.as_str() {
                        f("fx", id, source);
                    } else if let Some(id) = v["ref"].as_str() {
                        f("fx", id, &source.child("ref"));
                    }
                });
                continue;
            }
            "actors" | "statuses" | "inputs" | "phases" | "rules" | "effects" | "onEnter"
            | "onTick" | "onSpawn" | "onDeath" => {
                for (i, y) in items(x).enumerate() {
                    references(y, &loc.child(i), f);
                }
                continue;
            }
            "brain" | "hooks" | "when" | "overrides" => {
                references(x, &loc, f);
                continue;
            }
            _ => continue,
        };
        if let Some(id) = x.as_str() {
            f(table, id, &loc);
        }
    }
}
pub(super) fn visit_fx(v: &Value, at: &Source, f: &mut impl FnMut(&str, &Value, &Source)) {
    if v.is_string() || v.get("ref").is_some() {
        f("", v, at);
    } else {
        for (key, value) in entries(v) {
            if !key.starts_with("x-") {
                f(key, value, &at.child(key));
            }
        }
    }
}

pub(super) fn cross(
    ds: &mut ProjectDiagnostics,
    root: &Value,
    data: &Value,
    sources: &SourceMap,
    visuals: &Value,
) {
    let mut ids = BTreeMap::<_, BTreeSet<&str>>::new();
    for (name, _) in TABLES {
        ids.insert(
            name,
            items(&data[name])
                .filter_map(|x| x["id"].as_str())
                .collect(),
        );
    }
    for name in ["models", "fx"] {
        ids.insert(
            name,
            entries(&root[name]).map(|(k, _)| k.as_str()).collect(),
        );
    }
    let sim_templates = items(&data["encounters"])
        .flat_map(|e| items(&e["templates"]))
        .filter_map(|t| t["id"].as_str())
        .collect::<BTreeSet<_>>();
    for (name, topic) in TABLES {
        for (index, x) in items(&data[name]).enumerate() {
            let source = &sources[&format!("/combat/{name}/{index}")];
            let inline = items(&x["templates"])
                .filter_map(|t| t["id"].as_str())
                .collect::<BTreeSet<_>>();
            references(x, source, &mut |table, id, at| {
                if ids[table].contains(id)
                    || table == "mobs"
                        && at.pointer.ends_with("/template")
                        && (inline.contains(id)
                            || name != "encounters" && sim_templates.contains(id))
                {
                    return;
                }
                // A simulation-only actor may use a director byModel key without a bbmodel.
                if table == "models"
                    && name == "encounters"
                    && id.contains(':')
                    && visuals["actors"]["byModel"].get(id).is_some()
                    && !at.pointer.contains("/overrides/")
                {
                    return;
                }
                let code = match table {
                    "models" => "unknown_model_ref",
                    "fx" => "unknown_fx_ref",
                    "skills" => "unknown_skill_ref",
                    "statuses" => "unknown_status_ref",
                    "drops" => "unknown_drop_ref",
                    _ => "unknown_mob_ref",
                };
                ds.error(at, code, format!("unknown {table} id {id}"));
            });
            if matches!(topic, SchemaTopic::Drop) {
                let range = |ds: &mut ProjectDiagnostics, x: &Value, at: &Source| {
                    if x["min"].as_u64() > x["max"].as_u64() {
                        ds.error(&at.child("max"), "invalid_range", "max must be >= min");
                    }
                };
                for k in ["xp", "rolls"] {
                    range(ds, &x[k], &source.child(k));
                }
                for (i, e) in items(&x["entries"]).enumerate() {
                    range(
                        ds,
                        &e["item"]["amount"],
                        &source
                            .child("entries")
                            .child(i)
                            .child("item")
                            .child("amount"),
                    );
                }
            }
            for key in ["actors", "templates", "phases"] {
                let mut seen = BTreeSet::new();
                for (i, y) in items(&x[key]).enumerate() {
                    let loc = source.child(key).child(i);
                    if let Some(id) = y.as_str().or_else(|| y["id"].as_str()) {
                        if !seen.insert(id) {
                            ds.error(
                                &if y.is_object() {
                                    loc.child("id")
                                } else {
                                    loc.clone()
                                },
                                "duplicate_id",
                                id,
                            );
                        }
                    }
                    if key == "actors"
                        && y["kind"] == "mob"
                        && y["team"].is_null()
                        && y["overrides"]["defaultTeam"].is_null()
                        && items(&data["mobs"])
                            .any(|m| m["id"] == y["mobRef"] && m["defaultTeam"].is_null())
                    {
                        ds.error(
                            &loc.child("team"),
                            "missing_field",
                            "actor needs team or mob.defaultTeam",
                        );
                    }
                    if let Some(primary) = y["primaryAbility"].as_str() {
                        if !items(&y["abilities"]).any(|a| a == primary) {
                            ds.error(
                                &loc.child("primaryAbility"),
                                "unknown_skill_ref",
                                "primaryAbility not in actor abilities",
                            );
                        }
                    }
                }
            }
        }
    }
    for (i, id) in items(&root["targets"]["mythicMobs"]["exportMobs"]).enumerate() {
        if !ids["mobs"].contains(string(id)) {
            ds.error(
                &Source::new(MANIFEST, &format!("/targets/mythicMobs/exportMobs/{i}")),
                "unknown_mob_ref",
                string(id),
            );
        }
    }
}
