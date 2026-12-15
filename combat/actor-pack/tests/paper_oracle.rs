//! 可选的离线交叉验证。只用 JDK 编译仓库内纯 Java 引擎，播放器本身不依赖 Java。
//! cargo test --locked --offline --test paper_oracle -- --ignored --nocapture
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use studio_actor_pack::bundle;
use studio_actor_pack::compile::{Anchor, Compiled};
use studio_actor_pack::handoff::{handoff, HandoffOptions};
use studio_director::actors::{Ctx, ANCHORS};
use studio_model::{Mat4, Playback};

fn fixture(out: &Path, manifest: &Path) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let opts = HandoffOptions {
        manifest: manifest.to_owned(),
        out: out.to_owned(),
        base_visuals: Some(root.join("examples/director/visuals.prism_choir.json")),
        stage: Some(root.join("examples/director/stage.prism_choir.json")),
        replay: Some(root.join("examples/combat/prism-choir.replay.json")),
        merge: None,
        fx_playbacks: vec![],
        shots: vec![],
        preview: false,
    };
    handoff(&opts).unwrap_or_else(|e| panic!("{e}"));
}

fn java_output(work: &Path, pack: &Path, replay: &Path) -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src = std::env::join_paths(["../core/src/main/java", "../paper/src/main/java"].map(|s| here.join(s))).unwrap();
    let dump = work.join("java.ndjson");
    assert!(Command::new("javac")
        .args(["-encoding", "UTF-8", "-proc:none", "-d"])
        .arg(work)
        .arg("-sourcepath")
        .arg(src)
        .arg(here.join("tests/parity/PaperOracle.java"))
        .status()
        .unwrap()
        .success());
    assert!(Command::new("java").arg("-cp").arg(work).arg("PaperOracle").arg(pack).arg(replay).arg(&dump).status().unwrap().success());
    dump
}

