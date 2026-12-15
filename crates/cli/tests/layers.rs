//! 场景分层（x-layers）与封面选择的集成测试。
//! 无 GPU / ffmpeg 时打印 SKIP 并跳过相关断言；schema 与依赖追溯部分不需要 GPU。
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use studio_cli::adapter::{AdaptOptions, SceneFrames};
use studio_cli::diag::Failure;
use studio_cli::imaging::{cover_score, effect_metrics};
use studio_cli::input::{prepare, BuildArgs, Env, InputSpec, Prepared};
use studio_cli::layers::{self, Loaded};
use studio_cli::timespec::TimeSpec;
use studio_cli::work::{CoverSpec, RenderConfig, Session};
use studio_render::{ExtFrame, Frame as RenderFrame, Image, Renderer, RendererConfig};

const SAMPLES: &[&str] = &[
    "crystal-ripple",
    "prism-ward",
    "star-rite",
    "stair-sigils",
    "light-bands",
    "ensemble",
];

fn root() -> PathBuf {
    Env::from_env().root
}

fn example(name: &str) -> PathBuf {
    root().join(format!("examples/layers/{name}.json"))
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("studio-layers-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn prep(path: &Path) -> Result<Prepared, Failure> {
    prepare(
        &InputSpec::new(path.to_string_lossy(), BuildArgs::default()),
        &Env::from_env(),
    )
}

fn load(path: &Path) -> Result<Loaded, Failure> {
    let p = prep(path).expect("scene valid");
    layers::load(&p, &Env::from_env())
}

fn gpu(w: u32, h: u32) -> Option<Renderer> {
    match Renderer::new(RendererConfig {
        width: w,
        height: h,
        msaa_samples: 1,
        ..Default::default()
    }) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIP: 无 GPU 适配器: {e}");
            None
        }
    }
}

fn has_ffmpeg() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn codes(l: &Loaded) -> Vec<String> {
    l.notices.iter().map(|n| n.code.clone()).collect()
}

