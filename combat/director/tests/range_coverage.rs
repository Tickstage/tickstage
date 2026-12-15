//! 时间片 `range` 与关键时刻覆盖率：区间外上下文、区间内未采到帧、真实漏拍三者要分开。
//!
//! 规则：只有击倒落在 `[fromTick, toTick]` 内的簇计入分母并判定；击倒全在区间外（只有提前量 / 停留与区间相交）的簇
//! 列入 `context`，不判定；区间内为空时 verdict = "empty"，不是通过。
//! 合成回放的用例总会运行；依赖 `out/acceptance/...` 的用例在文件缺失时打印 SKIP。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_director::scene::Prepared;
use studio_director::session::{screen_check, Job, KeyCoverage};
use studio_director::{shot, stage, visual};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ex(p: &str) -> PathBuf {
    root().join(p)
}

const PRISM_VIS: &str = "examples/director/visuals.prism_choir.json";
const PRISM_STAGE: &str = "examples/director/stage.prism_choir.json";

fn load(rel: &str) -> Option<PathBuf> {
    let p = ex(rel);
    if p.exists() {
        Some(p)
    } else {
        eprintln!("SKIP：缺少 {}", p.display());
        None
    }
}

fn prepared_inline(replay: Value) -> Prepared {
    let ix = studio_director::replay::load_str(&replay.to_string()).unwrap();
    let vis_path = ex(PRISM_VIS);
    let vis = visual::load_str(&std::fs::read_to_string(&vis_path).unwrap()).unwrap();
    let st = stage::load_file(&ex(PRISM_STAGE)).unwrap();
    Prepared::new(ix, vis, vis_path.parent().unwrap().to_path_buf(), st)
}

fn doc(v: Value) -> shot::ShotDoc {
    let mut base = json!({"format": "studio.director.shot", "version": 1, "output": {"width": 1280, "height": 720, "fps": 30}});
    for (k, x) in v.as_object().unwrap() {
        base[k] = x.clone();
    }
    shot::load_str(&base.to_string()).unwrap()
}

