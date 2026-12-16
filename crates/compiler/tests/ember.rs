//! Public assets only. A13 exercises the optional external tools and game client.
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use tickstage_project::MANIFEST;

struct Example(PathBuf);

impl Example {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "ember {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects/prism-choir");
        fs::copy(
            src.join("assets/models/prism_colossus.bbmodel"),
            root.join("prism_colossus.bbmodel"),
        )
        .unwrap();
        let example = Self(root);
        example.write(MANIFEST,json!({
            "format":"tickstage.project","version":1,"id":"test","namespace":"example",
            "packageVersion":"1.0.0","minecraft":"1.21.11","models":{"boss":{"bbmodel":"prism_colossus.bbmodel"}}
        }));
        example
    }
    fn write(&self, path: &str, doc: Value) {
        fs::write(self.0.join(path), doc.to_string()).unwrap();
    }
    fn read(&self, path: &str) -> Value {
        serde_json::from_slice(&fs::read(self.0.join(path)).unwrap()).unwrap()
    }
    fn command(&self, targets: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_tickstage-compile"));
        c.env_remove("TICKSTAGE_EMBER_COMPILER")
            .env_remove("EMBER_COMPILER_BIN")
            .env_remove("TICKSTAGE_EMBER_VALIDATOR")
            .env_remove("TICKSTAGE_EMBER_TRUST_PROJECT_COMPILER")
            .arg("compile")
            .arg(&self.0)
            .args(["--targets", targets, "--out"])
            .arg(self.0.join("out"));
        c
    }
    fn run(&self, ok: bool) -> Value {
        run(&mut self.command("ember"), ok)
    }
    fn report(&self) -> Value {
        self.read("out/test/ember/compile-report.json")
    }
    fn model(&self) -> Value {
        self.read("out/test/ember/blueprints/boss.bbmodel")
    }
}
impl Drop for Example {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn run(c: &mut Command, ok: bool) -> Value {
    let output = c.output().unwrap();
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        output.status.success(),
        ok,
        "{} {} {}",
        v["error"],
        v["code"],
        v["acceptTemplate"]
    );
    assert_eq!(v["ok"], ok);
    v
}

#[test]
fn blueprints_bake_locators_without_claiming_a_verified_bundle() {
    let x = Example::new();
    let mut manifest = x.read(MANIFEST);
    manifest["models"]["boss"]["director"] = json!({"locators":{"hand":"hand_r","camera":"head"}});
    x.write(MANIFEST, manifest);
    x.run(true);
    let report = x.report();
    assert_eq!(
        report["output"]["compiler"]["code"],
        "ember.compiler_not_run"
    );
    assert_eq!(report["output"]["compiler"]["verified"], false);
    assert!(!x.0.join("out/test/ember/bundle").exists());
    assert!(report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["locator"] == "head"
            && w["renamed"] == true
            && w["references"][0] == "/models/boss/director/locators/camera"));
    let meta = &report["output"]["models"]["boss"];
    assert_eq!(meta["yawCorrection"], 180);
    assert_eq!(meta["locators"]["head"], "ts_locator_head");
    assert_eq!(meta["locators"]["hand_r"], "hand_r");
    let src = x.read("prism_colossus.bbmodel");
    let doc = x.model();
    assert!(doc["elements"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["type"] != "locator"));
    let a = studio_model::Model::from_bbmodel_value(&src).unwrap();
    let b = studio_model::Model::from_bbmodel_value(&doc).unwrap();
    for loc in &a.locators {
        let bone = &b.bones[b
            .bone_index(meta["locators"][&loc.name].as_str().unwrap())
            .unwrap()];
        assert_eq!(bone.origin, loc.position);
        assert_eq!(bone.rotation, loc.rotation);
        if let Some(index) = loc.bone {
            assert_eq!(b.bones[bone.parent.unwrap()].uuid, a.bones[index].uuid);
        }
    }
    assert_eq!(report["dispositions"][0]["decision"], "baked");
    x.run(true);
    assert_eq!(x.report(), report);
}

