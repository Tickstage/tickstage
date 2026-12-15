//! 关键时刻（击倒簇）自动机位与实际覆盖率回归。
//!
//! 覆盖率是纯 CPU 计算（按最终机位逐帧投影 + 遮挡射线），不需要 GPU。
//! 依赖 `out/acceptance/...` 真实模拟回放的用例在文件缺失时打印 SKIP；内联合成回放的用例总会运行，
//! 并且换了全部 id / 名字 / 位置，用来证明没有按名字或种子特判。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_director::camera::{first_person_view, point_in_other_actor, KeyMoment};
use studio_director::replay::ReplayIndex;
use studio_director::scene::Prepared;
use studio_director::session::Job;
use studio_director::shot::{self, ShotDoc, TimeMap};
use studio_director::{math, stage, visual};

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

fn prepared(replay: &Path, vis: &str, stg: &str) -> Prepared {
    studio_director::prepare(replay, &ex(vis), &ex(stg)).unwrap()
}

fn prepared_inline(replay: Value) -> Prepared {
    let ix = studio_director::replay::load_str(&replay.to_string()).unwrap();
    prepared_ix(ix)
}

fn prepared_ix(ix: ReplayIndex) -> Prepared {
    let vis_path = ex(PRISM_VIS);
    let vis = visual::load_str(&std::fs::read_to_string(&vis_path).unwrap()).unwrap();
    let st = stage::load_file(&ex(PRISM_STAGE)).unwrap();
    Prepared::new(ix, vis, vis_path.parent().unwrap().to_path_buf(), st)
}

fn doc(v: Value) -> ShotDoc {
    let mut base = json!({"format": "studio.director.shot", "version": 1, "output": {"width": 1280, "height": 720, "fps": 30}});
    for (k, x) in v.as_object().unwrap() {
        base[k] = x.clone();
    }
    shot::load_str(&base.to_string()).unwrap()
}

fn doc_file(rel: &str) -> Option<ShotDoc> {
    let p = load(rel)?;
    Some(shot::load_str(&std::fs::read_to_string(p).unwrap()).unwrap())
}

fn moment_at(job: &Job, tick: f64) -> &KeyMoment {
    job.keys.iter().find(|m| m.tick <= tick && tick <= m.last).unwrap_or_else(|| panic!("T{tick} 没有关键时刻"))
}

fn coverage_of(job: &Job, p: &Prepared, tick: f64) -> Value {
    let cov = job.key_coverage(p);
    cov.moments.iter().find(|m| m["tick"].as_f64().unwrap() <= tick && tick <= m["last"].as_f64().unwrap()).cloned().unwrap_or_else(|| panic!("T{tick} 不在覆盖统计里"))
}

/// 每个与区间相交、窗口未被截断的关键时刻都必须 pass。
fn assert_all_pass(name: &str, job: &Job, p: &Prepared) -> usize {
    let cov = job.key_coverage(p);
    let mut n = 0;
    for m in &cov.moments {
        if m["truncated"]["lead"] == true || m["truncated"]["hold"] == true {
            continue;
        }
        n += 1;
        assert!(m["pass"] == true, "{name}：关键时刻覆盖不合格 {}", serde_json::to_string(m).unwrap());
    }
    n
}

// ------------------------------------------------------------------ 真实模拟：同 tick 双倒下 + 遗留持续效果