fn codes(v: &[(&'static str, String, String)]) -> Vec<String> {
    v.iter().map(|d| format!("{}@{}", d.0, d.1)).collect()
}

fn summary_of(cov: &KeyCoverage) -> (usize, usize, &'static str) {
    (cov.moments.len(), cov.passed, cov.verdict())
}

// ------------------------------------------------------------------ 合成回放

/// 一簇两次击倒：hh 在 T120 打倒 aa，T126 打倒 cc（间隔 6 ≤ 8，同簇）。aa 站在左侧远处，
/// 用于构造"簇被区间切开、区间外受害者出画"的情形。簇窗口 = [96, 166]（无起因，提前量 24；停留 40）。
fn cluster() -> Value {
    let mut frames = Vec::new();
    for t in 0..=200 {
        let aa_dead = t >= 120;
        let cc_dead = t >= 126;
        frames.push(json!({"tick": t, "actors": [
            {"id": "hh", "pos": [0.0, 64.0, 0.0], "yaw": 180.0, "hp": 2000.0, "maxHp": 2000.0, "action": "idle", "alive": true},
            {"id": "aa", "pos": [-16.0, 64.0, -4.0], "yaw": 90.0, "hp": if aa_dead { 0.0 } else { 200.0 }, "maxHp": 200.0, "action": if aa_dead { "dead" } else { "idle" }, "alive": !aa_dead},
            {"id": "cc", "pos": [3.0, 64.0, 3.0], "yaw": 270.0, "hp": if cc_dead { 0.0 } else { 200.0 }, "maxHp": 200.0, "action": if cc_dead { "dead" } else { "idle" }, "alive": !cc_dead}
        ]}));
    }
    json!({
        "format": "studio.replay", "version": 1, "id": "synthetic-range", "seed": 0, "tickRate": 20, "durationTicks": 200,
        "actors": [
            {"id": "hh", "team": "north", "role": "boss", "name": "Heavy", "maxHp": 2000},
            {"id": "aa", "team": "south", "role": "warden", "name": "Ay", "maxHp": 200},
            {"id": "cc", "team": "south", "role": "binder", "name": "Cee", "maxHp": 200}
        ],
        "frames": frames,
        "events": [
            {"tick": 120, "type": "hit", "actor": "hh", "target": "aa", "ability": "smash", "amount": 300, "hp": 0},
            {"tick": 120, "type": "death", "actor": "aa", "ability": "smash", "by": "hh", "pos": [-16.0, 64.0, -4.0]},
            {"tick": 126, "type": "hit", "actor": "hh", "target": "cc", "ability": "smash", "amount": 300, "hp": 0},
            {"tick": 126, "type": "death", "actor": "cc", "ability": "smash", "by": "hh", "pos": [3.0, 64.0, 3.0]}
        ]
    })
}

/// 只对准 hh 和 cc 的手动机位（aa 在画框左外侧）。
fn on_hh_cc() -> Value {
    json!({"mode": "fixed", "eye": [1.5, 67.0, -11.0], "target": [1.5, 64.8, 1.5], "fov": 50})
}

/// 背对全部角色的手动机位：真实漏拍。
fn away() -> Value {
    json!({"mode": "fixed", "eye": [1.5, 67.0, -11.0], "target": [1.5, 67.0, -40.0], "fov": 50})
}

fn plan(p: &Prepared, from: f64, to: f64, camera: Value) -> Job {
    Job::plan(p, doc(json!({"range": {"fromTick": from, "toTick": to}, "camera": camera})))
}

#[test]
fn synthetic_cluster_is_one_moment_with_expected_window() {
    let p = prepared_inline(cluster());
    let job = plan(&p, 0.0, 200.0, json!({"mode": "auto"}));
    assert_eq!(job.keys.len(), 1, "{:?}", job.keys);
    let m = &job.keys[0];
    assert_eq!((m.tick, m.last, m.start, m.end), (120.0, 126.0, 96.0, 166.0));
    assert!(m.cast.contains(&"aa".into()) && m.cast.contains(&"cc".into()) && m.cast.contains(&"hh".into()), "{:?}", m.cast);
}

#[test]
fn whole_cluster_in_range_requires_full_cast_and_passes() {
    let p = prepared_inline(cluster());
    let job = plan(&p, 0.0, 200.0, json!({"mode": "auto"}));
    let cov = job.key_coverage(&p);
    assert_eq!(summary_of(&cov), (1, 1, "pass"), "{:?}", cov.moments);
    let m = &cov.moments[0];
    assert_eq!(m["scope"], "inRange");
    assert_eq!(m["status"], "pass");
    // 簇全部落在区间内时，必须同框集合 = 整簇 cast（与旧口径一致）。
    let mut req: Vec<String> = serde_json::from_value(m["required"].clone()).unwrap();
    let mut cast: Vec<String> = serde_json::from_value(m["cast"].clone()).unwrap();
    req.sort();
    cast.sort();
    assert_eq!(req, cast);
    assert!(cov.context.is_empty());
    assert!(m["atEvent"].as_array().unwrap().iter().all(|x| x["status"] == "seen" && x["counted"] == true), "{m}");
}

#[test]
fn falls_exactly_on_range_endpoints_are_judged() {
    let p = prepared_inline(cluster());
    // from = 第一次击倒：提前量全被截掉（0 帧，不判），击倒当帧照常判定。
    let a = plan(&p, 120.0, 200.0, json!({"mode": "auto"})).key_coverage(&p);
    assert_eq!(summary_of(&a), (1, 1, "pass"), "{:?}", a.moments);
    assert_eq!(a.moments[0]["scope"], "inRange");
    assert_eq!(a.moments[0]["leadFrames"], 0);
    assert!(codes(&a.diags).contains(&"keyMoment.leadTruncated@T120".into()));
    // to = 最后一次击倒：末帧恰好落在 126，击倒当帧有帧；停留 0 帧，给截断警告。
    let job = plan(&p, 0.0, 126.0, json!({"mode": "auto"}));
    assert_eq!(*job.time.ticks.last().unwrap(), 126.0);
    let b = job.key_coverage(&p);
    assert_eq!(summary_of(&b), (1, 1, "pass"), "{:?}", b.moments);
    assert_eq!(b.moments[0]["holdFrames"], 0);
    assert!(codes(&b.diags).contains(&"keyMoment.holdTruncated@T120".into()));
    // 两端都是击倒。
    let c = plan(&p, 120.0, 126.0, json!({"mode": "auto"})).key_coverage(&p);
    assert_eq!(summary_of(&c), (1, 1, "pass"), "{:?}", c.moments);
    assert!(c.moments[0]["atEvent"].as_array().unwrap().iter().all(|x| x["status"] == "seen"));
    // 区间退化成一个 tick，正好是最后一次击倒：第一次击倒在区间外，按区间内那一次判定。
    let d = plan(&p, 126.0, 126.0, json!({"mode": "auto"})).key_coverage(&p);
    assert_eq!(summary_of(&d), (1, 1, "pass"), "{:?}", d.moments);
    assert_eq!(d.moments[0]["scope"], "partial");
}

#[test]
fn lead_only_hold_only_and_gap_only_are_context_not_failures() {
    let p = prepared_inline(cluster());
    for (from, to, part) in [(96.0, 119.0, "提前量段"), (127.0, 200.0, "停留段"), (150.0, 166.0, "停留段"), (121.0, 125.0, "簇内击倒间隙")] {
        let cov = plan(&p, from, to, json!({"mode": "auto"})).key_coverage(&p);
        assert_eq!(summary_of(&cov), (0, 0, "empty"), "[{from},{to}] {:?}", cov.moments);
        assert_eq!(cov.summary()["verdict"], "empty");
        assert_eq!(cov.summary()["context"], 1);
        assert!(cov.diags.is_empty(), "[{from},{to}] 区间外上下文不应给 warn：{:?}", cov.diags);
        let c = &cov.context[0];
        assert_eq!(c["scope"], "context");
        assert_eq!(c["status"], "context");
        assert!(c["pass"].is_null(), "{c}");
        assert!(c["atEvent"].as_array().unwrap().iter().all(|x| x["status"] == "outOfRange" && x["counted"] == false), "{c}");
        // 上下文仍可查：区间内的帧照样统计。
        assert!(c["frames"].as_u64().unwrap() > 0, "{c}");
        let note = cov.notes.iter().find(|n| n.0 == "keyMoment.outOfRange").unwrap_or_else(|| panic!("{:?}", cov.notes));
        assert!(note.2.contains(part), "[{from},{to}] {}", note.2);
        assert!(cov.notes.iter().any(|n| n.0 == "keyMoment.none"), "空集要明说不作判定：{:?}", cov.notes);
    }
    // 区间完全不碰簇窗口：既不判定也不列上下文，verdict 仍是 empty。
    let cov = plan(&p, 170.0, 200.0, json!({"mode": "auto"})).key_coverage(&p);
    assert_eq!(summary_of(&cov), (0, 0, "empty"));
    assert!(cov.context.is_empty());
}

#[test]
fn cluster_split_by_range_judges_only_in_range_falls() {
    let p = prepared_inline(cluster());
    let job = plan(&p, 123.0, 200.0, on_hh_cc());
    // 前提：这个机位确实看不到区间外受害者 aa，而 cc / hh 都在画内。
    let w = p.world();
    let (aa, cc, hh) = (p.ix.actor("aa").unwrap(), p.ix.actor("cc").unwrap(), p.ix.actor("hh").unwrap());
    let all = [aa, cc, hh];
    for t in [123.0, 126.0, 140.0, 166.0] {
        let cam = job.camera_at(&p, t, 0.0);
        assert!(!screen_check(&w, &cam, job.aspect, aa, t, &all).unwrap().visible, "t={t} aa 应在画外");
        for a in [cc, hh] {
            assert!(screen_check(&w, &cam, job.aspect, a, t, &all).unwrap().visible, "t={t} {} 应可见", p.ix.actors()[a].id);
        }
    }
    let cov = job.key_coverage(&p);
    assert_eq!(summary_of(&cov), (1, 1, "pass"), "{:?}", cov.moments);
    let m = &cov.moments[0];
    assert_eq!(m["scope"], "partial");
    assert_eq!(m["fallsInRange"], 1);
    let req: Vec<String> = serde_json::from_value(m["required"].clone()).unwrap();
    assert!(req.contains(&"cc".into()) && req.contains(&"hh".into()) && !req.contains(&"aa".into()), "{req:?}");
    // 区间外受害者的同框率照常列出（这里是 0），但不拉低判定。
    assert_eq!(m["castVisible"]["aa"], 0.0, "{m}");
    let ev = m["atEvent"].as_array().unwrap();
    assert_eq!(ev.iter().find(|x| x["victim"] == "aa").unwrap()["status"], "outOfRange");
    assert_eq!(ev.iter().find(|x| x["victim"] == "cc").unwrap()["status"], "seen");
    assert!(!codes(&cov.diags).iter().any(|c| c.starts_with("keyMoment.coverage")), "{:?}", cov.diags);
    assert!(cov.notes.iter().any(|n| n.0 == "keyMoment.partial"), "{:?}", cov.notes);
    // 同一机位、区间覆盖整簇：aa 是区间内击倒的受害者，出画就是真实漏拍。
    let full = plan(&p, 96.0, 200.0, on_hh_cc()).key_coverage(&p);
    assert_eq!(summary_of(&full), (1, 0, "fail"));
    assert_eq!(full.moments[0]["status"], "missed");
    let aa_ev = full.moments[0]["atEvent"].as_array().unwrap().iter().find(|x| x["victim"] == "aa").unwrap().clone();
    assert_eq!(aa_ev["status"], "missed", "{aa_ev}");
}

#[test]
fn cluster_split_by_range_end_judges_only_earlier_fall() {
    let p = prepared_inline(cluster());
    let cov = plan(&p, 100.0, 122.0, json!({"mode": "auto"})).key_coverage(&p);
    assert_eq!(summary_of(&cov), (1, 1, "pass"), "{:?}", cov.moments);
    let m = &cov.moments[0];
    assert_eq!(m["scope"], "partial");
    assert_eq!(m["holdFrames"], 0);
    let mut req: Vec<String> = serde_json::from_value(m["required"].clone()).unwrap();
    req.sort();
    assert_eq!(req, ["aa", "hh"]);
    let ev = m["atEvent"].as_array().unwrap();
    assert_eq!(ev.iter().find(|x| x["victim"] == "cc").unwrap()["status"], "outOfRange");
    assert_eq!(ev.iter().find(|x| x["victim"] == "aa").unwrap()["status"], "seen");
    assert!(codes(&cov.diags).contains(&"keyMoment.holdTruncated@T120".into()), "{:?}", cov.diags);
}

#[test]
fn real_miss_in_range_still_fails_with_warning() {
    let p = prepared_inline(cluster());
    for (from, to) in [(100.0, 200.0), (123.0, 200.0), (120.0, 120.0)] {
        let cov = plan(&p, from, to, away()).key_coverage(&p);
        assert_eq!(summary_of(&cov), (1, 0, "fail"), "[{from},{to}] {:?}", cov.moments);
        let m = &cov.moments[0];
        assert_eq!(m["status"], "missed");
        assert!(m["atEvent"].as_array().unwrap().iter().any(|x| x["status"] == "missed"), "{m}");
        let d = cov.diags.iter().find(|d| d.0 == "keyMoment.coverage").unwrap_or_else(|| panic!("{:?}", cov.diags));
        assert!(d.2.starts_with("关键角色同框不足") && d.2.contains("缺 "), "{}", d.2);
        assert_eq!(cov.summary()["missed"], 1);
    }
}

#[test]
fn in_range_fall_without_frame_is_unsampled_not_pass() {
    let p = prepared_inline(cluster());
    let mut job = plan(&p, 100.0, 200.0, json!({"mode": "auto"}));
    // 模拟"区间内却没有输出帧"：去掉 125 之后的所有帧，T126 的击倒找不到帧。
    job.time.ticks.retain(|&t| t < 125.0);
    let cov = job.key_coverage(&p);
    assert_eq!(summary_of(&cov), (1, 0, "fail"), "{:?}", cov.moments);
    let m = &cov.moments[0];
    assert_eq!(m["status"], "unsampled", "{m}");
    let ev = m["atEvent"].as_array().unwrap();
    assert_eq!(ev.iter().find(|x| x["victim"] == "aa").unwrap()["status"], "seen");
    let cc = ev.iter().find(|x| x["victim"] == "cc").unwrap();
    assert_eq!(cc["status"], "unsampled");
    assert!(cc["frame"].is_null());
    let c = codes(&cov.diags);
    assert!(c.contains(&"keyMoment.unsampled@T120".into()), "{c:?}");
    assert!(!c.iter().any(|x| x.starts_with("keyMoment.coverage")), "未采到帧不能写成同框不足：{c:?}");
    assert_eq!(cov.summary()["unsampled"], 1);
}

// ------------------------------------------------------------------ 真实回放：camera-02 的 last-stand 局部渲染

const WIPE: &str = "out/acceptance/combat-01.FyBD1s/wipe.replay.json";
const LAST_STAND: &str = "out/acceptance/camera-02.b004Dd/last-stand.json";
const LAST_STAND_REPORT: &str = "out/acceptance/camera-02.b004Dd/clean/last-stand.report.json";

fn wipe() -> Option<Prepared> {
    let rp = load(WIPE)?;
    Some(studio_director::prepare(&rp, &ex(PRISM_VIS), &ex(PRISM_STAGE)).unwrap())
}

fn shot_file(rel: &str) -> Option<shot::ShotDoc> {
    Some(shot::load_str(&std::fs::read_to_string(load(rel)?).unwrap()).unwrap())
}

/// 新值 `a` 保留了旧值 `b` 的全部字段且取值相同（对象可以多出新字段）；数值允许 1e-9 误差（报告经过一次 JSON 往返）。
fn keeps_old(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-9,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| keeps_old(x, y)),
        (Value::Object(x), Value::Object(y)) => y.iter().all(|(k, w)| x.get(k).is_some_and(|v| keeps_old(v, w))),
        _ => a == b,
    }
}

