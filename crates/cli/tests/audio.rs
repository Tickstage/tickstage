//! `--audio` 集成测试：分层事件提取的精确时刻 / 结论（纯 CPU），配置诊断，
//! 以及真实 GPU + FFmpeg 出片（母带与父验收基线逐字节一致、失败不污染已有作品、便携包携带音效并可重放）。
//! 没有 GPU、ffmpeg 或 python3 时打印 SKIP 并跳过相关断言。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use studio_cli::input::{prepare, BuildArgs, Env, InputSpec, Prepared};
use studio_cli::portable;
use studio_cli::work::audio::{self, Entry};

/// 父验收基线 out/acceptance/audio-01.6wEF8M/rite/star_rite.wav 的 sha256。
/// 依赖 FFmpeg 构建（vorbis 解码器版本）；实测环境为 Homebrew FFmpeg 7.1.1，换机器时可能需要更新。
const BASELINE_WAV: &str = "798dd51c6bc05f2a055a27f839572d2c17cade15318dace9760c01e3d9a0b6ff";

fn root() -> PathBuf {
    Env::from_env().root
}

fn prep(rel: &str) -> Prepared {
    prepare(
        &InputSpec::new(root().join(rel).to_string_lossy(), BuildArgs::default()),
        &Env::from_env(),
    )
    .expect("scene valid")
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("studio-audio-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn entry<'a>(es: &'a [Entry], id: &str) -> &'a Entry {
    es.iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("台账里没有 {id}"))
}

fn approx(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() < 1e-9)
}

