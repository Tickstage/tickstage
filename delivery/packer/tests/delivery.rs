//! 集成测试：共享夹具、能力阻断/确认、构建确定性、产物校验与篡改检测、from-scene。

use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use studio_delivery::bundle::{self, BuildOptions};
use studio_delivery::jsonv::Issues;
use studio_delivery::pack::Vanilla;
use studio_delivery::playback;
use studio_delivery::source::parse_source;
use studio_delivery::zip::{write_zip, ZipReader};

fn delivery() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}
fn fixtures() -> PathBuf {
    delivery().join("fixtures")
}
fn tmp(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&p);
    p
}
fn codes(iss: &Issues) -> BTreeSet<(String, String)> {
    iss.errors.iter().map(|e| (e.code.clone(), e.pointer.clone())).collect()
}
fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

#[test]
fn shared_playback_fixtures_match_expected_exactly() {
    let dir = fixtures().join("playback");
    let expected = read_json(&dir.join("invalid/expected.json"));
    let mut n = 0;
    for entry in std::fs::read_dir(dir.join("invalid")).unwrap() {
        let p = entry.unwrap().path();
        let name = p.file_name().unwrap().to_str().unwrap().to_string();
        let Some(case) = name.strip_suffix(".fxp.json") else { continue };
        let mut iss = Issues::default();
        playback::validate_playback(&read_json(&p), &mut iss);
        let want: BTreeSet<(String, String)> = expected[case]
            .as_array()
            .unwrap_or_else(|| panic!("expected.json 缺少 {case}"))
            .iter()
            .map(|e| (e["code"].as_str().unwrap().into(), e["pointer"].as_str().unwrap().into()))
            .collect();
        assert_eq!(codes(&iss), want, "夹具 {case}");
        n += 1;
    }
    assert!(n >= 25);
    let mut iss = Issues::default();
    playback::validate_playback(&read_json(&dir.join("valid/minimal.fxp.json")), &mut iss);
    assert!(iss.ok(), "{:?}", iss.errors);
}

#[test]
fn advanced_features_are_blocked_not_dropped() {
    let p = fixtures().join("source/advanced.fx.json");
    let (iss, report) = bundle::check(&p).err().expect("必须阻断");
    let blocked: BTreeSet<_> = iss.errors.iter().filter(|e| e.code == "capability_blocked").map(|e| e.pointer.clone()).collect();
    for ptr in ["/camera", "/entities/0/skeleton", "/entities/0/blend", "/particles/0/alphaEnd", "/particles/0/lifetime", "/lights"] {
        assert!(blocked.contains(ptr), "{ptr} 未被阻断: {blocked:?}");
    }
    let report = report.unwrap();
    assert_eq!(report.status, "blocked");
    // 构建也必须失败且不写输出
    let out = tmp("blocked-build");
    assert!(bundle::build(&[p], &BuildOptions { out: out.clone(), description: None, vanilla: None }).is_err());
    assert!(!out.exists());
}

