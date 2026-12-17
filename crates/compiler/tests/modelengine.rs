use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use tickstage_compiler::*;
use tickstage_project::{load_project, MANIFEST};

struct Case(PathBuf);
impl Case {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "me-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn source(&self, doc: &Value, mut spec: Value) {
        fs::write(self.0.join("unit.bbmodel"), doc.to_string()).unwrap();
        spec["bbmodel"] = json!("unit.bbmodel");
        fs::write(self.0.join(MANIFEST),json!({"format":"tickstage.project","version":1,"id":"unit",
            "packageVersion":"1.0.0","namespace":"unit","minecraft":"1.21.11","models":{"test":spec}}).to_string()).unwrap();
    }
    fn result(&self, accept: &[(&str, &str)]) -> Result<Value> {
        let project = load_project(&self.0)?;
        let plan = CompilePlan::new(&project.ir, BTreeSet::from([TargetId::ModelEngine]), None)?;
        let mut a = Acceptances::new();
        a.insert(
            TargetId::ModelEngine,
            accept
                .iter()
                .map(|(feature, action)| Acceptance {
                    feature: (*feature).into(),
                    action: (*action).into(),
                    reason: "fixture keeps only cuboid poses".into(),
                })
                .collect(),
        );
        compile(&project, &plan, &a, Some(&self.0.join("dist")))
    }
    fn file(&self, path: &str) -> PathBuf {
        self.0.join("dist/unit/modelengine").join(path)
    }
    fn blueprint(&self) -> Value {
        read(self.file("plugins/ModelEngine/blueprints/test.bbmodel"))
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn read(file: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}
fn prism() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects/prism-choir")
}
fn input() -> Value {
    let mut texture = read(prism().join("assets/models/shard_wisp.bbmodel"))["textures"][0].clone();
    texture["path"] = json!("private-source.png");
    json!({"meta":{"format_version":"5.0","model_format":"free"},
        "resolution":{"width":16,"height":16},"textures":[texture],
        "elements":[{"uuid":"cube","type":"cube","name":"badge","from":[1,0,3],"to":[5,8,6],
         "origin":[1,2,3],"rotation":[22.5,0,0],"faces":{"north":{"texture":0,"uv":[1,2,3,4]},"up":{"texture":0,"uv":[0,1,1,2],"rotation":90}}},
         {"type":"locator","uuid":"eye","name":"eye","position":[2,6,4]}],
        "groups":[{"uuid":"bone","name":"h_face","origin":[0,2,1],"rotation":[5,6,7]}],
        "outliner":[{"uuid":"bone","children":["cube","eye"]}],
        "animations":[{"name":"rest","length":1,"animators":{"bone":{"name":"stale","keyframes":[
         {"channel":"position","data_points":[{"x":1,"y":2,"z":3},{"x":4,"y":5,"z":6}],"time":0},
         {"channel":"rotation","data_points":[{"x":"90","y":3,"z":-4}],"time":0.25},
         {"channel":"scale","data_points":[{"x":2}],"time":1}]}}}]})
}