#[test]
fn sidecar_replaces_aliases_and_pbr_needs_a_real_matching_base() {
    let x = Example::new();
    let mut manifest = x.read(MANIFEST);
    manifest["models"]["boss"]["materialTracks"] = json!("tracks.json");
    manifest["models"]["boss"]["forward"] = json!("-z");
    x.write(MANIFEST, manifest);
    let mut doc = x.read("prism_colossus.bbmodel");
    let torso = doc["animations"][0]["animators"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .find(|a| a["name"] == "torso")
        .unwrap();
    torso["keyframes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"time":0,"channel":"ember_opacity","data_points":[{"x":0.06}]}));
    x.write("prism_colossus.bbmodel", doc);
    x.write(
        "tracks.json",
        json!({"format":"studio-model/material-tracks","version":1,"animations":{"idle":{"torso":[
            {"time":0,"channel":"color","data_points":[{"x":1,"y":0.6,"z":1}]},
            {"time":0,"channel":"opacity","data_points":[{"x":0.5}]},
            {"time":0,"channel":"uv_offset","data_points":[{"x":"query.life_time * 4","y":0}]}
        ]}}}),
    );
    let path = x.0.join("prism_colossus_n.png");
    fs::write(&path, studio_delivery::png::encode_rgba(2, 2, &[0; 16])).unwrap();
    assert_eq!(x.run(false)["code"], "ember.invalid_pbr");
    let png = studio_delivery::png::encode_rgba(256, 256, &vec![127; 256 * 256 * 4]);
    fs::write(&path, &png).unwrap();
    x.run(true);
    let out = x.model();
    let keys = out["animations"][0]["animators"]
        .as_object()
        .unwrap()
        .values()
        .find(|a| a["name"] == "torso")
        .unwrap()["keyframes"]
        .as_array()
        .unwrap();
    let material: Vec<_> = keys
        .iter()
        .filter(|k| k["channel"].as_str().unwrap().starts_with("ember_"))
        .collect();
    assert_eq!(material.len(), 3);
    assert_eq!(material[0]["channel"], "ember_color");
    assert_eq!(material[1]["channel"], "ember_opacity");
    assert_eq!(material[1]["data_points"][0]["x"], 0.5);
    assert_eq!(material[2]["channel"], "ember_uv");
    assert_eq!(material[2]["data_points"][0]["x"], "query.life_time * 4");
    assert_eq!(out["textures"][2]["name"], "prism_colossus_n.png");
    assert_eq!(
        fs::read(x.0.join("out/test/ember/blueprints/boss_n.png")).unwrap(),
        png
    );
    assert_eq!(x.report()["output"]["models"]["boss"]["yawCorrection"], 0);
    assert!(x.report()["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["feature"] == "ember.replaced"));
}

#[test]
fn model_fx_shares_bytes_but_has_separate_accounting_and_no_playback_claim() {
    let x = Example::new();
    let mut doc = x.read(MANIFEST);
    doc["fx"] = json!({"effect":{"kind":"model","durationTicks":30,"bbmodel":"prism_colossus.bbmodel","play":[{"animation":"cast"}]},
        "unrelated":{"kind":"vanilla","particles":[{"particle":"minecraft:flame","count":2}]}});
    x.write(MANIFEST, doc);
    let blocked = x.run(false);
    assert_eq!(
        blocked["acceptTemplate"],
        json!(["ember:ember.playback:omit:<reason>"])
    );
    run(
        x.command("ember").args([
            "--accept",
            "ember:ember.playback:omit:scheduled by the host",
        ]),
        true,
    );
    let report = x.report();
    assert_eq!(report["output"]["fxModels"]["effect"], "boss");
    assert_eq!(
        fs::read_dir(x.0.join("out/test/ember/blueprints"))
            .unwrap()
            .count(),
        1
    );
    let ds = report["dispositions"].as_array().unwrap();
    assert!(ds
        .iter()
        .any(|d| d["assetKind"] == "play" && d["decision"] == "omitted"));
    assert!(ds
        .iter()
        .any(|d| d["assetKind"] == "keyframe" && d["assetId"] == "effect"));
    assert!(!ds.iter().any(|d| d["assetId"] == "unrelated"));
}

#[test]
fn missing_attachment_and_invalid_bones_fail_before_publication() {
    let x = Example::new();
    let original = x.read("prism_colossus.bbmodel");
    let mut doc = original.clone();
    doc["outliner"][0]["name"] = json!("hit_");
    x.write("prism_colossus.bbmodel", doc);
    assert_eq!(x.run(false)["code"], "ember.invalid_bone");
    let mut doc = original;
    doc["animations"][0]["animators"]["effects"] = json!({"type":"effect","keyframes":[
        {"time":0,"channel":"particle","data_points":[{"effect":"spark","locator":"absent"}]}
    ]});
    x.write("prism_colossus.bbmodel", doc);
    assert_eq!(x.run(false)["code"], "ember.missing_locator");
    assert!(!x.0.join("out/test").exists());
}

#[test]
fn unsupported_key_and_behavior_require_distinct_approvals_and_tool_failure_is_atomic() {
    let x = Example::new();
    x.run(true);
    let successful = x.report();
    let mut doc = x.read("prism_colossus.bbmodel");
    doc["outliner"][0]["name"] = json!("phys_charm");
    doc["animations"][0]["animators"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap()["keyframes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"time":0,"channel":"future_channel","data_points":[{"x":1}]}));
    x.write("prism_colossus.bbmodel", doc);
    let v = x.run(false);
    assert!(v["acceptTemplate"]
        .to_string()
        .contains("ember.unknown:omit"));
    assert!(v["acceptTemplate"]
        .to_string()
        .contains("ember.behavior_bone:approximate"));
    let mut command = x.command("ember");
    command.args([
        "--accept",
        "ember:ember.unknown:omit:unused channel",
        "--accept",
        "ember:ember.behavior_bone:approximate:allow secondary motion",
    ]);
    run(
        command.env("TICKSTAGE_EMBER_COMPILER", x.0.join("missing program")),
        false,
    );
    assert_eq!(x.report(), successful);
    run(command.env_remove("TICKSTAGE_EMBER_COMPILER"), true);
    assert!(!x.model().to_string().contains("future_channel"));
}

#[test]
fn mythic_bridge_resolves_actions_and_refuses_missing_clips() {
    let x = Example::new();
    let mut doc = x.read(MANIFEST);
    doc["models"]["boss"]["actions"] = json!({"move":"walk"});
    doc["models"]["boss"]["scale"] = json!(1.25);
    doc["combat"] = json!({"mobs":["mobs.json"],"skills":["skills.json"]});
    x.write(MANIFEST, doc);
    x.write("mobs.json",json!([{"id":"mage","role":"boss","hp":80,"moveSpeed":0,"model":"boss","brain":{"policy":"idle","dodge":false},"abilities":["heal"]}]));
    let mut skills = json!([{"id":"heal","target":"self","anim":{"cast":"move","release":"cast"},"effects":[{"type":"heal","amount":1},{"type":"cue","anim":"release","on":"caster"}]}]);
    x.write("skills.json", skills.clone());
    run(&mut x.command("mythicmobs,ember"), true);
    let mob = fs::read_to_string(x.0.join("out/test/mythicmobs/Mobs/TS_mage.yml")).unwrap();
    assert!(mob.contains("embermodel{mid=boss;i=true;scale=1.25} @self ~onSpawn"));
    assert!(!mob.contains("Invisible"));
    let yaml = fs::read_dir(x.0.join("out/test/mythicmobs/Skills"))
        .unwrap()
        .map(|p| fs::read_to_string(p.unwrap().path()).unwrap())
        .collect::<String>();
    for clip in ["walk", "cast", "release"] {
        assert!(yaml.contains(&format!("emberstate{{mid=boss;s={clip}}} @self")));
    }
    skills[0]["anim"]["release"] = json!("not_a_clip");
    x.write("skills.json", skills);
    let blocked = run(&mut x.command("mythicmobs,ember"), false);
    assert!(blocked["acceptTemplate"]
        .to_string()
        .contains("mm.animation:omit"));
}

#[test]
fn separate_group_table_keeps_locator_parent_and_scale_loss_is_gated() {
    fn split(nodes: &mut Value, groups: &mut Vec<Value>) {
        for entry in nodes.as_array_mut().unwrap() {
            if !entry.is_object() {
                continue;
            }
            let mut group = entry.take();
            let mut children = group
                .as_object_mut()
                .unwrap()
                .remove("children")
                .unwrap_or(json!([]));
            split(&mut children, groups);
            *entry = json!({"uuid":group["uuid"],"children":children});
            groups.push(group);
        }
    }
    let x = Example::new();
    let mut doc = x.read("prism_colossus.bbmodel");
    doc["meta"]["format_version"] = json!("5.0");
    let mut groups = vec![];
    split(&mut doc["outliner"], &mut groups);
    doc["groups"] = json!(groups);
    let locator = doc["elements"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|v| v["name"] == "hand_r" && v["type"] == "locator")
        .unwrap();
    locator["ignore_inherited_scale"] = json!(true);
    x.write("prism_colossus.bbmodel", doc);
    let blocked = x.run(false);
    assert_eq!(
        blocked["acceptTemplate"],
        json!(["ember:ember.locator_scale:approximate:<reason>"])
    );
    run(
        x.command("ember").args([
            "--accept",
            "ember:ember.locator_scale:approximate:inherit scale from the hand",
        ]),
        true,
    );
    let out = x.model();
    let model = studio_model::Model::from_bbmodel_value(&out).unwrap();
    assert_eq!(model.bones.len(), 21);
    let hand = &model.bones[model.bone_index("hand_r").unwrap()];
    assert_eq!(model.bones[hand.parent.unwrap()].name, "forearm_r");
}

#[test]
fn target_cue_cannot_be_redirected_to_the_caster() {
    let x = Example::new();
    let mut doc = x.read(MANIFEST);
    doc["combat"] = json!({"mobs":["mobs.json"],"skills":["skills.json"]});
    x.write(MANIFEST, doc);
    x.write("mobs.json",json!([{"id":"caster","role":"boss","hp":10,"model":"boss","moveSpeed":0,"brain":{"policy":"idle","dodge":false},"abilities":["restore"]}]));
    x.write("skills.json",json!([{"id":"restore","target":"self","effects":[{"type":"heal","amount":1},{"type":"cue","on":"target","anim":"death"}]}]));
    let blocked = run(&mut x.command("mythicmobs,ember"), false);
    assert_eq!(
        blocked["acceptTemplate"],
        json!(["mythicmobs:mm.animation:omit:<reason>"])
    );
    run(
        x.command("mythicmobs,ember").args([
            "--accept",
            "mythicmobs:mm.animation:omit:target has no attached model",
        ]),
        true,
    );
    for file in fs::read_dir(x.0.join("out/test/mythicmobs/Skills")).unwrap() {
        assert!(!fs::read_to_string(file.unwrap().path())
            .unwrap()
            .contains("emberstate{"));
    }
}

// Derive UUIDs before corrupting the display names. Both source tracks already
// have opacity keys; change the sidecar values so retaining the old keys fails too.
fn ward_material_case(mutation: &str) {
    let x = Example::new();
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects/prism-choir/models");
    let read = |file: &str| -> Value {
        serde_json::from_slice(&fs::read(source.join(file)).unwrap()).unwrap()
    };
    let mut model = read("prism_ward.bbmodel");
    let mut sidecar = read("prism_ward.fx.json");
    let deploy = model["animations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|a| a["name"] == "deploy")
        .unwrap();
    let animators = deploy["animators"].as_object_mut().unwrap();
    let ids = ["veil_0", "veil_1"].map(|name| {
        animators
            .iter()
            .find(|(_, v)| v["name"] == name)
            .unwrap()
            .0
            .clone()
    });
    let [first, second] = &ids;
    match mutation {
        "swapped" => {
            animators.get_mut(first).unwrap()["name"] = json!("veil_1");
            animators.get_mut(second).unwrap()["name"] = json!("veil_0");
        }
        "occupied" => animators.get_mut(first).unwrap()["type"] = json!("future"),
        "unresolved" => {
            let track = animators.remove(first).unwrap();
            animators.insert("stale-id".into(), track);
        }
        "misleading" => {
            animators.remove(first);
            animators.get_mut(second).unwrap()["name"] = json!("veil_0");
        }
        _ => unreachable!(),
    }
    sidecar["animations"]["deploy"]["veil_0"][1]["data_points"][0]["x"] = json!(0.35);
    x.write("ward.bbmodel", model);
    x.write("tracks.json", sidecar);
    let mut manifest = x.read(MANIFEST);
    manifest["models"]["boss"] = json!({"bbmodel":"ward.bbmodel","materialTracks":"tracks.json"});
    x.write(MANIFEST, manifest);
    let mut command = x.command("ember");
    command.args([
        "--accept",
        "ember:ember.event_binding:omit:external event resources",
    ]);
    if mutation == "occupied" {
        let blocked = run(&mut command, false);
        assert_eq!(
            blocked["acceptTemplate"],
            json!(["ember:ember.unknown:omit:<reason>"])
        );
        command.args([
            "--accept",
            "ember:ember.unknown:omit:omit only the unsupported animator",
        ]);
    }
    run(&mut command, true);
    let exported = x.model();
    let deploy = exported["animations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "deploy")
        .unwrap();
    for (index, (time, opacity)) in [(0.60, 0.35), (0.66, 0.0)].into_iter().enumerate() {
        let animator = &deploy["animators"][&ids[index]];
        assert_eq!(animator["type"], "bone", "{mutation}");
        assert_eq!(animator["name"], format!("veil_{index}"), "{mutation}");
        let frames: Vec<_> = animator["keyframes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|k| k["channel"] == "ember_opacity")
            .map(|k| json!([k["time"], k["data_points"][0]["x"]]))
            .collect();
        assert_eq!(
            Value::Array(frames),
            json!([[0.0, 0.0], [time, opacity], [0.95, 1.0]]),
            "{mutation}"
        );
    }
}

#[test]
fn material_uses_resolved_uuid_before_display_name() {
    for mutation in ["swapped", "misleading", "unresolved"] {
        ward_material_case(mutation);
    }
}

#[test]
fn omitting_a_foreign_animator_does_not_drop_the_sidecar_at_its_uuid() {
    ward_material_case("occupied");
}
