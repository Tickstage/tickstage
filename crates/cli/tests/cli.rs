//! studio-cli 集成测试：真实 GPU 像素断言 + 作品目录契约 + 批量隔离。
//! 没有 GPU 适配器（或 ffmpeg）时打印 SKIP 并跳过相关断言。
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use studio_cli::adapter::{coverage, AdaptOptions, FrameLayer, SceneFrames};
use studio_cli::diag::Failure;
use studio_cli::input::{prepare, BuildArgs, Env, InputSpec, Prepared};
use studio_cli::work::{RenderConfig, Session};
use studio_core::{parse_scene, Frame as CoreFrame, Scene};
use studio_render::{Cube, Frame as RenderFrame, Image, Renderer, RendererConfig};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("studio-cli-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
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

fn has(tool: &str) -> bool {
    Command::new(tool)
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// 俯视相机：屏幕右 = +X，屏幕上 ≈ −Z；200×200 时约 14 px/格。
fn top_down_scene() -> Value {
    json!({
        "version": 1, "id": "pixel-test", "seed": 1, "durationTicks": 40,
        "camera": { "eye": [0, 20.5, 0.5], "target": [0, 0.5, 0], "fov": 40 },
        "environment": { "sky": [0, 0, 0], "ground": [0, 0, 0] },
        "blocks": [ { "position": [-3, 3, 3], "size": [2, 1, 2], "color": [0, 0, 1] } ],
        "emitters": [
            { "kind": "ring", "start": 0, "end": 20, "position": [-3, 1, 0], "color": [0, 1, 0],
              "count": 1, "radius": 0, "speed": 0, "lifetime": 40, "size": 1.5, "gravity": 0, "collide": false },
            { "kind": "ring", "start": 0, "end": 20, "position": [-3, 1, 3], "color": [0, 1, 0],
              "count": 1, "radius": 0, "speed": 0, "lifetime": 40, "size": 1.5, "gravity": 0, "collide": false }
        ],
        "displays": [ { "id": "bar", "color": [1, 0, 0], "size": [6, 1, 1],
            "keyframes": [ { "tick": 0, "translation": [2, 0.5, 0], "rotation": [0, 45, 0] } ] } ]
    })
}

fn scene_of(v: &Value) -> Scene {
    parse_scene(&v.to_string()).expect("valid scene").scene
}

fn render_at(r: &mut Renderer, scene: Scene, opts: AdaptOptions, tick: f64) -> Image {
    let mut f = SceneFrames::new(scene, opts);
    let mut rf = RenderFrame::default();
    f.frame_at(tick, &mut rf).unwrap();
    r.render(&rf).unwrap()
}

fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
    img.pixel(x, y).unwrap()
}

#[test]
fn display_transform_particle_color_and_occlusion() {
    let Some(mut r) = gpu(200, 200) else { return };
    let img = render_at(
        &mut r,
        scene_of(&top_down_scene()),
        AdaptOptions::default(),
        10.0,
    );
    // 展示体：绕 Y 转 +45°，局部 +X 端落在世界 (+x, −z) → 屏幕右上；右下应为背景。
    let cx = 100 + 28;
    let up_right = px(&img, cx + 20, 100 - 20);
    let down_right = px(&img, cx + 20, 100 + 20);
    assert!(
        up_right[0] > 150 && up_right[1] < 60 && up_right[2] < 60,
        "右上应为红色展示体: {up_right:?}"
    );
    assert!(down_right[0] < 40, "右下应为背景: {down_right:?}");
    // 粒子：(-3,1,0) 可见且为纯绿（sRGB 值直出，不受光照）。
    let p = px(&img, 100 - 42, 100);
    assert!(p[1] > 230 && p[0] < 20 && p[2] < 20, "粒子应为绿色: {p:?}");
    // 被 (-3,3,3) 的蓝色方块从上方遮住的粒子不可见。
    let hidden = px(&img, 100 - 42, 100 + 42);
    assert!(
        hidden[2] > 150 && hidden[1] < 60,
        "被遮挡处应为蓝色方块: {hidden:?}"
    );

    let no_p = render_at(
        &mut r,
        scene_of(&top_down_scene()),
        AdaptOptions {
            particles: false,
            ..Default::default()
        },
        10.0,
    );
    assert!(
        px(&no_p, 100 - 42, 100)[1] < 40,
        "--no-particles 时不应画粒子"
    );
}

#[test]
fn camera_and_time_follow_core() {
    let mut v = top_down_scene();
    // 相机关键帧：tick 0 正上方，tick 40 平移 +4 格 → 场景整体在屏幕上左移约 56 px。
    v["camera"]["keyframes"] = json!([
        { "tick": 0, "eye": [0, 20.5, 0.5], "target": [0, 0.5, 0], "fov": 40 },
        { "tick": 40, "eye": [4, 20.5, 0.5], "target": [4, 0.5, 0], "fov": 40 }
    ]);
    let scene = scene_of(&v);
    let mut f = SceneFrames::new(scene.clone(), AdaptOptions::default());
    let mut rf = RenderFrame::default();
    let info = f.frame_at(20.0, &mut rf).unwrap();
    assert_eq!(info.tick, 20.0);
    assert!((rf.camera.position[0] - 2.0).abs() < 1e-4);
    // 与 core 直接采样一致：粒子数、位置。
    let mut sim = studio_core::Simulation::new(scene);
    let core = sim.frame_at(20.0).unwrap();
    assert_eq!(rf.particles.len(), core.particles.len());
    assert_eq!(rf.particles[0].position, core.particles[0].position);
    // 方块数 = 地面 + blocks + displays。
    assert_eq!(rf.cubes.len(), 1 + 1 + 1);
    let Some(mut r) = gpu(200, 200) else { return };
    let img = r.render(&rf).unwrap();
    let p = px(&img, 100 - 42 - 28, 100);
    assert!(p[1] > 230, "相机右移 2 格后粒子应左移约 28 px: {p:?}");
}

struct TagLayer;
impl FrameLayer for TagLayer {
    fn name(&self) -> &str {
        "tag"
    }
    fn claims(&self) -> Vec<String> {
        vec!["models".into()]
    }
    fn contribute(
        &mut self,
        _: &Scene,
        _: &CoreFrame,
        out: &mut RenderFrame,
    ) -> Result<(), String> {
        out.cubes.push(Cube::centered([0.0, 9.0, 0.0], [1.0; 3]));
        Ok(())
    }
}

#[test]
fn coverage_reports_unrendered_and_layers_claim() {
    let mut v = top_down_scene();
    v["models"] = json!([{ "id": "m" }]);
    v["x-itemfx"] = json!({ "item": "sword" });
    v["emitters"][0]["x-trail"] = json!(true);
    let parsed = parse_scene(&v.to_string()).unwrap();
    let opts = AdaptOptions {
        particles: false,
        ..Default::default()
    };
    let codes = |claims: &[String]| -> Vec<(String, String)> {
        coverage(&v, &parsed.warnings, claims, &parsed.scene, &opts)
            .into_iter()
            .map(|n| (n.code, n.path))
            .collect()
    };
    let all = codes(&[]);
    assert!(
        all.contains(&("unrendered_field".into(), "models".into())),
        "{all:?}"
    );
    assert!(all.contains(&("unrendered_extension".into(), "x-itemfx".into())));
    assert!(all.contains(&("unrendered_extension".into(), "emitters[0].x-trail".into())));
    assert!(all.contains(&("particles_disabled".into(), "emitters".into())));

    let mut f = SceneFrames::new(parsed.scene.clone(), opts);
    f.add_layer(Box::new(TagLayer));
    let claimed = codes(&f.claims());
    assert!(
        !claimed.iter().any(|(_, p)| p == "models"),
        "层认领后不再报: {claimed:?}"
    );
    let mut rf = RenderFrame::default();
    f.frame_at(5.0, &mut rf).unwrap();
    assert_eq!(
        rf.cubes.last().unwrap().from,
        [-0.5, 8.5, -0.5],
        "层贡献的几何追加到帧末尾"
    );
}

fn small_cfg() -> RenderConfig {
    RenderConfig {
        width: 160,
        height: 96,
        fps: 10,
        msaa: 1,
        strip_count: 3,
        ..Default::default()
    }
}

fn write_scene(dir: &Path, name: &str, v: &Value) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, serde_json::to_string_pretty(v).unwrap()).unwrap();
    p
}

