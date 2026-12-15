//! 报告里的听者轨迹（listenerTrack）与视频哈希：编码往返、切镜/第一人称分段、左右手性锚点、
//! 与渲染器实际机位逐帧一致、video.sha256 与落盘文件一致。GPU 用例在没有适配器时跳过。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_director::camera::Cam;
use studio_director::replay::ReplayIndex;
use studio_director::scene::{project, Prepared};
use studio_director::session::{self, decode_listener_track, listener_track, Job, Renderer, TrackFrame};
use studio_director::shot::{self, ShotDoc};
use studio_director::{fixture, stage, visual};

fn ex(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
}

fn fixture_prepared() -> Prepared {
    let st = stage::load_file(&ex("examples/director/stage.crystal_hollow.json")).unwrap();
    let ix = ReplayIndex::build(fixture::crystal_colossus(&st));
    let vis_path = ex("examples/director/visuals.crystal.json");
    let vis = visual::load_str(&std::fs::read_to_string(&vis_path).unwrap()).unwrap();
    Prepared::new(ix, vis, vis_path.parent().unwrap().to_path_buf(), st)
}

fn small(w: u32, h: u32, extra: Value) -> ShotDoc {
    let mut v = json!({"format": "studio.director.shot", "version": 1, "output": {"width": w, "height": h, "fps": 30}, "camera": {"mode": "auto"}});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    shot::load_str(&v.to_string()).unwrap()
}

/// 带一段手动第一人称（硬切进入、硬切离开）和一段慢放的请求。
fn cut_and_slowmo() -> Value {
    json!({
        "range": {"fromTick": 280, "toTick": 340},
        "speed": [{"fromTick": 300, "toTick": 320, "rate": 0.4}],
        "segments": [{"fromTick": 305, "toTick": 325, "camera": {"mode": "first_person", "actor": "warden"}}],
        "hud": false,
    })
}

fn right_of(c: &Cam) -> [f32; 3] {
    let f = [c.target[0] - c.eye[0], c.target[1] - c.eye[1], c.target[2] - c.eye[2]];
    [-f[2], 0.0, f[0]]
}

#[test]
fn encode_decode_roundtrip_and_segments() {
    let p = fixture_prepared();
    let job = Job::plan(&p, small(320, 180, cut_and_slowmo()));
    let mut frames = Vec::new();
    for (k, &t) in job.time.ticks.iter().enumerate() {
        let mut cam = job.path.at(t);
        cam.eye[0] += k as f32 * 1e-3; // 让每帧可区分
        let s = job.path.shot_at(t);
        frames.push(TrackFrame { cam, shot: s.map(|x| x.0), first_person: s.and_then(|x| x.1.spec.as_ref()).is_some_and(|sp| sp.mode == "first_person") });
    }
    let v = listener_track(&frames, &job.path.shots, job.time.fps);
    assert_eq!(v["frames"], frames.len());
    let dec = decode_listener_track(&v).expect("能解码");
    assert_eq!(dec.len(), frames.len());
    for (a, b) in dec.iter().zip(&frames) {
        assert_eq!(a.eye, b.cam.eye);
        assert_eq!(a.target, b.cam.target);
        assert_eq!(a.fov, b.cam.fov);
    }
    // 分段：首尾相接覆盖全部帧；第一人称段是硬切进入
    let segs = v["segments"].as_array().unwrap();
    assert_eq!(segs[0]["fromFrame"], 0);
    assert_eq!(segs.last().unwrap()["toFrame"], frames.len());
    for w in segs.windows(2) {
        assert_eq!(w[0]["toFrame"], w[1]["fromFrame"]);
    }
    let fp: Vec<_> = segs.iter().filter(|s| s["firstPerson"] == true).collect();
    assert_eq!(fp.len(), 1, "{segs:?}");
    assert_eq!(fp[0]["cut"], true, "手动分段进入是硬切");
    let after = segs.iter().find(|s| s["fromFrame"] == fp[0]["toFrame"]).expect("第一人称段之后还有帧");
    assert_eq!(after["cut"], true, "离开手动分段也是硬切");
    // 慢放：第一人称段 20 tick 里有一部分在 0.4 倍速内，帧数多于常速的 30 帧
    let n_fp = fp[0]["toFrame"].as_u64().unwrap() - fp[0]["fromFrame"].as_u64().unwrap();
    assert!(n_fp > 30, "慢放应拉长帧数：{n_fp}");
    // 坏数据不解码
    let mut bad = v.clone();
    bad["frames"] = json!(frames.len() + 1);
    assert!(decode_listener_track(&bad).is_none());
}

