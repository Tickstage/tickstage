use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use studio_actor_pack::pack::sha256_hex;
use tickstage_project::MANIFEST;

fn fixture(name: &str, spec: Value) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("vanilla-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let doc = json!({"format":"tickstage.project","version":1,"id":"audit",
        "namespace":"stage","packageVersion":"1.0.0","minecraft":"1.21.11","fx":{"spark":spec}});
    fs::write(dir.join(MANIFEST), doc.to_string()).unwrap();
    dir
}
fn cli(args: &[&str], ok: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_tickstage-compile"))
        .args(args)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        output.status.code(),
        Some(if ok { 0 } else { 1 }),
        "{:?} {:?} {:?}",
        v["error"],
        v["code"],
        v["acceptTemplate"]
    );
    assert_eq!(v["ok"], ok);
    assert_eq!(output.stdout.iter().filter(|&&b| b == b'\n').count(), 1);
    v
}
fn read(p: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

#[test]
fn raw_particles_and_tamper_checks() {
    let root = fixture("raw", json!({"kind":"source","source":"only.fx.json"}));
    let source = json!({"format":"studio-fx-source","formatVersion":1,"id":"raw","namespace":"sample",
        "version":"1.0.0","durationTicks":7,"anchor":{"mode":"caster","followYaw":true},
        "models":[],"entities":[],"particles":[{"start":1,"end":5,"particle":"minecraft:crit","count":4}]});
    fs::write(root.join("only.fx.json"), source.to_string()).unwrap();
    let out = root.join("output");
    let dir = out.join("audit/vanilla-fx");
    let args = [
        "compile",
        root.to_str().unwrap(),
        "--targets",
        "vanilla-fx",
        "--out",
        out.to_str().unwrap(),
    ];
    cli(&args, true);
    let report = dir.join("compile-report.json");
    let first = fs::read(&report).unwrap();
    cli(&args, true);
    assert_eq!(first, fs::read(&report).unwrap());
    let m = read(dir.join("manifest.json"));
    let fx = &m["effects"][0];
    let pb_path = dir.join(fx["playback"]["path"].as_str().unwrap());
    let pb = read(&pb_path);
    assert_eq!(pb["entities"], json!([]));
    assert_eq!(pb["models"], json!([]));
    assert_eq!(pb["timeline"].as_array().unwrap().len(), 4);
    assert_eq!(pb["timeline"][0]["ops"][0]["count"], 4);
    assert_eq!(pb["resourcePack"]["sha1"], m["resourcePack"]["sha1"]);
    assert!(fx["id"]
        .as_str()
        .unwrap()
        .starts_with("ts_stage_audit_spark_"));
    assert!(studio_delivery::bundle::verify(&dir, None).0.ok());
    let verify = ["verify", dir.to_str().unwrap()];
    cli(&verify, true);
    let mut altered = read(&report);
    altered["dispositions"].as_array_mut().unwrap().remove(1);
    let bytes = serde_json::to_vec(&altered).unwrap();
    fs::write(&report, &bytes).unwrap();
    fs::write(
        dir.join("compile-report.sha256"),
        format!("{}\n", sha256_hex(&bytes)),
    )
    .unwrap();
    assert_eq!(cli(&verify, false)["code"], "unaccounted_track");
    fs::write(&report, &first).unwrap();
    fs::write(
        dir.join("compile-report.sha256"),
        format!("{}\n", sha256_hex(&first)),
    )
    .unwrap();
    fs::write(pb_path, b"{}").unwrap();
    assert_eq!(cli(&verify, false)["code"], "invalid_delivery");
}

#[test]
fn native_layer_resources_are_in_the_isolated_build_and_must_be_tracked() {
    let root = fixture(
        "layer",
        json!({"kind":"source","source":"assets/show.fx.json"}),
    );
    let assets = root.join("assets");
    fs::create_dir_all(&assets).unwrap();
    let source = json!({"format":"studio-fx-source","formatVersion":1,"id":"dancer","namespace":"sample",
        "version":"1.0.0","durationTicks":7,"anchor":{"mode":"fixed","followYaw":false},
        "models":[],"entities":[],"layers":[{"id":"steps","kind":"choreography","timeline":"track.json","inputs":"inputs.json","offset":[2,0,1]}]});
    fs::write(assets.join("show.fx.json"), source.to_string()).unwrap();
    let timeline = json!({"format":"studio.choreography","version":1,"id":"idle","durationTicks":10,
        "actors":[{"id":"hero","rig":"builtin:blockman","motion":{"type":"fixed","position":[0,0,0]}}]});
    fs::write(assets.join("track.json"), timeline.to_string()).unwrap();
    fs::write(assets.join("inputs.json"), r#"{"inputs":[]}"#).unwrap();
    let out = root.join("dist");
    let args = [
        "compile",
        root.to_str().unwrap(),
        "--targets",
        "vanilla-fx",
        "--out",
        out.to_str().unwrap(),
    ];
    let v = cli(&args, true);
    let report = &v["targets"]["vanilla-fx"];
    assert!(report["inputs"]["assets/track.json"].is_string());
    assert!(report["inputs"]["assets/inputs.json"].is_string());
    assert!(report["dispositions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["file"] == "assets/track.json"
            && d["pointer"] == "/actors/0"
            && d["decision"] == "baked"));
    let dir = out.join("audit/vanilla-fx");
    let fx = read(dir.join("manifest.json"));
    let pb = read(dir.join(fx["effects"][0]["playback"]["path"].as_str().unwrap()));
    assert!(pb["entities"].as_array().unwrap().len() >= 6);
    fs::remove_file(assets.join("track.json")).unwrap();
    let err = cli(&args, false);
    assert_eq!(err["code"], "project_invalid");
    assert!(err.to_string().contains("/layers/0/timeline"));
    assert_eq!(fx, read(dir.join("manifest.json")));
}

#[test]
fn loss_confirmation_is_per_target_and_blocking_never_replaces_output() {
    let root = fixture("curve", json!({"kind":"scene","base":"particles.json"}));
    fs::write(
        root.join("particles.json"),
        include_str!("../../../acceptance/fixtures/A5/particles.json"),
    )
    .unwrap();
    let out = root.join("dist");
    let args = [
        "compile",
        root.to_str().unwrap(),
        "--targets",
        "studio-combat,vanilla-fx",
        "--out",
        out.to_str().unwrap(),
    ];
    let v = cli(&args, false);
    assert_eq!(v["code"], "capability_blocked");
    assert!(!out.exists());
    let ack: Vec<_> = v["acceptTemplate"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            e.as_str()
                .unwrap()
                .replace("<reason>", "explicit dust approximation for the test scene")
        })
        .collect();
    assert!(ack
        .iter()
        .any(|s| s.starts_with("vanilla-fx:particle.size_curve:approximate:")));
    for bad in [
        "vanilla-fx:particle.size_curve:omit:keep original",
        "vanilla-fx:particle.alpha_fade:omit:<reason>",
        "vanilla-fx:layer.choreography:omit:drop layer",
        "vanilla-fx:particle.vanilla:approximate:change exact particle",
    ] {
        let mut invalid = args.to_vec();
        invalid.extend(["--accept", bad]);
        assert_eq!(cli(&invalid, false)["code"], "invalid_value");
    }
    let mut accepted = args.to_vec();
    for a in ack.iter().filter(|a| a.starts_with("studio-combat:")) {
        accepted.extend(["--accept", a]);
    }
    let partial = cli(&accepted, false);
    assert_eq!(partial["targets"]["studio-combat"]["status"], "ok");
    assert_eq!(partial["targets"]["vanilla-fx"]["status"], "blocked");
    assert!(!out.exists());
    for a in ack.iter().filter(|a| a.starts_with("vanilla-fx:")) {
        accepted.extend(["--accept", a]);
    }
    let ok = cli(&accepted, true);
    let v = &ok["targets"]["vanilla-fx"];
    assert!(v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["feature"] == "particle.size_curve" && w["pointer"] == "/emitters/0/sizeEnd"));
    let dir = out.join("audit/vanilla-fx");
    let manifest = read(dir.join("manifest.json"));
    let pb = read(dir.join(manifest["effects"][0]["playback"]["path"].as_str().unwrap()));
    assert_eq!(pb["timeline"][0]["ops"][0]["size"], 1.5);
    assert_eq!(pb["timeline"][0]["ops"][0]["toColor"], json!([0, 0.5, 1]));
    assert_eq!(cli(&args, false)["code"], "capability_blocked");
    assert_eq!(manifest, read(dir.join("manifest.json")));
    cli(&["verify", out.to_str().unwrap()], true);
}

