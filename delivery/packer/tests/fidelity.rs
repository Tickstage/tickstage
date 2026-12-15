//! 目标预览输入层（`--features preview`）：只读交付目录 → 校验 → 解压 → item-fx 中立层。
#![cfg(feature = "preview")]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use studio_delivery::bundle::{self, BuildOptions};
use studio_delivery::fidelity::{self, AnchorOpts};
use studio_delivery::vparticles::ParticleSim;
use studio_item_fx as fx;

fn delivery() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}
fn tmp(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn build(example: &str, name: &str) -> PathBuf {
    let dir = tmp(name);
    let src = delivery().join(format!("examples/{example}/{example}.fx.json"));
    bundle::build(&[src], &BuildOptions { out: dir.clone(), description: None, vanilla: None }).unwrap();
    dir
}

struct Loaded {
    lib: fx::AssetLibrary,
    tl: fx::Timeline,
    fxp: Value,
    layers: fidelity::Layers,
}

fn load(bundle_dir: &Path, out: &Path) -> Loaded {
    fidelity::prepare_out(out).unwrap();
    let ob = fidelity::open_bundle(bundle_dir, out).map_err(|(i, _)| i.errors).unwrap();
    let eff = &ob.effects[0];
    let layers = fidelity::layers_from_playback(&eff.fxp, AnchorOpts::default());
    let tl_path = out.join("t.timeline.json");
    std::fs::write(&tl_path, serde_json::to_vec(&layers.timeline).unwrap()).unwrap();
    let mut lib = fx::AssetLibrary::open(&ob.pack_dir).unwrap();
    let spec = fx::Timeline::load_spec(&tl_path).unwrap();
    let tl = fx::Timeline::compile(&spec, &mut lib).unwrap();
    Loaded { lib, tl, fxp: eff.fxp.clone(), layers }
}

fn tri_count(lib: &mut fx::AssetLibrary, id: &str) -> usize {
    lib.item(id).layers.iter().flat_map(|l| l.model.batches.iter()).map(|b| b.indices.len() / 3).sum()
}

/// 不透明（alpha ≥ 0.1）像素占比。
fn coverage(lib: &mut fx::AssetLibrary, id: &str) -> f64 {
    let item = lib.item(id);
    let b = &item.layers[0].model.batches[0];
    let t = lib.texture(b.texture);
    let px = &t.frames[0];
    px.chunks(4).filter(|p| p[3] >= 26).count() as f64 / (t.width * t.height) as f64
}

#[test]
fn rune_crystal_uses_real_models_not_bounding_boxes() {
    let b = build("rune_crystal", "fid-rune");
    let mut l = load(&b, &tmp("fid-rune-out"));
    assert!(!l.lib.has_errors(), "{:?}", l.lib.diagnostics());
    // 圆盘：镂空符文贴图（大量透明像素），绝非实心方片
    let disc = "studiofx:rune_crystal/disc_awakened";
    let cov = coverage(&mut l.lib, disc);
    assert!(cov > 0.05 && cov < 0.9, "圆盘贴图覆盖率 {cov}");
    // 水晶：多元素立体模型，三角形远多于一个包围盒（12）
    assert!(tri_count(&mut l.lib, "studiofx:rune_crystal/crystal_awakened") > 24);
    // 模型切换：tick 39 仍是 dormant，tick 40 起为 awakened；三块碎片在 tick 40 出现、90 消失
    let ids = |t: u64| -> Vec<(String, String)> {
        l.tl.sample(&l.lib, fx::TickTime { tick: t, frac: 0.0 }).entities.iter().map(|e| (e.id.clone(), e.item_model.clone())).collect()
    };
    assert!(ids(39).contains(&("disc".into(), "studiofx:rune_crystal/disc_dormant".into())));
    assert!(ids(40).contains(&("disc".into(), "studiofx:rune_crystal/disc_awakened".into())));
    assert_eq!(ids(40).iter().filter(|(i, _)| i.starts_with("shard")).count(), 3);
    assert_eq!(ids(39).iter().filter(|(i, _)| i.starts_with("shard")).count(), 0);
    assert_eq!(ids(90).iter().filter(|(i, _)| i.starts_with("shard")).count(), 0);
    assert!(ids(100).is_empty(), "实例在 durationTicks 结束时移除全部实体");
    // 粒子事件全部转出，且能生成轨迹
    let n_ops = l.fxp["timeline"].as_array().unwrap().iter().flat_map(|t| t["ops"].as_array().unwrap()).filter(|o| o["op"] == "particle").count();
    assert_eq!(l.layers.particles.len(), n_ops);
    assert!(ParticleSim::new(&l.layers.particles).tracks.len() > n_ops);
    assert_eq!(l.layers.sounds.len(), 5);
}

#[test]
fn sampled_transformation_reaches_playback_targets() {
    let b = build("rune_crystal", "fid-interp");
    let l = load(&b, &tmp("fid-interp-out"));
    // 对每条 transform：若其插值结束前同一实体没有新的 transform，则结束时刻的采样值必须等于目标
    let mut ops: Vec<(u64, String, Value, u64)> = Vec::new();
    for step in l.fxp["timeline"].as_array().unwrap() {
        for op in step["ops"].as_array().unwrap() {
            if op["op"] == "transform" {
                ops.push((step["tick"].as_u64().unwrap(), op["entity"].as_str().unwrap().into(), op["transform"].clone(), op["duration"].as_u64().unwrap()));
            }
        }
    }
    let mut checked = 0;
    for (i, (t, ent, target, d)) in ops.iter().enumerate() {
        let end = t + d;
        // 下一段恰在 end 开始时，end 时刻的值仍是本段目标（新段从当前值出发）
        if ops[i + 1..].iter().any(|(t2, e2, _, _)| e2 == ent && *t2 < end) {
            continue;
        }
        let f = l.tl.sample(&l.lib, fx::TickTime { tick: end, frac: 0.0 });
        let Some(e) = f.entities.iter().find(|e| &e.id == ent) else { continue };
        let tr = e.transformation;
        for k in 0..3 {
            assert!((tr.translation[k] as f64 - target["translation"][k].as_f64().unwrap()).abs() < 1e-4, "{ent}@{end}");
            assert!((tr.scale[k] as f64 - target["scale"][k].as_f64().unwrap()).abs() < 1e-4, "{ent}@{end}");
        }
        let q: Vec<f64> = target["rotation"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let dot: f64 = (0..4).map(|k| tr.left_rotation.0[k] as f64 * q[k]).sum();
        assert!(dot.abs() > 0.9999, "{ent}@{end} 旋转不符");
        checked += 1;
    }
    eprintln!("核对了 {checked} 段插值终点");
    assert!(checked >= 20, "只核对了 {checked} 段");
}

#[test]
fn second_example_is_handled_generically() {
    let b = build("frost_lantern", "fid-frost");
    let mut l = load(&b, &tmp("fid-frost-out"));
    assert!(!l.lib.has_errors(), "{:?}", l.lib.diagnostics());
    assert_eq!(l.fxp["effect"]["namespace"], "glacierfx");
    // 半透明冰壳 → Translucent 批次；item/generated 精灵 → 逐像素挤出（远多于 12 个三角形）
    let lantern = l.lib.item("glacierfx:frost_lantern/lantern_lit");
    assert!(lantern.layers[0].model.batches.iter().any(|b| b.material == fx::Material::Translucent));
    assert!(lantern.layers[0].model.batches.iter().any(|b| !b.shade));
    assert!(tri_count(&mut l.lib, "glacierfx:frost_lantern/glyph") > 40);
    // 未设 brightness 的实体给出说明；锚点 fixed 不跟随朝向
    assert!(l.layers.notes.iter().any(|n| n.code == "world_light"));
    assert_eq!(l.layers.timeline["meta"]["anchor"]["followYaw"], false);
    let f = l.tl.sample(&l.lib, fx::TickTime { tick: 55, frac: 0.0 });
    assert_eq!(f.entities.iter().filter(|e| e.id.starts_with("icicle")).count(), 4);
}

#[test]
fn tampered_or_mismatched_bundles_are_refused() {
    let b = build("rune_crystal", "fid-tamper");
    let zp = b.join("resourcepack.zip");
    let mut z = std::fs::read(&zp).unwrap();
    let n = z.len() / 2;
    z[n] ^= 0xFF;
    std::fs::write(&zp, &z).unwrap();
    let out = tmp("fid-tamper-out");
    fidelity::prepare_out(&out).unwrap();
    let err = fidelity::open_bundle(&b, &out).unwrap_err().0;
    assert!(err.errors.iter().any(|e| e.code == "hash_mismatch"), "{:?}", err.errors);
    assert!(!out.join("pack").exists(), "校验失败时不得解压");
    // 不覆盖陌生目录
    let foreign = tmp("fid-foreign");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join("keep.txt"), b"x").unwrap();
    assert!(fidelity::prepare_out(&foreign).is_err());
}

#[test]
fn unsupported_capabilities_are_reported() {
    let fxp = json!({
        "durationTicks": 4,
        "effect": {"namespace": "t", "id": "e", "version": "1"},
        "resourcePack": {"sha256": "x"},
        "anchor": {"mode": "caster", "followYaw": false},
        "entities": [{"id": "a", "billboard": "center"}],
        "timeline": [{"tick": 0, "ops": [{"op": "spawn", "entity": "a", "model": "t:m", "transform": {"translation": [0, 0, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}}]}]
    });
    let l = fidelity::layers_from_playback(&fxp, AnchorOpts { yaw: 45.0 });
    let codes: Vec<&str> = l.notes.iter().map(|n| n.code.as_str()).collect();
    assert!(codes.contains(&"billboard") && codes.contains(&"world_light") && codes.contains(&"anchor_static"), "{codes:?}");
    // followYaw=false 时忽略施法者 yaw（与插件一致）
    assert_eq!(l.timeline["entities"][0]["yaw"], 0.0);
}

#[test]
fn vanilla_references_outside_the_pack_are_stubbed_or_reported() {
    // icicle 改用 minecraft:block/block 父模型；新增一个覆盖成原版贴图的模型
    let src = tmp("fid-vanilla-src");
    let ex = delivery().join("examples/frost_lantern");
    for d in ["models", "textures"] {
        std::fs::create_dir_all(src.join(d)).unwrap();
        for f in std::fs::read_dir(ex.join(d)).unwrap() {
            let f = f.unwrap().path();
            std::fs::copy(&f, src.join(d).join(f.file_name().unwrap())).unwrap();
        }
    }
    let ic = src.join("models/icicle.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&ic).unwrap()).unwrap();
    m["parent"] = json!("minecraft:block/block");
    std::fs::write(&ic, serde_json::to_vec(&m).unwrap()).unwrap();
    let mut s: Value = serde_json::from_slice(&std::fs::read(ex.join("frost_lantern.fx.json")).unwrap()).unwrap();
    s["models"].as_array_mut().unwrap().push(json!({"id": "lantern_vanilla", "model": "models/lantern.json", "textures": {"glass": "minecraft:block/ice"}}));
    s["entities"][0]["modelSwaps"].as_array_mut().unwrap().push(json!({"tick": 60, "model": "lantern_vanilla"}));
    std::fs::write(src.join("fx.json"), serde_json::to_vec(&s).unwrap()).unwrap();
    let b = tmp("fid-vanilla");
    bundle::build(&[src.join("fx.json")], &BuildOptions { out: b.clone(), description: None, vanilla: None }).unwrap();

    let out = tmp("fid-vanilla-out");
    fidelity::prepare_out(&out).unwrap();
    let ob = fidelity::open_bundle(&b, &out).map_err(|(i, _)| i.errors).unwrap();
    let overlay = fidelity::vanilla_overlay(&ob.pack_dir, &ob.verify_summary, None).unwrap();
    assert!(overlay.records().is_empty(), "不能预取未请求的父模型");
    let mut lib = fx::AssetLibrary::open_with_fallback(&ob.pack_dir, overlay.clone()).unwrap();
    // 父模型空桩后 icicle 是真实几何；原版贴图没有 jar 时无法补，必须是 Error（预览不忠实 → 退出码 1）
    let icicle = lib.item("glacierfx:frost_lantern/icicle");
    assert!(!icicle.layers[0].model.missing);
    assert_eq!(overlay.records(), vec![json!({"file": "assets/minecraft/models/block/block.json", "source": "stub(display-only)", "inMemory": true})]);
    assert!(!ob.pack_dir.join("assets/minecraft").exists());
    let _ = lib.item("glacierfx:frost_lantern/lantern_vanilla");
    let errs: Vec<String> = lib.diagnostics().iter().filter(|d| d.severity == fx::Severity::Error).map(|d| d.subject.clone()).collect();
    assert_eq!(errs, vec!["textures/minecraft:block/ice".to_string()], "{:?}", lib.diagnostics());
    // 命令行：不忠实时退出码 1，report 标 faithfulModels=false
    let cli_out = tmp("fid-vanilla-cli");
    let st = std::process::Command::new(env!("CARGO_BIN_EXE_studio-fx-preview"))
        .arg(&b)
        .args(["--layers-only", "--out"])
        .arg(&cli_out)
        .output()
        .unwrap();
    assert_eq!(st.status.code(), Some(1), "{}", String::from_utf8_lossy(&st.stderr));
    let r: Value = serde_json::from_slice(&std::fs::read(cli_out.join("frost_lantern/report.json")).unwrap()).unwrap();
    assert_eq!(r["faithfulModels"], false);
    assert_eq!(r["resourcePack"]["vanillaOverlay"][0]["source"], "stub(display-only)");
}

/// 背面剔除（`CullMode::Back`，正面 = 逆时针）的前提：item-fx 烘焙出的三角形绕序与面法线一致。
/// 覆盖立方体元素、零厚度双面元素与 item/generated 逐像素挤出（正反两面各有自己的三角形）。
#[test]
fn baked_winding_agrees_with_normals_so_back_face_cull_is_safe() {
    for ex in ["rune_crystal", "frost_lantern"] {
        let b = build(ex, &format!("fid-wind-{ex}"));
        let l = load(&b, &tmp(&format!("fid-wind-{ex}-out")));
        let (mut checked, mut seen) = (0usize, std::collections::HashSet::new());
        for t in (0..=l.layers.duration).step_by(5) {
            let f = l.tl.sample(&l.lib, fx::TickTime { tick: t as u64, frac: 0.0 });
            for e in &f.entities {
                for layer in &e.layers {
                    for d in &layer.draws {
                        if !seen.insert((layer.model_id.to_string(), d.batch)) {
                            continue;
                        }
                        let mb = layer.batch(d);
                        for tri in mb.indices.chunks(3) {
                            let [a, b, c] = [0, 1, 2].map(|k| mb.positions[tri[k] as usize]);
                            let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
                            let g = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                            if g.iter().map(|x| x * x).sum::<f32>() < 1e-12 {
                                continue;
                            }
                            let n = [0, 1, 2].map(|k| (0..3).map(|j| mb.normals[tri[j] as usize][k]).sum::<f32>());
                            assert!((0..3).map(|k| g[k] * n[k]).sum::<f32>() > 0.0, "{ex} {} batch {}：三角形绕序与法线相反", layer.model_id, d.batch);
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 100, "{ex} 只核对了 {checked} 个三角形");
    }
}

/// 七个项目模型的独立逐面参考值。只检查烘焙输出，不需要客户端、探针或录制文件。
#[test]
fn reference_facing_for_all_rotated_models() {
    let lamp = "DUNSWE DUNSWE DUNSSN DUNSSE DUNSSE DUNESE DUNSWE DUNSWE";
    let crystal = "DUNSSN DUNSSN DUNSSN DUNSWE DUNSWE";
    let mut checked = 0;
    for (example, cases) in [
        ("frost_lantern", vec![("lantern_lit", lamp), ("lantern_dim", lamp), ("icicle", "DUNSWE DUNSUE")]),
        ("rune_crystal", vec![("crystal_awakened", crystal), ("crystal_dormant", crystal), ("crystal_fractured", crystal), ("shard", "DUNSWE DUNSWE")]),
    ] {
        let bundle = build(example, &format!("facings-{example}"));
        let mut loaded = load(&bundle, &tmp(&format!("facings-{example}-out")));
        let namespace = loaded.fxp["effect"]["namespace"].as_str().unwrap();
        for (model, expected) in cases {
            let item = loaded.lib.item(&format!("{namespace}:{example}/{model}"));
            let mut directions = String::new();
            for batch in &item.layers[0].model.batches {
                for &n in &batch.quad_facings {
                    directions.push(match n {
                        [0., -1., 0.] => 'D',
                        [0., 1., 0.] => 'U',
                        [0., 0., -1.] => 'N',
                        [0., 0., 1.] => 'S',
                        [-1., 0., 0.] => 'W',
                        [1., 0., 0.] => 'E',
                        _ => panic!("{model}: {n:?}"),
                    });
                }
            }
            assert_eq!(directions, expected.replace(' ', ""), "{model}");
            checked += directions.len();
        }
    }
    assert_eq!(checked, 210);
}

fn client_jar() -> Option<PathBuf> {
    // 日常回归一律可独立运行。历史素材对照只接受显式指定的路径。
    std::env::var_os("STUDIO_FX_CLIENT_JAR").map(PathBuf::from)
}

/// scene.cli.json 不能静默丢掉原版粒子：x-layers 带 `vanilla-particles` 项、meta.warnings 列出降级，
/// 并区分有 jar / 无 jar 两种模式（report.json 与 scene.cli.json 一致）。
#[test]
fn cli_scene_wires_particle_events_lighting_and_jar_mode() {
    let b = build("frost_lantern", "fid-cli-scene");
    let mut modes = vec![("no-jar", None)];
    match client_jar() {
        Some(j) => modes.push(("with-jar", Some(j))),
        None => eprintln!("运行默认离线贴图测试，未指定额外历史对照素材"),
    }
    for (mode, jar) in modes {
        let out = tmp(&format!("fid-cli-scene-{mode}"));
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_studio-fx-preview"));
        cmd.arg(&b).args(["--layers-only", "--out"]).arg(&out);
        if let Some(j) = &jar {
            cmd.arg("--client-jar").arg(j);
        }
        let st = cmd.output().unwrap();
        assert_eq!(st.status.code(), Some(0), "{mode}: {}", String::from_utf8_lossy(&st.stderr));
        let dir = out.join("frost_lantern");
        let scene: Value = serde_json::from_slice(&std::fs::read(dir.join("scene.cli.json")).unwrap()).unwrap();
        let report: Value = serde_json::from_slice(&std::fs::read(dir.join("report.json")).unwrap()).unwrap();
        let layers = scene["x-layers"].as_array().unwrap();
        assert!(layers.iter().any(|l| l["kind"] == "item-fx"));
        let vp = layers.iter().find(|l| l["kind"] == "vanilla-particles").expect("x-layers 缺少 vanilla-particles");
        assert_eq!(vp["events"], "particles.json");
        assert!(dir.join("particles.json").exists());
        let events = scene["meta"]["particleEvents"].as_u64().unwrap();
        assert!(events > 0);
        let codes: Vec<&str> = scene["meta"]["warnings"].as_array().unwrap().iter().filter_map(|w| w["code"].as_str()).collect();
        assert!(codes.contains(&"cli_builtin_particles"), "{codes:?}");
        assert_eq!(vp["seed"], 0);
        assert_eq!(scene["environment"]["timeOfDay"], report["lighting"]["timeOfDay"]);
        assert_eq!(scene["environment"]["gamma"], report["lighting"]["gamma"]);
        assert_eq!(scene["meta"]["clientJar"], mode);
        assert_eq!(report["clientJar"]["mode"], mode);
        let sprite_note = codes.contains(&"particle_sprite");
        assert_eq!(sprite_note, jar.is_none(), "{mode}: 无 jar 时必须有 particle_sprite 降级说明，有 jar 时不应有：{codes:?}");
        if jar.is_some() {
            assert!(!report["clientJar"]["spritesLoaded"].as_array().unwrap().is_empty());
        } else {
            let particles = &report["particles"];
            assert_eq!(particles["sprites"], "tickstage");
            assert_eq!(particles["builtinSprites"], particles["kinds"]);
            assert!(report["clientJar"]["spritesLoaded"].as_array().unwrap().is_empty());
            assert!(report["clientJar"]["spritesMissing"].as_array().unwrap().is_empty());
            assert!(particles["spriteFrames"]["snowflake"].as_u64().unwrap() > 1);
        }
    }
}
