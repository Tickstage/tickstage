//! 报告的来源陈述：notConnected 按本片实际输入生成，actorAssets / provenance 如实登记模型、回退、夹具、场地与音轨。
//!
//! CPU 用例直接断言 `session::provenance` / `session::not_connected`；整份报告形状的用例需要 GPU，没有适配器时打印 SKIP。
//! 交接目录（7 个模型演员）用 `STUDIO_DIRECTOR_HANDOFF=<dir>` 指定，含 replay.json / visuals.json / stage.json。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_director::scene::Prepared;
use studio_director::session::{self, Output, Renderer};
use studio_director::{replay, shot, stage, visual};

const PRISM_ACTORS: &str = "examples/director/actors/visuals.prism_choir.actors.json";

fn ex(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
}

fn existing(p: PathBuf) -> Option<PathBuf> {
    if p.exists() {
        Some(p)
    } else {
        eprintln!("SKIP：缺少 {}", p.display());
        None
    }
}

fn prepare(replay: &str, vis: &str, stage: &str) -> Option<Prepared> {
    let r = existing(ex(replay))?;
    Some(studio_director::prepare(&r, &ex(vis), &ex(stage)).unwrap())
}

/// 旧的固定文案与误导说法不得再出现；agent 用「程序化原型 + 未加载」识别旧文案，任何一条都不能同时含这两个词。
fn assert_no_stale(nc: &[String]) {
    for line in nc {
        assert!(!(line.contains("程序化原型") && line.contains("未加载")), "旧文案：{line}");
        for bad in ["Paper 适配器未实现", "无地形", "studio-combat 离线模拟产出"] {
            assert!(!line.contains(bad), "误导文案「{bad}」：{line}");
        }
    }
}

fn has(nc: &[String], needle: &str) -> bool {
    nc.iter().any(|l| l.contains(needle))
}

fn file_sha(base: &Path, rel: &str) -> String {
    session::sha256_file(&base.join(rel)).unwrap().0
}

#[test]
fn model_actors_register_real_asset_and_sidecar_hashes() {
    let Some(p) = prepare("examples/combat/prism-choir.replay.json", PRISM_ACTORS, "examples/director/stage.prism_choir.json") else { return };
    let rows = p.actor_assets_json();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), p.assets.len());
    assert!(!rows.is_empty());
    for r in rows {
        assert_eq!(r["modelSha256"].as_str().unwrap(), file_sha(&p.vis_dir, r["model"].as_str().unwrap()), "{r}");
        let sc = r["sidecar"].as_str().expect("示例模型都带 sidecar");
        assert_eq!(r["sidecarSha256"].as_str().unwrap(), file_sha(&p.vis_dir, sc), "{r}");
        assert!(!r["actors"].as_array().unwrap().is_empty());
    }
    let pv = session::provenance(&p, true);
    let model: Vec<&str> = pv["actors"]["model"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(model.contains(&"colossus") && model.contains(&"warden"), "{pv}");
    assert!(pv["actors"]["fallback"].as_array().unwrap().is_empty());
    assert_eq!(pv["actors"]["assets"], json!(rows.len()));
    assert_eq!(pv["replay"]["kind"], "replay-file");
    assert_eq!(pv["replay"]["liveStream"], false);
    let nc = session::not_connected(&p, true);
    assert_no_stale(&nc);
    assert!(!has(&nc, "加载失败"), "{nc:?}");
    assert!(has(&nc, "未接实时流") && has(&nc, "不判定"), "{nc:?}");
    assert!(has(&nc, "无音轨") && has(&nc, "后续配音"), "{nc:?}");
}