#[test]
fn canonical_north_transforms_geometry_caps_animation_and_aliases() {
    let w = Case::new();
    w.source(
        &input(),
        json!({"forward":"+z","scale":2,"actions":{"idle":"rest","move":"rest","dead":"rest"},
      "hitbox":{"mode":"explicit","width":1.5,"height":2,"eyeHeight":1.75}}),
    );
    let report = w.result(&[]).unwrap();
    assert_eq!(report["ok"], true, "{}", report["error"]);
    let b = w.blueprint();
    let cube = &b["elements"][0];
    assert_eq!(cube["from"], json!([-10., 0., -12.]));
    assert_eq!(cube["to"], json!([-2., 16., -6.]));
    assert_eq!(cube["rotation"], json!([-22.5, 0., 0.]));
    assert_eq!(cube["faces"]["south"]["uv"], json!([1., 2., 3., 4.]));
    assert_eq!(cube["faces"]["up"]["rotation"], 270);
    assert_eq!(b["elements"][1]["position"], json!([-4., 12., -8.]));
    assert_eq!(b["outliner"][0]["rotation"], json!([-5., 6., -7.]));
    assert_eq!(b["outliner"][1]["origin"], json!([0., 28., 0.]));
    assert_eq!(b["elements"][2]["to"], json!([12., 32., 12.]));
    assert_eq!(b["textures"][0]["namespace"], "");
    assert!(!b.to_string().contains("private-source"));
    let clips = b["animations"].as_array().unwrap();
    for (name, mode) in [
        ("idle", "loop"),
        ("walk", "loop"),
        ("death", "hold"),
        ("rest", "once"),
    ] {
        let clip = clips.iter().find(|v| v["name"] == name).unwrap();
        assert_eq!(clip["loop"], mode);
        let animator = &clip["animators"][b["outliner"][0]["uuid"].as_str().unwrap()];
        assert_eq!(animator["name"], "h_face");
        let frames = &animator["keyframes"];
        assert_eq!(
            frames[0]["data_points"][1],
            json!({"x":-8.,"y":10.,"z":-12.})
        );
        assert_eq!(frames[1]["data_points"][0], json!({"x":-90.,"y":3.,"z":4.}));
        assert_eq!(frames[2]["data_points"][0], json!({"x":2.,"y":2.,"z":2.}));
    }
    let ledger = read(w.file("compile-report.json"));
    assert_eq!(
        ledger["inventory"].as_array().unwrap().len(),
        ledger["dispositions"].as_array().unwrap().len()
    );
    assert_eq!(read(w.file("blueprints-report.json")), ledger["output"]);
    assert_eq!(w.result(&[]).unwrap(), report);
    assert_eq!(b, w.blueprint());
}

#[test]
fn native_forward_authored_box_and_bad_rigs() {
    let w = Case::new();
    let mut doc = input();
    doc["outliner"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"hitbox","uuid":"hb","origin":[0,11,0],"children":["box"]}));
    doc["elements"]
        .as_array_mut()
        .unwrap()
        .push(json!({"uuid":"box","from":[-4,0,-4],"to":[4,12,4],"faces":{}}));
    let spec = json!({"forward":"-z"});
    w.source(&doc, spec.clone());
    let r = w.result(&[]).unwrap();
    assert_eq!(r["ok"], true, "{}", r["error"]);
    let b = w.blueprint();
    assert_eq!(b["elements"][0]["from"], json!([1., 0., 3.]));
    assert_eq!(b["elements"][0]["faces"]["up"]["rotation"], 90);
    assert_eq!(b["outliner"].as_array().unwrap().len(), 2);
    assert_eq!(b["outliner"][1]["origin"][1], 11.);
    assert_eq!(
        r["targets"]["modelengine"]["output"]["models"]["test"]["hitbox"]["source"],
        "bone"
    );
    assert!(r["targets"]["modelengine"]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["name"] == "walk"));
    for (ptr, value, code) in [
        ("/elements/2/to/2", json!(2), "invalid_hitbox"),
        ("/groups/0/name", json!("h_"), "invalid_bone_name"),
        ("/groups/0/name", json!("mount"), "invalid_bone"),
        ("/groups/0/name", json!("b_collider"), "invalid_hitbox"),
        (
            "/animations/0/name",
            json!("bad;state"),
            "invalid_animation_name",
        ),
        ("/outliner/1/name", json!("face"), "resource_conflict"),
    ] {
        let mut bad = doc.clone();
        *bad.pointer_mut(ptr).unwrap() = value;
        w.source(&bad, spec.clone());
        let r = w.result(&[]).unwrap();
        assert_eq!(r["code"], code, "{ptr} {}", r["error"]);
        assert_eq!(w.blueprint(), b);
    }
}

