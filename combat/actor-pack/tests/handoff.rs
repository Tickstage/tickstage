
mod parity;
mod support;

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_actor_pack::handoff::{self, HandoffOptions};
use studio_actor_pack::{pack, samples};

fn studio() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ex(p: &str) -> PathBuf {
    studio().join(p)
}

fn fresh(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("handoff-tests").join(format!("{name}-{}-{nanos}", std::process::id()))
}

fn prism_opts(manifest: PathBuf, out: PathBuf) -> HandoffOptions {
    HandoffOptions {
        manifest,
        out,
        base_visuals: Some(ex("examples/director/visuals.prism_choir.json")),
        stage: Some(ex("examples/director/stage.prism_choir.json")),
        replay: Some(ex("examples/combat/prism-choir.replay.json")),
        merge: Some(support::fx("resourcepack.zip")),
        fx_playbacks: vec![support::fx("effects/rune_crystal.fxp.json")],
        shots: vec![ex("examples/director/shots/auto_full.json")],
        preview: false,
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        let q = to.join(e.file_name());
        if p.is_dir() {
            copy_tree(&p, &q);
        } else {
            std::fs::copy(&p, &q).unwrap();
        }
    }
}

fn codes(r: &Value) -> Vec<(String, String, String)> {
    r["issues"].as_array().unwrap().iter().map(|i| (i["severity"].as_str().unwrap().into(), i["code"].as_str().unwrap().into(), i["subject"].as_str().unwrap().into())).collect()
}

fn has(r: &Value, code: &str, subject_part: &str) -> bool {
    codes(r).iter().any(|(_, c, s)| c == code && s.contains(subject_part))
}

fn walk_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| walk_strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| walk_strings(x, out)),
        _ => {}
    }
}

#[test]
fn handoff_samples_are_reproducible_and_old_samples_untouched() {
    for (name, v) in samples::handoff_all() {
        let want = samples::to_bytes(&v);
        let got = std::fs::read(ex(&format!("examples/actor-pack/handoff/{name}"))).unwrap();
        assert!(got == want, "{name} 与生成器不一致（studio-actor-pack gen-samples examples/actor-pack/handoff --handoff）");
        let m = studio_model::Model::from_bbmodel_str(&String::from_utf8(got).unwrap()).unwrap();
        for a in handoff::DIRECTOR_ANCHORS {
            let i = m.locator_index(a).unwrap_or_else(|| panic!("{name} 缺少挂点 {a}"));
            assert!(m.locators[i].bone.is_some(), "{name}.{a} 应挂在骨骼下随动画运动");
        }
        assert!(m.diagnostics.iter().all(|d| d.severity == studio_model::Severity::Info), "{name}：{:?}", m.diagnostics);
    }
    for (name, v) in samples::all() {
        let got = std::fs::read(ex(&format!("examples/actor-pack/{name}"))).unwrap();
        assert!(got == samples::to_bytes(&v), "旧样例 {name} 被改动");
        assert!(!String::from_utf8(got).unwrap().contains("\"type\": \"locator\""), "旧样例 {name} 不应带挂点");
    }
}