#[test]
fn wipe_double_fall_auto_keeps_both_victims_with_lead_and_hold() {
    let Some(rp) = load("out/acceptance/combat-01.FyBD1s/wipe.replay.json") else { return };
    let p = prepared(&rp, PRISM_VIS, PRISM_STAGE);
    let shot = doc_file("out/acceptance/director-01.1vFN8m/withTail.json").unwrap_or_else(|| doc(json!({"range": {"fromTick": 1440, "toTick": 1612}, "camera": {"mode": "auto"}})));
    let job = Job::plan(&p, shot.clone());

    // 关键时刻按事件聚合：同 tick 两次击倒并成一簇，第二次的来源在更早倒下（遗留持续效果）。
    let m = moment_at(&job, 1563.0);
    assert_eq!(m.falls.len(), 2, "{m:?}");
    let lingering: Vec<_> = m.falls.iter().filter(|f| f.source_fell_at.is_some()).collect();
    assert_eq!(lingering.len(), 1, "应识别出一次来自已倒下来源的击倒：{m:?}");
    let src = lingering[0].by.clone().unwrap();
    assert!(lingering[0].source_fell_at.unwrap() < 1563.0);
    assert!(m.context.contains(&src), "已倒下的来源应作为尽量入画的上下文：{m:?}");
    for f in &m.falls {
        assert!(m.cast.contains(&f.victim));
    }
    assert!(m.lead() >= 14.0 && m.hold() >= 20.0, "提前量 {} / 停留 {}", m.lead(), m.hold());

    // 镜头：击倒那一 tick 的镜头是群像，主体含两名受害者，且从提前量开始一直拍到停留结束。
    let (_, s) = job.path.shot_at(1563.0).unwrap();
    assert_eq!(s.kind, "multi_fall");
    for f in &m.falls {
        assert!(s.subject_ids.contains(&f.victim), "{:?}", s.subject_ids);
    }
    assert!(s.start <= 1563.0 - 14.0 && s.end >= (1563.0 + 20.0f64).min(job.to), "镜头 {}–{}", s.start, s.end);

    // 实际覆盖：提前量、击倒当帧、停留都同框。
    let c = coverage_of(&job, &p, 1563.0);
    assert_eq!(c["pass"], true, "{c}");
    for x in c["atEvent"].as_array().unwrap() {
        assert_eq!(x["status"], "seen", "{c}");
    }

    // 校准：旧的纯贪心分镜（keyMoments:false）在同一份回放上必须判不合格，否则度量本身不可信。
    let mut legacy = shot.clone();
    legacy.camera.key_moments = Some(false);
    let old = Job::plan(&p, legacy);
    let c_old = coverage_of(&old, &p, 1563.0);
    assert_eq!(c_old["pass"], false, "旧分镜应判不合格：{c_old}");
}

#[test]
fn manual_duel_framing_passes_and_end_tick_is_inclusive() {
    let Some(rp) = load("out/acceptance/combat-01.FyBD1s/wipe.replay.json") else { return };
    let p = prepared(&rp, PRISM_VIS, PRISM_STAGE);
    // 手选的固定双主体机位：同一度量下应判合格（校准）。
    if let Some(duel) = doc_file("out/acceptance/director-01.1vFN8m/duel.json") {
        let job = Job::plan(&p, duel);
        let c = coverage_of(&job, &p, 1563.0);
        assert!(c["atEvent"].as_array().unwrap().iter().all(|x| x["status"] == "seen"), "{c}");
    }
    // end.json：toTick = 1563 含端点，最后一帧恰好落在 1563，击倒当帧有帧；停留被区间截断时给诊断。
    let end = doc_file("out/acceptance/director-01.1vFN8m/end.json").unwrap_or_else(|| {
        doc(json!({"range": {"fromTick": 1440, "toTick": 1563}, "speed": [{"fromTick": 1500, "toTick": 1563, "rate": 0.35}], "camera": {"mode": "auto"}}))
    });
    let job = Job::plan(&p, end);
    assert_eq!(*job.time.ticks.last().unwrap(), 1563.0);
    for (i, e) in p.ix.events().iter().enumerate() {
        if e.tick == 1563.0 {
            let f = job.time.frame_of(e.tick).unwrap_or_else(|| panic!("events[{i}] 没有帧"));
            assert_eq!(job.time.ticks[f], 1563.0);
        }
    }
    let cov = job.key_coverage(&p);
    assert!(cov.diags.iter().any(|d| d.0 == "keyMoment.holdTruncated"), "{:?}", cov.diags);
    let c = coverage_of(&job, &p, 1563.0);
    assert!(c["atEvent"].as_array().unwrap().iter().all(|x| x["status"] == "seen"), "{c}");
}