#[test]
fn lossy_tracks_are_blocked_then_physically_removed() {
    let w = Case::new();
    let mut doc = input();
    let spec = json!({"materialTracks":"unit.fx.json"});
    let color = json!({"channel":"color","time":0,"data_points":[{"x":1,"y":0.2,"z":1}]});
    fs::write(w.0.join("unit.fx.json"),json!({"format":"studio-model/material-tracks","version":1,"animations":{"rest":{"h_face":[color]}}}).to_string()).unwrap();
    doc["elements"].as_array_mut().unwrap().push(json!({"type":"mesh","uuid":"mesh","vertices":{"a":[1,1,1],"b":[1,2,1],"c":[2,2,1]},"faces":{"abc":{"vertices":["a","b","c"],"texture":0,"uv":{"a":[0,0],"b":[0,1],"c":[1,1]}}}}));
    doc["outliner"][0]["children"]
        .as_array_mut()
        .unwrap()
        .push(json!("mesh"));
    let anim = &mut doc["animations"][0]["animators"];
    anim["bone"]["keyframes"][0]["interpolation"] = json!("bezier");
    anim["bone"]["keyframes"]
        .as_array_mut()
        .unwrap()
        .push(color);
    anim["effects"] = json!({"type":"effect","keyframes":[{"channel":"sound","data_points":[{"effect":"chime"}],"time":0}]});
    w.source(&doc, spec);
    let r = w.result(&[]).unwrap();
    assert_eq!(r["code"], "capability_blocked", "{}", r["error"]);
    assert!(!w.file("blueprints-report.json").exists());
    assert_eq!(
        w.result(&[("me.material", "approximate")])
            .unwrap_err()
            .code,
        "invalid_value"
    );
    let flags = [
        ("me.mesh_unsupported", "omit"),
        ("me.material", "omit"),
        ("me.animator", "omit"),
        ("me.bezier", "approximate"),
    ];
    for (id, action) in flags {
        assert!(r["acceptTemplate"]
            .as_array()
            .unwrap()
            .contains(&json!(format!("modelengine:{id}:{action}:<reason>"))));
    }
    let r = w.result(&flags).unwrap();
    assert_eq!(r["ok"], true, "{}", r["acceptTemplate"]);
    let b = w.blueprint();
    assert!(!["mesh", "color", "effects", "chime", "bezier"]
        .iter()
        .any(|s| b.to_string().contains(s)));
    let disp = &r["targets"]["modelengine"]["dispositions"];
    assert!(disp
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["file"] == "unit.fx.json" && d["decision"] == "omitted"));
}

