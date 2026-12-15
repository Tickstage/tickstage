//! 便携重放包：带依赖的合奏样例复制到全新位置、删掉源资源后仍能校验与重放（帧摘要一致），
//! 篡改 / 缺件 / 越界 / 符号链接有机器可读诊断，普通单文件场景、批量与版本冲突不退化。
//! 没有 GPU 或 ffmpeg 时跳过出图部分（校验与打包部分不需要 GPU）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use studio_cli::imaging::sha256_hex;
use studio_cli::input::Env;
use studio_render::{Renderer, RendererConfig};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("studio-portable-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn gpu_and_ffmpeg() -> bool {
    let gpu = Renderer::new(RendererConfig {
        width: 16,
        height: 16,
        msaa_samples: 1,
        ..Default::default()
    })
    .is_ok();
    let ff = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !(gpu && ff) {
        eprintln!("SKIP: 需要 GPU 与 ffmpeg");
    }
    gpu && ff
}

/// 以 `root` 为 STUDIO_ROOT、`cwd` 为工作目录运行二进制。
fn studio_in(root: &Path, cwd: &Path, args: &[&str]) -> (Value, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_studio"))
        .args(args)
        .env("STUDIO_ROOT", root)
        .current_dir(cwd)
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

fn studio(root: &Path, args: &[&str]) -> (Value, i32) {
    studio_in(root, root, args)
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), &t).unwrap();
        }
    }
}