#[test]
fn time_map_range_end_is_inclusive_under_slowmo() {
    for (from, to, rate) in [(1440.0, 1563.0, 0.35), (0.0, 100.0, 1.0), (10.0, 10.5, 0.2), (3.0, 77.7, 0.6)] {
        let manual = [shot::SpeedSeg { from_tick: from, to_tick: to, rate }];
        let tm = TimeMap::build(from, to, 30, 20.0, &manual, &[]);
        assert_eq!(*tm.ticks.first().unwrap(), from);
        assert!((tm.ticks.last().unwrap() - to).abs() < 1e-9, "最后一帧 {} ≠ toTick {to}", tm.ticks.last().unwrap());
        assert!(tm.ticks.windows(2).all(|w| w[1] > w[0]));
        assert!(tm.frame_of(to).is_some());
        // 补帧的短步不应被当成慢放。
        let n = tm.frames();
        if n >= 3 {
            assert!((tm.rate_at_frame(n - 1) - tm.rate_at_frame(n - 3)).abs() < 0.2);
        }
    }
}

// ------------------------------------------------------------------ 其他真实回放回归

fn full_auto(p: &Prepared) -> Job {
    Job::plan(p, doc(json!({"camera": {"mode": "auto"}, "autoSlowmo": true})))
}

#[test]
fn seed7_every_knockout_is_framed() {
    let Some(rp) = load("out/acceptance/combat-01.FyBD1s/seed7.replay.json").or_else(|| load("examples/combat/prism-choir.replay.json")) else { return };
    let p = prepared(&rp, PRISM_VIS, PRISM_STAGE);
    let job = full_auto(&p);
    let n = assert_all_pass("seed7", &job, &p);
    assert!(n >= 1, "seed7 至少有一次非召唤单位击倒");
    // 可寻址：时间片 + 慢放里同一 tick 的机位与全片一致。
    let m = &job.keys[0];
    let slice = Job::plan(&p, doc(json!({"camera": {"mode": "auto"}, "range": {"fromTick": m.start - 30.0, "toTick": m.end}, "speed": [{"fromTick": m.tick - 5.0, "toTick": m.tick + 10.0, "rate": 0.3}]})));
    for t in [m.start, m.tick, m.last + 5.0] {
        let (a, b) = (job.camera_at(&p, t, 0.0), slice.camera_at(&p, t, 0.0));
        assert!(math::dist(a.eye, b.eye) < 1e-5, "t={t} 时间片机位应与全片一致");
    }
}

#[test]
fn seed11_knockouts_and_whole_summon_batch_are_framed() {
    let Some(rp) = load("out/acceptance/ai-01.VOPrHE/seed11/replay.json") else { return };
    let p = prepared(&rp, PRISM_VIS, PRISM_STAGE);
    let job = full_auto(&p);
    let n = assert_all_pass("seed11", &job, &p);
    assert!(n >= 3, "seed11 关键时刻数 {n}");
    // 每个 summon 镜头都包含同一批（同召唤者、8 tick 内）召唤出的全部单位，并且登场后整只入画（不被画框裁掉）。
    let w = p.world();
    let (mut units, mut frames) = (0, 0);
    for s in job.path.shots.iter().filter(|s| s.kind == "summon") {
        let e0 = &p.ix.events()[s.event.unwrap()];
        let owner = e0.extra.get("owner").cloned();
        let batch: Vec<usize> = p.ix.events().iter().filter(|x| x.kind == e0.kind && (x.tick - e0.tick).abs() < 8.0 && x.extra.get("owner").cloned() == owner).filter_map(|x| x.actor.as_deref().and_then(|a| p.ix.actor(a))).collect();
        for &a in &batch {
            assert!(s.subject_ids.contains(&p.ix.actors()[a].id), "召唤镜头 {} 漏了 {}：{:?}", s.reason, p.ix.actors()[a].id, s.subject_ids);
            units += 1;
        }
        let mut t = e0.tick + 2.0;
        while t < (e0.tick + 14.0).min(s.end) {
            let cam = job.camera_at(&p, t, 0.0);
            for &a in &batch {
                if let Some(sc) = studio_director::session::screen_check(&w, &cam, job.aspect, a, t, &batch) {
                    assert!(sc.visible && sc.whole, "{} t={t} {} 被裁或不可见", s.reason, p.ix.actors()[a].id);
                }
            }
            frames += 1;
            t += 2.0;
        }
    }
    assert!(units >= 2 && frames >= 3, "召唤镜头检查过少：{units} 个单位、{frames} 个时刻");
}