fn prep(path: &Path) -> Result<Prepared, Failure> {
    prepare(
        &InputSpec::new(path.to_string_lossy(), BuildArgs::default()),
        &Env::from_env(),
    )
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

#[test]
fn work_directory_contract_conflicts_and_reproducibility() {
    if gpu(16, 16).is_none() || !has("ffmpeg") {
        eprintln!("SKIP: 需要 GPU 与 ffmpeg");
        return;
    }
    let dir = tmp("work");
    let mut v = top_down_scene();
    v["meta"] = json!({ "title": "像素测试" });
    let scene = write_scene(&dir, "a.json", &v);
    let out = dir.join("works");
    let mut s = Session::new(small_cfg(), Env::from_env());

    let (res, f) = s.render_work(prep(&scene), &out);
    assert!(f.is_none(), "{res}");
    let wd = out.join("pixel-test");
    for f in [
        "preview.mp4",
        "cover.png",
        "filmstrip.png",
        "scene.json",
        "report.json",
    ] {
        assert!(wd.join(f).is_file(), "缺少 {f}");
    }
    assert_eq!(
        std::fs::read(wd.join("scene.json")).unwrap(),
        std::fs::read(&scene).unwrap(),
        "scene.json 原样拷贝"
    );
    let r = read_json(&wd.join("report.json"));
    for k in [
        "version",
        "id",
        "title",
        "seed",
        "fps",
        "width",
        "height",
        "durationTicks",
        "sceneSha256",
        "artifacts",
        "warnings",
        "status",
        "stats",
    ] {
        assert!(r.get(k).is_some(), "report 缺少 {k}");
    }
    assert_eq!(r["version"], 1);
    assert_eq!(r["title"], "像素测试");
    assert_eq!(r["status"], "preview");
    assert_eq!(r["durationTicks"], 40);
    assert_eq!(r["stats"]["frames"], 40 * 10 / 20 + 1);
    assert_eq!(r["stats"]["blankFrames"], 0);
    for (k, f) in r["artifacts"].as_object().unwrap() {
        assert!(wd.join(f.as_str().unwrap()).is_file(), "artifact {k}");
    }
    let strip = Image::load_png(wd.join("filmstrip.png")).unwrap();
    assert_eq!(strip.height, 48 + 8);
    assert!(
        !out.read_dir()
            .unwrap()
            .any(|e| e.unwrap().file_name().to_string_lossy().starts_with('.')),
        "不残留临时目录"
    );

    if has("ffprobe") {
        let o = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-count_frames",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=nb_read_frames,width,height",
                "-of",
                "csv=p=0",
            ])
            .arg(wd.join("preview.mp4"))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "160,96,21");
    }

    // 同一输入再渲染：report 逐字节一致（PNG 与帧摘要都在 report 里）。
    let before = std::fs::read(wd.join("report.json")).unwrap();
    let (_, f) = s.render_work(prep(&scene), &out);
    assert!(f.is_none());
    assert_eq!(
        before,
        std::fs::read(wd.join("report.json")).unwrap(),
        "两次渲染 report 应一致"
    );

    // 同一场景换渲染设置（如 --no-particles）也不能静默覆盖成片。
    let mut s2 = Session::new(
        RenderConfig {
            adapt: AdaptOptions {
                particles: false,
                ..Default::default()
            },
            ..small_cfg()
        },
        Env::from_env(),
    );
    let (res, f) = s2.render_work(prep(&scene), &out);
    assert_eq!(
        f.map(|f| f.first_code()),
        Some("version_conflict".into()),
        "{res}"
    );
    assert_eq!(before, std::fs::read(wd.join("report.json")).unwrap());

    // 同 id 不同内容：拒绝覆盖，原版本不动。
    v["seed"] = json!(2);
    let scene_b = write_scene(&dir, "b.json", &v);
    let (res, f) = s.render_work(prep(&scene_b), &out);
    assert_eq!(
        f.as_ref().map(|f| f.first_code()),
        Some("version_conflict".into()),
        "{res}"
    );
    assert_eq!(before, std::fs::read(wd.join("report.json")).unwrap());

    // 同 id 的失败（strict 下有警告）不覆盖已有成功版本。
    v["x-unrendered"] = json!(1);
    let scene_c = write_scene(&dir, "c.json", &v);
    s.cfg.strict = true;
    s.cfg.replace = true;
    let (_, f) = s.render_work(prep(&scene_c), &out);
    assert_eq!(f.map(|f| f.first_code()), Some("strict_warnings".into()));
    assert_eq!(read_json(&wd.join("report.json"))["status"], "preview");

    // --replace 用新内容覆盖。
    s.cfg.strict = false;
    let (_, f) = s.render_work(prep(&scene_b), &out);
    assert!(f.is_none());
    assert_eq!(read_json(&wd.join("report.json"))["seed"], 2);

    // 没有旧版本时，失败留下 status: failed 的报告且没有媒体文件。
    let mut bad = top_down_scene();
    bad["id"] = json!("bad-one");
    bad["emitters"][0]["lifetime"] = json!(0);
    let scene_bad = write_scene(&dir, "bad.json", &bad);
    let (res, f) = s.render_work(prep(&scene_bad), &out);
    assert_eq!(f.map(|f| f.exit), Some(1), "{res}");
    let fr = read_json(&out.join("bad-one/report.json"));
    assert_eq!(fr["status"], "failed");
    assert_eq!(fr["error"]["errors"][0]["code"], "out_of_range");
    assert!(!out.join("bad-one/preview.mp4").exists());
    assert!(out.join("bad-one/scene.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unsafe_ids_are_rejected() {
    let dir = tmp("ids");
    let mut v = top_down_scene();
    v["id"] = json!("..");
    let p = write_scene(&dir, "dots.json", &v);
    let f = prep(&p).unwrap_err();
    assert_eq!(f.first_code(), "unsafe_id");
    let _ = std::fs::remove_dir_all(&dir);
}

fn studio(args: &[&str]) -> (Value, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_studio"))
        .args(args)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| {
        panic!(
            "stdout 不是 JSON: {}\n{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    });
    (v, o.status.code().unwrap_or(-1))
}

#[test]
fn binary_usage_validate_and_batch_isolation() {
    let (v, code) = studio(&["render"]);
    assert_eq!((code, v["stage"].as_str()), (2, Some("usage")));
    let (_, code) = studio(&["render", "x.json", "--bogus"]);
    assert_eq!(code, 2);

    let dir = tmp("batch");
    let good = write_scene(&dir, "good.json", &top_down_scene());
    let mut bad = top_down_scene();
    bad["id"] = json!("broken");
    bad["durationTicks"] = json!(0);
    write_scene(&dir, "bad.json", &bad);
    let (v, code) = studio(&["validate", good.to_str().unwrap()]);
    assert_eq!((code, v["ok"].as_bool()), (0, Some(true)));
    let (v, code) = studio(&["validate", dir.join("bad.json").to_str().unwrap()]);
    assert_eq!((code, v["stage"].as_str()), (1, Some("core")));
    assert_eq!(v["errors"][0]["path"], "durationTicks");

    if gpu(16, 16).is_none() || !has("ffmpeg") {
        eprintln!("SKIP: 需要 GPU 与 ffmpeg");
        return;
    }
    std::fs::write(
        dir.join("jobs.txt"),
        "# 注释\nbad.json\ngood.json\nmissing.json\n",
    )
    .unwrap();
    let out = dir.join("out");
    let (v, code) = studio(&[
        "batch",
        dir.join("jobs.txt").to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--size",
        "96x64",
        "--fps",
        "5",
        "--msaa",
        "1",
        "--strip-count",
        "2",
    ]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(
        (v["total"].as_u64(), v["failed"].as_u64()),
        (Some(3), Some(2))
    );
    let jobs = v["jobs"].as_array().unwrap();
    assert!(jobs[0]["label"].as_str().unwrap().ends_with("jobs.txt:2"));
    assert_eq!(jobs[0]["stage"], "core");
    assert_eq!(jobs[1]["status"], "preview");
    assert_eq!(jobs[2]["stage"], "input");
    assert_eq!(
        read_json(&out.join("pixel-test/report.json"))["status"],
        "preview"
    );
    assert_eq!(
        read_json(&out.join("broken/report.json"))["status"],
        "failed"
    );

    // SDK batch manifest：正常 / sha 不符 / ok:false 三类条目。
    let good_sha = studio_cli::imaging::sha256_hex(&std::fs::read(&good).unwrap());
    let mut tampered = top_down_scene();
    tampered["id"] = json!("tampered");
    write_scene(&dir, "tampered.json", &tampered);
    let manifest = json!({ "sdkVersion": "0.1.0", "total": 3, "failed": 1, "scenes": [
        { "ok": true, "sceneId": "pixel-test", "effect": "e", "variant": "default", "seed": 1, "sha256": good_sha, "out": "good.json" },
        { "ok": true, "sceneId": "tampered", "sha256": "00".repeat(32), "out": "tampered.json" },
        { "ok": false, "sceneId": "sdk-fail.default.1", "title": "失败作品", "seed": 1,
          "errors": [{ "code": "script_error", "message": "boom", "source": "x.ts:3:1" }] }
    ]});
    std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    let out2 = dir.join("out2");
    let (v, code) = studio(&[
        "batch",
        dir.join("manifest.json").to_str().unwrap(),
        "--out",
        out2.to_str().unwrap(),
        "--size",
        "96x64",
        "--fps",
        "5",
        "--msaa",
        "1",
        "--strip-count",
        "2",
    ]);
    assert_eq!(code, 1, "{v}");
    let jobs = v["jobs"].as_array().unwrap();
    assert_eq!(jobs[0]["status"], "preview");
    assert!(jobs[1]["label"]
        .as_str()
        .unwrap()
        .ends_with("manifest.json#scenes[1]"));
    assert_eq!(jobs[1]["errors"][0]["code"], "manifest_mismatch");
    assert_eq!(jobs[2]["errors"][0]["code"], "script_error");
    assert_eq!(
        jobs[2]["errors"][0]["source"], "x.ts:3:1",
        "SDK 错误原样透传"
    );
    let r = read_json(&out2.join("pixel-test/report.json"));
    assert_eq!(r["source"]["manifest"]["effect"], "e");
    assert_eq!(
        read_json(&out2.join("tampered/report.json"))["status"],
        "failed"
    );
    let fr = read_json(&out2.join("sdk-fail.default.1/report.json"));
    assert_eq!(
        (fr["status"].as_str(), fr["title"].as_str()),
        (Some("failed"), Some("失败作品"))
    );
    assert_eq!(fr["artifacts"], json!({}));
    assert!(fr["sceneSha256"].is_null());
    let _ = std::fs::remove_dir_all(&dir);
}
