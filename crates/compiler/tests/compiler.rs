use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tickstage_compiler::*;
use tickstage_project::{load_project, MANIFEST};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "tickstage-compiler-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn example(id: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/projects")
        .join(id)
}
fn cli(args: &[&str], ok: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_tickstage-compile"))
        .args(args)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        output.status.success(),
        ok,
        "{:?}: {}",
        v["error"],
        v["code"]
    );
    assert_eq!(v["ok"], ok);
    assert_eq!(output.stdout.iter().filter(|&&c| c == b'\n').count(), 1);
    v
}
fn project(dir: &Path, spec: Value) {
    fs::write(
        dir.join(MANIFEST),
        json!({"format":"tickstage.project","version":1,"id":"sample",
        "packageVersion":"1.0.0","namespace":"sample","minecraft":"1.21.11","fx":{"spark":spec}})
        .to_string(),
    )
    .unwrap();
}

#[test]
fn unsupported_layer_needs_reason_and_cannot_replace_previous_delivery() {
    let tmp = Temp::new();
    let path = tmp.0.to_str().unwrap();
    let out = tmp.0.join("dist");
    let dest = out.join("sample/studio-combat");
    let mut args = vec![
        "compile",
        path,
        "--targets",
        "studio-combat",
        "--out",
        out.to_str().unwrap(),
    ];
    project(
        &tmp.0,
        json!({"kind":"vanilla","particles":[{"particle":"minecraft:crit","count":2}]}),
    );
    cli(&args, true);
    let before = fs::read(dest.join("compile-report.json")).unwrap();
    project(
        &tmp.0,
        json!({"kind":"scene","base":"scene.json","include":["addon.json"]}),
    );
    fs::write(
        tmp.0.join("scene.json"),
        json!({"version":1,"durationTicks":12,"seed":3,
        "camera":{"eye":[0,2,4],"target":[0,1,0],"fov":50},
        "environment":{"sky":[0,0,0],"ground":[0,0,0],"groundY":0},
        "displays":[{"id":"cube","size":[1,1,1],"color":[1,1,1],
            "keyframes":[{"tick":0,"translation":[0,1,0],"rotation":[0,0,0],"scale":[1,1,1]}]}]})
        .to_string(),
    )
    .unwrap();
    fs::write(
        tmp.0.join("addon.json"),
        json!({"x-layers":[{"kind":"custom-glow","id":"glow"}]}).to_string(),
    )
    .unwrap();
    let blocked = cli(&args, false);
    assert_eq!(
        blocked["code"], "capability_blocked",
        "{}",
        blocked["error"]
    );
    let tracks = blocked["targets"]["studio-combat"]["dispositions"]
        .as_array()
        .unwrap();
    assert!(tracks.iter().any(|t| t["file"] == "addon.json"
        && t["pointer"] == "/x-layers/0"
        && t["features"] == json!(["layer.custom_glow"])
        && t["decision"] == "blocked"));
    assert_eq!(fs::read(dest.join("compile-report.json")).unwrap(), before);
    for bad in [
        "studio-combat:layer.custom_glow:omit:<reason>",
        "studio-combat:layer.custom_glow:approximate:test",
        "studio-combat:studio.combat:omit:test",
    ] {
        let mut invalid = args.clone();
        invalid.extend(["--accept", bad]);
        assert_eq!(cli(&invalid, false)["code"], "invalid_value");
    }
    let accepts: Vec<_> = blocked["acceptTemplate"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            v.as_str()
                .unwrap()
                .replace("<reason>", "optional decoration for preview")
        })
        .collect();
    for a in &accepts {
        args.extend(["--accept", a]);
    }
    let v = cli(&args, true);
    assert!(v["targets"]["studio-combat"]["dispositions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["decision"] == "omitted" && t["file"] == "addon.json"));
    cli(&["verify", out.to_str().unwrap()], true);
    assert_ne!(fs::read(dest.join("compile-report.json")).unwrap(), before);
}

#[test]
fn coverage_is_independent_of_backend_decisions() {
    let t = Track::new(
        "effect",
        "a",
        "/combat/skills/0/effects/0",
        tickstage_project::Source {
            file: "skills.json".into(),
            pointer: "/0/effects/0".into(),
        },
    );
    let mut analysis = TargetAnalysis::default();
    assert_eq!(
        check_coverage(std::slice::from_ref(&t), &[])
            .unwrap_err()
            .code,
        "unaccounted_track"
    );
    analysis.record(&t, "studio.combat");
    check_coverage(std::slice::from_ref(&t), &analysis.dispositions).unwrap();
    analysis.record(&t, "studio.combat");
    assert!(check_coverage(&[t], &analysis.dispositions).is_err());
}

#[test]
fn registry_validates_baking_and_unused_acceptance() {
    let b = targets::backend(TargetId::StudioCombat);
    let r = CapabilityRegistry::new(b.id(), b.capabilities());
    let mut a = TargetAnalysis::default();
    let t = Track::new(
        "model",
        "a",
        "/models/a",
        tickstage_project::Source {
            file: MANIFEST.into(),
            pointer: "/models/a".into(),
        },
    );
    a.record(&t, "studio.actor");
    r.evaluate(
        std::slice::from_ref(&t),
        &mut a,
        &[Acceptance {
            feature: "model.opacity".into(),
            action: "approximate".into(),
            reason: "quantized alpha".into(),
        }],
    )
    .unwrap();
    assert!(!a.blocked());
    assert!(a.accept_template.is_empty());
    assert_eq!(a.dispositions[0].decision, Decision::Baked);
    assert_eq!(a.occurrences[0].decision, Decision::Baked);
    assert_eq!(a.warnings[0]["code"], "degrade_unused");
    for feature in ["studio.actor", "studio.combat", "studio.preview"] {
        for action in ["bake", "approximate", "omit"] {
            let ack = Acceptance {
                feature: feature.into(),
                action: action.into(),
                reason: "test invalid action".into(),
            };
            assert_eq!(
                r.evaluate(std::slice::from_ref(&t), &mut a, &[ack])
                    .unwrap_err()
                    .code,
                "invalid_value"
            );
        }
    }
}

#[test]
fn explicit_stubs_and_json_errors() {
    let tmp = Temp::new();
    for target in &[TargetId::MythicMobs, TargetId::ModelEngine, TargetId::Ember] {
        let v = cli(&["capabilities", "--target", target.as_str()], true);
        assert_eq!(v["targets"][0]["implemented"], false);
        let v = cli(
            &[
                "compile",
                example("pillar-gate").to_str().unwrap(),
                "--targets",
                target.as_str(),
                "--out",
                tmp.0.to_str().unwrap(),
            ],
            false,
        );
        assert_eq!(v["code"], "not_implemented");
    }
    assert_eq!(
        cli(
            &[
                "import",
                "mythicmobs",
                "unused",
                "--out",
                tmp.0.to_str().unwrap(),
                "--strict"
            ],
            false
        )["code"],
        "not_implemented"
    );
    assert_eq!(cli(&["compile"], false)["code"], "usage");
    assert_eq!(
        cli(&["verify", tmp.0.to_str().unwrap()], false)["code"],
        "missing_report"
    );
    assert_eq!(fs::read_dir(tmp.0.as_path()).unwrap().count(), 0);
}

#[test]
fn plan_and_reachable_mob_graph() {
    use TargetId::*;
    let p = load_project(&example("prism-choir")).unwrap();
    let all = BTreeSet::from([MythicMobs, ModelEngine, Ember]);
    assert_eq!(
        CompilePlan::new(&p.ir, all.clone(), None).unwrap_err().code,
        "conflicting_model_targets"
    );
    let plan = CompilePlan::new(&p.ir, all, Some("ember")).unwrap();
    assert_eq!(plan.model_hook, ModelHookStrategy::EmberEngine);
    let front = SharedFrontend::prepare(&p, &plan).unwrap();
    assert!(front.mob_closure.skills.contains("shatter_nova"));
    assert!(front.mob_closure.statuses.contains("shard_frenzy"));
    assert!(front.mob_closure.drops.contains("prism_colossus_drops"));
    assert!(!front.mob_closure.skills.contains("aegis_slam"));
    assert!(front.models["prism_colossus"].bounds.is_some());
    let ward = &front.fx["fx.prism_shatter"].models[&0];
    assert!(ward.materials.contains("opacity"));
    let parsed = studio_model::Model::from_bbmodel_value(&ward.standalone().unwrap()).unwrap();
    assert_eq!(
        parsed.animations[0].tracks.len(),
        ward.model.animations[0].tracks.len()
    );
}

#[test]
fn actor_binding_forces_caster_and_verify_rejects_fixed_bone() {
    let p = load_project(&example("bramble-gate")).unwrap();
    let tmp = Temp::new();
    let mut p = p;
    let source = json!({"format":"studio-fx-source","formatVersion":1,"id":"tangle","version":"1.0.0","namespace":"sample","durationTicks":4,
        "models":[],"entities":[],"layers":[],"anchor":{"mode":"fixed","followYaw":false},
        "particles":[{"start":0,"end":1,"count":2,"particle":"minecraft:crit"}]});
    p.ir.assets
        .insert("tangle.json".into(), serde_json::to_vec(&source).unwrap());
    p.ir.manifest.fields["fx"]["fx.bramble_snare"] =
        json!({"kind":"source","source":"tangle.json"});
    let plan = CompilePlan::new(&p.ir, BTreeSet::from([TargetId::StudioCombat]), None).unwrap();
    let report = compile(&p, &plan, &BTreeMap::new(), Some(&tmp.0)).unwrap();
    assert_eq!(report["ok"], true);
    let dir = tmp.0.join("bramble-gate/studio-combat");
    let b = dir.join("plugins/StudioCombat/projects/bramble-gate/fx-bindings.json");
    let mut bindings: Value = serde_json::from_slice(&fs::read(&b).unwrap()).unwrap();
    let binding = &mut bindings["bindings"]["fx.bramble_snare"];
    let id = binding["effectId"].as_str().unwrap();
    assert!(id.starts_with("ts_bramble_gate_bramble_gate_bramble_snare_"));
    let f = dir.join(format!("plugins/StudioFxPlayer/effects/{id}.fxp.json"));
    let mut playback: Value = serde_json::from_slice(&fs::read(&f).unwrap()).unwrap();
    assert_eq!(playback["effect"]["id"], id);
    assert_eq!(playback["anchor"]["mode"], "caster");
    binding["at"] = json!("bone");
    binding["bone"] = json!("hand");
    fs::write(b, serde_json::to_vec(&bindings).unwrap()).unwrap();
    playback["anchor"]["mode"] = json!("fixed");
    fs::write(f, serde_json::to_vec(&playback).unwrap()).unwrap();
    assert_eq!(verify(&dir).unwrap_err().code, "fixed_anchor");
}

#[test]
fn artifact_collisions_and_paths_are_errors() {
    let mut w = ArtifactWriter::new();
    w.write("a/b", b"same").unwrap();
    assert!(w.write("a/b", b"other").is_err());
    for name in ["../b", "/b", "a//b", "a/./b", "a\\b"] {
        assert!(w.write(name, vec![]).is_err());
    }
    let mut a = BTreeMap::from([
        (
            "pack.mcmeta".into(),
            studio_actor_pack::pack::mcmeta("pack"),
        ),
        ("assets/file".into(), vec![1]),
    ]);
    let b = a.clone();
    ArtifactWriter::merge_packs(&a, &b, "ok").unwrap();
    a.insert("assets/file".into(), vec![2]);
    assert_eq!(
        ArtifactWriter::merge_packs(&a, &b, "fail")
            .unwrap_err()
            .code,
        "resource_conflict"
    );
}

#[cfg(unix)]
#[test]
fn tool_argv_and_timeout() {
    let mut runner = ExternalToolRunner {
        timeout: Duration::from_secs(2),
    };
    let dir = Temp::new();
    let res = runner
        .run(
            Path::new("printf"),
            &["%s", "{\"value\":\"$HOME; *\"}"],
            &dir.0,
        )
        .unwrap();
    assert_eq!(res.json.unwrap()["value"], "$HOME; *");
    assert_eq!(
        runner
            .run(Path::new("sh"), &["-c", "exit"], &dir.0)
            .unwrap_err()
            .code,
        "shell_forbidden"
    );
    runner.timeout = Duration::from_millis(30);
    assert_eq!(
        runner
            .run(Path::new("sleep"), &["3"], &dir.0)
            .unwrap_err()
            .code,
        "tool_timeout"
    );
}

#[test]
fn prism_delivery_is_reproducible_and_uses_the_final_pack() {
    let tmp = Temp::new();
    let p = load_project(&example("prism-choir")).unwrap();
    let plan = CompilePlan::new(&p.ir, BTreeSet::from([TargetId::StudioCombat]), None).unwrap();
    let dir = tmp.0.join("prism-choir/studio-combat");
    let read = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap()
    };
    let build = || {
        let v = compile(&p, &plan, &Acceptances::new(), Some(&tmp.0)).unwrap();
        assert_eq!(v["ok"], true, "{}", v["acceptTemplate"]);
        verify(&tmp.0).unwrap();
        fs::read(dir.join("compile-report.json")).unwrap()
    };
    let report = build();
    let root = "plugins/StudioCombat/projects/prism-choir";
    let bundle = read(&format!("{root}/project-bundle.json"));
    assert_eq!(bundle["encounters"], json!(["prism-choir"]));
    let meta = read(&format!("{root}/encounters/prism-choir.meta.json"));
    assert_eq!(meta["playerSlots"].as_object().unwrap().len(), 4);
    assert_eq!(meta["mobDrops"]["colossus"]["id"], "prism_colossus_drops");
    let bindings = read(&format!("{root}/fx-bindings.json"));
    let id = bindings["bindings"]["fx.prism_shatter"]["effectId"]
        .as_str()
        .unwrap();
    assert!(id.starts_with("ts_studioactor_prism_choir_prism_shatter_"));
    let playback = read(&format!("plugins/StudioFxPlayer/effects/{id}.fxp.json"));
    assert_eq!(playback["effect"]["id"], id);
    assert_eq!(playback["anchor"]["mode"], "caster");
    assert_eq!(playback["resourcePack"], bundle["resourcePack"]);
    assert!(playback["models"].as_array().unwrap().len() > 1);
    let hashes = studio_actor_pack::pack::hashes(&fs::read(dir.join("resourcepack.zip")).unwrap());
    assert_eq!(hashes["sha1"], bundle["resourcePack"]["sha1"]);
    assert_eq!(hashes["sha256"], bundle["resourcePack"]["sha256"]);
    assert_eq!(
        read(&format!("{root}/actor-pack/actors.json"))["actors"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    let native = tickstage_project::materialize_encounter(&p.ir, "prism-choir", None).unwrap();
    assert_eq!(
        read(&format!("{root}/encounters/prism-choir.encounter.json")),
        native.encounter
    );
    // The verified report includes hashes and sizes for every payload file.
    assert!(report == build());
    let path = dir.join(format!("{root}/encounters/prism-choir.meta.json"));
    let original = fs::read(&path).unwrap();
    let mut invalid = meta;
    invalid["mobHitboxes"]["colossus"] = json!({"mode":"auto"});
    fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert_eq!(verify(&dir).unwrap_err().code, "invalid_hitbox");
    fs::write(path, original).unwrap();
    fs::write(dir.join("resourcepack.zip"), b"changed").unwrap();
    assert_eq!(verify(&dir).unwrap_err().code, "pack_hash_mismatch");
}

#[test]
fn unsupported_particle_has_a_source_and_omission_is_local() {
    let tmp = Temp::new();
    project(
        &tmp.0,
        json!({"kind":"vanilla","particles":[{"particle":"minecraft:block","count":4},{"particle":"minecraft:crit","count":5}]}),
    );
    let mut args = vec![
        "compile",
        tmp.0.to_str().unwrap(),
        "--targets",
        "studio-combat",
        "--out",
        tmp.0.to_str().unwrap(),
    ];
    let v = cli(&args, false);
    let occurrences = v["targets"]["studio-combat"]["occurrences"]
        .as_array()
        .unwrap();
    assert!(occurrences.iter().any(|o| o["file"] == MANIFEST
        && o["pointer"] == "/fx/spark/particles/0"
        && o["level"] == "unsupported"));
    assert!(occurrences
        .iter()
        .any(|o| o["pointer"] == "/fx/spark/particles/1" && o["feature"] == "particle.vanilla"));
    args.extend([
        "--accept",
        "studio-combat:studio.particle_data:omit:Keep crit instead of the block debris",
    ]);
    cli(&args, true);
    let effects = tmp
        .0
        .join("sample/studio-combat/plugins/StudioFxPlayer/effects");
    let f = fs::read_dir(effects)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let v: Value = serde_json::from_slice(&fs::read(f).unwrap()).unwrap();
    assert_eq!(v["timeline"][0]["ops"][0]["particle"], "minecraft:crit");
}

#[test]
fn director_spawn_requires_an_explicit_omission() {
    let mut p = load_project(&example("prism-choir")).unwrap();
    p.ir.manifest.fields["targets"]["studioCombat"]["accept"]
        .as_array_mut()
        .unwrap()
        .retain(|a| a["feature"] != "studio.director_animation");
    let plan = CompilePlan::new(&p.ir, BTreeSet::from([TargetId::StudioCombat]), None).unwrap();
    let report = compile(&p, &plan, &Acceptances::new(), None).unwrap();
    assert_eq!(report["status"], "blocked");
    assert_eq!(
        report["acceptTemplate"],
        json!(["studio-combat:studio.director_animation:omit:<reason>"])
    );
    let occurrences = report["targets"]["studio-combat"]["occurrences"]
        .as_array()
        .unwrap();
    for id in ["lumen_sprite", "shard_wisp"] {
        let model: Value =
            serde_json::from_slice(&p.ir.assets[&format!("assets/models/{id}.bbmodel")]).unwrap();
        let matches = |o: &&Value| {
            o["feature"] == "studio.director_animation"
                && o["assetId"] == id
                && o["level"] == "unsupported"
                && o["decision"] == "blocked"
        };
        assert!(occurrences
            .iter()
            .filter(matches)
            .any(|o| o["pointer"] == format!("/models/{id}/director/events/spawn")));
        assert!(occurrences
            .iter()
            .filter(matches)
            .any(|o| o["assetKind"] == "animation"
                && model.pointer(o["pointer"].as_str().unwrap()).unwrap()["name"] == "spawn"));
    }
}

#[test]
fn omitted_last_particle_blocks_check_and_compile_at_fx_pointer() {
    let tmp = Temp::new();
    project(
        &tmp.0,
        json!({"kind":"vanilla","particles":[{"particle":"minecraft:block","count":4}]}),
    );
    let root = tmp.0.to_str().unwrap();
    let out = tmp.0.join("dist");
    let mut args = vec![
        "check",
        root,
        "--targets",
        "studio-combat",
        "--accept",
        "studio-combat:studio.particle_data:omit:skip debris",
    ];
    let checked = cli(&args, false);
    assert_eq!(checked["code"], "nothing_to_export");
    assert_eq!(checked["error"]["file"], MANIFEST);
    assert_eq!(checked["error"]["pointer"], "/fx/spark");
    args[0] = "compile";
    args.extend(["--out", out.to_str().unwrap()]);
    assert_eq!(checked, cli(&args, false));
    assert!(!out.exists());
}

#[test]
fn schema_selects_model_provider_and_cli_overrides_it() {
    use TargetId::*;
    let tmp = Temp::new();
    let mut m = json!({"format":"tickstage.project","version":1,"id":"provider","namespace":"tests","minecraft":"1.21.11","packageVersion":"1.0.0",
        "targets":{"mythicMobs":{"modelProvider":"modelengine"}}});
    let path = tmp.0.join(MANIFEST);
    fs::write(&path, m.to_string()).unwrap();
    let p = load_project(&tmp.0).unwrap();
    let all = BTreeSet::from([MythicMobs, ModelEngine, Ember]);
    assert_eq!(
        CompilePlan::new(&p.ir, all.clone(), None)
            .unwrap()
            .model_hook,
        ModelHookStrategy::ModelEngine
    );
    assert_eq!(
        CompilePlan::new(&p.ir, all, Some("ember"))
            .unwrap()
            .model_hook,
        ModelHookStrategy::EmberEngine
    );
    m["targets"]["mythicMobs"]["modelProvider"] = json!("unknown");
    fs::write(path, m.to_string()).unwrap();
    assert!(load_project(&tmp.0).is_err());
}

#[test]
fn playback_ids_distinguish_projects_even_with_identical_truncated_slugs() {
    let tmp = Temp::new();
    project(
        &tmp.0,
        json!({"kind":"vanilla","particles":[{"particle":"minecraft:crit","count":1}]}),
    );
    let mut p = load_project(&tmp.0).unwrap();
    let mut ids = BTreeSet::new();
    let out = tmp.0.join("dist");
    for suffix in ["a", "b"] {
        p.ir.manifest.id = format!("identical-prefix-{suffix}");
        p.ir.manifest.namespace = "the_same_namespace".into();
        let plan = CompilePlan::new(&p.ir, BTreeSet::from([TargetId::StudioCombat]), None).unwrap();
        let v = compile(&p, &plan, &Acceptances::new(), Some(&out)).unwrap();
        assert_eq!(v["ok"], true);
        let dir = out
            .join(&p.ir.manifest.id)
            .join("studio-combat/plugins/StudioFxPlayer/effects");
        let file = fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
        let pb: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let id = pb["effect"]["id"].as_str().unwrap();
        assert!(
            id.len() <= 64
                && id
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        );
        assert!(file.ends_with(format!("{id}.fxp.json")));
        assert!(ids.insert(id.to_owned()));
    }
}

#[test]
fn unsupported_live_metadata_needs_explicit_omission() {
    let tmp = Temp::new();
    let write = |file: &str, value: Value| {
        fs::write(tmp.0.join(file), value.to_string()).unwrap();
    };
    write(
        MANIFEST,
        json!({"format":"tickstage.project","version":1,"id":"demo",
        "packageVersion":"1.0.0","namespace":"demo","minecraft":"1.21.11",
        "combat":{"encounters":["fight.json"],"mobs":["mob.json"],"skills":["skill.json"]}}),
    );
    write(
        "fight.json",
        json!({"id":"duel","seed":1,"maxTicks":100,
        "arena":{"shape":"circle","center":[0,64,0],"radius":10},
        "actors":[{"kind":"mob","id":"boss","mobRef":"giant","pos":[0,64,2]},
                  {"kind":"player_slot","id":"hero","role":"hero","team":"friends","hp":100,"pos":[0,64,0]}]}),
    );
    write(
        "mob.json",
        json!({"id":"giant","defaultTeam":"foes","role":"boss","hp":100,"abilities":["jab"],
        "hooks":{"onSpawn":[{"type":"heal","amount":1}],"onDeath":[{"type":"damage","amount":2}]}}),
    );
    write(
        "skill.json",
        json!({"id":"jab","target":"enemy","damageProfile":{"kind":"magic"},
        "effects":[{"type":"damage","amount":2}]}),
    );
    let dir = tmp.0.to_str().unwrap();
    let blocked = cli(&["check", dir, "--targets", "studio-combat"], false);
    assert_eq!(blocked["code"], "capability_blocked", "{blocked}");
    let occurrences = blocked["targets"]["studio-combat"]["occurrences"]
        .as_array()
        .unwrap();
    for (path, feature) in [
        ("/hooks/onSpawn/0", "studio.mob_hooks"),
        ("/hooks/onDeath/0", "studio.mob_hooks"),
        ("/damageProfile", "studio.damage_profile"),
    ] {
        assert!(
            occurrences.iter().any(|t| t["pointer"] == path
                && t["feature"] == feature
                && t["level"] == "unsupported"
                && t["decision"] == "blocked"),
            "{occurrences:?}"
        );
    }
    let out = tmp.0.join("dist");
    let mut args = vec![
        "compile",
        dir,
        "--targets",
        "studio-combat",
        "--out",
        out.to_str().unwrap(),
        "--accept",
        "studio-combat:studio.mob_hooks:omit:skip lifecycle events",
    ];
    assert_eq!(cli(&args, false)["code"], "capability_blocked");
    args.extend([
        "--accept",
        "studio-combat:studio.damage_profile:omit:use default mitigation",
    ]);
    let report = cli(&args, true);
    assert!(report["targets"]["studio-combat"]["dispositions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["logical"].as_str().unwrap().contains("/hooks")
            || d["assetKind"] == "damageProfile")
        .all(|d| d["decision"] == "omitted"));
    let meta: Value = serde_json::from_slice(
        &fs::read(out.join(
            "demo/studio-combat/plugins/StudioCombat/projects/demo/encounters/duel.meta.json",
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(meta["hooks"], json!({}));
    assert_eq!(meta["damageProfiles"], json!({}));
    verify(&out).unwrap();
}