#[test]
fn three_faction_bramble_knockouts_frame_victim_and_killer() {
    let Some(rp) = load("examples/combat/bramble-gate.replay.json") else { return };
    let p = prepared(&rp, "examples/director/visuals.bramble_gate.json", "examples/director/stage.bramble_gate.json");
    let job = full_auto(&p);
    assert!(job.keys.len() >= 3, "三方混战应有 ≥3 次非召唤击倒：{}", job.keys.len());
    for m in &job.keys {
        for f in &m.falls {
            if let Some(b) = &f.by {
                if f.source_fell_at.is_none() && m.cast.contains(b) {
                    continue;
                }
                assert!(m.context.contains(b) || m.cast.contains(b), "{m:?}");
            }
        }
    }
    assert_all_pass("bramble-gate", &job, &p);
    // 旧算法跑过的整场分镜仍能出（镜头数不退化）。
    assert!(job.path.shots.len() >= 10);
}

// ------------------------------------------------------------------ 内联合成回放：换名字、换位置

/// 三名角色：大型 "boss" 角色 Q、两名小队成员 X / Y。X 在 T100 先倒下；T140 同一 tick：Q 打倒 Y，
/// 同时 Q 被 X 遗留的持续伤害打倒。T50 同一 tick Y 召唤出两只召唤物。
fn synthetic() -> Value {
    let mut frames = Vec::new();
    for t in 0..=180 {
        let tf = t as f64;
        let mut actors = vec![
            json!({"id": "q9", "pos": [4.0, 64.0, 6.0], "yaw": 180.0, "hp": if t >= 140 { 0.0 } else { 3000.0 - tf * 20.0 }, "maxHp": 3000.0, "action": if t >= 140 { "dead" } else { "idle" }, "alive": t < 140}),
            json!({"id": "xx", "pos": [-5.0, 64.0, -6.0], "yaw": 30.0, "hp": if t >= 100 { 0.0 } else { 300.0 }, "maxHp": 300.0, "action": if t >= 100 { "dead" } else { "idle" }, "alive": t < 100}),
            json!({"id": "yy", "pos": [-6.0 + tf.min(140.0) * 0.012, 64.0, 7.0], "yaw": 90.0, "hp": if t >= 140 { 0.0 } else { 300.0 }, "maxHp": 300.0, "action": if t >= 140 { "dead" } else { "move" }, "alive": t < 140}),
        ];
        if (50..140).contains(&t) {
            actors.push(json!({"id": "yy.pet.1", "pos": [-8.0, 64.0, 4.0], "yaw": 0.0, "hp": 50.0, "maxHp": 50.0, "action": "idle", "alive": true}));
            actors.push(json!({"id": "yy.pet.2", "pos": [-3.5, 64.0, 9.5], "yaw": 0.0, "hp": 50.0, "maxHp": 50.0, "action": "idle", "alive": true}));
        }
        frames.push(json!({"tick": t, "actors": actors}));
    }
    json!({
        "format": "studio.replay", "version": 1, "id": "synthetic-kq", "seed": 0, "tickRate": 20, "durationTicks": 180,
        "actors": [
            {"id": "q9", "team": "north", "role": "boss", "name": "Quartz Q", "maxHp": 3000},
            {"id": "xx", "team": "south", "role": "starcaller", "name": "Ex", "maxHp": 300},
            {"id": "yy", "team": "south", "role": "binder", "name": "Why", "maxHp": 300},
            {"id": "yy.pet.1", "team": "south", "role": "summon", "name": "Pet", "owner": "yy", "template": "pet", "removedTick": 140},
            {"id": "yy.pet.2", "team": "south", "role": "summon", "name": "Pet", "owner": "yy", "template": "pet", "removedTick": 140}
        ],
        "frames": frames,
        "events": [
            {"tick": 50, "type": "spawn", "actor": "yy.pet.1", "owner": "yy", "pos": [-8.0, 64.0, 4.0]},
            {"tick": 50, "type": "spawn", "actor": "yy.pet.2", "owner": "yy", "pos": [-3.5, 64.0, 9.5]},
            {"tick": 90, "type": "hit", "actor": "xx", "target": "q9", "ability": "ember_mark", "amount": 10, "hp": 1200},
            {"tick": 100, "type": "hit", "actor": "q9", "target": "xx", "ability": "crush", "amount": 300, "hp": 0},
            {"tick": 100, "type": "death", "actor": "xx", "ability": "crush", "by": "q9", "pos": [-5.0, 64.0, -6.0]},
            {"tick": 122, "type": "telegraph", "actor": "q9", "ability": "quake", "id": 7, "pos": [-4.4, 64.0, 7.0], "shape": "circle", "radius": 2.5, "duration": 18},
            {"tick": 140, "type": "area", "actor": "q9", "ability": "quake", "id": 7, "pos": [-4.4, 64.0, 7.0], "shape": "circle", "radius": 2.5, "hits": ["yy"]},
            {"tick": 140, "type": "hit", "actor": "q9", "target": "yy", "ability": "quake", "amount": 400, "hp": 0, "overkill": 100},
            {"tick": 140, "type": "death", "actor": "yy", "ability": "quake", "by": "q9", "pos": [-4.4, 64.0, 7.0]},
            {"tick": 140, "type": "hit", "actor": "xx", "target": "q9", "ability": "ember_mark_tick", "amount": 20, "hp": 0},
            {"tick": 140, "type": "death", "actor": "q9", "ability": "ember_mark_tick", "by": "xx", "pos": [4.0, 64.0, 6.0]}
        ]
    })
}