#[test]
fn prism_choir_handoff_is_complete_self_contained_and_hashed() {
    let out = fresh("prism");
    let r = handoff::handoff(&prism_opts(support::prism_spec(), out.clone())).unwrap_or_else(|r| panic!("{}", serde_json::to_string_pretty(&r).unwrap()));
    assert_eq!(r["ok"], true);
    assert_eq!(r["fidelity"]["claim"], "approximate");
    assert_eq!(r["fidelity"]["verifiedInClient"], false);

    assert_eq!(r["coverage"]["replayModels"], 7);
    assert_eq!(r["coverage"]["sameModelBothSides"], 7, "{}", r["coverage"]);
    for (m, v) in r["coverage"]["byModel"].as_object().unwrap() {
        assert_eq!(v["director"], json!([format!("actors.byModel.{m}")]), "{m}");
    }
    let b = &r["budget"];
    assert_eq!(b["ok"], true);
    assert!(b["observedPeak"].as_u64().unwrap() <= 240 && b["observedPeak"].as_u64().unwrap() >= 49, "{b}");
    assert!(b["perModel"]["studio:lumen_sprite"]["maxConcurrentInstances"].as_u64().unwrap() >= 2, "{b}");
    assert_eq!(b["perModel"]["studio:shard_wisp"]["maxConcurrentInstances"], 2);
    assert!(b["staticWorstCase"].as_u64().unwrap() >= b["observedPeak"].as_u64().unwrap());

    for (id, m) in r["models"].as_object().unwrap() {
        for a in handoff::DIRECTOR_ANCHORS {
            assert!(m["locators"][a]["locator"].is_string(), "{id}.{a} 不应由包围盒推导");
        }
        assert_eq!(m["sha256"], m["serverRigSourceSha256"], "{id}：导演模型与 Paper 骨架必须同源");
    }

    let vis: Value = serde_json::from_slice(&std::fs::read(out.join("director/visuals.json")).unwrap()).unwrap();
    let mut strs = Vec::new();
    walk_strings(&vis, &mut strs);
    for s in &strs {
        assert!(!s.starts_with('/') && !s.contains("../") && !s.contains(":\\"), "visuals 里有仓库路径：{s}");
    }
    let deps = r["director"]["dependencies"].as_array().unwrap();
    assert_eq!(deps.len(), 2, "基础 visuals 引用的护盾模型与星阵编排应被拷贝：{deps:?}");
    for d in deps {
        assert!(out.join("director").join(d["path"].as_str().unwrap()).is_file());
    }
    let base: Value = serde_json::from_slice(&std::fs::read(ex("examples/director/visuals.prism_choir.json")).unwrap()).unwrap();
    assert_eq!(vis["actors"]["byRole"], base["actors"]["byRole"]);
    assert_eq!(vis["abilities"].as_object().unwrap().len(), base["abilities"].as_object().unwrap().len());
    assert_eq!(vis["defaults"], base["defaults"]);

    for (rel, h) in r["files"].as_object().unwrap() {
        let bytes = std::fs::read(out.join(rel)).unwrap();
        assert_eq!(h["sha256"], pack::sha256_hex(&bytes), "{rel}");
    }
    for (_, p) in r["resourcePacks"].as_object().unwrap() {
        assert_eq!(p["vanillaAssets"], 0);
    }
    let ns = &r["resourcePacks"]["merged"]["namespaces"];
    assert_eq!(ns, &json!(["studioactor", "studiofx"]));
    let idx: Value = serde_json::from_slice(&std::fs::read(out.join("server/plugins/StudioCombat/actor-pack/actors.json")).unwrap()).unwrap();
    assert_eq!(r["client"]["hash"]["sha1"], idx["mergedResourcePack"]["sha1"]);
    let src = std::fs::read_to_string(support::fx("effects/rune_crystal.fxp.json")).unwrap();
    let got = std::fs::read_to_string(out.join("server/plugins/StudioFxPlayer/effects/rune_crystal.fxp.json")).unwrap();
    let f = &r["server"]["fxPlaybacks"][0];
    let want = src.replacen(f["resourcePackBefore"]["sha1"].as_str().unwrap(), idx["mergedResourcePack"]["sha1"].as_str().unwrap(), 1).replacen(
        f["resourcePackBefore"]["sha256"].as_str().unwrap(),
        idx["mergedResourcePack"]["sha256"].as_str().unwrap(),
        1,
    );
    assert!(got == want, "fxp 除两个哈希外不应有任何改动");
    let fv: Value = serde_json::from_str(&got).unwrap();
    assert_eq!(fv["resourcePack"]["sha1"], idx["mergedResourcePack"]["sha1"]);
    let dist = std::fs::read(support::fx("resourcepack.zip")).unwrap();
    assert_eq!(r["inputs"]["merge"]["hash"]["sha1"], pack::hashes(&dist)["sha1"]);

    for (id, p) in r["parity"].as_object().unwrap() {
        for k in ["modelData", "facing", "scale", "hover", "modelId"] {
            assert_eq!(p[k]["level"], "same-data", "{id}.{k}");
        }
        assert_eq!(p["despawn"]["level"], "differs");
        assert_eq!(p["feedback"]["level"], "differs");
        assert_eq!(p["spawn"]["level"], "director-only");
        assert_ne!(p["actions"]["cast"]["level"], "same-data", "{id}：施法按进度/按时间取帧不应宣称一致");
    }
    assert!(has(&r, "server_death_clip_hidden", "studio:lumen_sprite"), "召唤物同 tick 死亡离场应被指出");

    let moved = fresh("prism-moved");
    copy_tree(&out, &moved);
    let sync = parity::replay_parity(&moved);
    let replay: Value = serde_json::from_slice(&std::fs::read(moved.join("director/replay.json")).unwrap()).unwrap();
    let expected: usize = replay["frames"].as_array().unwrap().iter().map(|f| f["actors"].as_array().unwrap().len()).sum();
    let mut total = 0;
    assert_eq!(sync["actors"].as_object().unwrap().len(), 7);
    assert!(sync["uncoveredActors"].as_array().unwrap().is_empty());
    for (id, a) in sync["actors"].as_object().unwrap() {
        assert_eq!(a["directorModelLoaded"], true, "{id}");
        assert!(a["directorOnly"].is_null(), "{id}：{a}");
        for (act, row) in a["byAction"].as_object().unwrap() {
            for key in ["frameExact", "visibleAnimSame", "animSame"] {
                assert_eq!(row[key], row["frames"], "{id} {act} {key}：{row}");
            }
            assert_eq!(row["directorBlendFrames"], 0, "{id} {act}");
            total += row["frames"].as_u64().unwrap() as usize;
        }
    }
    assert_eq!(total, expected);
    for rel in std::iter::once("actors.json").chain(idx["actors"].as_array().unwrap().iter().map(|a| a["rig"].as_str().unwrap())) {
        let bytes = std::fs::read(moved.join("director/paper").join(rel)).unwrap();
        assert_eq!(pack::sha256_hex(&bytes), r["files"][format!("server/plugins/StudioCombat/actor-pack/{rel}")]["sha256"]);
    }
    let pr = parity::compare(&moved, "visuals.cinematic.json");
    let c = &pr["directorCounts"];
    for k in ["actor.locator.derived", "actor.locator.missing", "actor.anim.missing", "actor.model.fallback"] {
        assert_eq!(c[k], 0, "{k}：{}", serde_json::to_string_pretty(&pr["directorDiagnostics"]).unwrap());
    }
    assert!(pr["uncoveredActors"].as_array().unwrap().is_empty());
    let acts = pr["actors"].as_object().unwrap();
    assert_eq!(acts.len(), 7);
    for (id, a) in acts {
        assert_eq!(a["directorModelLoaded"], true, "{id}");
        assert_eq!(a["directorLocators"].as_array().unwrap().len(), 7, "{id}");
        assert!(a["animSameRate"].as_f64().unwrap() >= 0.85, "{id}：{}", a);
        let g = &a["geometry"];
        assert!(g["facingFrames"].as_u64().unwrap() > 100, "{id}：{g}");
        assert_eq!(g["facingBackwardsFrames"], 0, "{id}：{g}");
        assert!(g["facingMaxDeg"].as_f64().unwrap() < 10.0, "{id}：{g}");
        assert!((g["scaleMeasured"][0].as_f64().unwrap() - g["scaleServer"].as_f64().unwrap()).abs() < 1e-3, "{id}：{g}");
    }
    for s in ["lumen_sprite", "shard_wisp"] {
        let d = &acts[s]["directorOnly"];
        assert!(d["afterServerRemovalFrames"].as_u64().unwrap_or(0) > 0, "{s}：{d}");
        assert!(d["spawnAnimFrames"].as_u64().unwrap_or(0) > 0, "{s}：{d}");
    }
    let cast = &acts["prism_colossus"]["byAction"]["cast"];
    assert!(cast["frameExact"].as_u64().unwrap() < cast["animSame"].as_u64().unwrap(), "{cast}");
    std::fs::write(out.join("parity.replay.json"), serde_json::to_vec_pretty(&pr).unwrap()).unwrap();

    let bad = fresh("prism-flipped");
    copy_tree(&moved, &bad);
    let vp = bad.join("director/visuals.cinematic.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&vp).unwrap()).unwrap();
    let b = &mut v["actors"]["byModel"]["studio:block_hero_guardian"];
    let f = b["rig"]["facing"].as_f64().unwrap();
    b["rig"]["facing"] = json!(f + 180.0);
    b["scale"] = json!(1.5);
    std::fs::write(&vp, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    let g = &parity::compare(&bad, "visuals.cinematic.json")["actors"]["hero_guardian"]["geometry"];
    assert!(g["facingBackwardsFrames"].as_u64().unwrap() > 100, "{g}");
    assert!((g["scaleMeasured"][0].as_f64().unwrap() - 1.5).abs() < 1e-3, "{g}");
}

#[test]
fn other_scene_is_not_claimed() {
    let out = fresh("bramble");
    let o = HandoffOptions {
        manifest: support::prism_spec(),
        out: out.clone(),
        base_visuals: Some(ex("examples/director/visuals.bramble_gate.json")),
        stage: Some(ex("examples/director/stage.bramble_gate.json")),
        replay: Some(ex("examples/combat/bramble-gate.replay.json")),
        merge: None,
        fx_playbacks: vec![],
        shots: vec![],
        preview: false,
    };
    let r = handoff::handoff(&o).unwrap_or_else(|r| panic!("{}", serde_json::to_string_pretty(&r).unwrap()));
    assert_eq!(r["coverage"]["sameModelBothSides"], 0);
    for (m, v) in r["coverage"]["byModel"].as_object().unwrap() {
        assert_eq!(v["status"], "not-covered", "{m} 不应被交接包认领");
        assert!(v["server"].is_null());
    }
    assert_eq!(r["budget"]["observedPeak"], 0);
    for m in ["studio:prism_colossus", "studio:lumen_sprite", "studio:shard_wisp"] {
        assert!(has(&r, "match_not_in_replay", m));
    }
    let base: Value = serde_json::from_slice(&std::fs::read(ex("examples/director/visuals.bramble_gate.json")).unwrap()).unwrap();
    let vis: Value = serde_json::from_slice(&std::fs::read(out.join("director/visuals.json")).unwrap()).unwrap();
    for (k, v) in base["actors"]["byModel"].as_object().unwrap() {
        assert_eq!(&vis["actors"]["byModel"][k], v, "{k}");
    }
    let pr = parity::replay_parity(&out);
    assert!(pr["actors"].as_object().unwrap().is_empty());
    assert_eq!(pr["uncoveredActors"].as_array().unwrap().len(), r["coverage"]["byModel"].as_object().unwrap().values().map(|v| v["instances"].as_u64().unwrap()).sum::<u64>() as usize);
}

#[test]
fn aliases_renames_and_counterexamples_are_reported() {
    let dir = fresh("counter-inputs");
    std::fs::create_dir_all(&dir).unwrap();
    let hx = |n: &str| ex(&format!("examples/actor-pack/handoff/{n}.bbmodel")).display().to_string();
    let mut sprite: Value = serde_json::from_slice(&std::fs::read(hx("lumen_sprite")).unwrap()).unwrap();
    for a in sprite["animations"].as_array_mut().unwrap() {
        if a["name"] == "release" {
            a["name"] = json!("zap");
        }
    }
    std::fs::write(dir.join("sprite_zap.bbmodel"), samples::to_bytes(&sprite)).unwrap();
    let manifest = json!({
        "format": "studio.actorpack", "version": 1, "namespace": "studioactor", "description": "counterexamples",
        "actors": [
            { "id": "prism_colossus", "bbmodel": hx("prism_colossus"), "match": { "models": ["studio:prism_colossus"] } },
            { "id": "hero_guardian", "bbmodel": ex("examples/actor-pack/hero_guardian.bbmodel").display().to_string(), "match": { "models": ["studio:block_hero_guardian"] } },
            { "id": "hero_binder", "bbmodel": hx("hero_binder"), "match": { "models": ["studio:block_hero_binder"] }, "actions": { "release": "recover" } },
            { "id": "lumen_sprite", "bbmodel": dir.join("sprite_zap.bbmodel").display().to_string(), "match": { "models": ["Studio:Lumen_Sprite"] }, "actions": { "release": "zap" } },
            { "id": "shard_wisp", "bbmodel": hx("shard_wisp"), "match": { "roles": ["add"] } }
        ]
    });
    std::fs::write(dir.join("test-spec.json"), serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    let mut base: Value = serde_json::from_slice(&std::fs::read(ex("examples/director/visuals.prism_choir.json")).unwrap()).unwrap();
    base["actors"]["byId"] = json!({ "warden": { "archetype": "humanoid" }, "colossus": { "archetype": "colossus" } });
    let bdir = dir.join("director");
    copy_tree(&ex("examples/models"), &dir.join("models"));
    copy_tree(&ex("examples/choreography"), &dir.join("choreography"));
    std::fs::create_dir_all(&bdir).unwrap();
    std::fs::write(bdir.join("visuals.json"), serde_json::to_vec_pretty(&base).unwrap()).unwrap();

    let mut o = prism_opts(dir.join("test-spec.json"), fresh("counter"));
    o.base_visuals = Some(bdir.join("visuals.json"));
    let r = handoff::handoff(&o).unwrap_or_else(|r| panic!("{}", serde_json::to_string_pretty(&r).unwrap()));

    let cov = &r["coverage"]["byModel"];
    assert_eq!(cov["studio:lumen_sprite"]["status"], "mismatch", "{cov}");
    assert!(has(&r, "coverage_mismatch", "studio:lumen_sprite"));
    assert!(has(&r, "match_not_in_replay", "Studio:Lumen_Sprite"));
    assert_eq!(cov["studio:shard_wisp"]["status"], "server-role-only");
    assert!(has(&r, "role_match_broad", "shard_wisp"));
    assert!(has(&r, "director_locator_derived", "hero_guardian"));
    assert!(has(&r, "director_anim_name_collision", "lumen_sprite.recover"), "{:?}", codes(&r));
    assert!(r["animNameCollisions"].as_array().unwrap().iter().any(|c| c["replayAnim"] == "zap" && c["action"] == "release" && c["same"] == true));
    let rel = &r["parity"]["hero_binder"]["actions"]["release"];
    assert_eq!(rel["server"]["anim"], "recover");
    assert_eq!(rel["director"]["anim"], "recover");
    assert_eq!(rel["animSame"], true);
    assert!(has(&r, "byid_shadow_removed", "warden") && has(&r, "byid_shadow_removed", "colossus"));
    let vis: Value = serde_json::from_slice(&std::fs::read(o.out.join("director/visuals.json")).unwrap()).unwrap();
    assert!(vis["actors"]["byId"].get("warden").is_none());
    assert_ne!(r["hashes"]["actions"]["hero_binder"]["server"], r["hashes"]["actions"]["hero_guardian"]["server"]);

    let sync = parity::replay_parity(&o.out);
    for name in ["lumen_sprite", "shard_wisp", "hero_binder"] {
        let a = &sync["actors"][name];
        assert_eq!(a["directorModelLoaded"], true, "{a}");
        assert_eq!(a["animSameRate"], 1.0, "{a}");
        assert_eq!(a["frameExactRate"], 1.0, "{a}");
    }
    let pr = parity::compare(&o.out, "visuals.cinematic.json");
    let sprite = &pr["actors"]["lumen_sprite"];
    assert_eq!(sprite["directorModelLoaded"], false, "{sprite}");
    assert!(pr["directorCounts"]["actor.locator.derived"].as_u64().unwrap() >= 1);
}

#[test]
fn failures_are_explicit() {
    let dir = fresh("fail-inputs");
    std::fs::create_dir_all(dir.join("director")).unwrap();
    let mut base: Value = serde_json::from_slice(&std::fs::read(ex("examples/director/visuals.prism_choir.json")).unwrap()).unwrap();
    base["abilities"]["bulwark"]["shield.gain"][1]["path"] = json!("../models/does_not_exist.bbmodel");
    std::fs::write(dir.join("director/visuals.json"), serde_json::to_vec_pretty(&base).unwrap()).unwrap();
    let mut o = prism_opts(support::prism_spec(), fresh("fail-dep"));
    o.base_visuals = Some(dir.join("director/visuals.json"));
    let r = handoff::handoff(&o).expect_err("缺依赖必须失败");
    assert!(has(&r, "missing_dependency", "abilities.bulwark"));

    let mut m: Value = serde_json::from_slice(&std::fs::read(support::prism_spec()).unwrap()).unwrap();
    m["limits"]["maxEntitiesPerSession"] = json!(40);
    std::fs::write(dir.join("tight.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    let r = handoff::handoff(&prism_opts(dir.join("tight.json"), fresh("fail-budget"))).expect_err("超预算必须失败");
    assert!(has(&r, "entity_budget_exceeded", "maxEntitiesPerSession"));
    assert!(!r["budget"]["refused"].as_array().unwrap().is_empty());

    m["limits"]["maxEntitiesPerSession"] = json!(240);
    m["actors"][5]["director"]["events"] = json!("spawn");
    std::fs::write(dir.join("bad.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    let r = handoff::handoff(&prism_opts(dir.join("bad.json"), fresh("fail-field"))).expect_err("坏字段必须失败");
    assert!(has(&r, "bad_director_field", "lumen_sprite.director.events"));

    let mut o = prism_opts(support::prism_spec(), fresh("fail-fxp"));
    o.merge = None;
    let r = handoff::handoff(&o).expect_err("fxp 没有合并包必须失败");
    assert!(has(&r, "fxp_without_merge", "rune_crystal"));

    let busy = fresh("busy");
    std::fs::create_dir_all(&busy).unwrap();
    std::fs::write(busy.join("old.txt"), b"x").unwrap();
    let r = handoff::handoff(&prism_opts(support::prism_spec(), busy)).expect_err("非空目录必须拒绝");
    assert_eq!(r["stage"], "output");
}

#[test]
fn paper_snapshot_reentry_once_hidden_and_baked_transforms() {
    use studio_actor_pack::samples::{Builder, Mat};
    use studio_director::actors::Ctx;
    use studio_model::{Mat4, Playback};
    let temp = fresh("snapshot");
    std::fs::create_dir_all(&temp).unwrap();
    let mut b = Builder::new("offsets");
    let base = b.bone("base", None, [2.0, 8.0, 0.0]);
    let tip = b.bone("tip", Some(base), [7.0, 8.0, 2.0]);
    let gem = Mat::Wood([80, 60, 30]);
    b.cube(base, "bar", [-25.0, 6.0, -1.0], [40.0, 10.0, 1.0], gem);
    b.cube(tip, "cap", [6.0, 7.0, 1.0], [8.0, 9.0, 3.0], gem);
    let split = b.cube(tip, "split", [6.0, 8.0, 2.0], [8.0, 12.0, 4.0], gem);
    b.tilt(split, 0, 31.0);
    b.locator(tip, "hand_r", [7.0, 9.0, 3.0]);
    b.anim("idle", "loop", 0.2).pos(base, &[(0.0, [0.0; 3]), (0.1, [2.0, 0.0, 0.0]), (0.2, [0.0; 3])]);
    b.anim("pulse", "hold", 0.2).rot(base, &[(0.0, [0.0; 3]), (0.2, [0.0, 90.0, 0.0])]);
    std::fs::write(temp.join("offsets.bbmodel"), samples::to_bytes(&b.finish())).unwrap();
    let manifest = temp.join("test-spec.json");
    std::fs::write(
        &manifest,
        json!({
            "format": "studio.actorpack", "version": 1, "namespace": "studioactor",
            "limits": { "updateEveryTicks": 3 },
            "actors": [{ "id": "offsets", "match": { "models": ["Test:Offsets"] }, "bbmodel": "offsets.bbmodel",
                "forward": "-z", "scale": 1.5, "actions": { "cast": "pulse", "dead": "pulse",
                    "release": {"anim":"pulse","mode":"once"} },
                "director": { "blendTicks": 20, "events": { "spawn": "pulse" } }
            }]
        })
        .to_string(),
    )
    .unwrap();
    let mut frames = Vec::new();
    for tick in 0..=24 {
        let action = match tick {
            3..=6 => "cast",
            7..=12 => "release",
            13..=15 => "missing",
            _ => "idle",
        };
        let mut a = json!({ "id":"a","pos":[2.0,64.0,1.0],"yaw":90.0,"action":action,
            "actionTick": tick, "anim":"pulse", "alive":tick!=16, "bodyHidden":tick==19 });
        if tick == 3 {
            a["progress"] = json!(0.625);
        }
        if tick == 4 {
            a["progress"] = json!(1.2);
        }
        let actors = if matches!(tick, 0 | 17 | 22) { vec![] } else { vec![a] };
        frames.push(json!({"tick":tick,"actors":actors}));
    }
    let replay = temp.join("input.json");
    std::fs::write(
        &replay,
        json!({
            "format":"studio.replay","version":1,"id":"edge","durationTicks":25,
            "actors":[{"id":"a","model":"test:offsets"}],"frames":frames
        })
        .to_string(),
    )
    .unwrap();
    let out = fresh("snapshot-handoff");
    let mut o = prism_opts(manifest.clone(), out.clone());
    o.base_visuals = None;
    o.replay = Some(replay);
    o.merge = None;
    o.fx_playbacks.clear();
    handoff::handoff(&o).unwrap_or_else(|e| panic!("{e}"));
    let (_, actors) = studio_actor_pack::bundle::compile_manifest(&manifest).unwrap();
    let plan = &actors[0].plan;
    assert_eq!(plan.parts.len(), 2);
    assert!(plan.parts[0].fit < 1.0 && plan.parts[0].bones.len() == 2);
    let d = out.join("director");
    let load = |v: &str| studio_director::prepare(&d.join("replay.json"), &d.join(v), &d.join("stage.json"));
    for sent in [false, true] {
        let p = load(if sent { "visuals.sent.json" } else { "visuals.json" }).unwrap();
        let m = p.models[0].as_ref().unwrap();
        let cx = Ctx { ix: &p.ix, vis: &p.vis };
        let expected = if sent {
            [-2, 0, 0, 3, 3, 3, 3, 0, 0, 0, 3, 3, 3, 0, 0, 0, 0, -2, 0, -2, 2, 2, -2, 0, 0]
        } else {
            [-2, 0, 1, 3, 4, 2, 3, 0, 1, 2, 3, 4, -1, 0, 1, 2, 0, -2, 0, -2, 2, 3, -2, 0, 1]
        };
        for (tick, index) in expected.into_iter().enumerate().rev() {
            let t = tick as f64 + 0.75;
            assert_eq!(p.world().view(0, t).is_some(), index != -2);
            if index == -2 {
                assert!(p.drive(0, t).is_none());
                continue;
            }
            let s = m.paper_sample(t).unwrap();
            assert_eq!(s.frame, index, "sent={sent} tick={tick}");
            let drive = p.drive(0, t).unwrap();
            let got = m.frame(&cx, 0, t, &drive, false, &|_| unreachable!());
            let key = plan.actions.get(&s.action).or_else(|| plan.actions.get("idle")).unwrap();
            let pb = if index < 0 { Playback::default() } else { plan.clip_playback(plan.clip(key).unwrap()) };
            let root = Mat4::translation([2.0, 64.0, 1.0]) * Mat4::rotation_y(-90.0) * plan.root;
            let want = plan.model.sample(&pb, index.max(0) as f64, root);
            let pt = want.locator_by_name(&plan.model, "hand_r").unwrap().position;
            assert!((0..3).all(|i| (got.anchors.hand_r[i] - pt[i]).abs() < 0.0001));
            assert_eq!(got.layers.len(), usize::from(index >= 0));
            for part in &plan.parts {
                let a = plan.entity_matrix(&want, part);
                let b = plan.entity_matrix(&got.pose, part);
                assert!(a.cols.iter().flatten().zip(b.cols.iter().flatten()).all(|(x, y)| (x - y).abs() < 0.0001));
            }
        }
        assert!(p.drive(0, 36.0).is_some(), "片尾保持仍在场的角色");
    }
    std::fs::write(d.join("paper/rigs/offsets.rig.json"), b"{}").unwrap();
    assert!(load("visuals.json").err().unwrap().contains("SHA-256"));
    assert!(load("visuals.cinematic.json").is_ok());
}