#[test]
fn last_stand_range_counts_only_t1563_and_keeps_t1515_as_context() {
    let (Some(p), Some(shot)) = (wipe(), shot_file(LAST_STAND)) else { return };
    let job = Job::plan(&p, shot.clone());
    assert_eq!((job.from, job.to), (1523.0, 1612.0));
    let cov = job.key_coverage(&p);
    assert_eq!(summary_of(&cov), (1, 1, "pass"), "{:?}", cov.moments);
    let m = &cov.moments[0];
    assert_eq!(m["tick"], 1563.0);
    assert_eq!(m["scope"], "inRange");
    // T1515：击倒在区间外，只有停留段 [1523, 1535] 相交。列为上下文，不判失败、不给 warn。
    assert_eq!(cov.context.len(), 1);
    let c = &cov.context[0];
    assert_eq!(c["tick"], 1515.0);
    assert!(c["pass"].is_null());
    assert_eq!(c["atEvent"][0]["status"], "outOfRange");
    assert!(c["frames"].as_u64().unwrap() > 0);
    let warn = codes(&cov.diags);
    assert!(!warn.iter().any(|d| d.ends_with("@T1515")), "T1515 不应再有 warn：{warn:?}");
    assert!(!warn.iter().any(|d| d.starts_with("keyMoment.coverage")), "{warn:?}");
    let note = cov.notes.iter().find(|n| n.0 == "keyMoment.outOfRange" && n.1 == "T1515").unwrap_or_else(|| panic!("{:?}", cov.notes));
    assert!(note.2.contains("停留段") && note.2.contains("T1523") && note.2.contains("T1535"), "{}", note.2);

    // 旧字段兼容：T1563 的每个旧字段与修复前的 clean 报告一致（像素与机位不变，判定口径对完整在区间内的簇不变）。
    if let Some(rep) = load(LAST_STAND_REPORT) {
        let old: Value = serde_json::from_str(&std::fs::read_to_string(rep).unwrap()).unwrap();
        let old_m = old["keyMoments"].as_array().unwrap().iter().find(|x| x["tick"] == 1563.0).unwrap();
        for (k, v) in old_m.as_object().unwrap() {
            assert!(keeps_old(&m[k.as_str()], v), "T1563 字段 {k} 变了：旧 {v}，新 {}", m[k.as_str()]);
        }
        let old_t1515 = old["keyMoments"].as_array().unwrap().iter().find(|x| x["tick"] == 1515.0).unwrap();
        for k in ["frames", "allCastVisible", "holdAllVisible", "castVisible", "truncated", "window"] {
            assert!(keeps_old(&c[k], &old_t1515[k]), "T1515 上下文统计 {k} 应保留：旧 {}，新 {}", old_t1515[k], c[k]);
        }
    }
}