const FX_TARGETS: [&str; 2] = ["studio-combat", "vanilla-fx"];

fn build_pair(root: &Path, accepts: &[String], ok: bool) -> Value {
    let out = root.join("output");
    let mut args = vec![
        "compile",
        root.to_str().unwrap(),
        "--targets",
        "studio-combat,vanilla-fx",
        "--out",
        out.to_str().unwrap(),
    ];
    for ack in accepts {
        args.extend(["--accept", ack]);
    }
    let result = cli(&args, ok);
    if ok {
        cli(&["verify", out.to_str().unwrap()], true);
    }
    result
}
fn playback(root: &Path, target: &str) -> Value {
    let folder = if target == "vanilla-fx" {
        "effects"
    } else {
        "plugins/StudioFxPlayer/effects"
    };
    let dir = root.join("output/audit").join(target).join(folder);
    read(fs::read_dir(dir).unwrap().next().unwrap().unwrap().path())
}
fn frames(doc: &Value, kind: &str) -> Vec<u64> {
    doc["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| {
            row["ops"]
                .as_array()
                .unwrap()
                .iter()
                .filter(move |o| o["op"] == kind)
                .map(move |_| row["tick"].as_u64().unwrap())
        })
        .collect()
}

#[test]
fn actor_lifetime_and_material_transitions_must_have_a_playback_tick() {
    let actor = json!({"id":"main","model":"a","motion":{"type":"fixed","position":[0,1,0]}});
    let spawn = json!([{"op":"spawn","at":1,"id":"small","model":"b","lifetime":1,
        "motion":{"type":"fixed","position":[1,1,0]}}]);
    let swap = json!([{"op":"swap_part","at":1,"target":"/main","model":"b"},
        {"op":"swap_part","at":2,"target":"/main","model":"a"}]);
    for (name, steps, feature) in [
        ("new", spawn, "choreography.subtick_part"),
        ("skin", swap, "choreography.subtick_material"),
    ] {
        for rate in [1, 2, 4, 9] {
            let root = fixture(
                &format!("{name}-{rate}"),
                json!({"kind":"source","source":"dance.fx.json"}),
            );
            let timeline = json!({"format":"studio.choreography","version":1,"id":"turn","durationTicks":40,
                "actors":[actor],"models":[
                    {"id":"a","parts":[{"id":"tile","size":[1,1,1],"color":[1,0,0]}]},
                    {"id":"b","parts":[{"id":"tile","size":[1,1,1],"color":[0,1,0]}]}],
                "scripts":[{"id":"turn","steps":steps}],"runs":[{"tick":0,"script":"turn","caster":"main"}]});
            let source = json!({"format":"studio-fx-source","formatVersion":1,"id":"turn","namespace":"stage","version":"1.0.0",
                "durationTicks":4,"anchor":{"mode":"fixed","followYaw":false},"models":[],"entities":[],
                "layers":[{"kind":"choreography","id":"layer","timeline":"arbitrary.json","timeScale":rate}]});
            fs::write(root.join("arbitrary.json"), timeline.to_string()).unwrap();
            fs::write(root.join("dance.fx.json"), source.to_string()).unwrap();
            let result = build_pair(&root, &[], rate == 1);
            let acknowledged = if rate != 1 {
                assert_eq!(result["code"], "capability_blocked");
                let acks = FX_TARGETS.map(|target| {
                    format!(
                        "{target}:{feature}:omit:exclude transitions between consecutive frames"
                    )
                });
                build_pair(&root, &acks[..1], false);
                assert!(!root.join("output").exists());
                build_pair(&root, &acks, true)
            } else {
                result.clone()
            };
            for target in FX_TARGETS {
                for i in 0..steps.as_array().unwrap().len() {
                    let ptr = format!("/scripts/0/steps/{i}");
                    for (report, state) in [(&result, "blocked"), (&acknowledged, "omitted")] {
                        let d = report["targets"][target]["dispositions"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|t| t["file"] == "arbitrary.json" && t["pointer"] == ptr)
                            .unwrap();
                        if rate == 1 {
                            assert_eq!(d["decision"], "baked");
                        } else {
                            assert_eq!(d["decision"], state);
                            assert_eq!(d["features"], json!([feature]));
                        }
                    }
                }
                let doc = playback(&root, target);
                if rate == 1 && name == "new" {
                    assert_eq!(frames(&doc, "spawn"), [0, 1]);
                    assert_eq!(frames(&doc, "despawn"), [2, 4]);
                } else if rate == 1 {
                    assert_eq!(frames(&doc, "model"), [1, 2]);
                } else {
                    assert_eq!(doc["notes"]["omitted"], json!([feature]));
                    assert_eq!(frames(&doc, "spawn"), [0]);
                    assert!(frames(&doc, "model").is_empty());
                }
            }
        }
    }
}

