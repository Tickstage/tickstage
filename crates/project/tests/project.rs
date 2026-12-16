use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tickstage_project::*;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn projects() -> PathBuf {
    repo().join("examples/projects")
}
fn prism() -> LoadedProject {
    load_project(&projects().join("prism-choir")).unwrap()
}
fn temp(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&p).unwrap();
    p
}
fn doc(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn put(path: impl AsRef<Path>, value: &Value) {
    fs::write(path, format!("{value:#}\n")).unwrap();
}
fn cli(args: &[&str], ok: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_tickstage-project"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn combat(args: &[&str]) -> Value {
    let o = Command::new(repo().join("combat/core/combat"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{} {}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn prism_seed_7_uses_the_real_core() {
    let out = temp("seed").join("prism.json");
    let report = cli(
        &[
            "materialize",
            projects().join("prism-choir").to_str().unwrap(),
            "--encounter",
            "prism-choir",
            "--out",
            out.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(
        doc(&out),
        doc(repo().join("examples/combat/prism-choir.encounter.json"))
    );
    assert_eq!(
        report["meta"]["playerSlots"]["warden"]["primaryAbility"],
        "aegis_slam"
    );
    assert_eq!(
        report["meta"]["mobDrops"]["colossus"]["id"],
        "prism_colossus_drops"
    );
    assert_eq!(
        report["fxBindings"]["bindings"]["fx.prism_shatter"]["on"],
        json!(["phase"])
    );
    let summary = combat(&[
        "simulate",
        out.to_str().unwrap(),
        "--seed",
        "7",
        "--summary-only",
    ]);
    assert_eq!(summary["outcome"]["digest"], "cef5ebfe7646514d");
}

/// The first differing JSON Pointer and both values; missing is shown as "<absent>".
fn first_diff(a: &Value, b: &Value, at: String) -> (String, String, String) {
    let child = |k: &str| format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
    let show = |v: Option<&Value>| v.map_or("<absent>".into(), |v| v.to_string());
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) if p == q => {}
                    (Some(p), Some(q)) => return first_diff(p, q, child(k)),
                    (p, q) => return (child(k), show(p), show(q)),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for i in 0..x.len().max(y.len()) {
                match (x.get(i), y.get(i)) {
                    (Some(p), Some(q)) if p == q => {}
                    (Some(p), Some(q)) => return first_diff(p, q, child(&i.to_string())),
                    (p, q) => return (child(&i.to_string()), show(p), show(q)),
                }
            }
        }
        _ => {}
    }
    (at, a.to_string(), b.to_string())
}

#[test]
fn first_diff_reports_one_pointer() {
    let a = json!({"a/b":[1,{"c~":2}],"same":true});
    let b = json!({"a/b":[1,{"c~":3}],"same":true});
    assert_eq!(
        first_diff(&a, &b, String::new()),
        ("/a~1b/1/c~0".into(), "2".into(), "3".into())
    );
    let (at, x, y) = first_diff(&json!({"k":[1]}), &json!({"k":[1,2]}), String::new());
    assert_eq!(
        (at.as_str(), x.as_str(), y.as_str()),
        ("/k/1", "<absent>", "2")
    );
}

#[test]
fn all_examples_validate_and_materialize_from_split_sources() {
    let mut names = vec![];
    let mut pinned = vec![];
    for dir in fs::read_dir(projects()).unwrap() {
        let path = dir.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        let loaded = load_project(&path).unwrap();
        let ir = &loaded.ir;
        names.push(ir.manifest.id.clone());
        let report = cli(&["validate", path.to_str().unwrap()], true);
        assert_eq!(report["ok"], true);
        assert!(ir.manifest.fields["preview"].get("encounter").is_none());
        if matches!(
            ir.manifest.id.as_str(),
            "prism-choir" | "paper-party-ai" | "bramble-gate"
        ) {
            let id = &ir.combat.encounters[0].id;
            let file = format!("examples/combat/{id}.encounter.json");
            let input = doc(repo().join(&file));
            let output = materialize_encounter(ir, id, None).unwrap();
            if output.encounter != input {
                let (at, a, b) = first_diff(&output.encounter, &input, String::new());
                panic!(
                    "{}: materialized {a}, {file} has {b} at {at:?}",
                    ir.manifest.id
                );
            }
            pinned.push(ir.manifest.id.clone());
        }
        for e in &ir.combat.encounters {
            let output = materialize_encounter(ir, &e.id, None).unwrap();
            let file = temp("enc").join("out.json");
            put(&file, &output.encounter);
            assert_eq!(combat(&["validate", file.to_str().unwrap()])["ok"], true);
        }
    }
    for name in [
        "lantern-orbit",
        "spore-bloom",
        "pillar-gate",
        "bramble-gate",
        "prism-choir",
        "paper-party-ai",
    ] {
        assert!(names.iter().any(|n| n == name));
    }
    for name in ["bramble-gate", "prism-choir", "paper-party-ai"] {
        assert!(pinned.iter().any(|n| n == name));
    }
}

/// schemas/v1 is generated: `tickstage-project schema <topic>`, then formatted
/// with two-space indentation.
#[test]
fn schemas_match_checked_in_artifacts_and_core() {
    assert_eq!(
        combat(&["schema", "encounter"]),
        doc(repo().join("crates/project/src/core.schema.json"))
    );
    for name in [
        "project",
        "mob",
        "skill",
        "drop",
        "encounter",
        "status",
        "fx-ref",
    ] {
        assert_eq!(
            cli(&["schema", name], true),
            doc(repo().join(format!("schemas/v1/{name}.schema.json")))
        );
    }
    assert_eq!(
        json_schema(SchemaTopic::Skill)["$defs"]["Effect"]["oneOf"]
            .as_array()
            .unwrap()
            .len(),
        15
    );
    assert_eq!(
        cli(&["schema", "other"], false)["errors"][0]["code"],
        "usage"
    );
}

#[test]
fn deterministic_snapshot_variants_and_round_trip() {
    let p = prism();
    let again = prism();
    assert_eq!(p.input_hashes, again.input_hashes);
    assert_eq!(
        p.input_hashes["fx/rune_crystal/textures/disc_dormant.png"].len(),
        64
    );
    let ir = &p.ir;
    let short = materialize_encounter(ir, "prism-choir", Some("short-warn")).unwrap();
    assert_eq!(
        short.encounter["abilities"][16]["effects"][0]["warnTicks"],
        18
    );
    let mixed = materialize_encounter(ir, "prism-choir", Some("mixed")).unwrap();
    assert_eq!(mixed.encounter["inputs"].as_array().unwrap().len(), 7);
    let base = materialize_encounter(ir, "prism-choir", None).unwrap();
    assert_eq!(
        base.encounter["abilities"][16]["effects"][0]["warnTicks"],
        26
    );
    assert_eq!(
        json!(base),
        json!(materialize_encounter(&again.ir, "prism-choir", None).unwrap())
    );
    let a = temp("roundtrip");
    write_project(ir, &a).unwrap();
    let reloaded = load_project(&a).unwrap();
    let b = temp("written");
    write_project(&reloaded.ir, &b).unwrap();
    assert_eq!(
        reloaded.input_hashes,
        load_project(&b).unwrap().input_hashes
    );
    assert_eq!(
        json!(materialize_encounter(&reloaded.ir, "prism-choir", None).unwrap()),
        json!(base)
    );
    assert_eq!(actor_pack_spec(ir).actors.len(), 7);
}

#[test]
fn scenes_and_delivery_inputs_are_native() {
    let p = prism();
    let ward = materialize_fx_scene(&p.ir, "fx.prism_shatter", None).unwrap();
    assert!(studio_core::parse_scene_value(&ward.input).is_ok());
    assert_eq!(ward.input["x-layers"][0]["kind"], "model");
    assert!(ward.material_tracks.unwrap().is_file());
    let source = materialize_fx_scene(&p.ir, "rune_crystal", None).unwrap();
    assert_eq!(source.input["format"], "studio-fx-source");
    assert!(source.base_dir.join("models/crystal.json").is_file());
    let spark = materialize_fx_scene(&p.ir, "fx.slam_hit", None).unwrap();
    assert_eq!(spark.kind, "vanilla");
    let p = load_project(&projects().join("lantern-orbit")).unwrap();
    let storm = materialize_fx_scene(&p.ir, "lantern-orbit", Some("storm")).unwrap();
    assert_eq!(storm.input["seed"], 9);
    assert_eq!(storm.input["emitters"][0]["count"], 6);
    assert_eq!(storm.input["emitters"].as_array().unwrap().len(), 4);
    studio_core::parse_scene_value(&storm.input).unwrap();
}

#[test]
fn aggregates_diagnostics_at_original_source_pointers() {
    let p = temp("broken");
    write_project(&prism().ir, &p).unwrap();
    let m = p.join(MANIFEST);
    let mut root = doc(&m);
    root["namespace"] = json!("minecraft");
    root["version"] = json!(2);
    root["models"]["hero_guardian"]["actions"]["idle"] = json!("missing");
    root["fx"]["fx.prism_shatter"]["play"][0]["animation"] = json!("missing");
    root["fx"]["fx.slam_arc"]["anchor"] = json!({"at":"bone:unknown"});
    root["unexpected/key~"] = json!(true);
    root["x-tool"] = json!({"foo":"bar"});
    put(&m, &root);
    let edit = |table: &str, change: fn(&mut Value)| {
        let f = p.join(root["combat"][table][0].as_str().unwrap());
        let mut v = doc(&f);
        change(&mut v);
        put(f, &v);
    };
    edit("mobs", |v| {
        v[0]["drops"] = json!("typo");
        v[0]["abilities"][0] = json!("typo");
        v[0]["phases"][1]["fx"]["ref"] = json!("typo");
        v[1]["model"] = json!("typo");
        v[0]["phases"][1]["onEnter"][1]["template"] = json!("typo");
    });
    edit("skills", |v| {
        v[0]["effects"] =
            json!([{"type":"delay","ticks":0,"effects":[{"type":"status","status":"bad"}]}]);
        v[1]["id"] = v[0]["id"].clone();
    });
    edit("drops", |v| {
        v[0]["entries"][0]["chance"] = json!(2);
        v[0]["entries"][0]["item"]["amount"]["max"] = json!(1);
    });
    let report = validate_project(&p, false);
    assert!(!report.ok);
    let has = |code: &str, file: &str, pointer: &str| {
        assert!(
            report
                .errors
                .iter()
                .any(|d| d.code == code && d.source.file == file && d.source.pointer == pointer),
            "missing {code} {pointer} in {:#?}",
            report.errors
        )
    };
    has("unknown_field", MANIFEST, "/unexpected~1key~0");
    has("invalid_value", MANIFEST, "/namespace");
    has(
        "unknown_model_anim",
        MANIFEST,
        "/models/hero_guardian/actions/idle",
    );
    has(
        "unknown_model_anim",
        MANIFEST,
        "/fx/fx.prism_shatter/play/0/animation",
    );
    has("unknown_model_bone", MANIFEST, "/fx/fx.slam_arc/anchor/at");
    let mobs = "combat/mobs/definitions.json";
    has("unknown_drop_ref", mobs, "/0/drops");
    has("unknown_skill_ref", mobs, "/0/abilities/0");
    has("unknown_model_ref", mobs, "/1/model");
    has("unknown_fx_ref", mobs, "/0/phases/1/fx/ref");
    has("unknown_mob_ref", mobs, "/0/phases/1/onEnter/1/template");
    has(
        "unknown_status_ref",
        "combat/skills/definitions.json",
        "/0/effects/0/effects/0/status",
    );
    has("duplicate_id", "combat/skills/definitions.json", "/1/id");
    has(
        "out_of_range",
        "combat/drops/definitions.json",
        "/0/entries/0/chance",
    );
    has(
        "invalid_range",
        "combat/drops/definitions.json",
        "/0/entries/0/item/amount/max",
    );
    assert_eq!(report.warnings[0].source.pointer, "/x-tool");
}

fn basic() -> Value {
    json!({"format":"tickstage.project","version":1,"id":"test","packageVersion":"1.0.0","namespace":"tests","minecraft":"1.21.11"})
}
#[test]
fn extensions_strict_mode_and_scripts() {
    let p = temp("strict");
    let mut root = basic();
    root["x-editor"] = json!(42);
    root["fx"] = json!({"spin":{"kind":"script","script":"spin.ts"}});
    fs::write(p.join("spin.ts"), "throw new Error('do not run');").unwrap();
    put(p.join(MANIFEST), &root);
    assert!(validate_project(&p, false).ok);
    assert!(!validate_project(&p, true).ok);
    let ir = load_project(&p).unwrap().ir;
    assert_eq!(
        materialize_fx_scene(&ir, "spin", None).unwrap_err().errors[0].code,
        "script_untrusted"
    );
    let out = temp("strict-copy");
    write_project(&ir, &out).unwrap();
    assert_eq!(doc(out.join(MANIFEST)), root);
}

#[test]
fn paths_cannot_escape() {
    let parent = temp("paths");
    let p = parent.join("root");
    fs::create_dir(&p).unwrap();
    put(parent.join("outside.json"), &json!([]));
    let mut root = basic();
    let mut paths = vec!["../outside.json", "/etc/passwd", "C:\\outside.json"];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(parent.join("outside.json"), p.join("link.json")).unwrap();
        paths.push("link.json");
    }
    root["combat"] = json!({"skills":paths});
    put(p.join(MANIFEST), &root);
    let report = validate_project(&p, false);
    for i in 0..paths.len() {
        assert!(report
            .errors
            .iter()
            .any(|d| d.code == "path_escape" && d.source.pointer == format!("/combat/skills/{i}")));
    }
    let mut ir = ProjectIR::new(serde_json::from_value(basic()).unwrap());
    ir.assets.insert("../outside.json".into(), vec![]);
    assert!(write_project(&ir, &p).is_err());
    assert_eq!(doc(parent.join("outside.json")), json!([]));
}

/// Every manifest field that names a file or directory of the project, in
/// every example, rejects a non-canonical spelling with exactly one report.
#[test]
fn every_manifest_path_is_reported_once() {
    fn leaves(v: &Value, at: String, out: &mut Vec<(String, String)>) {
        let key = |k: &str| format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
        match v {
            Value::Object(m) => m.iter().for_each(|(k, x)| leaves(x, key(k), out)),
            Value::Array(a) => a
                .iter()
                .enumerate()
                .for_each(|(i, x)| leaves(x, key(&i.to_string()), out)),
            Value::String(s) => out.push((at, s.clone())),
            _ => {}
        }
    }
    let mut checked = vec![];
    for dir in fs::read_dir(projects()).unwrap() {
        let src = dir.unwrap().path();
        let p = temp("every-path");
        write_project(&load_project(&src).unwrap().ir, &p).unwrap();
        let root = doc(p.join(MANIFEST));
        let mut all = vec![];
        leaves(&root, String::new(), &mut all);
        let paths: Vec<_> = all
            .into_iter()
            .filter(|(_, v)| v.contains(['/', '.']) && p.join(v).exists())
            .collect();
        assert!(!paths.is_empty(), "{}", src.display());
        for (pointer, value) in paths {
            let mut broken = root.clone();
            *broken.pointer_mut(&pointer).unwrap() = json!(if value.contains('/') {
                value.replacen('/', "//", 1)
            } else {
                format!("./{value}")
            });
            put(p.join(MANIFEST), &broken);
            let report = validate_project(&p, false);
            let n = report
                .errors
                .iter()
                .filter(|d| d.code == "path_escape" && d.source.pointer == pointer)
                .count();
            assert_eq!(n, 1, "{} {pointer}: {:#?}", src.display(), report.errors);
            checked.push(pointer);
        }
    }
    // The three complete encounters formerly listed under preview are gone.
    // Keep coverage for every remaining file and reject the old field itself.
    assert!(checked.len() >= 69, "{checked:#?}");
    assert!(!checked.iter().any(|p| p == "/preview/encounter"));
}

#[test]
fn complete_agent_encounters_are_not_project_inputs() {
    for name in ["bramble-gate", "prism-choir", "paper-party-ai"] {
        let src = projects().join(name);
        let p = temp("removed-preview");
        write_project(&load_project(&src).unwrap().ir, &p).unwrap();
        let mut root = doc(p.join(MANIFEST));
        root["preview"]["encounter"] = json!("encounter.json");
        put(p.join(MANIFEST), &root);
        let report = validate_project(&p, false);
        assert!(report
            .errors
            .iter()
            .any(|e| e.code == "unknown_field" && e.source.pointer == "/preview/encounter"));
        assert!(!src.join("encounter.json").exists());
        assert!(!src
            .join("ai/party-warden-first/prism-choir.encounter.json")
            .exists());
    }
}

#[test]
fn non_canonical_paths_are_reported_once_where_written() {
    let p = temp("canonical");
    write_project(
        &load_project(&projects().join("lantern-orbit")).unwrap().ir,
        &p,
    )
    .unwrap();
    assert!(validate_project(&p, false).ok);
    let mut root = doc(p.join(MANIFEST));
    let fx = &mut root["fx"]["lantern-orbit"];
    fx["base"] = json!("scene//base.json");
    fx["include"][0] = json!("scene/./embers.json");
    root["models"] = json!({"m":{"bbmodel":"assets/m.bbmodel/"}});
    root["combat"] = json!({"skills":["a:b.json"]});
    put(p.join(MANIFEST), &root);
    let report = validate_project(&p, false);
    for pointer in [
        "/fx/lantern-orbit/base",
        "/fx/lantern-orbit/include/0",
        "/models/m/bbmodel",
        "/combat/skills/0",
    ] {
        let n = report
            .errors
            .iter()
            .filter(|d| d.code == "path_escape" && d.source.pointer == pointer)
            .count();
        assert_eq!(n, 1, "{pointer}: {:#?}", report.errors);
    }
    // Keep in step with agent/test/project-paths.test.ts.
    for (path, ok) in [
        ("scene/base.json", true),
        (".hidden/a.json", true),
        ("...", true),
        ("..b/x", true),
        ("a//b", false),
        ("./a", false),
        ("a/.", false),
        ("a/", false),
        ("/a", false),
        ("a/../b", false),
        ("..", false),
        ("a:b", false),
        ("C:/x", false),
        ("a\\b", false),
        ("a\0b", false),
        ("a\n/../b", false),
        ("", false),
    ] {
        let p = temp("case");
        let mut root = basic();
        root["combat"] = json!({ "skills": [path] });
        put(p.join(MANIFEST), &root);
        let report = validate_project(&p, false);
        let escaped = report.errors.iter().any(|d| d.code == "path_escape");
        assert_eq!(escaped, !ok, "{path:?}: {:#?}", report.errors);
    }
}

#[test]
fn script_dependencies_report_each_bad_path_once() {
    let p = temp("deps");
    let mut root = basic();
    root["fx"] = json!({"spin":{"kind":"script","script":"spin.ts","deps":["assets//foo","deps"]}});
    fs::write(p.join("spin.ts"), "").unwrap();
    fs::create_dir(p.join("deps")).unwrap();
    #[cfg(unix)]
    for name in ["a:b", "c:d"] {
        fs::write(p.join("deps").join(name), "").unwrap();
    }
    put(p.join(MANIFEST), &root);
    let report = validate_project(&p, false);
    let at = |pointer: &str| {
        report
            .errors
            .iter()
            .filter(|d| d.code == "path_escape" && d.source.pointer == pointer)
            .map(|d| d.message.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(at("/fx/spin/deps/0").len(), 1, "{:#?}", report.errors);
    // One directory entry, so each rejected file is named in its own report.
    #[cfg(unix)]
    {
        let mut inside = at("/fx/spin/deps/1");
        inside.sort();
        assert_eq!(inside, ["deps/a:b", "deps/c:d"]);
    }
}

#[test]
fn recursive_closure_local_overrides_and_binding_disambiguation() {
    let p = temp("closure");
    let mut root = basic();
    root["fx"] =
        json!({"spark":{"kind":"vanilla","sounds":[{"sound":"minecraft:block.bell.use"}]}});
    root["combat"] = json!({"encounters":["enc.json"],"skills":["skills.json"],"statuses":["status.json"],"mobs":["mobs.json"]});
    put(p.join(MANIFEST), &root);
    put(
        p.join("mobs.json"),
        &json!([
            {"id":"boss","role":"boss","defaultTeam":"one","hp":80,"abilities":["summon"]},
            {"id":"minion","role":"add","hp":10,"abilities":["sting"]},
            {"id":"unused","role":"mob","hp":15}
        ]),
    );
    put(
        p.join("skills.json"),
        &json!([
            {"id":"sting","target":"enemy","effects":[{"type":"damage","amount":2,"fx":{"ref":"spark","at":"target"}}]},
            {"id":"unused","target":"self","effects":[]},
            {"id":"summon","target":"self","fx":{"cast":"spark"},"effects":[{"type":"status","status":"hive"}],"damageProfile":{"kind":"magic"}}
        ]),
    );
    put(
        p.join("status.json"),
        &json!({"id":"hive","durationTicks":2,"tickEveryTicks":1,"onTick":[{"type":"spawn","template":"minion"}]}),
    );
    put(
        p.join("enc.json"),
        &json!({"id":"duel","seed":3,"maxTicks":20,"arena":{"shape":"circle","center":[0,0,0],"radius":5},
        "actors":[{"kind":"mob","mobRef":"boss","id":"b","pos":[0,0,0],"overrides":{"hp":42}},{"kind":"sim_actor","team":"two","id":"s","pos":[1,0,1],"role":"npc","hp":60}]}),
    );
    let loaded = load_project(&p).unwrap();
    let m = materialize_encounter(&loaded.ir, "duel", None).unwrap();
    let e = &m.encounter;
    assert_eq!(e["actors"][0]["hp"], 42);
    assert_eq!(e["actors"][0]["team"], "one");
    assert_eq!(e["templates"][0]["id"], "minion");
    assert_eq!(e["templates"].as_array().unwrap().len(), 1);
    assert_eq!(e["abilities"][0]["id"], "sting");
    assert_eq!(e["abilities"][1]["id"], "summon");
    assert_eq!(e["abilities"].as_array().unwrap().len(), 2);
    assert!(e["abilities"][1].get("damageProfile").is_none());
    assert_eq!(m.meta.damage_profiles["summon"]["kind"], "magic");
    assert_eq!(m.fx_bindings.bindings.len(), 2);
    assert_eq!(m.fx_bindings.bindings["spark"]["on"], json!(["hit"]));
    assert_eq!(m.fx_bindings.bindings["spark#1"]["at"], "actor");
    assert_eq!(loaded.source_map["/combat/statuses/0"].pointer, "");
}

#[test]
fn duplicate_registry_keys_are_not_silently_overwritten() {
    let p = temp("duplicates");
    let raw = basic().to_string();
    let entries =
        r#""fx":{"spark":{"kind":"vanilla","sounds":[]},"spark":{"kind":"vanilla","sounds":[]}}"#;
    fs::write(
        p.join(MANIFEST),
        format!("{},{entries}}}", raw.trim_end_matches('}')),
    )
    .unwrap();
    let report = validate_project(&p, false);
    assert!(report
        .errors
        .iter()
        .any(|e| e.code == "duplicate_id" && e.source.pointer == "/fx/spark"));
}

#[test]
fn references_retain_source_locations_in_variants_and_external_inputs() {
    let p = temp("variants");
    let loaded = prism();
    let src = loaded
        .source("/combat/skills/16/effects/0/warnTicks")
        .unwrap();
    assert_eq!(src.file, "combat/skills/core.json");
    assert_eq!(src.pointer, "/16/effects/0/warnTicks");
    write_project(&loaded.ir, &p).unwrap();
    let mut manifest = doc(p.join(MANIFEST));
    manifest["preview"]["encounterVariants"]["short-warn"]["set"]
        ["abilities[id=facet_cleave].effects[0].warnTicks"] = json!(-1);
    put(p.join(MANIFEST), &manifest);
    let report = validate_project(&p, false);
    assert!(report.errors.iter().any(|e|e.source.file==MANIFEST&&e.source.pointer=="/preview/encounterVariants/short-warn/set/abilities[id=facet_cleave].effects[0].warnTicks"&&e.code=="out_of_range"));
    let mut inputs = doc(p.join("inputs/mixed.json"));
    inputs[2]["ability"] = json!("absent");
    put(p.join("inputs/mixed.json"), &inputs);
    let bad = validate_project(&p, false);
    assert!(bad
        .errors
        .iter()
        .any(|e| e.source.file == "inputs/mixed.json"
            && e.source.pointer == "/2/ability"
            && e.code == "unknown_skill_ref"));
}

#[test]
fn fx_anchor_uses_the_casters_model_and_binding_overrides() {
    let p = temp("anchor");
    write_project(&prism().ir, &p).unwrap();
    let file = p.join("combat/skills/definitions.json");
    let mut skills = doc(&file);
    skills[0]["fx"]["release"] = json!({"ref":"fx.slam_arc","at":"bone:hand_r","followYaw":true,"yOffset":1,"channel":"arc"});
    put(&file, &skills);
    let ir = load_project(&p).unwrap().ir;
    let m = materialize_encounter(&ir, "prism-choir", None).unwrap();
    let binding = &m.fx_bindings.bindings["fx.slam_arc"];
    assert_eq!(binding["bone"], "hand_r");
    assert_eq!(binding["at"], "bone");
    assert_eq!(binding["followYaw"], true);
    assert_eq!(binding["channel"], "arc");
    skills[0]["fx"]["release"]["at"] = json!("bone:nonexistent");
    put(&file, &skills);
    let report = validate_project(&p, false);
    assert!(report
        .errors
        .iter()
        .any(|d| d.code == "unknown_model_bone" && d.source.pointer == "/0/fx/release/at"));
}

#[test]
fn acceptance_features_allow_digits_inside_the_name_only() {
    let dir = temp("features");
    let mut manifest = basic();
    for (name, valid) in [
        ("mm.area_3d_distance", true),
        ("mm.range_3d", true),
        ("mm.3d", false),
        ("m2.range", false),
        ("mm.a٣", false),
        ("mm.", false),
        ("a.b.c", false),
        ("mm.UPPER", false),
    ] {
        manifest["targets"]["mythicMobs"]["accept"] = json!([{
            "feature": name, "action":"approximate", "reason":"flat arena"
        }]);
        put(dir.join(MANIFEST), &manifest);
        assert_eq!(validate_project(&dir, true).ok, valid, "{name}");
    }
}