#[test]
fn synthetic_double_fall_lingering_source_and_summon_batch() {
    let p = prepared_inline(synthetic());
    let job = Job::plan(&p, doc(json!({"camera": {"mode": "auto"}})));
    assert_eq!(job.keys.len(), 2, "{:?}", job.keys);
    let m = moment_at(&job, 140.0);
    assert_eq!(m.falls.len(), 2);
    let q = m.falls.iter().find(|f| f.victim == "q9").unwrap();
    assert_eq!(q.by.as_deref(), Some("xx"));
    assert_eq!(q.source_fell_at, Some(100.0), "遗留伤害来源应识别为已在 T100 倒下");
    let y = m.falls.iter().find(|f| f.victim == "yy").unwrap();
    assert_eq!(y.cause_start, Some(122.0), "提前量应从致命预警开始");
    assert!(m.lead() >= 18.0 - 1e-9);
    let (_, s) = job.path.shot_at(140.0).unwrap();
    assert_eq!(s.kind, "multi_fall");
    assert!(s.subject_ids.contains(&"q9".to_string()) && s.subject_ids.contains(&"yy".to_string()));
    assert_all_pass("synthetic", &job, &p);
    // 同一 tick 的两只召唤物都在召唤镜头里。
    let sum = job.path.shots.iter().find(|s| s.kind == "summon").expect("应有召唤镜头");
    assert!(sum.subject_ids.contains(&"yy.pet.1".to_string()) && sum.subject_ids.contains(&"yy.pet.2".to_string()), "{:?}", sum.subject_ids);
    // 召唤镜头里两只召唤物在登场后都完整入画（不被画框裁掉）。
    let w = p.world();
    let mut checked = 0;
    for t in [51.0, 56.0, 62.0] {
        if job.path.shot_at(t).map(|(_, s)| s.kind.as_str()) != Some("summon") {
            continue;
        }
        checked += 1;
        let cam = job.camera_at(&p, t, 0.0);
        for id in ["yy.pet.1", "yy.pet.2"] {
            let a = p.ix.actor(id).unwrap();
            let sc = studio_director::session::screen_check(&w, &cam, job.aspect, a, t, &[a]).unwrap();
            assert!(sc.visible && sc.whole, "t={t} {id} 被裁");
        }
    }
    assert!(checked >= 2, "召唤镜头应覆盖登场后的检查时刻");
}