/// 把合奏样例需要的四个目录复制成一个独立“源仓库”。
fn source_copy(dir: &Path) -> PathBuf {
    let repo = Env::from_env().root;
    let src = dir.join("src");
    for d in ["layers", "models", "item-fx", "choreography"] {
        copy_dir(
            &repo.join("examples").join(d),
            &src.join("examples").join(d),
        );
    }
    src
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

fn codes(v: &Value) -> Vec<String> {
    v["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["code"].as_str().map(str::to_string))
        .collect()
}

/// (layer, role) → sha256；用来比较“依赖内容”而与路径无关。
fn dep_digests(v: &Value) -> BTreeMap<String, String> {
    v["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                format!(
                    "{}.{}",
                    d["layer"].as_str().unwrap(),
                    d["role"].as_str().unwrap()
                ),
                d["sha256"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn all_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            all_files(&e.path(), out);
        } else {
            out.push(e.path());
        }
    }
}

const PNG: &[&str] = &["--size", "160x96", "--msaa", "1", "--at", "20,70,95,150"];
const SMALL: &[&str] = &[
    "--size",
    "96x64",
    "--fps",
    "5",
    "--msaa",
    "1",
    "--strip-count",
    "2",
];

fn png_digests(root: &Path, input: &Path, out: &Path) -> Vec<String> {
    let mut args = vec!["png", s(input)];
    args.extend_from_slice(PNG);
    args.extend(["--out", s(out)]);
    let (v, code) = studio(root, &args);
    assert_eq!(code, 0, "{v}");
    v["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["sha256"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn ensemble_package_replays_from_a_fresh_location() {
    let dir = tmp("fresh");
    let src = source_copy(&dir);
    let scene = src.join("examples/layers/ensemble.json");
    let original_bytes = std::fs::read(&scene).unwrap();

    let (orig, code) = studio(&src, &["validate", s(&scene), "--strict"]);
    assert_eq!(code, 0, "{orig}");
    let deps = dep_digests(&orig);
    assert_eq!(deps.len(), 9);

    let pkg = dir.join("pkg");
    let (v, code) = studio(&src, &["portable", s(&scene), "--out", s(&pkg)]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["references"], 9);
    assert_eq!(v["assets"], 8, "两条 item-fx 轨道共用的资源包只复制一份");
    assert_eq!(v["originSceneSha256"], json!(sha256_hex(&original_bytes)));
    assert_ne!(
        v["sceneSha256"], v["originSceneSha256"],
        "改写后的场景有自己的哈希"
    );
    assert_eq!(std::fs::read(&scene).unwrap(), original_bytes, "源场景不动");
    let m = read_json(&pkg.join("portable.json"));
    assert_eq!(
        std::fs::read(pkg.join("origin.scene.json")).unwrap(),
        original_bytes
    );
    for r in m["references"].as_array().unwrap() {
        assert_eq!(
            r["sha256"],
            json!(
                deps[&format!(
                    "{}.{}",
                    r["layer"].as_str().unwrap(),
                    r["role"].as_str().unwrap()
                )]
            )
        );
    }

    let gpu = gpu_and_ffmpeg();
    let before = gpu.then(|| png_digests(&src, &scene, &dir.join("png-a")));

    // 换到全新位置，删掉源资源副本与原包，仓库根指向空目录。
    let far = dir.join("elsewhere/deep/archive");
    copy_dir(&pkg, &far);
    std::fs::remove_dir_all(&src).unwrap();
    std::fs::remove_dir_all(&pkg).unwrap();
    let empty = dir.join("empty-root");
    std::fs::create_dir_all(&empty).unwrap();

    let (v, code) = studio_in(
        &empty,
        &dir.join("elsewhere"),
        &["validate", "deep/archive", "--strict"],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["input"]["kind"], "portable");
    assert_eq!(v["input"]["verified"], true);
    assert_eq!(dep_digests(&v), deps, "重放时每个依赖摘要与原始一致");
    assert_eq!(v["sceneSha256"], m["sceneSha256"]);
    let (v, code) = studio(&empty, &["validate", s(&far.join("scene.json"))]);
    assert_eq!((code, &v["input"]["kind"]), (0, &json!("portable")), "{v}");

    // 包内不含机器路径。
    let mut files = Vec::new();
    all_files(&far, &mut files);
    let needle = dir.to_string_lossy().into_owned();
    for f in &files {
        let text = String::from_utf8_lossy(&std::fs::read(f).unwrap()).into_owned();
        assert!(!text.contains(&needle), "{} 含有临时目录路径", f.display());
    }

    if let Some(before) = before {
        let after = png_digests(&empty, &far, &dir.join("png-b"));
        assert_eq!(before, after, "输入路径变化后帧摘要一致");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tamper_missing_and_reference_policy_diagnostics() {
    let dir = tmp("tamper");
    let src = source_copy(&dir);
    let scene = src.join("examples/layers/ensemble.json");
    let pkg = dir.join("pkg");
    let (v, code) = studio(&src, &["portable", s(&scene), "--out", s(&pkg)]);
    assert_eq!(code, 0, "{v}");
    let m = read_json(&pkg.join("portable.json"));
    let model = m["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["path"].as_str().unwrap().ends_with("prism_ward.bbmodel"))
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_string();
    let pack = m["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == "dir")
        .unwrap()
        .clone();

    let variant = |name: &str, f: &dyn Fn(&Path)| -> (Value, i32) {
        let d = dir.join(name);
        copy_dir(&pkg, &d);
        f(&d);
        studio(&src, &["validate", s(&d)])
    };
    let expect = |(v, code): (Value, i32), code_: &str| {
        assert_eq!(code, 1, "{v}");
        assert_eq!(v["stage"], "portable", "{v}");
        assert!(codes(&v).contains(&code_.to_string()), "缺少 {code_}: {v}");
        v
    };

    let v = expect(
        variant("flip", &|d| {
            let p = d.join(&model);
            let mut b = std::fs::read(&p).unwrap();
            b[100] ^= 1;
            std::fs::write(p, b).unwrap();
        }),
        "portable_tampered",
    );
    assert_eq!(v["errors"][0]["path"], json!(model));
    assert!(v["errors"][0]["expected"].is_string() && v["errors"][0]["actual"].is_string());

    let first = format!(
        "{}/{}",
        pack["path"].as_str().unwrap(),
        pack["files"][0]["path"].as_str().unwrap()
    );
    expect(
        variant("missing", &|d| {
            std::fs::remove_file(d.join(&first)).unwrap()
        }),
        "portable_missing",
    );
    expect(
        variant("missing-asset", &|d| {
            std::fs::remove_file(d.join(&model)).unwrap()
        }),
        "portable_missing",
    );
    expect(
        variant("extra", &|d| {
            std::fs::write(d.join("assets/notes.txt"), "x").unwrap()
        }),
        "portable_unexpected_file",
    );
    expect(
        variant("scene-edit", &|d| {
            let p = d.join("scene.json");
            let t = std::fs::read_to_string(&p)
                .unwrap()
                .replacen("160", "161", 1);
            std::fs::write(p, t).unwrap();
        }),
        "portable_scene_tampered",
    );
    // 同时改场景并重算清单哈希：仍不等于“原始场景 + 登记改写”，拒绝。
    expect(
        variant("scene-consistent", &|d| {
            let p = d.join("scene.json");
            let t = std::fs::read_to_string(&p)
                .unwrap()
                .replacen("160", "161", 1);
            std::fs::write(&p, &t).unwrap();
            let mp = d.join("portable.json");
            let mut m = read_json(&mp);
            m["sceneSha256"] = json!(sha256_hex(t.as_bytes()));
            std::fs::write(mp, m.to_string()).unwrap();
        }),
        "portable_scene_mismatch",
    );
    expect(
        variant("escape", &|d| {
            let mp = d.join("portable.json");
            let mut m = read_json(&mp);
            m["assets"][0]["path"] = json!("assets/../../outside.json");
            std::fs::write(mp, m.to_string()).unwrap();
        }),
        "portable_bad_path",
    );
    #[cfg(unix)]
    expect(
        variant("link", &|d| {
            let p = d.join(&model);
            std::fs::remove_file(&p).unwrap();
            std::os::unix::fs::symlink(src.join("examples/models/prism_ward.bbmodel"), &p).unwrap();
        }),
        "portable_symlink",
    );

    // 越出受控目录的引用：场景放在单独目录，引用其外的模型。
    let alone = dir.join("alone");
    let (lone, mut raw) = outside_scene(&src, &alone);
    let (v, code) = studio(&alone.join("scene"), &["validate", s(&lone)]);
    assert_eq!(code, 0, "场景本身合法: {v}");
    let (v, code) = studio(
        &alone.join("scene"),
        &["portable", s(&lone), "--out", s(&alone.join("p1"))],
    );
    assert_eq!(code, 1, "{v}");
    assert_eq!(codes(&v), ["portable_outside_root"]);
    assert!(!alone.join("p1").exists(), "失败不留半成品");
    let (v, code) = studio(
        &alone.join("scene"),
        &[
            "portable",
            s(&lone),
            "--out",
            s(&alone.join("p2")),
            "--asset-root",
            s(&alone.join("outside")),
        ],
    );
    assert_eq!(code, 0, "{v}");
    // 调用者工作目录（项目根）也是受控根：agent 在项目根调用、场景在 .studio-agent/scenes 下即是此情形。
    let (v, code) = studio_in(
        &alone.join("scene"),
        &alone,
        &["portable", s(&lone), "--out", s(&alone.join("p4"))],
    );
    assert_eq!(code, 0, "{v}");

    // 隐藏目录里的资源不打包。
    std::fs::create_dir_all(alone.join("scene/.private")).unwrap();
    std::fs::copy(
        alone.join("outside/ward.bbmodel"),
        alone.join("scene/.private/ward.bbmodel"),
    )
    .unwrap();
    raw["x-layers"][0]["model"] = json!(".private/ward.bbmodel");
    std::fs::write(&lone, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    let (v, code) = studio(
        &alone.join("scene"),
        &["portable", s(&lone), "--out", s(&alone.join("p3"))],
    );
    assert_eq!(
        (code, codes(&v)),
        (1, vec!["portable_hidden_path".to_string()]),
        "{v}"
    );

    // 资源包内的符号链接、输出落进依赖目录（循环）。
    #[cfg(unix)]
    {
        let packdir = src.join("examples/item-fx/crystal_ripple_pack");
        let (v, code) = studio(
            &src,
            &["portable", s(&scene), "--out", s(&packdir.join("inner"))],
        );
        assert_eq!(code, 1, "{v}");
        assert!(
            codes(&v).contains(&"portable_out_overlap".to_string()),
            "{v}"
        );
        std::os::unix::fs::symlink(packdir.join("pack.mcmeta"), packdir.join("zz-link.json"))
            .unwrap();
        let (v, code) = studio(
            &src,
            &["portable", s(&scene), "--out", s(&dir.join("p-link"))],
        );
        assert_eq!(code, 1, "{v}");
        assert!(codes(&v).contains(&"portable_symlink".to_string()), "{v}");
        std::fs::remove_file(packdir.join("zz-link.json")).unwrap();
    }

    // 已存在的输出：非便携包目录拒绝；便携包需 --replace。
    let (v, code) = studio(&src, &["portable", s(&scene), "--out", s(&alone)]);
    assert_eq!(
        (code, codes(&v)),
        (2, vec!["portable_out_exists".to_string()]),
        "{v}"
    );
    let (_, code) = studio(&src, &["portable", s(&scene), "--out", s(&pkg)]);
    assert_eq!(code, 2);
    let (v, code) = studio(
        &src,
        &["portable", s(&scene), "--out", s(&pkg), "--replace"],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        read_json(&pkg.join("portable.json")),
        m,
        "同一来源重打包结果相同"
    );
    // 对包再打包是不动点。
    let (v, code) = studio(&src, &["portable", s(&pkg), "--out", s(&dir.join("pkg2"))]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        std::fs::read(dir.join("pkg2/scene.json")).unwrap(),
        std::fs::read(pkg.join("scene.json")).unwrap()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 单独目录里的场景 `<dir>/scene/s.json`，模型引用场景目录之外的 `../outside/ward.bbmodel`。
fn outside_scene(src: &Path, dir: &Path) -> (PathBuf, Value) {
    std::fs::create_dir_all(dir.join("scene")).unwrap();
    std::fs::create_dir_all(dir.join("outside")).unwrap();
    std::fs::copy(
        src.join("examples/models/prism_ward.bbmodel"),
        dir.join("outside/ward.bbmodel"),
    )
    .unwrap();
    std::fs::copy(
        src.join("examples/models/prism_ward.events.json"),
        dir.join("scene/ward.events.json"),
    )
    .unwrap();
    let mut raw = read_json(&src.join("examples/layers/prism-ward.json"));
    raw["x-layers"][0]["model"] = json!("../outside/ward.bbmodel");
    raw["x-layers"][0]["director"]["events"] = json!("ward.events.json");
    let lone = dir.join("scene/s.json");
    std::fs::write(&lone, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    (lone, raw)
}

/// 模拟旧作品目录（没有 portable/）：只有原始 scene.json 与 report.json。
fn fake_old_work(src: &Path, work: &Path) -> Value {
    let scene = src.join("examples/layers/ensemble.json");
    let (v, code) = studio(src, &["validate", s(&scene)]);
    assert_eq!(code, 0);
    std::fs::create_dir_all(work).unwrap();
    let bytes = std::fs::read(&scene).unwrap();
    std::fs::write(work.join("scene.json"), &bytes).unwrap();
    let report = json!({
        "version": 1, "id": "layers-ensemble", "status": "preview",
        "sceneSha256": sha256_hex(&bytes), "inputsSha256": v["inputsSha256"],
        "dependencies": v["dependencies"],
        "source": { "kind": "scene", "ref": "examples/layers/ensemble.json" },
        "width": 96, "height": 64, "fps": 5, "render": { "msaa": 1, "particles": true, "particleBlend": "alpha" },
    });
    std::fs::write(work.join("report.json"), report.to_string()).unwrap();
    report
}

#[test]
fn old_work_dirs_are_located_bound_and_never_fall_back() {
    let dir = tmp("old");
    let src = source_copy(&dir);
    let work = dir.join("lib/layers-ensemble");
    fake_old_work(&src, &work);

    // 没有便携包：作品目录输入明确报错，不回退到原始路径。
    let (v, code) = studio(&src, &["validate", s(&work)]);
    assert_eq!(
        (code, codes(&v)),
        (1, vec!["portable_missing".to_string()]),
        "{v}"
    );
    // 显式给旧作品里的原 scene.json 也一样：不按作品目录解析 ../ 引用。
    let (v, code) = studio(&src, &["validate", s(&work.join("scene.json")), "--strict"]);
    assert_eq!(
        (code, codes(&v)),
        (1, vec!["portable_missing".to_string()]),
        "{v}"
    );

    let out = dir.join("archived");
    let (v, code) = studio(&src, &["portable", s(&work), "--out", s(&out)]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["input"]["kind"], "work");
    let m = read_json(&out.join("portable.json"));
    assert_eq!(
        m["replay"]["render"],
        json!([
            "render",
            "scene.json",
            "--size",
            "96x64",
            "--fps",
            "5",
            "--msaa",
            "1",
            "--particle-blend",
            "alpha"
        ])
    );
    assert!(m["origin"]["inputsSha256"].is_string());

    // 依赖在渲染后被改：与 report 登记的摘要不符。
    let ev = src.join("examples/models/prism_ward.events.json");
    let keep = std::fs::read(&ev).unwrap();
    let mut changed = keep.clone();
    changed.extend_from_slice(b"\n");
    std::fs::write(&ev, &changed).unwrap();
    let (v, code) = studio(
        &src,
        &["portable", s(&work), "--out", s(&dir.join("drift"))],
    );
    assert_eq!(code, 1, "{v}");
    assert_eq!(codes(&v), ["portable_dependency_drift"]);
    assert_eq!(v["errors"][0]["path"], "/x-layers/1/director/events");
    std::fs::write(&ev, &keep).unwrap();

    // 作品 scene.json 被改：拒绝。
    let w2 = dir.join("lib2/layers-ensemble");
    copy_dir(&work, &w2);
    std::fs::write(w2.join("scene.json"), b"{}").unwrap();
    let (v, code) = studio(&src, &["portable", s(&w2), "--out", s(&dir.join("t"))]);
    assert_eq!(
        (code, codes(&v)),
        (1, vec!["portable_scene_tampered".to_string()]),
        "{v}"
    );

    // 源位置变了：按 report.source 找不到时用 --base 指定。
    let moved = dir.join("moved");
    std::fs::rename(&src, &moved).unwrap();
    let (v, code) = studio(&moved, &["portable", s(&work), "--out", s(&dir.join("b0"))]);
    assert_eq!(code, 0, "STUDIO_ROOT 跟着移动，report.source 仍可定位: {v}");
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let (v, code) = studio(&empty, &["portable", s(&work), "--out", s(&dir.join("b1"))]);
    assert_eq!(
        (code, codes(&v)),
        (1, vec!["portable_source_unresolved".to_string()]),
        "{v}"
    );
    let (v, code) = studio(
        &empty,
        &[
            "portable",
            s(&work),
            "--out",
            s(&dir.join("b2")),
            "--base",
            s(&moved.join("examples/layers")),
            "--asset-root",
            s(&moved),
        ],
    );
    assert_eq!(code, 0, "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn render_attaches_package_and_plain_batch_conflict_unchanged() {
    if !gpu_and_ffmpeg() {
        return;
    }
    let dir = tmp("render");
    let src = source_copy(&dir);
    let scene = src.join("examples/layers/ensemble.json");
    let original = std::fs::read(&scene).unwrap();
    let lib = dir.join("lib");
    let mut args = vec!["render", s(&scene), "--out", s(&lib)];
    args.extend_from_slice(SMALL);
    let (v, code) = studio(&src, &args);
    assert_eq!(code, 0, "{v}");
    let work = lib.join("layers-ensemble");
    assert_eq!(
        v["portable"]["entry"],
        json!(work.join("portable/scene.json"))
    );
    let report = read_json(&work.join("report.json"));
    assert_eq!(
        report["sceneSha256"],
        json!(sha256_hex(&original)),
        "原 sceneSha256 不变"
    );
    assert_eq!(
        std::fs::read(work.join("scene.json")).unwrap(),
        original,
        "原 scene.json 字节不变"
    );
    assert_eq!(report["artifacts"]["scene"], "scene.json");
    let rp = &report["portable"];
    assert_eq!(
        (rp["status"].as_str(), rp["entry"].as_str()),
        (Some("ok"), Some("portable/scene.json"))
    );
    assert_ne!(rp["sceneSha256"], report["sceneSha256"]);
    assert_eq!(
        rp["manifestSha256"],
        json!(sha256_hex(
            &std::fs::read(work.join("portable/portable.json")).unwrap()
        ))
    );
    let frame_digest = report["stats"]["frameDigest"].clone();

    // 作品目录与其中的原 scene.json 都优先走便携包。
    let (v, code) = studio(&src, &["validate", s(&work), "--strict"]);
    assert_eq!((code, &v["input"]["kind"]), (0, &json!("portable")), "{v}");
    let (v, code) = studio(&src, &["validate", s(&work.join("scene.json")), "--strict"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["input"]["requested"], json!(work.join("scene.json")));

    // 整个作品目录换到别处，删掉源，空仓库根下重渲：帧摘要一致。
    let far = dir.join("far/layers-ensemble");
    copy_dir(&work, &far);
    std::fs::remove_dir_all(&src).unwrap();
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let lib2 = dir.join("lib2");
    let mut args = vec!["render", s(&far), "--out", s(&lib2)];
    args.extend_from_slice(SMALL);
    let (v, code) = studio(&empty, &args);
    assert_eq!(code, 0, "{v}");
    let r2 = read_json(&lib2.join("layers-ensemble/report.json"));
    assert_eq!(
        r2["stats"]["frameDigest"], frame_digest,
        "换位置重放逐像素一致"
    );
    assert_eq!(
        r2["portable"]["originSceneSha256"], report["sceneSha256"],
        "包链保留最初的原始场景"
    );
    assert_eq!(
        std::fs::read(lib2.join("layers-ensemble/portable/scene.json")).unwrap(),
        std::fs::read(far.join("portable/scene.json")).unwrap(),
        "重放作品的便携包与原包场景相同（不动点）"
    );

    // 版本冲突：把重放（场景哈希不同）渲到原作品库，拒绝且不动旧版本与旧包。
    let before = (
        std::fs::read(work.join("report.json")).unwrap(),
        std::fs::read(work.join("portable/portable.json")).unwrap(),
    );
    let mut args = vec!["render", s(&far), "--out", s(&lib)];
    args.extend_from_slice(SMALL);
    let (v, code) = studio(&empty, &args);
    assert_eq!(code, 2, "{v}");
    assert_eq!(codes(&v), ["version_conflict"]);
    assert!(v.get("portable").is_none());
    assert_eq!(
        before,
        (
            std::fs::read(work.join("report.json")).unwrap(),
            std::fs::read(work.join("portable/portable.json")).unwrap(),
        )
    );

    // 普通单文件场景 + 批量：无依赖不建 portable/，report 不变；同批的合奏照常带包。
    let plain = dir.join("plain.json");
    let mut raw = read_json(&far.join("portable/scene.json"));
    raw.as_object_mut().unwrap().remove("x-layers");
    raw["id"] = json!("plain-scene");
    std::fs::write(&plain, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    std::fs::write(
        dir.join("jobs.txt"),
        format!("plain.json\n{}\n", far.display()),
    )
    .unwrap();
    let out = dir.join("batch");
    let jobs = dir.join("jobs.txt");
    let mut args = vec!["batch", s(&jobs), "--out", s(&out)];
    args.extend_from_slice(SMALL);
    let (v, code) = studio(&empty, &args);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["jobs"][0]["portable"]["selfContained"], true);
    assert!(!out.join("plain-scene/portable").exists());
    assert!(read_json(&out.join("plain-scene/report.json"))
        .get("portable")
        .is_none());
    assert_eq!(v["jobs"][1]["input"]["kind"], "portable");
    assert!(out.join("layers-ensemble/portable/portable.json").is_file());
    let (v, code) = studio(&empty, &["validate", s(&out.join("plain-scene"))]);
    assert_eq!(
        (code, &v["input"]["selfContained"]),
        (0, &json!(true)),
        "{v}"
    );

    // 同一会话重复渲染同一版本：允许且 report 逐字节一致（含 portable 字段）。
    let first = std::fs::read(out.join("layers-ensemble/report.json")).unwrap();
    let (v, code) = studio(&empty, &args);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        first,
        std::fs::read(out.join("layers-ensemble/report.json")).unwrap()
    );

    // 便携包生成失败（引用越出受控目录）：产物保留，但作品记为失败，之后不会回退。
    let src2 = source_copy(&dir.join("s2"));
    let (lone, _) = outside_scene(&src2, &dir.join("alone"));
    let scene_dir = dir.join("alone/scene");
    let fo = dir.join("fail-out");
    let mut args = vec!["render", s(&lone), "--out", s(&fo)];
    args.extend_from_slice(SMALL);
    let (v, code) = studio(&scene_dir, &args);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["ok"], false);
    assert_eq!(codes(&v["portable"]), ["portable_outside_root"]);
    let fw = fo.join(v["id"].as_str().unwrap());
    assert!(fw.join("preview.mp4").is_file());
    let r = read_json(&fw.join("report.json"));
    assert_eq!(r["status"], "preview");
    assert_eq!(r["portable"]["status"], "failed");
    let (v, code) = studio(&scene_dir, &["validate", s(&fw)]);
    assert_eq!(
        (code, codes(&v)),
        (1, vec!["portable_missing".to_string()]),
        "{v}"
    );
    std::fs::write(
        dir.join("jobs2.txt"),
        format!("{}\n{}\n", plain.display(), lone.display()),
    )
    .unwrap();
    let jobs2 = dir.join("jobs2.txt");
    let fb = dir.join("fail-batch");
    let mut args = vec!["batch", s(&jobs2), "--out", s(&fb)];
    args.extend_from_slice(SMALL);
    let (v, code) = studio(&scene_dir, &args);
    assert_eq!(code, 1, "{v}");
    assert_eq!(
        (v["succeeded"].as_u64(), v["failed"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(v["jobs"][1]["portable"]["stage"], "portable");

    // --no-portable：不生成，旧语义。
    let np = dir.join("np");
    let mut args = vec!["render", s(&far), "--out", s(&np), "--no-portable"];
    args.extend_from_slice(SMALL);
    let (v, code) = studio(&empty, &args);
    assert_eq!(code, 0, "{v}");
    assert!(!dir.join("np/layers-ensemble/portable").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