#[test]
fn procedural_bindings_are_named_without_claiming_missing_assets() {
    let Some(p) = prepare("examples/combat/prism-choir.replay.json", "examples/director/visuals.prism_choir.json", "examples/director/stage.prism_choir.json") else { return };
    assert_eq!(p.actor_assets_json(), json!([]));
    let pv = session::provenance(&p, true);
    assert_eq!(pv["actors"]["procedural"].as_array().unwrap().len(), p.ix.actors().len());
    assert!(pv["actors"]["model"].as_array().unwrap().is_empty());
    let nc = session::not_connected(&p, true);
    assert_no_stale(&nc);
    assert!(has(&nc, &format!("{} 个演员的绑定是程序化原型", p.ix.actors().len())), "{nc:?}");
    assert!(!has(&nc, "夹具"), "{nc:?}");
}

#[test]
fn fixture_replay_is_called_a_hand_written_fixture() {
    let Some(p) = prepare("examples/director/replay.fixture.crystal_colossus.json", "examples/director/visuals.crystal.json", "examples/director/stage.crystal_hollow.json") else { return };
    assert!(p.is_fixture());
    let pv = session::provenance(&p, true);
    assert_eq!(pv["replay"]["kind"], "director-fixture");
    assert_eq!(pv["replay"]["declaredSource"], "director-fixture");
    let nc = session::not_connected(&p, true);
    assert_no_stale(&nc);
    assert!(nc[0].contains("导演夹具") && nc[0].contains("手写"), "{nc:?}");
    assert!(!has(&nc, "不判定"), "夹具不应被说成来源不明的回放文件：{nc:?}");
}

#[test]
fn failed_model_binding_is_reported_as_fallback() {
    let Some(r) = existing(ex("examples/combat/prism-choir.replay.json")) else { return };
    let mut vis: Value = serde_json::from_str(&std::fs::read_to_string(ex(PRISM_ACTORS)).unwrap()).unwrap();
    let mut broken = None;
    for (key, look) in vis["actors"]["byModel"].as_object_mut().unwrap() {
        if look["archetype"] == "model" {
            look["model"] = json!("does-not-exist.bbmodel");
            broken = Some(key.clone());
            break;
        }
    }
    let broken = broken.expect("示例绑定里应有模型演员");
    let ix = replay::load_file(&r).unwrap();
    let p = Prepared::new(ix, visual::load_str(&vis.to_string()).unwrap(), ex("examples/director/actors"), stage::load_file(&ex("examples/director/stage.prism_choir.json")).unwrap());
    let fallback: Vec<String> = (0..p.ix.actors().len()).filter(|&a| session::actor_appearance(&p, a) == "fallback").map(|a| p.ix.actors()[a].id.clone()).collect();
    assert!(!fallback.is_empty(), "{broken} 的演员应回退");
    assert!(fallback.iter().all(|id| p.ix.actors().iter().find(|a| &a.id == id).unwrap().model.as_deref() == Some(broken.as_str())));
    assert!(p.actor_assets_json().as_array().unwrap().iter().all(|r| r["model"] != "does-not-exist.bbmodel"), "失败的模型不登记哈希");
    let pv = session::provenance(&p, true);
    assert_eq!(pv["actors"]["fallback"].as_array().unwrap().len(), fallback.len());
    let nc = session::not_connected(&p, true);
    assert_no_stale(&nc);
    assert!(has(&nc, &format!("{} 个演员的模型绑定加载失败", fallback.len())), "{nc:?}");
}

#[test]
fn terrain_and_no_video_are_stated_from_inputs() {
    // 场地分支只读回放是否带 terrain 块，不假设战斗核心有没有地形。
    for (replay, vis, stage) in [
        ("examples/combat/prism-choir.replay.json", "examples/director/visuals.prism_choir.json", "examples/director/stage.prism_choir.json"),
        ("examples/combat/terrain/pillar-gate.replay.json", "examples/director/terrain/visuals.pillar_gate.json", "examples/director/terrain/stage.pillar_gate.json"),
    ] {
        let Some(p) = prepare(replay, vis, stage) else { continue };
        let pv = session::provenance(&p, false);
        let nc = session::not_connected(&p, false);
        assert_no_stale(&nc);
        match &p.ix.terrain {
            Some(t) => {
                assert_eq!(pv["stage"]["replayTerrain"]["obstacles"], json!(t.obstacles.len()), "{replay}");
                assert!(has(&nc, &format!("回放 terrain 的 {} 个盒体已并入舞台", t.obstacles.len())), "{replay}: {nc:?}");
            }
            None => {
                assert!(pv["stage"]["replayTerrain"].is_null());
                assert!(has(&nc, "回放没有 terrain 块"), "{replay}: {nc:?}");
            }
        }
        assert_eq!(pv["stage"]["id"], json!(p.stage.doc.id));
        assert_eq!(pv["audio"], json!({"track": false, "video": false}));
        assert!(has(&nc, "本次未编码视频") && !has(&nc, "MP4 无音轨"), "{nc:?}");
    }
}