#[test]
fn star_rite_three_sound_events_at_0_20_50() {
    let p = prep("examples/layers/star-rite.json");
    let spec = audio::load(&root().join("examples/audio/star-rite.audio.json"), false).unwrap();
    let ex = audio::extract(&p, &spec).unwrap();
    let queued: Vec<&Entry> = ex.queued().collect();
    assert_eq!(queued.len(), 3);
    let want = [
        ("rite/sound#6", 0.0, "studiodemo:rite.charge"),
        ("rite/sound#26", 20.0, "studiodemo:sprite.chime"),
        ("rite/sound#42", 50.0, "studiodemo:rite.release"),
    ];
    for (e, (id, tick, sound)) in queued.iter().zip(want) {
        assert_eq!(e.id, id);
        assert!(approx(e.tick, tick));
        assert_eq!(e.sound.as_deref(), Some(sound));
    }
    // offset [0, 0.1, 0] 加在编舞解析出的挂点位置上
    assert_eq!(queued[1].position, Some([1.6, 1.6, 0.0]));
    // 两个镜头事件只给第一/第三人称：旁观者过滤；两个 cue 配置里明确忽略
    let s = ex.summary(false);
    assert_eq!(
        (s["filtered"].as_u64(), s["ignored"].as_u64()),
        (Some(2), Some(2))
    );
    assert_eq!(s["sources"], 7);
    // 整数 tick 必须序列化为 JSON 整数（studio-audio 用 "{tick}|{sound}" 派生选音种子）
    let cues = ex.cues_json(&p.scene.id);
    let ticks: Vec<String> = cues["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["tick"].to_string())
        .collect();
    assert_eq!(ticks, ["0", "20", "50"]);
    assert!(ex.notices.is_empty());
}

#[test]
fn cascade_maps_speed_stagger_loop_cancel_release_and_end() {
    let p = prep("examples/audio/regress/cascade.json");
    let spec = audio::load(
        &root().join("examples/audio/regress/cascade.audio.json"),
        false,
    )
    .unwrap();
    let ex = audio::extract(&p, &spec).unwrap();
    let es = &ex.entries;
    // fast：startTick 12、timeScale 1.5 → 12 + local/1.5；第一人称能看到镜头事件；yaw 90 + scale 0.8 改变世界位置
    assert!(approx(entry(es, "fast/sound#26").tick, 12.0 + 20.0 / 1.5));
    assert!(approx(entry(es, "fast/sound#42").tick, 12.0 + 50.0 / 1.5));
    assert_eq!(entry(es, "fast/camera#7").status, "queued");
    assert_eq!(entry(es, "fast/camera#43").status, "ignored");
    let pos = entry(es, "fast/sound#26").position.unwrap();
    // 层内 [1.6, 1.5, 0]：Ry(90)·0.8 → x≈0, z≈−1.28，再加 offset [-3.5, 0.1, 0]
    assert!(
        (pos[0] + 3.5).abs() < 1e-9 && (pos[1] - 1.3).abs() < 1e-9 && (pos[2] + 1.28).abs() < 1e-9,
        "{pos:?}"
    );
    // loop：每 40 tick 回绕，endTick 150；尾音在回绕 / 层结束时切断
    for (id, tick, stop, why) in [
        ("loop/sound#6@0", 30.0, 70.0, "loop"),
        ("loop/sound#6@1", 70.0, 110.0, "loop"),
        ("loop/sound#6@2", 110.0, 150.0, "end"),
        ("loop/sound#26@2", 130.0, 150.0, "end"),
        ("config/pulse@1", 80.0, 110.0, "loop"),
    ] {
        let e = entry(es, id);
        assert!(approx(e.tick, tick), "{id}: {:?}", e.tick);
        assert_eq!(e.stop, Some((stop, why)), "{id}");
    }
    assert!(es.iter().all(|e| !e.id.starts_with("loop/sound#6@3")));
    let beyond = entry(es, "loop/sound#42");
    assert_eq!(beyond.status, "omitted");
    assert!(beyond.reason.as_deref().unwrap().contains("loopTicks"));
    // cancel：cancel_mid 在层内 30 取消 rite → 场景 4 + 30/2 = 19；释放音不再出现；detached 的精灵 scope 不受影响
    assert_eq!(entry(es, "cancel/sound#6").stop, Some((19.0, "cancel")));
    assert!(approx(entry(es, "cancel/sound#26").tick, 14.0));
    assert_eq!(entry(es, "cancel/sound#26").stop, None);
    assert!(!es.iter().any(|e| e.layer.as_deref() == Some("cancel")
        && e.sound.as_deref() == Some("studiodemo:rite.release")));
    // early：early_release 把释放提前到层内 26 → 场景 86；endTick 100 之后的落地 cue 记为 omitted
    assert!(approx(entry(es, "early/sound#34").tick, 86.0));
    let late = entry(es, "early/cue#49");
    assert_eq!(late.status, "omitted");
    assert!(late.reason.as_deref().unwrap().contains("endTick"));
    // 模型导演：startTick 6、timeScale 1.6；声音通道 cue 映射，粒子通道记为 unmapped
    assert!(approx(entry(es, "ward/model#3").tick, 6.0 + 70.0 / 1.6));
    assert_eq!(
        entry(es, "ward/model#3").sound.as_deref(),
        Some("studiodemo:rite.release")
    );
    assert_eq!(entry(es, "ward/model#3").category, "neutral");
    assert_eq!(entry(es, "ward/model#2").status, "unmapped");
    // 中立事件：场景级 + 挂在循环层上
    assert!(approx(entry(es, "config/gong").tick, 0.0));
    assert_eq!(entry(es, "config/gong").position, None);
    let s = ex.summary(false);
    assert_eq!(s["queued"], 30);
    assert_eq!(s["omitted"], 3);
    assert_eq!(s["unmapped"], 5);
    assert_eq!(s["filtered"], 5);
    assert_eq!(s["accounted"], true);
    assert_eq!(
        ex.notices
            .iter()
            .map(|n| n.code.as_str())
            .collect::<Vec<_>>(),
        ["audio_events_outside"]
    );
}

fn write(dir: &Path, name: &str, v: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, v).unwrap();
    p
}