/// 绝对锚点：屏幕右侧（project 的 x > 0）的点，在下游声像公式 right = (-f.z, 0, f.x) 上也是正值。
/// 只测"镜像机位声像反号"会在整体左右颠倒时照样通过，所以这里直接对齐渲染投影。
#[test]
fn handedness_matches_screen_projection() {
    let cams = [
        Cam { eye: [0.0, 2.0, 0.0], target: [0.0, 1.0, 10.0], fov: 60.0 },
        Cam { eye: [5.0, 4.0, 5.0], target: [-3.0, 1.0, -2.0], fov: 45.0 },
        Cam { eye: [-8.0, 3.0, 1.0], target: [4.0, 1.0, 1.5], fov: 70.0 },
    ];
    for c in &cams {
        let r = right_of(c);
        let f = [c.target[0] - c.eye[0], c.target[1] - c.eye[1], c.target[2] - c.eye[2]];
        for side in [-1.0f32, 1.0] {
            let p = [c.eye[0] + f[0] * 0.8 + r[0] * side * 0.3, c.eye[1] + f[1] * 0.8, c.eye[2] + f[2] * 0.8 + r[2] * side * 0.3];
            let q = project(c, 16.0 / 9.0, p).expect("在机位前方");
            let pan = (p[0] - c.eye[0]) * r[0] + (p[2] - c.eye[2]) * r[2];
            assert_eq!(q[0] > 0.0, pan > 0.0, "cam {c:?} side {side}");
            assert_eq!(q[0] > 0.0, side > 0.0);
        }
    }
}

fn gpu<'p>(p: &'p Prepared, w: u32, h: u32) -> Option<Renderer<'p>> {
    match Renderer::new(p, w, h) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIP：没有可用 GPU 适配器（{e}）");
            None
        }
    }
}

/// run() 写进报告的轨迹 = 渲染器每帧实际用的机位（含抖动、第一人称），帧数 = 视频帧数。
#[test]
fn gpu_report_track_is_the_rendered_camera() {
    let p = fixture_prepared();
    let Some(mut r) = gpu(&p, 320, 180) else { return };
    let tmp = std::env::temp_dir().join(format!("studio-director-track-{}", std::process::id()));
    let out = session::Output { dir: tmp.clone(), name: "track".into(), video: false, keyframes: false, inputs: BTreeMap::new() };
    let rep = session::run(&p, small(320, 180, cut_and_slowmo()), &out, Some(&mut r)).unwrap();
    let tr = &rep["listenerTrack"];
    let n = rep["timeMap"]["frames"].as_u64().unwrap() as usize;
    assert_eq!(tr["frames"], n);
    assert_eq!(tr["fps"], 30);
    let cams = decode_listener_track(tr).unwrap();
    let job = Job::plan(&p, small(320, 180, cut_and_slowmo()));
    for k in [0, n / 3, n / 2, n - 1] {
        let (info, _) = r.render(&job, job.time.ticks[k], false, true).unwrap();
        assert_eq!(cams[k].eye, info.cam.eye, "帧 {k}");
        assert_eq!(cams[k].target, info.cam.target, "帧 {k}");
    }
    let _ = std::fs::remove_file(tmp.join("track.report.json"));
    let _ = std::fs::remove_dir(&tmp);
}

/// video.sha256 是编码结束后对落盘 MP4 计算的。
#[test]
fn gpu_video_sha256_matches_file_on_disk() {
    let p = fixture_prepared();
    let Some(mut r) = gpu(&p, 160, 96) else { return };
    let tmp = std::env::temp_dir().join(format!("studio-director-vsha-{}", std::process::id()));
    let out = session::Output { dir: tmp.clone(), name: "v".into(), video: true, keyframes: false, inputs: BTreeMap::new() };
    let rep = match session::run(&p, small(160, 96, json!({"range": {"fromTick": 300, "toTick": 312}, "hud": false})), &out, Some(&mut r)) {
        Ok(v) => v,
        Err(e) if e.contains("编码器") => {
            eprintln!("SKIP：没有可用视频编码器（{e}）");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let mp4 = tmp.join("v.mp4");
    let (sha, bytes) = session::sha256_file(&mp4).unwrap();
    assert_eq!(rep["video"]["sha256"], sha);
    assert_eq!(rep["video"]["bytes"], bytes);
    assert_eq!(sha.len(), 64);
    for f in ["v.mp4", "v.report.json"] {
        let _ = std::fs::remove_file(tmp.join(f));
    }
    let _ = std::fs::remove_dir(&tmp);
}