#[test]
fn last_stand_range_still_separates_legacy_and_hand_picked_baseline() {
    let (Some(p), Some(shot)) = (wipe(), shot_file(LAST_STAND)) else { return };
    // 旧的纯贪心分镜：T1563 必须判不合格。
    let mut legacy = shot.clone();
    legacy.camera.key_moments = Some(false);
    let old = Job::plan(&p, legacy).key_coverage(&p);
    assert_eq!(summary_of(&old), (1, 0, "fail"), "{:?}", old.moments);
    assert_eq!(old.moments[0]["status"], "missed");
    assert!(old.diags.iter().any(|d| d.0 == "keyMoment.coverage" && d.1 == "T1563"), "{:?}", old.diags);
    // 手选双主体固定机位（duel.json 的机位，区间换成 last-stand 的 [1523, 1612]）：必须判合格。
    if let Some(duel) = shot_file("out/acceptance/director-01.1vFN8m/duel.json") {
        let mut s = shot.clone();
        s.camera = duel.camera.clone();
        let cov = Job::plan(&p, s).key_coverage(&p);
        assert_eq!(summary_of(&cov), (1, 1, "pass"), "{:?}", cov.moments);
        assert_eq!(cov.context.len(), 1);
        // duel.json 自己的区间 [1490, 1612] 包含 T1515 的击倒：两簇都判定。
        let own = Job::plan(&p, duel).key_coverage(&p);
        assert_eq!(own.moments.len(), 2);
        assert!(own.context.is_empty());
    }
}