#[test]
fn acknowledged_degrade_is_recorded_in_playback_and_manifest() {
    let out = tmp("ack-build");
    let p = fixtures().join("source/advanced_ack.fx.json");
    let (manifest, _) = bundle::build(&[p], &BuildOptions { out: out.clone(), description: None, vanilla: None }).unwrap();
    let pb = read_json(&out.join("effects/advanced_ack.fxp.json"));
    let omitted: BTreeSet<&str> = pb["notes"]["omitted"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(omitted, BTreeSet::from(["camera.control", "entity.blend", "entity.skeleton", "particle.alpha_fade", "world.lights"]));
    assert_eq!(pb["notes"]["approximated"], json!(["particle.lifetime"]));
    let feats = &manifest["effects"][0]["capabilities"]["features"];
    let cam = feats.as_array().unwrap().iter().find(|f| f["feature"] == "camera.control").unwrap();
    assert_eq!(cam["decision"], "omitted");
    assert_eq!(cam["acknowledged"], "服务器端不控制玩家镜头");
    // 被省略的内容不会出现在播放文件里
    let timeline = pb["timeline"].to_string();
    assert!(!timeline.contains("skeleton") && !timeline.contains("additive") && !timeline.contains("alpha"));
    assert!(!timeline.contains("camera") && !timeline.contains("light"));
}

fn src_with(edit: impl FnOnce(&mut Value)) -> Result<(), BTreeSet<(String, String)>> {
    let mut v = read_json(&fixtures().join("source/basic.fx.json"));
    edit(&mut v);
    match parse_source(&v, fixtures().join("source")) {
        Ok(_) => Ok(()),
        Err(iss) => Err(codes(&iss)),
    }
}

fn has(r: Result<(), BTreeSet<(String, String)>>, code: &str, ptr: &str) {
    let errs = r.expect_err("应当报错");
    assert!(errs.contains(&(code.to_string(), ptr.to_string())), "缺少 ({code}, {ptr})，实际 {errs:?}");
}

#[test]
fn source_validation_rejects_bad_input() {
    assert!(src_with(|_| {}).is_ok());
    has(src_with(|v| v["entities"][0]["glow"] = json!(true)), "unknown_field", "/entities/0/glow");
    has(src_with(|v| v["version"] = json!("1.0")), "invalid_value", "/version");
    has(src_with(|v| v["namespace"] = json!("minecraft")), "invalid_value", "/namespace");
    has(src_with(|v| v["particles"][0].as_object_mut().unwrap().remove("color").map(|_| ()).unwrap()), "missing_field", "/particles/0/particle");
    has(src_with(|v| v["particles"][1]["size"] = json!(1)), "invalid_value", "/particles/1/particle");
    has(src_with(|v| v["particles"][1]["particle"] = json!("minecraft:block")), "unsupported_particle", "/particles/1/particle");
    has(src_with(|v| v["entities"][0]["spawnTick"] = json!(6)), "entity_not_live", "/particles/1/entity");
    has(src_with(|v| v["entities"][0]["modelSwaps"][0]["tick"] = json!(40)), "out_of_range", "/entities/0/modelSwaps/0/tick");
    has(src_with(|v| v["entities"][0]["modelSwaps"][0]["model"] = json!("nope")), "unknown_reference", "/entities/0/modelSwaps/0/model");
    has(src_with(|v| v["entities"][0]["keyframes"][1]["tick"] = json!(0)), "invalid_order", "/entities/0/keyframes/1/tick");
    has(src_with(|v| v["entities"][0]["keyframes"][1]["ease"] = json!("bounce")), "invalid_value", "/entities/0/keyframes/1/ease");
    has(src_with(|v| v["sounds"][0]["sound"] = json!("testfx:basic.missing")), "unknown_reference", "/sounds/0/sound");
    has(src_with(|v| v["sounds"][0]["pitch"] = json!(3)), "out_of_range", "/sounds/0/pitch");
    has(src_with(|v| v["models"][0]["model"] = json!("../escape.json")), "invalid_value", "/models/0/model");
}

fn check_with(name: &str, edit: impl FnOnce(&mut Value)) -> Result<Issues, Issues> {
    let mut v = read_json(&fixtures().join("source/basic.fx.json"));
    edit(&mut v);
    let p = fixtures().join("source").join(format!("tmp_{name}.fx.json"));
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    let r = bundle::check(&p).map(|(_, w)| w).map_err(|(e, _)| e);
    std::fs::remove_file(&p).unwrap();
    r
}

#[test]
fn degrade_entries_are_validated() {
    // 等级要求 omit 却写 approximate
    let e = check_with("deg1", |v| {
        v["camera"] = json!({"keyframes": [1]});
        v["degrade"] = json!([{ "feature": "camera.control", "action": "approximate", "reason": "x" }]);
    })
    .unwrap_err();
    assert!(codes(&e).contains(&("invalid_value".into(), "/degrade/0/action".into())));
    assert!(codes(&e).iter().any(|(c, _)| c == "capability_blocked"));
    // 原版可导出的能力不允许降级
    let e = check_with("deg2", |v| v["degrade"] = json!([{ "feature": "entity.transform", "action": "omit", "reason": "x" }])).unwrap_err();
    assert!(codes(&e).contains(&("invalid_value".into(), "/degrade/0/feature".into())));
    // 未知能力
    let e = check_with("deg3", |v| v["degrade"] = json!([{ "feature": "magic", "action": "omit", "reason": "x" }])).unwrap_err();
    assert!(codes(&e).contains(&("unknown_reference".into(), "/degrade/0/feature".into())));
    // 空理由
    let e = check_with("deg4", |v| v["degrade"] = json!([{ "feature": "world.lights", "action": "omit", "reason": " " }])).unwrap_err();
    assert!(codes(&e).contains(&("invalid_value".into(), "/degrade/0/reason".into())));
    // 未使用的确认：只警告
    let w = check_with("deg5", |v| v["degrade"] = json!([{ "feature": "world.lights", "action": "omit", "reason": "无" }])).unwrap();
    assert!(w.warnings.iter().any(|i| i.code == "degrade_unused"));
}

fn build_err(name: &str, edit: impl FnOnce(&mut Value)) -> BTreeSet<(String, String)> {
    let mut v = read_json(&fixtures().join("source/basic.fx.json"));
    edit(&mut v);
    let p = fixtures().join("source").join(format!("tmp_{name}.fx.json"));
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    let r = bundle::build(std::slice::from_ref(&p), &BuildOptions { out: tmp(name), description: None, vanilla: None });
    std::fs::remove_file(&p).unwrap();
    match r {
        Ok(_) => BTreeSet::new(),
        Err((e, _)) => codes(&e),
    }
}

#[test]
fn model_and_texture_checks() {
    let e = build_err("angle", |v| v["models"][0]["model"] = json!("models/bad_angle.json"));
    assert!(e.iter().any(|(c, p)| c == "invalid_value" && p.contains("bad_angle.json#/elements/0/rotation/angle")), "{e:?}");
    let e = build_err("texsize", |v| v["models"][0]["model"] = json!("models/texture_size.json"));
    assert!(e.iter().any(|(c, p)| c == "invalid_value" && p.ends_with("#/texture_size")), "{e:?}");
    let e = build_err("wide", |v| v["models"][1]["textures"] = json!({"all": "textures/wide.png"}));
    assert!(e.contains(&("bad_texture".into(), "/models/1/textures/all".into())), "{e:?}");
    let e = build_err("missing", |v| v["models"][1]["textures"] = json!({"all": "textures/none.png"}));
    assert!(e.contains(&("missing_file".into(), "/models/1/textures/all".into())), "{e:?}");
    let e = build_err("undefvar", |v| v["models"][1]["textures"] = json!({"other": "textures/blue.png", "all": "#nothing"}));
    assert!(e.iter().any(|(c, _)| c == "unknown_reference"), "{e:?}");
    // item/generated 平面模型 + 自定义声音可以构建
    let e = build_err("flat_and_sound", |v| {
        v["models"][1]["model"] = json!("models/flat.json");
        v["models"][1].as_object_mut().unwrap().remove("textures");
        v["customSounds"] = json!([{ "name": "hum", "files": ["sounds/hum.ogg"] }]);
        v["sounds"] = json!([{ "tick": 3, "sound": "testfx:basic.hum", "category": "ambient" }]);
    });
    assert!(e.is_empty(), "{e:?}");
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("flat_and_sound");
    let data = std::fs::read(out.join("resourcepack.zip")).unwrap();
    let z = ZipReader::open(&data).unwrap();
    let sounds: Value = serde_json::from_slice(&z.read_name("assets/testfx/sounds.json").unwrap().unwrap()).unwrap();
    assert_eq!(sounds["basic.hum"]["sounds"][0]["name"], "testfx:basic/hum");
    assert!(z.find("assets/testfx/sounds/basic/hum.ogg").is_some());
    let e = build_err("badogg", |v| {
        v["customSounds"] = json!([{ "name": "hum", "files": ["textures/red.png"] }]);
    });
    assert!(e.iter().any(|(c, _)| c == "invalid_value" || c == "bad_sound"), "{e:?}");
}

fn example() -> PathBuf {
    delivery().join("examples/rune_crystal/rune_crystal.fx.json")
}

fn client_jar() -> Option<Vanilla> {
    let p = std::env::var_os("STUDIO_FX_CLIENT_JAR")?;
    let mut v = Vanilla::from_client_jar(Path::new(&p)).expect("读取客户端 jar");
    if let Some(s) = std::env::var_os("STUDIO_FX_VANILLA_SOUNDS") {
        v.load_sounds(Path::new(&s)).unwrap();
    }
    Some(v)
}

#[test]
fn example_build_is_deterministic_and_verifies() {
    let a = tmp("example-a");
    let b = tmp("example-b");
    let (m1, w1) = bundle::build(&[example()], &BuildOptions { out: a.clone(), description: None, vanilla: None }).unwrap();
    bundle::build(&[example()], &BuildOptions { out: b.clone(), description: None, vanilla: None }).unwrap();
    assert!(w1.warnings.is_empty(), "{:?}", w1.warnings);
    for f in ["resourcepack.zip", "manifest.json", "effects/rune_crystal.fxp.json", "preview/rune_crystal.scene.json"] {
        assert_eq!(std::fs::read(a.join(f)).unwrap(), std::fs::read(b.join(f)).unwrap(), "{f} 不确定");
    }
    assert_eq!(m1["target"]["minecraft"], "1.21.11");
    assert_eq!(m1["target"]["resourcePackFormat"], 75);
    assert_eq!(m1["effects"][0]["capabilities"]["status"], "ok");
    // 要求：至少有模型更替与动作
    let pb = read_json(&a.join("effects/rune_crystal.fxp.json"));
    let ops: Vec<&Value> = pb["timeline"].as_array().unwrap().iter().flat_map(|t| t["ops"].as_array().unwrap()).collect();
    assert!(ops.iter().filter(|o| o["op"] == "model").count() >= 3);
    assert!(ops.iter().filter(|o| o["op"] == "transform").count() >= 10);
    assert!(ops.iter().any(|o| o["op"] == "sound") && ops.iter().any(|o| o["op"] == "particle"));
    let (iss, summary) = bundle::verify(&a, None);
    assert!(iss.ok(), "{:?}", iss.errors);
    assert_eq!(summary["vanillaCheck"]["clientJar"], "not_provided");
    // 导出预览是合法的 studio-core 场景
    let pv = std::fs::read_to_string(a.join("preview/rune_crystal.scene.json")).unwrap();
    studio_core::parse_scene(&pv).expect("预览场景合法");

    match client_jar() {
        Some(v) => {
            let (iss, summary) = bundle::verify(&a, Some(&v));
            assert!(iss.ok(), "{:?}", iss.errors);
            assert_eq!(summary["vanillaCheck"]["version"], "1.21.11");
            if v.sounds.is_some() {
                assert_eq!(summary["vanillaCheck"]["unverified"], json!([]));
            }
            eprintln!("原版离线核对：已执行");
        }
        None => eprintln!("原版离线核对：SKIPPED（未设置 STUDIO_FX_CLIENT_JAR，不算通过）"),
    }
}

#[test]
fn verify_detects_tampering_and_broken_closure() {
    let dir = tmp("tamper");
    bundle::build(&[example()], &BuildOptions { out: dir.clone(), description: None, vanilla: None }).unwrap();
    // 1) 改播放文件 → 哈希不符
    let pbp = dir.join("effects/rune_crystal.fxp.json");
    let orig = std::fs::read(&pbp).unwrap();
    let mut t = orig.clone();
    let n = t.len();
    t[n - 3] = b' ';
    std::fs::write(&pbp, &t).unwrap();
    let (iss, _) = bundle::verify(&dir, None);
    assert!(iss.errors.iter().any(|e| e.code == "hash_mismatch"), "{:?}", iss.errors);
    std::fs::write(&pbp, &orig).unwrap();
    // 2) 从包中删掉一张贴图并同步更新清单哈希 → 引用闭合失败
    let zp = dir.join("resourcepack.zip");
    let data = std::fs::read(&zp).unwrap();
    let z = ZipReader::open(&data).unwrap();
    let mut files = std::collections::BTreeMap::new();
    for e in &z.entries {
        if !e.name.ends_with("crystal_awakened.png") {
            files.insert(e.name.clone(), z.read(e).unwrap());
        }
    }
    let broken = write_zip(&files);
    std::fs::write(&zp, &broken).unwrap();
    let mp = dir.join("manifest.json");
    let mut m = read_json(&mp);
    use studio_delivery::hash::{hex, sha1, sha256};
    m["resourcePack"]["sha1"] = json!(hex(&sha1(&broken)));
    m["resourcePack"]["sha256"] = json!(hex(&sha256(&broken)));
    m["resourcePack"]["size"] = json!(broken.len());
    std::fs::write(&mp, serde_json::to_vec(&m).unwrap()).unwrap();
    let (iss, _) = bundle::verify(&dir, None);
    let c = codes(&iss);
    assert!(c.iter().any(|(code, p)| code == "missing_file" && p.contains("crystal_awakened")), "{c:?}");
    // 播放文件里记录的资源包哈希也随之不符
    assert!(c.iter().any(|(code, _)| code == "version_mismatch"), "{c:?}");
}

#[test]
fn build_refuses_to_overwrite_foreign_directory() {
    let dir = tmp("foreign");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("keep.txt"), b"user data").unwrap();
    let r = bundle::build(&[example()], &BuildOptions { out: dir.clone(), description: None, vanilla: None });
    assert!(r.is_err());
    assert_eq!(std::fs::read(dir.join("keep.txt")).unwrap(), b"user data");
}