#[test]
fn manual_segments_still_override_key_moment_shots() {
    let p = prepared_inline(synthetic());
    let job = Job::plan(&p, doc(json!({"camera": {"mode": "auto"}, "segments": [{"fromTick": 130, "toTick": 150, "camera": {"mode": "orbit", "actor": "yy"}}]})));
    let (_, s) = job.path.shot_at(140.0).unwrap();
    assert_eq!(s.kind, "orbit", "手动段必须覆盖自动关键镜头");
    // 手动整段机位不受关键时刻影响，但覆盖率照常统计。
    let fixed = Job::plan(&p, doc(json!({"camera": {"mode": "fixed", "eye": [0.0, 90.0, 0.0], "target": [0.0, 64.0, 0.0]}})));
    assert_eq!(fixed.path.shots.len(), 1);
    assert_eq!(fixed.key_coverage(&p).moments.len(), 2);
}

// ------------------------------------------------------------------ 第一人称贴近大型角色

fn hugging() -> Value {
    let mut frames = Vec::new();
    for t in 0..=60 {
        // 小队成员从远处走到大型角色身边，正面贴住。
        let x = (8.0 - t as f64 * 0.2).max(1.2);
        frames.push(json!({"tick": t, "actors": [
            {"id": "big", "pos": [0.0, 64.0, 0.0], "yaw": 90.0, "hp": 100.0, "maxHp": 5000.0, "action": "idle", "alive": true},
            {"id": "me", "pos": [x, 64.0, 0.0], "yaw": 90.0, "hp": 100.0, "maxHp": 100.0, "action": "move", "alive": true}
        ]}));
    }
    json!({"format": "studio.replay", "version": 1, "id": "hug", "tickRate": 20, "durationTicks": 60,
        "actors": [{"id": "big", "team": "a", "role": "boss", "name": "Big"}, {"id": "me", "team": "b", "role": "guardian", "name": "Me"}],
        "frames": frames, "events": []})
}

#[test]
fn first_person_never_ends_up_inside_a_large_actor() {
    let p = prepared_inline(hugging());
    let w = p.world();
    let me = p.ix.actor("me").unwrap();
    // 判据是实际骨架部件（含近裁面余量），不是包围球。
    let inside = |job: &Job, t: f64| point_in_other_actor(&w, me, job.camera_at(&p, t, 0.0).eye, t);
    let fp = |extra: Value| {
        let mut cam = json!({"mode": "first_person", "actor": "me"});
        for (k, x) in extra.as_object().unwrap() {
            cam[k] = x.clone();
        }
        Job::plan(&p, doc(json!({"camera": cam})))
    };
    let off = fp(json!({"fpIntrusion": "off"}));
    assert!(inside(&off, 55.0), "夹具应确实让旧行为穿进大型角色");
    let push = fp(json!({}));
    let third = fp(json!({"fpIntrusion": "third_person"}));
    for t in [40.0, 50.0, 55.0, 60.0] {
        assert!(!inside(&push, t), "t={t} 缺省 push 仍在大型角色体内");
        assert!(!inside(&third, t), "t={t} third_person 降级仍在大型角色体内");
    }
    // 远处是纯第一人称（视点不动）；降级后不再隐藏自己的头（不会出现无头角色 + 准星）。
    let v2 = w.view(me, 2.0).unwrap();
    assert!(math::dist(push.camera_at(&p, 2.0, 0.0).eye, v2.eye) < 1e-4);
    assert!(push.fp_actor(&p, 2.0).is_some() && push.fp_actor(&p, 58.0).is_some());
    assert!(third.fp_actor(&p, 2.0).is_some());
    assert!(third.fp_actor(&p, 58.0).is_none());
    let spec = &third.path.shots[0].spec.clone().unwrap();
    assert!(first_person_view(&w, spec, 58.0).unwrap().degraded);
    assert!(!first_person_view(&w, spec, 2.0).unwrap().degraded);
}