#[test]
fn joint_export_resolves_slots_and_hidden_parts_while_mm_only_has_no_hooks() {
    use TargetId::*;
    let w = Case::new();
    let root = w.0.join("sample");
    importers::mythicmobs::import(&prism().join("../../mythicmobs"), &root, true).unwrap();
    let mut manifest = read(root.join(MANIFEST));
    manifest["models"] = json!({"sentinel":{"bbmodel":"unit.bbmodel","actions":{"release":"rest"},"hitbox":{"mode":"explicit","width":1,"height":2}}});
    fs::write(root.join(MANIFEST), manifest.to_string()).unwrap();
    let mut model = input();
    model["groups"][0]["visibility"] = json!(false);
    let mut hit = model["animations"][0].clone();
    hit["name"] = json!("hit");
    model["animations"].as_array_mut().unwrap().push(hit);
    fs::write(root.join("unit.bbmodel"), model.to_string()).unwrap();
    let file = root.join("combat/mobs/definitions.json");
    let mut mobs = read(&file);
    mobs[0]["model"] = json!("sentinel");
    fs::write(file, mobs.to_string()).unwrap();
    let file = root.join("combat/skills/definitions.json");
    let mut skills = read(&file);
    assert_eq!(skills[0]["id"], "beaconflash");
    assert_eq!(skills[0]["effects"][1]["type"], "delay");
    skills[0]["anim"] = json!({"release":"rest","hit":"missing_name"});
    skills[1]["anim"] = json!({"release":"release"});
    skills[2]["anim"] = json!({"release":"rest"});
    fs::write(file, skills.to_string()).unwrap();

    let p = load_project(&root).unwrap();
    let output = w.0.join("joint");
    for joint in [true, false] {
        let mut targets = BTreeSet::from([MythicMobs]);
        if joint {
            targets.insert(ModelEngine);
        }
        let plan = CompilePlan::new(&p.ir, targets, None).unwrap();
        let mut a = Acceptances::new();
        let blocked = compile(&p, &plan, &a, None).unwrap();
        let template = blocked["acceptTemplate"].to_string();
        assert_eq!(template.contains("mm.model:omit"), !joint);
        assert_eq!(template.contains("mm.animation:omit"), !joint);
        assert_eq!(
            template.contains("mm.animation_fallback:approximate"),
            joint
        );
        let mut flags = vec![
            ("mm.damage_vanilla_formula", "approximate"),
            ("mm.selector", "approximate"),
            ("mm.range_3d", "approximate"),
        ];
        if joint {
            flags.push(("mm.animation_fallback", "approximate"));
        } else {
            flags.extend([("mm.model", "omit"), ("mm.animation", "omit")]);
        }
        a.insert(
            MythicMobs,
            flags
                .into_iter()
                .map(|(f, action)| Acceptance {
                    feature: f.into(),
                    action: action.into(),
                    reason: "single observer in a flat arena".into(),
                })
                .collect(),
        );
        let r = compile(&p, &plan, &a, Some(&output)).unwrap();
        assert_eq!(r["ok"], true, "{} {}", r["error"], r["acceptTemplate"]);
        let dest = output.join("imported-mm/mythicmobs");
        let mob = fs::read_to_string(dest.join("Mobs/TS_lanternkeeper.yml")).unwrap();
        assert_eq!(
            mob.contains("model{mid=sentinel;i=true;h=true} @self ~onSpawn"),
            joint
        );
        assert_eq!(
            mob.contains("partvisibility{mid=sentinel;pid=face;v=false;child=true} @self ~onSpawn"),
            joint
        );
        assert!(!mob.contains("Invisible:"));
        let yaml = fs::read_dir(dest.join("Skills"))
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .collect::<String>();
        assert_eq!(
            yaml.contains("state{mid=sentinel;s=rest;loop=ONCE} @self"),
            joint
        );
        let hit_line = "state{mid=sentinel;s=hit;loop=ONCE} @self";
        assert_eq!(yaml.matches(hit_line).count(), usize::from(joint));
        if joint {
            let hit_file = fs::read_dir(dest.join("Skills"))
                .unwrap()
                .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
                .find(|s| s.contains(hit_line))
                .unwrap();
            assert!(hit_file.find("damage{").unwrap() < hit_file.find(hit_line).unwrap());
            assert!(hit_file.contains("_Effect_"));
        }
        assert_eq!(
            yaml.matches("state{").count(),
            if joint {
                mobs[0]["abilities"].as_array().unwrap().len() + 1
            } else {
                0
            }
        );
        assert!(!yaml.contains("missing_name"));
    }

    // The pure heal has no damage callback at which to dispatch a hit.
    assert_eq!(skills[1]["id"], "lanternbloom");
    skills[1]["anim"]["hit"] = json!("hit");
    fs::write(
        root.join("combat/skills/definitions.json"),
        skills.to_string(),
    )
    .unwrap();
    let p = load_project(&root).unwrap();
    let plan = CompilePlan::new(&p.ir, BTreeSet::from([MythicMobs, ModelEngine]), None).unwrap();
    let r = compile(&p, &plan, &Acceptances::new(), None).unwrap();
    assert!(r["targets"]["mythicmobs"]["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["assetId"] == "lanternbloom"
            && o["feature"] == "mm.animation"
            && o["decision"] == "blocked"));
}

#[test]
fn loose_untextured_cube_uses_white_and_a_pivot_for_multi_axis_rotation() {
    let w = Case::new();
    let mut doc = input();
    doc["elements"][0]["rotation"] = json!([12, 30, -7]);
    doc["elements"][0]["faces"]["up"]["texture"] = json!(false);
    doc["outliner"][0]["children"] = json!(["eye"]);
    w.source(&doc, json!({}));
    let report = w.result(&[]).unwrap();
    assert_eq!(report["ok"], true, "{}", report["error"]);
    let b = w.blueprint();
    let cube = &b["elements"][0];
    assert_eq!(cube["rotation"], json!([0., 0., 0.]));
    assert_eq!(cube["faces"]["up"]["texture"], 1);
    let pivot = &b["outliner"][1]["children"][0];
    assert_eq!(pivot["rotation"], json!([-12., 30., 7.]));
    assert_eq!(pivot["origin"], cube["origin"]);
    assert_eq!(pivot["children"][0], cube["uuid"]);
    let loaded = studio_model::Model::from_bbmodel_value(&b).unwrap();
    assert_eq!(loaded.textures[1].rgba.as_deref(), Some(&[255; 4][..]));
    let metadata = &report["targets"]["modelengine"]["output"]["models"]["test"];
    assert_eq!(metadata["hitbox"]["source"], "bounds");
    assert_eq!(
        metadata["bones"],
        json!(["h_face", "ts_loose", "ts_pivot_0", "hitbox"])
    );
}