#[test]
fn multiple_sources_share_one_pack() {
    let out = tmp("multi");
    let (m, _) = bundle::build(
        &[example(), fixtures().join("source/basic.fx.json")],
        &BuildOptions { out: out.clone(), description: None, vanilla: None },
    )
    .unwrap();
    assert_eq!(m["effects"].as_array().unwrap().len(), 2);
    let sha = m["resourcePack"]["sha1"].as_str().unwrap();
    for id in ["rune_crystal", "basic"] {
        let pb = read_json(&out.join(format!("effects/{id}.fxp.json")));
        assert_eq!(pb["resourcePack"]["sha1"], sha);
    }
    let (iss, _) = bundle::verify(&out, None);
    assert!(iss.ok(), "{:?}", iss.errors);
    // 同一 id 两次 → 拒绝
    let r = bundle::build(&[example(), example()], &BuildOptions { out: tmp("dup"), description: None, vanilla: None });
    assert!(r.is_err());
}

#[test]
fn from_scene_keeps_unsupported_content_visible() {
    use studio_delivery::scene_import::import_scene;
    let scene_path = delivery().parent().unwrap().join("fixtures/core/showcase.json");
    let scene = studio_core::load_scene_file(&scene_path).unwrap().scene;
    let out = tmp("from-scene");
    let r = import_scene(&scene, &out, "testfx", &[]).unwrap();
    let (iss, report) = bundle::check(&r.fx_path).err().expect("showcase 含镜头/方块等，必须阻断");
    let report = report.unwrap();
    let blocked: BTreeSet<String> = report.features.iter().filter(|f| f.decision == "blocked").map(|f| f.feature.clone()).collect();
    assert!(blocked.contains("camera.control"), "{blocked:?}");
    assert!(blocked.contains("scene.blocks"), "{blocked:?}");
    assert!(blocked.contains("particle.lifetime"), "{blocked:?}");
    assert!(iss.errors.iter().all(|e| e.code == "capability_blocked"), "{:?}", iss.errors);
    // 显式确认全部被阻断项后可以构建
    let accept: Vec<(String, String)> = report
        .features
        .iter()
        .filter(|f| f.decision == "blocked")
        .map(|f| (f.feature.clone(), if f.level == studio_delivery::capability::Level::Approximate { "approximate".into() } else { "omit".into() }))
        .collect();
    let out2 = tmp("from-scene-ack");
    let r2 = import_scene(&scene, &out2, "testfx", &accept).unwrap();
    let bout = tmp("from-scene-build");
    let (m, _) = bundle::build(&[r2.fx_path], &BuildOptions { out: bout.clone(), description: None, vanilla: None }).unwrap();
    let feats = m["effects"][0]["capabilities"]["features"].as_array().unwrap();
    assert!(feats.iter().any(|f| f["feature"] == "entity.generated_model" && f["decision"] == "baked"));
    let (iss, _) = bundle::verify(&bout, None);
    assert!(iss.ok(), "{:?}", iss.errors);
}
