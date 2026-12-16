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