/// 带一条 x-layers 的最小场景，写到 `dir/name`。
fn scene_with(dir: &Path, name: &str, duration: u32, layers: Value) -> PathBuf {
    let v = json!({
        "version": 1, "id": name.trim_end_matches(".json"), "seed": 1, "durationTicks": duration,
        "camera": { "eye": [0, 4, 8], "target": [0, 1, 0], "fov": 55 },
        "environment": { "sky": [0.05, 0.05, 0.1], "ground": [0.2, 0.2, 0.25], "groundY": 0 },
        "blocks": [], "emitters": [],
        "x-layers": layers,
    });
    let p = dir.join(name);
    std::fs::write(&p, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    p
}

fn rel_to(dir: &Path, target: &Path) -> String {
    // 测试场景写在临时目录，资源引用写成相对场景目录的路径（逐级 ..）。
    let up = dir.canonicalize().unwrap().components().count() - 1;
    let mut s = "../".repeat(up);
    s.push_str(target.strip_prefix("/").unwrap().to_str().unwrap());
    s
}

#[test]
fn samples_load_strict_clean_and_trace_dependencies() {
    for name in SAMPLES {
        let p = prep(&example(name)).unwrap();
        let l =
            layers::load(&p, &Env::from_env()).unwrap_or_else(|f| panic!("{name}: {:?}", f.errors));
        assert!(l.present, "{name}");
        assert!(
            l.notices.is_empty(),
            "{name} 应在 --strict 下干净: {:?}",
            l.notices
        );
        assert_eq!(l.claims(), vec!["x-layers".to_string()]);
        assert!(!l.deps.is_empty(), "{name}");
        for d in &l.deps {
            assert_eq!(d.sha256.len(), 64);
            assert!(
                d.path.starts_with("examples/"),
                "仓库内依赖记为相对仓库根: {}",
                d.path
            );
        }
        assert_ne!(l.inputs_sha256, p.sha256, "inputsSha256 合成了依赖");
    }
    let l = load(&example("ensemble")).unwrap();
    let mut kinds: Vec<String> = l
        .layers
        .iter()
        .map(|x| x.report()["kind"].as_str().unwrap().to_string())
        .collect();
    // 交付事件轨道独立于原创的 ensemble，避免改变原作。
    let d = tmp("delivery-particles");
    let input = d.join("particles.json");
    std::fs::write(
        &input,
        json!({
            "format":"studio-fx-vanilla-particles","formatVersion":1,
            "events":[{"particle":"minecraft:snowflake","position":[0,1,0],"tick":0}]
        })
        .to_string(),
    )
    .unwrap();
    let path = scene_with(
        &d,
        "snow.json",
        40,
        json!([
            {"kind":"vanilla-particles","id":"snow","events":"particles.json"}
        ]),
    );
    let particles = load(&path).unwrap();
    assert_eq!(particles.deps.len(), 1);
    assert_eq!(particles.deps[0].role, "events");
    assert_eq!(particles.layers[0].report()["kind"], "vanilla-particles");
    for bad in [
        json!({"particle":"minecraft:minecraft:snowflake"}),
        json!({"count":-1}),
        json!({"spread":[0,1]}),
    ] {
        let mut event = json!({"particle":"snowflake","position":[0,1,0],"tick":0});
        event
            .as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        std::fs::write(
            &input,
            json!({"format":"studio-fx-vanilla-particles","formatVersion":1,"events":[event]})
                .to_string(),
        )
        .unwrap();
        assert_eq!(
            load(&path).err().unwrap().first_code(),
            "layer_resource_invalid"
        );
    }
    kinds.push(
        particles.layers[0].report()["kind"]
            .as_str()
            .unwrap()
            .into(),
    );
    for k in layers::KINDS {
        assert!(kinds.iter().any(|x| x == k), "ensemble 含 {k} 轨道");
    }
    // 资源包目录按文件逐个哈希。
    let pack = l.deps.iter().find(|d| d.role == "pack").unwrap();
    assert!(pack.files.unwrap() > 5);
}

#[test]
fn schema_errors_and_unrendered_features_are_structured() {
    let dir = tmp("schema");
    let r = root();
    let timeline = rel_to(&dir, &r.join("examples/choreography/star_rite.json"));
    let bbmodel = rel_to(&dir, &r.join("examples/models/prism_ward.bbmodel"));
    let events = rel_to(&dir, &r.join("examples/models/prism_ward.events.json"));

    // 未知轨道：结构化警告，不静默跳过。
    let l = load(&scene_with(
        &dir,
        "a.json",
        40,
        json!([{ "kind": "volumetric-fog", "id": "fog" }]),
    ))
    .unwrap();
    assert_eq!(codes(&l), vec!["unrendered_layer"]);
    assert_eq!(l.notices[0].path, "x-layers[0]");

    // 拼错字段 / 缺必填字段 → 失败（stage layer，退出码 1）。
    let f = load(&scene_with(
        &dir,
        "b.json",
        40,
        json!([{ "kind": "choreography", "timline": timeline }]),
    ))
    .err()
    .unwrap();
    assert_eq!(f.stage, "layer");
    assert_eq!(f.exit, 1);
    let errs: Vec<&str> = f.errors.iter().filter_map(|e| e["code"].as_str()).collect();
    assert!(
        errs.contains(&"layer_unknown_field") && errs.contains(&"layer_missing_field"),
        "{errs:?}"
    );

    // 绝对路径与缺失文件。
    let f = load(&scene_with(
        &dir,
        "c.json",
        40,
        json!([{ "kind": "choreography", "timeline": "/etc/hosts" }]),
    ))
    .err()
    .unwrap();
    assert_eq!(f.first_code(), "layer_path");
    let f = load(&scene_with(
        &dir,
        "d.json",
        40,
        json!([{ "kind": "choreography", "timeline": "nope.json" }]),
    ))
    .err()
    .unwrap();
    assert_eq!(f.first_code(), "layer_resource_missing");

    // 不渲染的事件：未确认 → 警告；确认 → 不进警告。轨道超出场景 → layer_truncated。
    let l = load(&scene_with(
        &dir,
        "e.json",
        40,
        json!([{ "kind": "choreography", "timeline": timeline }]),
    ))
    .unwrap();
    let c = codes(&l);
    assert!(
        c.contains(&"choreography_events_unrendered".to_string()),
        "{c:?}"
    );
    assert!(c.contains(&"layer_truncated".to_string()), "{c:?}");
    let l = load(&scene_with(
        &dir,
        "f.json",
        140,
        json!([{ "kind": "choreography", "timeline": timeline, "acknowledge": ["events"] }]),
    ))
    .unwrap();
    assert!(l.notices.is_empty(), "{:?}", l.notices);
    assert!(l.layers[0].report()["acknowledged"][0]
        .as_str()
        .unwrap()
        .starts_with("events:"));

    // model 粒子提示未确认 → 警告；play 驱动未知动画 → 错误。
    let l = load(&scene_with(
        &dir,
        "g.json",
        230,
        json!([{ "kind": "model", "model": bbmodel, "director": { "kind": "prism-ward", "events": events } }]),
    ))
    .unwrap();
    assert_eq!(codes(&l), vec!["model_cues_unrendered"]);
    let f = load(&scene_with(
        &dir,
        "h.json",
        40,
        json!([{ "kind": "model", "model": bbmodel, "play": [{ "animation": "no-such" }] }]),
    ))
    .err()
    .unwrap();
    assert_eq!(f.first_code(), "layer_bad_value");

    // spatial-fx 只支持 offset；资源相对场景文件目录解析（与 cwd 无关）。
    std::fs::copy(
        r.join("examples/layers/light-bands.fx.json"),
        dir.join("bands.fx.json"),
    )
    .unwrap();
    let f = load(&scene_with(
        &dir,
        "i.json",
        80,
        json!([{ "kind": "spatial-fx", "scene": "bands.fx.json", "yawDeg": 30 }]),
    ))
    .err()
    .unwrap();
    assert_eq!(f.first_code(), "layer_bad_value");
    let l = load(&scene_with(
        &dir,
        "j.json",
        80,
        json!([{ "kind": "spatial-fx", "scene": "bands.fx.json" }]),
    ))
    .unwrap();
    assert!(l.notices.is_empty());
    assert!(l.deps[0].path.ends_with("bands.fx.json"));

    // 重复 id、非数组。
    let f = load(&scene_with(
        &dir,
        "k.json",
        80,
        json!([{ "kind": "spatial-fx", "id": "x", "scene": "bands.fx.json" }, { "kind": "spatial-fx", "id": "x", "scene": "bands.fx.json" }]),
    ))
    .err()
    .unwrap();
    assert_eq!(f.first_code(), "layer_duplicate_id");
    let f = load(&scene_with(
        &dir,
        "l.json",
        80,
        json!({ "kind": "spatial-fx" }),
    ))
    .err()
    .unwrap();
    assert_eq!(f.first_code(), "layer_bad_type");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 渲染一个时刻（与 CLI 相同的 `SceneFrames::draw`，旧帧 + 扩展帧）：
/// (画面, 只含环境与方块的背景, 本帧旧帧, 本帧扩展帧)。
fn shot(
    r: &mut Renderer,
    frames: &mut SceneFrames,
    tick: f64,
) -> (Image, Image, RenderFrame, ExtFrame) {
    let mut rf = RenderFrame::default();
    frames.frame_at(tick, &mut rf).unwrap();
    let mut img = Image::default();
    frames.draw(r, &mut rf, &mut img).unwrap();
    let keep = rf.clone();
    let ext = frames.ext().clone();
    rf.particles.clear();
    rf.cubes.truncate(frames.backdrop_cubes());
    rf.meshes.clear();
    (img, r.render(&rf).unwrap(), keep, ext)
}

fn frames_for(r: &mut Renderer, name: &str, particles: bool) -> SceneFrames {
    let p = prep(&example(name)).unwrap();
    let mut l = layers::load(&p, &Env::from_env()).unwrap();
    let mut f = SceneFrames::new(
        p.scene.clone(),
        AdaptOptions {
            particles,
            ..Default::default()
        },
    );
    for x in l.take_layers() {
        f.add_layer(x);
    }
    f.prepare(r).unwrap();
    f
}

#[test]
fn every_track_draws_geometry_with_particles_off() {
    let Some(mut r) = gpu(320, 180) else { return };
    let mut ext_names: Vec<&str> = Vec::new();
    for (name, tick) in [
        ("crystal-ripple", 22.0),
        ("prism-ward", 60.0),
        ("star-rite", 50.0),
        ("stair-sigils", 40.0),
        ("light-bands", 26.0),
        ("ensemble", 80.0),
    ] {
        let mut f = frames_for(&mut r, name, false);
        let (img, back, rf, ext) = shot(&mut r, &mut f, tick);
        assert!(rf.particles.is_empty());
        let ratio = effect_metrics(&img, &back, 2).ratio;
        assert!(
            ratio > 0.003,
            "{name}@{tick}: 关闭粒子后轨道几何占比 {ratio}"
        );
        f.release(&mut r);
        // 释放后本作品的网格（旧网格与扩展网格）不可再用（不会串到下一个作品）。
        if !rf.meshes.is_empty() {
            assert!(r.render(&rf).is_err(), "{name}: release 后旧网格应已删除");
        }
        if !ext.draws.is_empty() {
            ext_names.push(name);
            assert!(
                r.render_ext(&rf, &ext).is_err(),
                "{name}: release 后扩展网格应已删除"
            );
        }
    }
    // item-fx（crystal-ripple 的模型已走正式扩展渲染）、spatial-fx 样例与合奏走扩展绘制；star-rite（编舞）只用旧帧。
    assert_eq!(
        ext_names,
        [
            "crystal-ripple",
            "prism-ward",
            "stair-sigils",
            "light-bands",
            "ensemble"
        ],
        "走扩展绘制（且 release 后扩展网格已删除）的样例"
    );

    // 水晶涟漪：场景 tick 10..35 每 5 tick 换一个真实模型，六帧两两不同。
    let mut f = frames_for(&mut r, "crystal-ripple", false);
    let imgs: Vec<Image> = [10.5, 15.5, 20.5, 25.5, 30.5, 35.5]
        .iter()
        .map(|t| shot(&mut r, &mut f, *t).0)
        .collect();
    for i in 0..imgs.len() {
        for j in i + 1..imgs.len() {
            assert!(
                effect_metrics(&imgs[i], &imgs[j], 2).ratio > 0.002,
                "涟漪第 {i} 与第 {j} 帧相同"
            );
        }
    }
    let models = f.layer_reports()[0]["stats"]["distinctModels"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(models, 6, "f0..f5 六个模型都出现过");
    f.release(&mut r);

    // 镜头效果改写相机，闪白抬亮全屏（只在闪白时刻）。
    let mut f = frames_for(&mut r, "stair-sigils", false);
    let (calm, _, rf_calm, ext_calm) = shot(&mut r, &mut f, 30.0);
    let (flash, _, rf_flash, ext_flash) = shot(&mut r, &mut f, 45.0);
    assert_eq!(ext_calm.overlay.flash[3], 0.0);
    assert!(ext_flash.overlay.flash[3] > 0.0, "闪白走 ScreenOverlay");
    assert_ne!(
        rf_calm.camera.position, rf_flash.camera.position,
        "震动 / FOV 冲击作用于相机"
    );
    let mean = |i: &Image| {
        i.data
            .chunks_exact(4)
            .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
            .sum::<u64>() as f64
            / (i.data.len() / 4) as f64
    };
    assert!(
        mean(&flash) > mean(&calm) + 30.0,
        "闪白: {} vs {}",
        mean(&flash),
        mean(&calm)
    );
    f.release(&mut r);
}

fn small_cfg() -> RenderConfig {
    RenderConfig {
        width: 192,
        height: 108,
        fps: 10,
        msaa: 1,
        strip_count: 3,
        ..Default::default()
    }
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

#[test]
fn cover_picks_visible_moment_not_particle_count() {
    if gpu(16, 16).is_none() || !has_ffmpeg() {
        eprintln!("SKIP: 需要 GPU 与 ffmpeg");
        return;
    }
    // 展示体前 60 tick 缩成一点，之后展开；全程没有粒子（旧逻辑会取第 0 帧）。
    let dir = tmp("cover");
    let scene = json!({
        "version": 1, "id": "late-bloom", "seed": 1, "durationTicks": 100,
        "camera": { "eye": [0, 3, 9], "target": [0, 2, 0], "fov": 50 },
        "environment": { "sky": [0.05, 0.05, 0.1], "ground": [0.2, 0.2, 0.25], "groundY": 0 },
        "blocks": [], "emitters": [],
        "displays": [ { "id": "petal", "color": [0.9, 0.6, 0.2], "size": [1, 1, 1], "keyframes": [
            { "tick": 0, "translation": [0, 2, 0], "scale": [0.01, 0.01, 0.01] },
            { "tick": 60, "translation": [0, 2, 0], "scale": [0.01, 0.01, 0.01] },
            { "tick": 75, "translation": [0, 2, 0], "rotation": [0, 45, 0], "scale": [3, 3, 3] },
            { "tick": 100, "translation": [0, 2, 0], "rotation": [0, 90, 0], "scale": [2.5, 2.5, 2.5] } ] } ]
    });
    let path = dir.join("late.json");
    std::fs::write(&path, serde_json::to_string(&scene).unwrap()).unwrap();
    let out = dir.join("out");

    let mut s = Session::new(small_cfg(), Env::from_env());
    let (res, f) = s.render_work(prep(&path), &out);
    assert!(f.is_none(), "{res}");
    let c = &res["stats"]["cover"];
    assert_eq!(c["selection"], "auto");
    assert!(c["tick"].as_f64().unwrap() >= 66.0, "{c}");
    assert!(c["effectPixelRatio"].as_f64().unwrap() > 0.02, "{c}");
    assert!(c["candidatesEvaluated"].as_u64().unwrap() <= 49);
    assert!(res["warnings"].as_array().unwrap().is_empty(), "{res}");
    // 封面就是视频里的那一帧（帧号 × 2 = tick，fps 10）。
    assert_eq!(
        c["frame"].as_f64().unwrap() * 2.0,
        c["tick"].as_f64().unwrap()
    );

    // 指定关键时刻：只在候选里挑。
    let mut cfg = small_cfg();
    cfg.cover = CoverSpec::Among(vec![
        TimeSpec::parse("10").unwrap(),
        TimeSpec::parse("70").unwrap(),
    ]);
    cfg.replace = true;
    let mut s = Session::new(cfg, Env::from_env());
    let (res, _) = s.render_work(prep(&path), &out);
    assert_eq!(res["stats"]["cover"]["tick"].as_f64().unwrap(), 70.0);
    assert_eq!(res["stats"]["cover"]["selection"], "candidates");

    // 显式时刻原样采用；看不到效果时如实警告。
    let mut cfg = small_cfg();
    cfg.cover = CoverSpec::At(TimeSpec::parse("5").unwrap());
    cfg.replace = true;
    let mut s = Session::new(cfg, Env::from_env());
    let (res, _) = s.render_work(prep(&path), &out);
    assert_eq!(res["stats"]["cover"]["tick"].as_f64().unwrap(), 5.0);
    let codes: Vec<&str> = res["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w["code"].as_str())
        .collect();
    assert_eq!(codes, vec!["cover_without_effects"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 全屏叠加（暗角、闪白）进入封面背景帧：评分只看叠加之下的主体，闪白帧不会因为“满屏都变了”胜出。
#[test]
fn cover_ignores_full_screen_overlays() {
    let Some(mut r) = gpu(192, 108) else { return };
    let mut frames = frames_for(&mut r, "stair-sigils", true);
    // tick 45：暗角与闪白同时生效（fx 时间线 vignette 4..58、flash 44..53），走一次 ScreenOverlay。
    let mut rf = RenderFrame::default();
    frames.frame_at(45.0, &mut rf).unwrap();
    let mut img = Image::default();
    frames.draw(&mut r, &mut rf, &mut img).unwrap();
    let ov = frames.screen_overlay();
    assert!(ov.flash[3] > 0.0 && ov.vignette.intensity > 0.0, "{ov:?}");
    assert!(r.ext_stats().overlay);
    assert!(
        frames.screen_overlays().is_empty(),
        "内置轨道不再用全屏网格模拟叠层"
    );
    rf.particles.clear();
    rf.cubes.truncate(frames.backdrop_cubes());
    rf.meshes.clear();
    let bare = r.render(&rf).unwrap();
    let veiled = r
        .render_ext(
            &rf,
            &ExtFrame {
                overlay: ov,
                ..ExtFrame::default()
            },
        )
        .unwrap();
    let against_bare = effect_metrics(&img, &bare, 2);
    let against_veiled = effect_metrics(&img, &veiled, 2);
    assert!(against_bare.ratio > 0.9, "{against_bare:?}");
    assert!(
        against_veiled.ratio < 0.3 && against_veiled.ratio > 0.005,
        "{against_veiled:?}"
    );
    // 不扣除叠加时，闪白把整屏都算成“特效”；扣除后只剩主体，分数来自主体本身。
    assert!(
        against_bare.weighted > 3.0 * against_veiled.weighted,
        "{against_bare:?} {against_veiled:?}"
    );
    assert!(cover_score(&against_veiled) > 0.0);
    frames.release(&mut r);

    if !has_ffmpeg() {
        return;
    }
    let out = tmp("cover-overlay");
    let mut s = Session::new(small_cfg(), Env::from_env());
    let (res, f) = s.render_work(prep(&example("stair-sigils")), &out);
    assert!(f.is_none(), "{res}");
    let c = &res["stats"]["cover"];
    let tick = c["tick"].as_f64().unwrap();
    // 闪白在 tick 44 起攻（该刻 alpha 仍为 0），45..53 期间可见。
    assert!(!(tick > 44.0 && tick < 53.0), "封面落在闪白期间：{c}");
    assert!(c["effectPixelRatio"].as_f64().unwrap() < 0.3, "{c}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn dependency_changes_are_new_versions_and_batches_do_not_leak() {
    if gpu(16, 16).is_none() || !has_ffmpeg() {
        eprintln!("SKIP: 需要 GPU 与 ffmpeg");
        return;
    }
    let dir = tmp("deps");
    let fx = dir.join("bands.fx.json");
    std::fs::copy(root().join("examples/layers/light-bands.fx.json"), &fx).unwrap();
    let scene = scene_with(
        &dir,
        "bands.json",
        60,
        json!([{ "kind": "spatial-fx", "id": "bands", "scene": "bands.fx.json" }]),
    );
    let out = dir.join("out");
    let mut s = Session::new(small_cfg(), Env::from_env());
    let (res, f) = s.render_work(prep(&scene), &out);
    assert!(f.is_none(), "{res}");
    let report = read_json(&out.join("bands/report.json"));
    assert_eq!(report["dependencies"][0]["role"], "scene");
    assert_eq!(report["stats"]["layers"][0]["kind"], "spatial-fx");
    let first = std::fs::read(out.join("bands/report.json")).unwrap();
    // 场景与依赖都不变：允许重渲，报告逐字节一致。
    let (_, f) = s.render_work(prep(&scene), &out);
    assert!(f.is_none());
    assert_eq!(std::fs::read(out.join("bands/report.json")).unwrap(), first);

    // 只改依赖文件：sceneSha256 不变，但 inputsSha256 变 → 版本冲突，旧版本不动。
    let text = std::fs::read_to_string(&fx)
        .unwrap()
        .replace("\"degPerTick\": 16", "\"degPerTick\": 20");
    std::fs::write(&fx, text).unwrap();
    let (res, f) = s.render_work(prep(&scene), &out);
    assert_eq!(f.unwrap().first_code(), "version_conflict", "{res}");
    assert_eq!(std::fs::read(out.join("bands/report.json")).unwrap(), first);
    let mut cfg = small_cfg();
    cfg.replace = true;
    let (_, f) = Session::new(cfg, Env::from_env()).render_work(prep(&scene), &out);
    assert!(f.is_none());
    let second = read_json(&out.join("bands/report.json"));
    assert_eq!(second["sceneSha256"], report["sceneSha256"]);
    assert_ne!(second["inputsSha256"], report["inputsSha256"]);

    // 同一会话先渲别的分层作品再渲涟漪，与单独渲涟漪逐帧一致（GPU 资源与缓存不串）。
    let mut a = Session::new(small_cfg(), Env::from_env());
    let (_, f) = a.render_work(prep(&example("prism-ward")), &dir.join("a"));
    assert!(f.is_none());
    let (ra, f) = a.render_work(prep(&example("crystal-ripple")), &dir.join("a"));
    assert!(f.is_none());
    let (rb, f) = Session::new(small_cfg(), Env::from_env())
        .render_work(prep(&example("crystal-ripple")), &dir.join("b"));
    assert!(f.is_none());
    assert_eq!(ra["stats"]["frameDigest"], rb["stats"]["frameDigest"]);
    assert_eq!(
        ra["stats"]["cover"]["sha256"],
        rb["stats"]["cover"]["sha256"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vanilla_track_prefers_the_declared_author_sequence() {
    let dir = tmp("particle-source");
    let pack = dir.join("assets-pack");
    let definitions = pack.join("assets/minecraft/particles");
    let textures = pack.join("assets/test/textures/particle");
    std::fs::create_dir_all(&definitions).unwrap();
    std::fs::create_dir_all(&textures).unwrap();
    std::fs::write(
        definitions.join("dust.json"),
        r#"{"textures":["test:ink"]}"#,
    )
    .unwrap();
    std::fs::write(
        textures.join("ink.png"),
        studio_item_fx::texture::encode_png(1, 1, &[45, 70, 95, 255]),
    )
    .unwrap();
    std::fs::write(
        dir.join("events.json"),
        json!({
            "format":"studio-fx-vanilla-particles","formatVersion":1,
            "events":[{"particle":"dust","tick":0,"position":[0,1,0]}]
        })
        .to_string(),
    )
    .unwrap();
    let path = scene_with(
        &dir,
        "author.json",
        30,
        json!([
            {"kind":"vanilla-particles","id":"p","pack":"assets-pack","events":"events.json"}
        ]),
    );
    let scene = load(&path).unwrap();
    assert_eq!(scene.deps.len(), 2);
    assert!(scene.layers[0].particles_only());
    let report = scene.layers[0].report();
    assert!(
        report.to_string().contains("\"packagedKinds\":1"),
        "{report}"
    );
    std::fs::write(
        definitions.join("dust.json"),
        r#"{"textures":["test:../ink"]}"#,
    )
    .unwrap();
    assert_eq!(
        load(&path).err().unwrap().first_code(),
        "layer_resource_invalid"
    );
}