#[test]
fn handoff_dir_loads_every_model_actor() {
    let Ok(dir) = std::env::var("STUDIO_DIRECTOR_HANDOFF") else {
        eprintln!("SKIP：未设置 STUDIO_DIRECTOR_HANDOFF");
        return;
    };
    let d = PathBuf::from(dir);
    let p = studio_director::prepare(&d.join("replay.json"), &d.join("visuals.json"), &d.join("stage.json")).unwrap();
    let rows = p.actor_assets_json();
    assert!(!rows.as_array().unwrap().is_empty(), "交接目录应至少加载一个模型资产");
    for r in rows.as_array().unwrap() {
        assert_eq!(r["modelSha256"].as_str().unwrap(), file_sha(&p.vis_dir, r["model"].as_str().unwrap()), "{r}");
        if let Some(sc) = r["sidecar"].as_str() {
            assert_eq!(r["sidecarSha256"].as_str().unwrap(), file_sha(&p.vis_dir, sc), "{r}");
        }
    }
    let pv = session::provenance(&p, true);
    eprintln!("handoff：{} 个资产，演员 {}", rows.as_array().unwrap().len(), pv["actors"]);
    assert!(pv["actors"]["fallback"].as_array().unwrap().is_empty(), "{pv}");
    let nc = session::not_connected(&p, true);
    assert_no_stale(&nc);
    eprintln!("notConnected：{nc:#?}");
}

#[test]
fn gpu_report_keeps_old_fields_and_adds_provenance() {
    let Some(p) = prepare("examples/combat/prism-choir.replay.json", PRISM_ACTORS, "examples/director/stage.prism_choir.json") else { return };
    let mut r = match Renderer::new(&p, 160, 90) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("SKIP：没有可用 GPU 适配器（{e}）");
            return;
        }
    };
    let doc = shot::load_str(&json!({"format": "studio.director.shot", "version": 1, "output": {"width": 160, "height": 90, "fps": 20}, "range": {"fromTick": 0, "toTick": 20}, "camera": {"mode": "auto"}}).to_string()).unwrap();
    let mut inputs = BTreeMap::new();
    inputs.insert("replay".to_string(), ("r.json".to_string(), "a".repeat(64)));
    let out = Output { dir: PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("report_provenance"), name: "shape".into(), video: false, keyframes: false, inputs };
    let rep = session::run(&p, doc, &out, Some(&mut r)).unwrap();
    assert_eq!(rep["inputs"], json!({"replay": {"path": "r.json", "sha256": "a".repeat(64)}}), "inputs 形状不变");
    assert!(rep["notConnected"].as_array().unwrap().iter().all(Value::is_string));
    assert_eq!(rep["actorAssets"], p.actor_assets_json());
    assert_eq!(rep["provenance"], session::provenance(&p, false));
    assert!(rep["replay"]["isDirectorFixture"].is_boolean());
    for a in rep["replay"]["actors"].as_array().unwrap() {
        assert!(a["look"].is_string() && a["appearance"].is_string(), "{a}");
        assert_eq!(a["asset"].is_string(), a["appearance"] == "model", "{a}");
    }
    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(out.dir.join("shape.report.json")).unwrap()).unwrap();
    assert_eq!(on_disk["notConnected"], rep["notConnected"]);
}