fn codes(f: &studio_cli::diag::Failure) -> Vec<String> {
    f.errors
        .iter()
        .filter_map(|e| e["code"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn config_diagnostics_are_structured() {
    let d = tmp("cfg");
    let head = r#""format": "studio-scene-audio", "formatVersion": 1"#;
    let cases = [
        (
            r#"{"format": "studio-scene-audio", "formatVersion": 2}"#.to_string(),
            "audio_config_version",
        ),
        (
            format!(r#"{{{head}, "pack": []}}"#),
            "audio_config_unknown_field",
        ),
        (
            format!(r#"{{{head}, "packs": ["/abs"]}}"#),
            "audio_pack_path",
        ),
        (
            format!(r#"{{{head}, "packs": ["missing_pack"]}}"#),
            "audio_pack_missing",
        ),
        (
            format!(r#"{{{head}, "map": {{"sound:x": "a"}}}}"#),
            "audio_config_bad_value",
        ),
        (
            format!(r#"{{{head}, "map": {{"cue:a": "b"}}, "ignore": ["cue:a"]}}"#),
            "audio_config_conflict",
        ),
        (
            format!(r#"{{{head}, "events": [{{"id": "a", "tick": -1, "sound": "x"}}]}}"#),
            "audio_config_bad_value",
        ),
        (
            format!(
                r#"{{{head}, "events": [{{"id": "a", "tick": 1, "sound": "x"}}, {{"id": "a", "tick": 2, "sound": "x"}}]}}"#
            ),
            "audio_config_duplicate_id",
        ),
        (
            format!(r#"{{{head}, "layers": {{"rite": {{"cut": ["later"]}}}}}}"#),
            "audio_config_bad_value",
        ),
    ];
    for (i, (text, code)) in cases.iter().enumerate() {
        let f = audio::load(&write(&d, &format!("c{i}.json"), text), false).unwrap_err();
        assert!(
            codes(&f).iter().any(|c| c == code),
            "case {i}: {:?}",
            f.errors
        );
        assert_eq!(f.exit, 1);
    }
    // 绑定了别的场景 / 引用不存在的层
    let p = prep("examples/layers/star-rite.json");
    let other = audio::load(
        &write(&d, "o.json", &format!(r#"{{{head}, "sceneId": "x"}}"#)),
        false,
    )
    .unwrap();
    assert_eq!(
        codes(&audio::extract(&p, &other).err().expect("scene mismatch")),
        ["audio_scene_mismatch"]
    );
    let nolayer = audio::load(
        &write(
            &d,
            "n.json",
            &format!(r#"{{{head}, "layers": {{"nope": {{}}}}}}"#),
        ),
        false,
    )
    .unwrap();
    assert_eq!(
        codes(&audio::extract(&p, &nolayer).err().expect("unknown layer")),
        ["audio_unknown_layer"]
    );
    // 未映射的 cue：台账记 unmapped，并给出作者可处理的警告
    let bare = audio::load(
        &write(
            &d,
            "b.json",
            &format!(r#"{{{head}, "defaultNamespace": "studiodemo"}}"#),
        ),
        false,
    )
    .unwrap();
    let ex = audio::extract(&p, &bare).unwrap();
    assert_eq!(ex.summary(false)["unmapped"], 2);
    assert_eq!(ex.notices.len(), 2);
    assert!(ex.notices.iter().all(|n| n.code == "audio_cue_unmapped"));
}

fn has(tool: &str, arg: &str) -> bool {
    Command::new(tool)
        .arg(arg)
        .output()
        .is_ok_and(|o| o.status.success())
}

fn studio(args: &[&str]) -> (Value, i32) {
    let out = Command::new(env!("CARGO_BIN_EXE_studio"))
        .args(args)
        .current_dir(root())
        .output()
        .expect("run studio");
    let v = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (v, out.status.code().unwrap_or(-1))
}

fn tree_digest(dir: &Path) -> String {
    let mut files = Vec::new();
    fn walk(d: &Path, out: &mut Vec<(String, Vec<u8>)>, root: &Path) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out, root);
            } else {
                out.push((
                    p.strip_prefix(root).unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&p).unwrap(),
                ));
            }
        }
    }
    walk(dir, &mut files, dir);
    files.sort();
    let mut s = String::new();
    for (n, b) in files {
        s.push_str(&format!("{n}:{}\n", studio_cli::imaging::sha256_hex(&b)));
    }
    studio_cli::imaging::sha256_hex(s.as_bytes())
}

#[test]
fn validate_without_audio_has_no_audio_section() {
    let (v, code) = studio(&["validate", "examples/layers/star-rite.json", "--strict"]);
    assert_eq!(code, 0, "{v}");
    assert!(v.get("audio").is_none());
    if !(has("ffmpeg", "-version") && has("python3", "--version")) {
        eprintln!("SKIP: 无 ffmpeg / python3");
        return;
    }
    let (v, code) = studio(&[
        "validate",
        "examples/layers/star-rite.json",
        "--strict",
        "--audio",
        "examples/audio/star-rite.audio.json",
    ]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["audio"]["summary"]["queued"], 3);
    assert_eq!(v["audio"]["check"]["ok"], true);
    let (v, code) = studio(&[
        "render",
        "examples/layers/star-rite.json",
        "--no-audio",
        "--audio-vanilla",
    ]);
    assert_eq!(code, 2, "{v}");
}

#[test]
fn gpu_render_with_audio_matches_baseline_and_failures_do_not_pollute() {
    if !(has("ffmpeg", "-version") && has("python3", "--version")) {
        eprintln!("SKIP: 无 ffmpeg / python3");
        return;
    }
    let d = tmp("render");
    let out = d.join("works");
    let out_s = out.to_string_lossy().into_owned();
    let (v, code) = studio(&[
        "render",
        "examples/layers/star-rite.json",
        "--audio",
        "examples/audio/star-rite.audio.json",
        "--size",
        "320x180",
        "--msaa",
        "1",
        "--strict",
        "--out",
        &out_s,
    ]);
    if code == 3 && v["errors"][0]["code"] == "gpu_unavailable" {
        eprintln!("SKIP: 无 GPU 适配器");
        return;
    }
    assert_eq!(code, 0, "{v}");
    let work = out.join("layers-star-rite");
    let wav = std::fs::read(work.join("preview.wav")).unwrap();
    // 时长只取决于帧数（211 帧 / 30 fps），与分辨率无关：母带与父验收基线逐字节一致
    assert_eq!(studio_cli::imaging::sha256_hex(&wav), BASELINE_WAV);
    let report: Value =
        serde_json::from_slice(&std::fs::read(work.join("report.json")).unwrap()).unwrap();
    let a = &report["audio"];
    assert_eq!(a["summary"]["mixed"], 3);
    assert_eq!(a["summary"]["accounted"], true);
    for k in [
        "wav",
        "tracks",
        "videoCopy",
        "duration",
        "alignment",
        "decode",
    ] {
        assert_eq!(a["mix"]["verify"][k]["ok"], true, "{k}");
    }
    assert_eq!(report["artifacts"]["audio"], "preview.wav");
    assert!(!work.join("preview.silent.mp4").exists());
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(work.join("preview.mp4"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&probe.stdout)
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["video", "audio"]
    );
    // 便携包：带 audio.json / origin.audio.json 与原创音源包，不含本机绝对路径
    let pkg = work.join("portable");
    let verified = portable::verify(&pkg).unwrap();
    assert_eq!(
        verified.audio.as_deref(),
        Some(pkg.canonicalize().unwrap().join("audio.json").as_path())
    );
    let cfg = std::fs::read_to_string(pkg.join("audio.json")).unwrap();
    assert!(!cfg.contains(&*root().to_string_lossy()));

    // 失败不污染：缺音源包、未知声音、工具缺失，都不改动已有的成功作品
    let before = tree_digest(&work);
    let bad = write(&d, "bad.json", &std::fs::read_to_string(root().join("examples/audio/star-rite.audio.json"))
        .unwrap()
        .replace("\"ignore\": [\"cue:astro.sparkle\", \"cue:sprite.land\"]", "\"map\": {\"cue:astro.sparkle\": \"studiodemo:no.such\"}, \"ignore\": [\"cue:sprite.land\"]")
        .replace("\"demo_pack\"", &format!("{:?}", relative(&d, &root().join("examples/audio/demo_pack")))));
    let bad_s = bad.to_string_lossy().into_owned();
    let (v, code) = studio(&[
        "render",
        "examples/layers/star-rite.json",
        "--audio",
        &bad_s,
        "--size",
        "320x180",
        "--msaa",
        "1",
        "--replace",
        "--out",
        &out_s,
    ]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["errors"][0]["code"], "audio_mix_failed");
    assert!(v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["code"] == "unknown_sound_event"));
    assert_eq!(tree_digest(&work), before);
    let leftovers: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, ["layers-star-rite"]);
    // 同一场景已有带音效的版本：不带 --audio 重渲是版本冲突
    let (v, code) = studio(&[
        "render",
        "examples/layers/star-rite.json",
        "--size",
        "320x180",
        "--msaa",
        "1",
        "--out",
        &out_s,
    ]);
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["code"], "version_conflict");
    assert_eq!(tree_digest(&work), before);
}

/// `to` 相对 `from` 的路径（两者都是绝对路径）。
fn relative(from: &Path, to: &Path) -> String {
    let a: Vec<_> = from
        .canonicalize()
        .unwrap()
        .components()
        .map(|c| c.as_os_str().to_owned())
        .collect();
    let b: Vec<_> = to
        .canonicalize()
        .unwrap()
        .components()
        .map(|c| c.as_os_str().to_owned())
        .collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".into(); a.len() - common];
    parts.extend(b[common..].iter().map(|c| c.to_string_lossy().into_owned()));
    parts.join("/")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        let dst = to.join(p.file_name().unwrap());
        if p.is_dir() {
            copy_dir(&p, &dst);
        } else {
            std::fs::copy(&p, &dst).unwrap();
        }
    }
}

#[test]
fn portable_with_external_audio_config_leaks_no_local_paths() {
    // 配置和音源包都在仓库外：包里只能出现包内相对路径和文件名
    let d = tmp("ext");
    copy_dir(&root().join("examples/audio/demo_pack"), &d.join("mypack"));
    let cfg = std::fs::read_to_string(root().join("examples/audio/star-rite.audio.json"))
        .unwrap()
        .replace("\"demo_pack\"", "\"mypack\"");
    let cfg = write(&d, "ext.audio.json", &cfg);
    let pkg = d.join("pkg");
    let (v, code) = studio(&[
        "portable",
        "examples/layers/star-rite.json",
        "--audio",
        &cfg.to_string_lossy(),
        "--out",
        &pkg.to_string_lossy(),
    ]);
    assert_eq!(code, 0, "{v}");
    let verified = portable::verify(&pkg).unwrap();
    assert!(verified.audio.is_some());
    let canon = d.canonicalize().unwrap();
    let m: Value =
        serde_json::from_slice(&std::fs::read(pkg.join("portable.json")).unwrap()).unwrap();
    for name in portable::manifest_files(&m) {
        let Ok(text) = std::fs::read_to_string(pkg.join(&name)) else {
            continue;
        };
        for prefix in [d.to_string_lossy(), canon.to_string_lossy()] {
            assert!(!text.contains(&*prefix), "{name} 含本机路径 {prefix}");
        }
    }
    assert_eq!(m["audio"]["origin"]["path"], "ext.audio.json");
}
