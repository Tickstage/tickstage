//! 渲染溯源（report.render.provenance）与「新渲染程序改画面后不得无声覆盖旧版本」的测试。
//! 解析与漂移判定不需要 GPU；出片部分无 GPU / ffmpeg 时打印 SKIP。
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use studio_cli::diag::Failure;
use studio_cli::imaging::sha256_hex;
use studio_cli::input::{prepare, BuildArgs, Env, InputSpec, Prepared};
use studio_cli::work::provenance::{drift, parse_ffmpeg_version, program};
use studio_cli::timespec::TimeSpec;
use studio_cli::work::{CoverSpec, RenderConfig, Session};
use studio_render::{Renderer, RendererConfig};

fn example(name: &str) -> PathBuf {
    Env::from_env()
        .root
        .join(format!("examples/layers/{name}.json"))
}

fn prep(path: &Path) -> Result<Prepared, Failure> {
    prepare(
        &InputSpec::new(path.to_string_lossy(), BuildArgs::default()),
        &Env::from_env(),
    )
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "studio-provenance-test-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ready() -> bool {
    let gpu = Renderer::new(RendererConfig {
        width: 16,
        height: 16,
        msaa_samples: 1,
        ..Default::default()
    })
    .is_ok();
    let ffmpeg = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !(gpu && ffmpeg) {
        eprintln!("SKIP: 需要 GPU 与 ffmpeg");
    }
    gpu && ffmpeg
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

fn strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(m) => m.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

#[test]
fn program_fingerprint_is_sha256_of_running_binary() {
    let p = program();
    let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    assert_eq!(p["sha256"], json!(sha256_hex(&exe)));
    assert_eq!(p["package"], "studio-cli");
    assert!(p.get("unavailable").is_none());
}

#[test]
fn ffmpeg_version_parsing_drops_paths() {
    let text = "ffmpeg version 7.1.1 Copyright (c) 2000-2025 the FFmpeg developers\n\
                built with Apple clang version 17.0.0\n\
                configuration: --prefix=/opt/homebrew/Cellar/ffmpeg/7.1.1 --enable-videotoolbox\n\
                libavutil      59. 39.100 / 59. 39.100\n\
                libavcodec     61. 19.101 / 61. 19.101\n";
    assert_eq!(
        parse_ffmpeg_version(text),
        (Some("7.1.1".into()), Some("61.19.101".into()))
    );
    let odd = "ffmpeg version /usr/local/bin/x Copyright\n";
    assert_eq!(parse_ffmpeg_version(odd), (None, None));
    assert_eq!(parse_ffmpeg_version(""), (None, None));
}

fn rep(digest: &str, cover: &str, program: Option<&str>, adapter: &str) -> Value {
    let mut r = json!({
        "status": "preview",
        "stats": { "frameDigest": digest, "cover": { "sha256": cover }, "filmstrip": { "sha256": "s" } },
        "render": { "adapter": adapter },
    });
    if let Some(p) = program {
        r["render"]["provenance"] = json!({ "program": { "sha256": p }, "adapter": { "name": adapter } });
    }
    r
}

#[test]
fn drift_compares_pixels_and_explains_cause() {
    let new = rep("d174", "c", Some("bbb"), "GPU");
    // 画面一致：程序变了也允许（只是重编译）。
    assert!(drift(&rep("d174", "c", Some("aaa"), "GPU"), &new).is_none());
    assert!(drift(&rep("d174", "c", None, "GPU"), &new).is_none());
    // 只有封面 / 条带不同（--cover、--strip 等选项变化）：既有行为，允许覆盖。
    assert!(drift(&rep("d174", "other-cover", Some("bbb"), "GPU"), &new).is_none());

    // 旧报告（无指纹）画面不同：明确说明无法确认程序。
    let f = drift(&rep("e719", "c", None, "GPU"), &new).unwrap();
    assert_eq!(f.first_code(), "render_drift");
    let e = &f.errors[0];
    let msg = e["message"].as_str().unwrap();
    assert!(msg.contains("未记录渲染程序指纹"), "{msg}");
    assert!(msg.contains("e719") && msg.contains("d174"), "{msg}");
    assert_eq!(e["existing"]["frameDigest"], "e719");
    assert_eq!(e["existing"]["programSha256"], Value::Null);
    assert_eq!(e["rendered"]["programSha256"], "bbb");
    assert_eq!(e["changed"], json!(["frameDigest"]));
    assert!(e["hint"].as_str().unwrap().contains("--replace"));

    // 程序不同且画面不同。
    let f = drift(&rep("e719", "x", Some("aaa"), "GPU"), &new).unwrap();
    let msg = f.errors[0]["message"].as_str().unwrap();
    assert!(msg.contains("渲染程序已变"), "{msg}");
    assert_eq!(f.errors[0]["changed"], json!(["frameDigest", "cover"]));

    // 程序相同、画面不同：指向适配器 / 不确定性。
    let f = drift(&rep("e719", "c", Some("bbb"), "Other GPU"), &new).unwrap();
    let msg = f.errors[0]["message"].as_str().unwrap();
    assert!(msg.contains("适配器") && msg.contains("Other GPU"), "{msg}");

    // 旧报告没有任何画面摘要：无法确认，按不同处理。
    let bare = json!({ "status": "preview", "stats": {}, "render": {} });
    let f = drift(&bare, &new).unwrap();
    assert!(f.errors[0]["message"]
        .as_str()
        .unwrap()
        .contains("没有逐帧摘要"));
}

#[test]
fn reports_record_provenance_and_block_silent_pixel_overwrite() {
    if !ready() {
        return;
    }
    let dir = tmp("work");
    let scene = example("prism-ward");
    let out = dir.join("out");
    let report_path = out.join("layers-prism-ward/report.json");

    let (res, f) = Session::new(small_cfg(), Env::from_env()).render_work(prep(&scene), &out);
    assert!(f.is_none(), "{res}");
    let first = std::fs::read(&report_path).unwrap();
    let report: Value = serde_json::from_slice(&first).unwrap();
    let pv = &report["render"]["provenance"];
    assert_eq!(pv["format"], 1);
    assert_eq!(pv["program"], *program());
    assert_eq!(pv["program"]["sha256"].as_str().unwrap().len(), 64);
    assert!(pv["adapter"]["name"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(pv["adapter"]["backend"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(pv["encoder"]["codec"], report["stats"]["video"]["codec"]);
    assert_eq!(pv["encoder"]["requested"], "auto");
    assert!(pv["encoder"]["ffmpeg"].is_string());
    assert_eq!(res["provenance"], *pv, "stdout 结果（batch 汇总）带同一份溯源");
    // 既有字段语义不变。
    assert_eq!(report["render"]["adapter"], pv["adapter"]["name"]);
    assert_eq!(report["render"]["tool"], "studio-cli 0.1.0");
    // 溯源字段不含本机路径或用户目录（适配器名在 GL 后端可能带 `/`，只查程序与编码器段）。
    let mut ss = Vec::new();
    strings(&pv["program"], &mut ss);
    strings(&pv["encoder"], &mut ss);
    for s in &ss {
        assert!(!s.contains('/') && !s.contains('\\'), "疑似路径: {s}");
    }
    let mut all = Vec::new();
    strings(pv, &mut all);
    let home = std::env::var("HOME").unwrap_or_default();
    for s in &all {
        assert!(home.len() < 2 || !s.contains(&home), "含用户目录: {s}");
    }

    // 同一二进制同输入：另起会话重渲，报告逐字节一致（允许覆盖）。
    let (res, f) = Session::new(small_cfg(), Env::from_env()).render_work(prep(&scene), &out);
    assert!(f.is_none(), "{res}");
    assert_eq!(std::fs::read(&report_path).unwrap(), first);

    // 模拟旧程序产物：旧报告无溯源字段、画面摘要不同 → 拒绝换入，旧版本逐字节不动、不留临时目录。
    let mut legacy = report.clone();
    legacy["render"].as_object_mut().unwrap().remove("provenance");
    legacy["stats"]["frameDigest"] = json!("e719cdb1d4e5cb4751e06ee58fbe0bdb2e6987477950b5ecf6dd53118b45ca8a");
    let legacy_bytes = serde_json::to_vec_pretty(&legacy).unwrap();
    std::fs::write(&report_path, &legacy_bytes).unwrap();
    let preview_before = std::fs::read(out.join("layers-prism-ward/preview.mp4")).unwrap();
    let (res, f) = Session::new(small_cfg(), Env::from_env()).render_work(prep(&scene), &out);
    let f = f.expect("画面变化必须拒绝");
    assert_eq!(f.first_code(), "render_drift", "{res}");
    let msg = f.errors[0]["message"].as_str().unwrap();
    assert!(msg.contains("未记录渲染程序指纹") && msg.contains("e719cdb1d4e5"), "{msg}");
    assert_eq!(f.errors[0]["rendered"]["programSha256"], pv["program"]["sha256"]);
    assert_eq!(std::fs::read(&report_path).unwrap(), legacy_bytes);
    assert_eq!(
        std::fs::read(out.join("layers-prism-ward/preview.mp4")).unwrap(),
        preview_before
    );
    let leftovers: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "残留临时目录 {leftovers:?}");

    // 同样的旧产物，指纹存在但不同：诊断指出程序已变。
    let mut older = report.clone();
    older["render"]["provenance"]["program"]["sha256"] = json!("0".repeat(64));
    older["stats"]["frameDigest"] = json!("e719");
    std::fs::write(&report_path, serde_json::to_vec_pretty(&older).unwrap()).unwrap();
    let (_, f) = Session::new(small_cfg(), Env::from_env()).render_work(prep(&scene), &out);
    let f = f.unwrap();
    assert_eq!(f.first_code(), "render_drift");
    assert!(f.errors[0]["message"].as_str().unwrap().contains("渲染程序已变"));

    // 旧报告无溯源字段但画面一致（同一画面的旧作品）：照常允许重渲。
    let mut same = report.clone();
    same["render"].as_object_mut().unwrap().remove("provenance");
    std::fs::write(&report_path, serde_json::to_vec_pretty(&same).unwrap()).unwrap();
    let (res, f) = Session::new(small_cfg(), Env::from_env()).render_work(prep(&scene), &out);
    assert!(f.is_none(), "{res}");
    assert_eq!(std::fs::read(&report_path).unwrap(), first);

    // 同一程序只改封面选项：逐帧摘要不变，按既有行为直接覆盖。
    let mut cfg = small_cfg();
    cfg.cover = CoverSpec::At(TimeSpec::parse("50%").unwrap());
    let (res, f) = Session::new(cfg, Env::from_env()).render_work(prep(&scene), &out);
    assert!(f.is_none(), "{res}");
    let recovered = read_json(&report_path);
    assert_eq!(recovered["stats"]["cover"]["selection"], "explicit");
    assert_eq!(recovered["stats"]["frameDigest"], report["stats"]["frameDigest"]);

    // --replace 显式覆盖。
    std::fs::write(&report_path, &legacy_bytes).unwrap();
    let mut cfg = small_cfg();
    cfg.replace = true;
    let (res, f) = Session::new(cfg, Env::from_env()).render_work(prep(&scene), &out);
    assert!(f.is_none(), "{res}");
    assert_eq!(std::fs::read(&report_path).unwrap(), first);

    let _ = std::fs::remove_dir_all(&dir);
}