#[test]
fn model_sound_half_open_windows_are_reported_per_keyframe() {
    for (i, limits) in [
        json!({"stopTick":14}),
        json!({"endTick":14}),
        json!({"loopTicks":14}),
    ]
    .iter()
    .enumerate()
    {
        let root = fixture(
            &format!("cut-{i}"),
            json!({"kind":"scene","base":"clock.json"}),
        );
        let mut doc: Value = serde_json::from_str(include_str!(
            "../../../delivery/packer/tests/layers/model-graybox/graybox_lamp.bbmodel"
        ))
        .unwrap();
        let cue = |time: f64| json!({"channel":"sound","time":time,"data_points":[{"effect":"minecraft:block.note_block.bell"}]});
        // Unsorted source frames ensure the report preserves original pointers.
        doc["animations"][0]["animators"]["effects"] =
            json!({"type":"effect","keyframes":[cue(0.7),cue(0.65),cue(0.75)]});
        let mut scene: Value = serde_json::from_str(include_str!(
            "../../../acceptance/fixtures/A5/particles.json"
        ))
        .unwrap();
        scene["durationTicks"] = json!(24);
        scene["emitters"] = json!([]);
        let mut layer = json!({"kind":"model","model":"clock.bbmodel","id":"time","play":[{"animation":"spin"}]});
        if i == 0 {
            layer["play"][0]["stopTick"] = limits["stopTick"].clone();
        } else {
            layer
                .as_object_mut()
                .unwrap()
                .extend(limits.as_object().unwrap().clone());
        }
        scene["x-layers"] = json!([layer]);
        fs::write(root.join("clock.bbmodel"), doc.to_string()).unwrap();
        fs::write(root.join("clock.json"), scene.to_string()).unwrap();
        let blocked = build_pair(&root, &[], false);
        let acks: Vec<_> = blocked["acceptTemplate"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                let s = x.as_str().unwrap();
                assert!(
                    s.contains(":model.fullbright:")
                        || s.contains(":model.spawn_lag:")
                        || s.contains(":timing.subtick:"),
                    "{s}"
                );
                s.replace("<reason>", "allow sampled poses and display lighting")
            })
            .collect();
        let built = build_pair(&root, &acks, true);
        for target in FX_TARGETS {
            assert_eq!(frames(&playback(&root, target), "sound"), [13]);
            for (j, feature) in ["model.sound_outside", "model.sound", "model.sound_outside"]
                .iter()
                .enumerate()
            {
                let ptr = format!("/animations/0/animators/effects/keyframes/{j}");
                let d = built["targets"][target]["dispositions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|t| t["pointer"] == ptr && t["file"] == "clock.bbmodel")
                    .unwrap();
                assert_eq!(d["features"], json!([feature]));
                assert_eq!(d["decision"], if j == 1 { "baked" } else { "preview_only" });
            }
        }
    }
}