fn compare(dir: &Path, lines: &str, compiled: &[Compiled], mode: &str) -> Value {
    let sent = mode == "sent";
    let d = dir.join("director");
    let visuals = d.join(if sent { "visuals.sent.json" } else { "visuals.json" });
    let p = studio_director::prepare(&d.join("replay.json"), &visuals, &d.join("stage.json")).unwrap();
    let ctx = Ctx { ix: &p.ix, vis: &p.vis };
    let mut actors = BTreeMap::<String, usize>::new();
    let mut actions = BTreeMap::<String, usize>::new();
    let mut models = BTreeSet::new();
    let (mut visible, mut anchors, mut absent, mut transitions, mut spawns, mut frames) = (0usize, 0, 0, 0, 0, 0);
    let mut max_world = 0.0f64;
    let mut max_locator = 0.0f32;
    // 逆序换机位采样，不能依赖上一帧的渲染状态。
    assert_eq!(lines.lines().count(), p.ix.replay.frames.len());
    for (line, input) in lines.lines().rev().zip(p.ix.replay.frames.iter().rev()) {
        let (tick, rows): (i32, BTreeMap<String, Value>) = serde_json::from_str(line).unwrap();
        let t = tick as f64;
        assert_eq!(t, input.tick);
        assert_eq!(rows.len(), input.actors.len());
        for (a, def) in p.ix.actors().iter().enumerate() {
            let id = &def.id;
            let Some(row) = rows.get(id).filter(|v| v["hidden"] != true) else {
                assert!(p.drive(a, t).is_none() && p.drive(a, t + 0.75).is_none(), "{id} @{t} 多画");
                assert!(p.world().view(a, t).is_none(), "{id} @{t} 取景仍在跟踪缺席角色");
                absent += 1;
                continue;
            };
            frames += 1;
            *actors.entry(id.clone()).or_default() += 1;
            let rig = row["id"].as_str().unwrap();
            models.insert(rig.to_owned());
            let c = compiled.iter().find(|c| c.id == rig).unwrap();
            let m = p.models[a].as_ref().unwrap();
            let expected = row[if sent { "sentFrame" } else { "frame" }].as_i64().unwrap() as i32;
            let s = m.paper_sample(t).unwrap();
            assert_eq!(s.frame, expected, "{id} @{t} {mode}");
            assert_eq!(m.paper_sample(t + 0.75).unwrap().frame, expected);
            assert_eq!(row["action"], s.action);
            assert_eq!(row["start"], s.start);
            *actions.entry(s.action.clone()).or_default() += 1;
            if s.start == tick {
                if m.paper_sample(t - 0.01).is_none() {
                    spawns += 1;
                } else {
                    transitions += 1;
                }
            }
            let drive = p.drive(a, t).unwrap_or_else(|| panic!("{id} @{t} 少画"));
            assert_eq!(p.world().view(a, t + 0.75).unwrap().pos, drive.pos);
            let fr = m.frame(&ctx, a, t, &drive, false, &|_| panic!("同步模式不应通过淡化回查"));
            assert_eq!(fr.presence, 1.0);
            let clip = row["clip"].as_str().and_then(|key| c.plan.clip(key)).filter(|_| expected >= 0);
            if let Some(clip) = clip {
                assert_eq!(fr.layers.len(), 1);
                assert_eq!(fr.layers[0].0, c.plan.model.animations[clip.anim].name);
                assert_eq!(fr.layers[0].2, 1.0);
            } else {
                assert!(fr.layers.is_empty());
            }
            // 从实际渲染姿态反推 ItemDisplay 世界矩阵，逐部件比较 Java 的 12 个系数。
            let parts = row[mode].as_array().unwrap();
            assert_eq!(parts.len(), c.plan.parts.len());
            for (part, want) in c.plan.parts.iter().zip(parts) {
                let bone = match &part.anchor {
                    Anchor::Bone(i) => Some(*i),
                    Anchor::Root => None,
                    Anchor::Rotated { bone, .. } => *bone,
                };
                if let Some(i) = bone {
                    let b = &fr.pose.bones[i];
                    assert!(b.visible && b.opacity > 0.999, "{id} @{t} 隐藏了 {}", part.name);
                }
                let got = c.plan.entity_matrix(&fr.pose, part);
                for j in 0..12 {
                    let err = (got.cols[j % 4][j / 4] as f64 - want[j].as_f64().unwrap()).abs();
                    assert!(err < 0.0001, "{id} @{t} {mode} {} matrix[{j}] Δ={err}", part.name);
                    max_world = max_world.max(err);
                }
                visible += 1;
            }
            // Paper 没有 locator。用 Java 选定的帧与脚底坐标重新采样原始模型，不读预览反变换表。
            let root = &row[if sent { "sentRoot" } else { "poseRoot" }];
            let world =
                Mat4::translation(std::array::from_fn(|i| root[i].as_f64().unwrap() as f32)) * Mat4::rotation_y(-root[3].as_f64().unwrap() as f32);
            let pb = clip.map_or_else(Playback::default, |clip| c.plan.clip_playback(clip));
            let reference = c.plan.model.sample(&pb, expected.max(0) as f64, world * c.plan.root);
            let aa = fr.anchors;
            for (name, got) in ANCHORS.iter().zip([aa.hand_r, aa.hand_l, aa.head, aa.eye, aa.chest, aa.feet, aa.overhead]) {
                let want = reference.locator_by_name(&c.plan.model, name).unwrap().position;
                let dist = got.into_iter().zip(want).map(|(x, y)| (x - y).powi(2)).sum::<f32>().sqrt();
                assert!(dist < 0.0001, "{id} @{t} {mode} {name} Δ={dist}");
                max_locator = max_locator.max(dist);
                anchors += 1;
            }
        }
    }
    assert_eq!(models.len(), 7);
    assert_eq!(actors.len(), p.ix.actors().len());
    assert!(transitions > 100 && spawns >= 7 && absent > 0 && anchors == frames * 7 && visible > frames);
    json!({ "mode": mode, "ticks": lines.lines().count(), "instances": actors, "models": models, "actions": actions,
        "transitions": transitions, "spawns": spawns, "actorFrames": frames, "absent": absent, "partFrames": visible, "locatorSamples": anchors,
        "maxWorldCoefficientError": max_world, "maxLocatorDistance": max_locator })
}

#[test]
#[ignore = "独立交叉验证需要本地 JDK 21，无需服务端或游戏客户端"]
fn compare_paper_engine() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/actor-pack/handoff/actor-pack.json");
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("paper-oracle-{nonce}"));
    fs::create_dir_all(&work).unwrap();
    let dir = std::env::var_os("PAPER_HANDOFF_DIR").map(PathBuf::from).unwrap_or_else(|| {
        let dir = work.join("handoff");
        fixture(&dir, &manifest);
        dir
    });
    let server = std::env::var_os("PAPER_REFERENCE_DIR").map(PathBuf::from).unwrap_or_else(|| dir.clone());
    let pack = server.join("server/plugins/StudioCombat/actor-pack");
    let dump = java_output(&work, &pack, &server.join("director/replay.json"));
    let lines = fs::read_to_string(&dump).unwrap();
    let (_, compiled) = bundle::compile_manifest(&manifest).unwrap();
    let reports = ["pose", "sent"].map(|mode| compare(&dir, &lines, &compiled, mode));
    let report = serde_json::to_string_pretty(&reports).unwrap();
    fs::write(work.join("report.json"), &report).unwrap();
    println!("{}\n{report}", work.display());
}