#[test]
fn numeric_string_times_preserve_seconds_and_invalid_times_require_omission() {
    let w = Case::new();
    let mut doc = input();
    let keys = &mut doc["animations"][0]["animators"]["bone"]["keyframes"];
    for (i, time) in ["0", " 0.5 ", "1"].iter().enumerate() {
        keys[i]["time"] = json!(time);
    }
    w.source(&doc, json!({}));
    assert_eq!(w.result(&[]).unwrap()["ok"], true);
    let b = w.blueprint();
    let bone = b["outliner"][0]["uuid"].as_str().unwrap();
    let times: Vec<_> = b["animations"][0]["animators"][bone]["keyframes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["time"].as_f64().unwrap())
        .collect();
    assert_eq!(times, [0., 0.5, 1.]);
    doc["animations"][0]["animators"]["bone"]["keyframes"][1]["time"] = json!("nan");
    w.source(&doc, json!({}));
    let r = w.result(&[]).unwrap();
    assert_eq!(
        r["acceptTemplate"],
        json!(["modelengine:me.channel:omit:<reason>"])
    );
    assert_eq!(w.blueprint(), b);
    assert_eq!(w.result(&[("me.channel", "omit")]).unwrap()["ok"], true);
    assert_eq!(
        w.blueprint()["animations"][0]["animators"][bone]["keyframes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn retain_playback_fields_and_explicit_modes_on_default_aliases_and_direct_clips() {
    for name in ["rest", "idle"] {
        let w = Case::new();
        let mut doc = input();
        let clip = &mut doc["animations"][0];
        clip["name"] = json!(name);
        clip["loop"] = json!("loop");
        clip["start_delay"] = json!(0.25);
        clip["loop_delay"] = json!("0.5");
        clip["blend_weight"] = json!(0.25);
        w.source(
            &doc,
            json!({"actions":{"idle":{"anim":name,"mode":"once"}}}),
        );
        let r = w.result(&[]).unwrap();
        assert_eq!(
            r["acceptTemplate"],
            json!(["modelengine:me.playback:approximate:<reason>"])
        );
        let r = w.result(&[("me.playback", "approximate")]).unwrap();
        assert_eq!(r["ok"], true);
        let b = w.blueprint();
        for v in b["animations"].as_array().unwrap() {
            assert_eq!(v["start_delay"], 0.25);
            assert_eq!(v["loop_delay"], "0.5");
            assert_eq!(v["blend_weight"], 0.25);
            assert_eq!(v["loop"], if v["name"] == "idle" { "once" } else { "loop" });
        }
        assert!(b["animations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "idle"));
    }
}

#[test]
fn auto_eye_uses_rest_pose_and_model_scale_once() {
    let w = Case::new();
    let mut doc = input();
    doc["groups"][0]["origin"] = json!([0, 0, 0]);
    doc["groups"][0]["rotation"] = json!([0, 0, 90]);
    doc["elements"][0]["rotation"] = json!([0, 0, 0]);
    doc["elements"][1]["position"] = json!([3, 1, 0]);
    w.source(&doc, json!({"scale":2}));
    let r = w.result(&[]).unwrap();
    assert_eq!(r["ok"], true);
    assert_eq!(
        r["targets"]["modelengine"]["output"]["models"]["test"]["hitbox"]["eyeHeight"],
        0.375
    );
    assert_eq!(w.blueprint()["outliner"][1]["origin"][1], 6.);
}

#[test]
fn animated_texture_sequence_round_trips() {
    for (mode, order, expected) in [
        ("backwards", "", vec![1, 0]),
        ("custom", "1,0,0", vec![1, 0, 0]),
    ] {
        let w = Case::new();
        let mut doc = input();
        let lamp = read(
            prism()
                .join("../../../delivery/packer/tests/layers/model-graybox/graybox_lamp.bbmodel"),
        );
        let texture = &mut doc["textures"][0];
        *texture = lamp["textures"][1].clone();
        texture["render_mode"] = json!("default");
        texture["frame_order_type"] = json!(mode);
        texture["frame_order"] = json!(order);
        texture["frame_time"] = json!(3);
        texture["frame_interpolate"] = json!(true);
        w.source(&doc, json!({}));
        let r = w.result(&[]).unwrap();
        assert_eq!(r["ok"], true, "{}", r["acceptTemplate"]);
        let blueprint = w.blueprint();
        assert_eq!(
            blueprint["textures"][0]["frame_order"],
            expected
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        );
        let model = studio_model::Model::from_bbmodel_value(&blueprint).unwrap();
        let t = &model.textures[0];
        assert_eq!(t.frame_sequence, expected);
        assert_eq!(t.frame_time, 3);
        assert!(t.frame_interpolate);
    }
    let w = Case::new();
    let mut doc = input();
    doc["textures"][0]["uv_height"] = json!(16);
    doc["textures"][0]["frame_order_type"] = json!("back_and_forth");
    w.source(&doc, json!({}));
    assert_eq!(
        w.result(&[]).unwrap()["acceptTemplate"],
        json!(["modelengine:me.texture_frame_shape:approximate:<reason>"])
    );
    assert_eq!(
        w.result(&[("me.texture_frame_shape", "approximate")])
            .unwrap()["ok"],
        true
    );
    assert_eq!(w.blueprint()["textures"][0]["frame_order"], "0 1 2 3 2 1");
}

#[test]
fn default_state_progress_and_custom_clock_need_separate_decisions() {
    let w = Case::new();
    let mut doc = input();
    let clip = &mut doc["animations"][0];
    clip["start_delay"] = json!("0");
    clip["loop_delay"] = json!("");
    clip["blend_weight"] = json!("1");
    clip["anim_time_update"] = json!("query.life_time");
    w.source(
        &doc,
        json!({"actions":{"move":{"anim":"rest","mode":"progress"}}}),
    );
    let blocked = w.result(&[]).unwrap();
    assert_eq!(
        blocked["acceptTemplate"],
        json!([
            "modelengine:me.animation_clock:omit:<reason>",
            "modelengine:me.default_progress:approximate:<reason>"
        ])
    );
    let r = w
        .result(&[
            ("me.animation_clock", "omit"),
            ("me.default_progress", "approximate"),
        ])
        .unwrap();
    assert_eq!(r["ok"], true);
    assert!(!w.blueprint().to_string().contains("anim_time_update"));
}

fn skill_project(w: &Case) -> Value {
    w.source(&input(), json!({"scale":3}));
    let mut doc = read(w.0.join(MANIFEST));
    doc["targets"] = json!({"mythicMobs":{"x-model-fx":true}});
    doc["fx"] = json!({"spark":{"kind":"model","bbmodel":"unit.bbmodel","durationTicks":20,
        "anchor":{"at":"actor","yOffset":2.5},"play":[{"animation":"rest","mode":"once"}]},
        "unused":{"kind":"model","bbmodel":"unit.bbmodel","durationTicks":20,"play":[{"animation":"rest","mode":"once"}]}});
    doc["combat"] = json!({"skills":["skill.json"],"mobs":["mob.json"]});
    fs::write(w.0.join("mob.json"),json!({"id":"keeper","name":"Keeper","role":"boss","defaultTeam":"tower",
        "hp":100,"radius":0.6,"moveSpeed":0,"abilities":["dawn"],
        "brain":{"rangeMin":0,"rangeMax":15,"dodge":false,"rules":[{"ability":"dawn","target":"self"}]}}).to_string()).unwrap();
    fs::write(w.0.join("skill.json"),json!({"id":"dawn","name":"Dawn","target":"self","cooldownTicks":40,
        "fx":{"cast":"spark","release":{"ref":"spark","yOffset":1}},
        "effects":[{"type":"cue","on":"caster","fx":"spark"},{"type":"heal","on":"caster","amount":1}]}).to_string()).unwrap();
    doc
}

fn skill_compile(w: &Case, doc: &Value, approvals: &[(&str, &str)]) -> Value {
    fs::write(w.0.join(MANIFEST), doc.to_string()).unwrap();
    let project = load_project(&w.0).unwrap();
    let plan = CompilePlan::new(
        &project.ir,
        BTreeSet::from([TargetId::MythicMobs, TargetId::ModelEngine]),
        None,
    )
    .unwrap();
    let mut accept = Acceptances::new();
    accept.insert(
        TargetId::MythicMobs,
        approvals
            .iter()
            .map(|(f, a)| Acceptance {
                feature: (*f).into(),
                action: (*a).into(),
                reason: "Fixed encounter effect at launch position".into(),
            })
            .collect(),
    );
    compile(&project, &plan, &accept, Some(&w.0.join("dist"))).unwrap()
}

#[test]
fn skill_model_requires_opt_in_and_approval_and_preserves_v1() {
    let w = Case::new();
    let mut doc = skill_project(&w);
    let report = skill_compile(&w, &doc, &[]);
    assert!(
        report["acceptTemplate"]
            .to_string()
            .contains("mm.model_fx:approximate"),
        "{report}"
    );
    doc["targets"] = json!({});
    let legacy = skill_compile(&w, &doc, &[("mm.fx", "omit")]);
    assert_eq!(legacy["ok"], true, "{legacy}");
    let mm = w.file("../mythicmobs");
    assert!(!mm.join("Mobs/TS_Fx_spark.yml").exists());
    assert!(fs::read_to_string(mm.join("Mobs/TS_keeper.yml"))
        .unwrap()
        .contains("remove @Children ~onDeath"));
    assert!(!w
        .file("plugins/ModelEngine/blueprints/tsfx_spark.bbmodel")
        .exists());
}

#[test]
fn model_fx_uses_own_scale_expiry_and_snapshot_per_trigger() {
    let w = Case::new();
    let mut doc = skill_project(&w);
    doc.as_object_mut().unwrap().remove("models");
    let report = skill_compile(&w, &doc, &[("mm.model_fx", "approximate")]);
    assert_eq!(report["ok"], true, "{report}");
    let mm = w.file("../mythicmobs");
    for dir in [mm.clone(), w.file("")] {
        assert_eq!(verify(&dir).unwrap()["ok"], true);
    }
    let b = read(w.file("plugins/ModelEngine/blueprints/tsfx_spark.bbmodel"));
    assert_eq!(b["elements"][0]["from"], json!([-5., 0., -6.]));
    assert!(!w
        .file("plugins/ModelEngine/blueprints/tsfx_unused.bbmodel")
        .exists());
    let carrier = fs::read_to_string(mm.join("Mobs/TS_Fx_spark.yml")).unwrap();
    assert!(
        carrier.contains("state{mid=tsfx_spark;s=rest;loop=ONCE}") && !carrier.contains("Marker")
    );
    let expire = fs::read_to_string(mm.join("Skills/TS_Fx_spark_Expire.yml")).unwrap();
    assert!(expire.contains("delay 20") && expire.contains("remove @self"));
    let skills = fs::read_dir(mm.join("Skills"))
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect::<String>();
    assert_eq!(skills.matches("summon{type=TS_Fx_spark;").count(), 3);
    assert_eq!(skills.matches("@SelfLocation{yOffset=2.5}").count(), 2);
    assert_eq!(skills.matches("@SelfLocation{yOffset=1}").count(), 1);
}

#[test]
fn unsupported_binding_is_never_emitted_with_a_shared_supported_ref() {
    let w = Case::new();
    let doc = skill_project(&w);
    let mut skill = read(w.0.join("skill.json"));
    skill["fx"]["release"]["at"] = json!("target");
    fs::write(w.0.join("skill.json"), skill.to_string()).unwrap();
    let approvals = [
        ("mm.model_fx", "approximate"),
        ("mm.model_fx_unsupported", "omit"),
    ];
    let report = skill_compile(&w, &doc, &approvals[..1]);
    assert_eq!(report["ok"], false);
    assert!(
        report["acceptTemplate"]
            .to_string()
            .contains("mm.model_fx_unsupported:omit"),
        "{report}"
    );
    assert_eq!(skill_compile(&w, &doc, &approvals)["ok"], true);
    let run = fs::read_to_string(w.file("../mythicmobs/Skills/TS_keeper_Run_0.yml")).unwrap();
    assert_eq!(run.matches("summon{type=").count(), 1);
    assert!(!run.contains("yOffset=1"));
}

#[test]
fn carrier_rejects_unrepresentable_timing_and_attachment() {
    for (path, value) in [
        ("/play/0/mode", json!("loop")),
        ("/play/0/speed", json!(0.5)),
        ("/play/0/startTick", json!(3)),
        ("/play/0/stopTick", json!(10)),
        ("/play/0/weight", json!(0.3)),
        ("/anchor/followYaw", json!(true)),
        ("/cooldownTicks", json!(5)),
        ("/channel", json!("exclusive")),
        ("/timeoutTicks", json!(10)),
    ] {
        let w = Case::new();
        let mut doc = skill_project(&w);
        let (parent, key) = path.rsplit_once('/').unwrap();
        doc["fx"]["spark"].pointer_mut(parent).unwrap()[key] = value;
        let report = skill_compile(&w, &doc, &[("mm.model_fx", "approximate")]);
        assert_eq!(report["ok"], false, "{path}");
        assert!(
            report["acceptTemplate"]
                .to_string()
                .contains("mm.model_fx_unsupported:omit"),
            "{path}: {report}"
        );
        assert!(!w
            .file("plugins/ModelEngine/blueprints/tsfx_spark.bbmodel")
            .exists());
    }
}

#[test]
fn skill_blueprint_cannot_replace_an_actor_registration() {
    let w = Case::new();
    let mut doc = skill_project(&w);
    doc["models"]["tsfx_spark"] = doc["models"]["test"].take();
    doc["models"].as_object_mut().unwrap().remove("test");
    let report = skill_compile(&w, &doc, &[("mm.model_fx", "approximate")]);
    assert_eq!(report["ok"], false, "{report}");
    assert!(report.to_string().contains("resource_conflict"));
    assert!(!w
        .file("plugins/ModelEngine/blueprints/tsfx_spark.bbmodel")
        .exists());
}

#[test]
fn cast_or_release_model_can_be_the_entire_skill() {
    for slot in ["cast", "release"] {
        let w = Case::new();
        let doc = skill_project(&w);
        let mut skill = read(w.0.join("skill.json"));
        skill["fx"] = json!({(slot):"spark"});
        skill["effects"] = json!([]);
        fs::write(w.0.join("skill.json"), skill.to_string()).unwrap();
        let report = skill_compile(&w, &doc, &[("mm.model_fx", "approximate")]);
        assert_eq!(report["ok"], true, "{report}");
        let name = if slot == "cast" { "Cast_dawn" } else { "Run_0" };
        let run = fs::read_to_string(w.file(&format!("../mythicmobs/Skills/TS_keeper_{name}.yml")))
            .unwrap();
        assert_eq!(run.matches("summon{type=TS_Fx_spark").count(), 1);
    }
}

#[test]
fn checking_and_cleansing_aura_does_not_play_its_tick_effect() {
    for apply in [false, true] {
        let w = Case::new();
        let mut doc = skill_project(&w);
        doc["combat"]["statuses"] = json!(["status.json"]);
        let status = json!({"id":"hot","durationTicks":50,"tickEveryTicks":10,
            "onTick":[{"type":"cue","on":"caster","fx":"spark"}]});
        fs::write(w.0.join("status.json"), status.to_string()).unwrap();
        let mut mob = read(w.0.join("mob.json"));
        mob["brain"]["rules"][0]["when"] = json!({"selfLacksStatus":"hot"});
        fs::write(w.0.join("mob.json"), mob.to_string()).unwrap();
        let mut skill = read(w.0.join("skill.json"));
        skill.as_object_mut().unwrap().remove("fx");
        skill["effects"] =
            json!([{"type":if apply {"status"} else {"cleanse"},"status":"hot","on":"caster"}]);
        fs::write(w.0.join("skill.json"), skill.to_string()).unwrap();
        let approvals = [("mm.model_fx", "approximate")];
        let report = skill_compile(&w, &doc, &approvals[..usize::from(apply)]);
        assert_eq!(report["ok"], true, "{report}");
        for path in [
            "../mythicmobs/Mobs/TS_Fx_spark.yml",
            "../mythicmobs/Skills/TS_Fx_spark_Expire.yml",
            "plugins/ModelEngine/blueprints/tsfx_spark.bbmodel",
        ] {
            assert_eq!(w.file(path).exists(), apply, "{path}");
        }
    }
}