#[test]
fn an_invisible_edit_cannot_split_a_missed_draw_interval() {
    let hide_socket =
        json!({"op":"visibility","at":2,"target":"/hero","bone":"socket","visible":false});
    for (name, steps, lost) in [
        (
            "flicker",
            json!([
                {"op":"swap_part","at":1,"target":"/hero","model":"green"}, hide_socket,
                {"op":"swap_part","at":3,"target":"/hero","model":"red"}
            ]),
            vec![0, 2],
        ),
        (
            "blink",
            json!([
                {"op":"spawn","at":1,"lifetime":2,"id":"blink","motion":{"type":"fixed","position":[1,1,0]},"rig":"rig"},
                {"op":"visibility","at":2,"target":"blink","bone":"socket","visible":false}
            ]),
            vec![0],
        ),
        (
            "hide",
            json!([
                {"op":"visibility","at":1,"target":"/hero","visible":false},
                {"op":"swap_part","at":2,"target":"/hero","model":"green"},
                {"op":"visibility","at":3,"target":"/hero","visible":true}
            ]),
            vec![0],
        ),
    ] {
        let root = fixture(name, json!({"kind":"source","source":"show.fx.json"}));
        let timeline = json!({"format":"studio.choreography","version":1,"id":"show","durationTicks":40,
            "actors":[{"id":"hero","rig":"rig","motion":{"type":"fixed","position":[0,1,0]}}],
            "models":[{"id":"red","parts":[{"id":"tile","size":[1,1,1],"color":[1,0,0]}]},
                {"id":"green","parts":[{"id":"tile","size":[1,1,1],"color":[0,1,0]}]}],
            "rigs":[{"id":"rig","bones":[{"name":"root"},{"name":"socket","parent":"root"}],"skin":{"root":"red"}}],
            "scripts":[{"id":"show","steps":steps}],"runs":[{"tick":0,"script":"show","caster":"hero"}]});
        let source = json!({"format":"studio-fx-source","formatVersion":1,"id":"show","namespace":"stage","version":"1.0.0",
            "durationTicks":4,"anchor":{"mode":"fixed","followYaw":false},"models":[],"entities":[],
            "layers":[{"kind":"choreography","id":"layer","timeline":"cue.json","timeScale":4}]});
        fs::write(root.join("cue.json"), timeline.to_string()).unwrap();
        fs::write(root.join("show.fx.json"), source.to_string()).unwrap();
        let result = build_pair(&root, &[], false);
        assert_eq!(result["code"], "capability_blocked");
        for target in FX_TARGETS {
            let rows = result["targets"][target]["dispositions"]
                .as_array()
                .unwrap();
            for i in 0..steps.as_array().unwrap().len() {
                let p = format!("/scripts/0/steps/{i}");
                let row = rows
                    .iter()
                    .find(|d| d["file"] == "cue.json" && d["pointer"] == p)
                    .unwrap();
                assert_eq!(
                    row["decision"] == "blocked",
                    lost.contains(&i),
                    "{name}: {row}"
                );
            }
        }
    }
}
