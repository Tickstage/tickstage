//! 第三人称锁定的角色倒下后：身体仍是画面主体（画内、不被墙挡、够大），过渡平滑，存活帧不受影响，复活后平滑回到肩位。
//! 倒下的角色从回放帧里找（alive 变 false 的开局演员），不写死角色名或 tick；有地形 / 去掉地形各跑一遍。

use std::path::PathBuf;

use serde_json::{json, Value};
use studio_director::camera::{manual_camera, occluded_by_world, Cam};
use studio_director::math::{self, V3};
use studio_director::replay;
use studio_director::scene::{project, Prepared};
use studio_director::session::Job;
use studio_director::shot::{self, CameraSpec};
use studio_director::{stage, visual};

const REPLAY: &str = "examples/combat/terrain/pillar-gate.replay.json";
const VISUALS: &str = "examples/director/terrain/visuals.pillar_gate.json";
const STAGE: &str = "examples/director/terrain/stage.pillar_gate.json";
/// 倒地动作（12 tick）加镜头过渡之后才要求身体稳定在画内。
const SETTLE: f64 = 24.0;

fn ex(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
}

fn replay_json() -> Value {
    serde_json::from_str(&std::fs::read_to_string(ex(REPLAY)).unwrap()).unwrap()
}

fn without_terrain(mut rj: Value) -> Value {
    rj.as_object_mut().unwrap().remove("terrain");
    rj
}

fn prepared(rj: &Value) -> Prepared {
    let ix = replay::load_str(&rj.to_string()).unwrap();
    let vis = visual::load_str(&std::fs::read_to_string(ex(VISUALS)).unwrap()).unwrap();
    let st = stage::load_file(&ex(STAGE)).unwrap();
    Prepared::new(ix, vis, ex("examples/director/terrain"), st)
}

fn third_person(actor: &str) -> Value {
    json!({"mode": "third_person", "actor": actor})
}

fn job(p: &Prepared, camera: Value) -> Job {
    let v = json!({"format": "studio.director.shot", "version": 1, "output": {"width": 640, "height": 360, "fps": 30}, "hud": false, "camera": camera});
    Job::plan(p, shot::load_str(&v.to_string()).unwrap())
}

/// 开局就在场、非召唤物、在回放中倒下的演员及其倒下 tick。
fn fallen_actors(rj: &Value) -> Vec<(String, f64)> {
    let summoned = |id: &str| {
        rj["actors"].as_array().unwrap().iter().any(|a| a["id"] == id && (a.get("owner").is_some() || a.get("template").is_some() || a["role"] == "summon"))
    };
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut seen_alive: Vec<String> = Vec::new();
    for f in rj["frames"].as_array().unwrap() {
        let tick = f["tick"].as_f64().unwrap();
        for a in f["actors"].as_array().unwrap() {
            let id = a["id"].as_str().unwrap().to_string();
            let alive = a["alive"].as_bool().unwrap_or(true);
            if alive && tick <= 1.0 && !summoned(&id) && !seen_alive.contains(&id) {
                seen_alive.push(id.clone());
            }
            if !alive && seen_alive.contains(&id) && !out.iter().any(|(o, _)| *o == id) {
                out.push((id, tick));
            }
        }
    }
    out
}

/// 回放副本：`id` 在 `from` 之后的帧全部改成 `alive`（复活 / 从未倒下）。
fn with_alive_from(rj: &Value, id: &str, from: f64, alive: bool) -> Value {
    let mut rj = rj.clone();
    for f in rj["frames"].as_array_mut().unwrap() {
        if f["tick"].as_f64().unwrap() < from {
            continue;
        }
        for a in f["actors"].as_array_mut().unwrap() {
            if a["id"] == id {
                a["alive"] = json!(alive);
                if alive && a["hp"].as_f64().unwrap_or(0.0) <= 0.0 {
                    a["hp"] = json!(a["maxHp"].as_f64().unwrap_or(100.0) * 0.3);
                }
            }
        }
    }
    rj
}

fn turn_deg(a: &Cam, b: &Cam) -> f32 {
    let f0 = math::norm(math::sub(a.target, a.eye));
    let f1 = math::norm(math::sub(b.target, b.eye));
    math::dot(f0, f1).clamp(-1.0, 1.0).acos().to_degrees()
}

struct FallStats {
    frames: u32,
    framed: u32,
    /// 与可见率评分同一判据：中心在画内、不被舞台或其他演员挡住、机位不贴着其他演员。
    seen: u32,
    min_size: f32,
    worst_turn: (f32, f64),
    worst_step: (f32, f64),
}

/// 倒下后逐帧（30 fps）：身体中心落在画面内框（|x|,|y| < 0.8）且不被地形挡住算"在画"，按评分判据算"可见"；另记身体在画面上的最小尺寸、
/// 以及倒下前 10 tick 到倒下后 40 tick 之间的最大单帧转角与相对位移（角色没倒下的回放副本上同样统计，作为对照）。
fn fall_stats(p: &Prepared, actor: &str, died: f64) -> FallStats {
    let j = job(p, third_person(actor));
    let w = p.world();
    let me = p.ix.actor(actor).unwrap();
    let frame = p.ix.tick_rate() / 30.0;
    let end = p.ix.duration().min(died + 400.0);
    let mut s = FallStats { frames: 0, framed: 0, seen: 0, min_size: f32::MAX, worst_turn: (0.0, 0.0), worst_step: (0.0, 0.0) };
    let mut prev: Option<Cam> = None;
    let mut t = died - 10.0;
    while t <= end {
        let cam = j.path.at(t);
        if let Some(pc) = prev.filter(|_| t <= died + 40.0) {
            let turn = turn_deg(&pc, &cam);
            if turn > s.worst_turn.0 {
                s.worst_turn = (turn, t);
            }
            let step = math::dist(pc.eye, cam.eye) / math::dist(cam.eye, cam.target).max(1.0);
            if step > s.worst_step.0 {
                s.worst_step = (step, t);
            }
        }
        prev = Some(cam);
        let v = w.view(me, t).unwrap();
        if t >= died + SETTLE && !v.alive {
            s.frames += 1;
            let q = project(&cam, j.aspect, v.center);
            let walled = w.stage.occluded(cam.eye, v.center, 0.9).is_some();
            if q.is_some_and(|q| q[0].abs() < 0.8 && q[1].abs() < 0.8) && !walled {
                s.framed += 1;
            }
            if q.is_some_and(|q| q[0].abs() < 1.0 && q[1].abs() < 1.0) && !occluded_by_world(&w, cam.eye, v.center, &[me], t) {
                s.seen += 1;
            }
            if let Some(q) = q {
                s.min_size = s.min_size.min(v.radius / (q[2] * (cam.fov.to_radians() * 0.5).tan()));
            }
        }
        t += frame;
    }
    s
}

fn check_fallen_framing(rj: &Value, label: &str) {
    let falls = fallen_actors(rj);
    assert!(falls.len() >= 2, "{label}：回放里倒下的开局演员太少：{falls:?}");
    let p = prepared(rj);
    for (actor, died) in falls {
        if p.ix.duration() - died < SETTLE + 30.0 {
            continue;
        }
        let s = fall_stats(&p, &actor, died);
        // 对照：同一角色在同一时段不倒下时，镜头本来就有的转身 / 位移（朝向变化、换肩）。
        let r = fall_stats(&prepared(&with_alive_from(rj, &actor, died, true)), &actor, died);
        let ratio = s.framed as f32 / s.frames.max(1) as f32;
        eprintln!("{label} {actor}（T{died} 倒下）：{}/{} 帧在画内且未被墙挡，{} 帧按评分判据可见，最小画面尺寸 {:.2}，最大转角 {:.2}° @T{:.1}（不倒下 {:.2}°），最大相对位移 {:.3} @T{:.1}（不倒下 {:.3}）",
            s.framed, s.frames, s.seen, s.min_size, s.worst_turn.0, s.worst_turn.1, r.worst_turn.0, s.worst_step.0, s.worst_step.1, r.worst_step.0);
        assert!(ratio >= 0.97, "{label} {actor}：倒下后只有 {}/{} 帧身体在画内且未被墙挡", s.framed, s.frames);
        // 站在尸体旁的演员（pillar-gate 的 keeper）会挡掉少量帧，见 docs/director-terrain.md。
        assert!(s.seen as f32 >= 0.9 * s.frames as f32, "{label} {actor}：倒下后只有 {}/{} 帧按评分判据可见", s.seen, s.frames);
        assert!(s.min_size >= 0.2, "{label} {actor}：倒下的身体在画面上太小（{:.2}）", s.min_size);
        assert!(s.worst_turn.0 < r.worst_turn.0.max(3.0) + 1.0, "{label} {actor}：倒下过渡 T{:.1} 单帧转角 {:.2}°（不倒下 {:.2}°）", s.worst_turn.1, s.worst_turn.0, r.worst_turn.0);
        assert!(s.worst_step.0 < r.worst_step.0.max(0.03) * 1.5, "{label} {actor}：倒下过渡 T{:.1} 单帧相对位移 {:.3}（不倒下 {:.3}）", s.worst_step.1, s.worst_step.0, r.worst_step.0);
    }
}

#[test]
fn fallen_actor_stays_the_subject_with_terrain() {
    check_fallen_framing(&replay_json(), "有地形");
}

#[test]
fn fallen_actor_stays_the_subject_without_terrain() {
    check_fallen_framing(&without_terrain(replay_json()), "无地形");
}

fn spec(actor: &str) -> CameraSpec {
    serde_json::from_value(third_person(actor)).unwrap()
}

fn raw(p: &Prepared, actor: &str, t: f64) -> Cam {
    manual_camera(&p.world(), &spec(actor), t, 16.0 / 9.0)
}

fn same(a: &Cam, b: &Cam) -> bool {
    a.eye == b.eye && a.target == b.target && a.fov == b.fov
}

/// 单个肩位的原始机位（不经整段规划与地形平滑）：倒下之前与"该角色从未倒下"的回放逐样本一致；倒下之后才不同。
#[test]
fn living_raw_camera_is_untouched() {
    let rj = replay_json();
    for (actor, died) in fallen_actors(&rj) {
        let (dies, lives) = (prepared(&rj), prepared(&with_alive_from(&rj, &actor, died, true)));
        let mut t = 0.0;
        while t < died {
            assert!(same(&raw(&dies, &actor, t), &raw(&lives, &actor, t)), "{actor} t={t}：倒下之前的机位被改动");
            t += 0.25;
        }
        let late = died + SETTLE;
        if late < dies.ix.duration() {
            assert!(!same(&raw(&dies, &actor, late), &raw(&lives, &actor, late)), "{actor} t={late}：倒下之后机位没有变化");
        }
    }
}

/// 整段机位路径：肩位规划是整段全局最优、地形收臂 / 抬高有前瞻与限速，倒下后的机位会往前影响一小段。
/// 倒下前 60 tick 以外与"从未倒下"的回放逐样本一致；这 60 tick 内角色按评分判据可见的帧不少于对照。
#[test]
fn living_path_changes_only_shortly_before_the_fall() {
    const LOOKAHEAD: f64 = 60.0;
    for rj in [replay_json(), without_terrain(replay_json())] {
        for (actor, died) in fallen_actors(&rj) {
            let (dies, lives) = (prepared(&rj), prepared(&with_alive_from(&rj, &actor, died, true)));
            let (jd, jl) = (job(&dies, third_person(&actor)), job(&lives, third_person(&actor)));
            let me = dies.ix.actor(&actor).unwrap();
            let (mut first_diff, mut seen_d, mut seen_l) = (None, 0, 0);
            let mut t = 0.0;
            while t < died {
                let (a, b) = (jd.path.at(t), jl.path.at(t));
                if !same(&a, &b) {
                    first_diff.get_or_insert(t);
                }
                if t >= died - LOOKAHEAD {
                    let seen = |p: &Prepared, c: &Cam| {
                        let w = p.world();
                        let v = w.view(me, t).unwrap();
                        project(c, jd.aspect, v.center).is_some_and(|q| q[0].abs() < 1.0 && q[1].abs() < 1.0) && !occluded_by_world(&w, c.eye, v.center, &[me], t)
                    };
                    seen_d += seen(&dies, &a) as u32;
                    seen_l += seen(&lives, &b) as u32;
                }
                t += 0.25;
            }
            eprintln!("{actor}（T{died} 倒下）：机位路径从 {first_diff:?} 起不同；倒下前 {LOOKAHEAD} tick 可见样本 {seen_d}（对照 {seen_l}）");
            assert!(first_diff.is_none_or(|f| f >= died - LOOKAHEAD), "{actor}：T{first_diff:?} 起机位就变了（倒下在 T{died}）");
            assert!(seen_d >= seen_l, "{actor}：倒下前 {LOOKAHEAD} tick 可见样本 {seen_d} < 对照 {seen_l}");
        }
    }
}

/// 复活：从倒地机位平滑回到肩位，之后与从未倒下的回放一致。
#[test]
fn revive_returns_smoothly_to_the_shoulder() {
    let rj = replay_json();
    let (actor, died) = fallen_actors(&rj).into_iter().next().unwrap();
    for dead_for in [6.0, 30.0] {
        let back = died + dead_for;
        let revived = prepared(&with_alive_from(&rj, &actor, back, true));
        let lives = prepared(&with_alive_from(&rj, &actor, died, true));
        let mut prev: Option<V3> = None;
        let mut worst = (0.0f32, 0.0f64);
        let mut t = died - 4.0;
        while t < back + 60.0 {
            let e = raw(&revived, &actor, t).eye;
            if let Some(pe) = prev {
                let d = math::dist(pe, e);
                if d > worst.0 {
                    worst = (d, t);
                }
            }
            prev = Some(e);
            // 过渡约 1 秒（24 tick），之后不应再有任何差别。
            if t >= back + 30.0 {
                assert!(same(&raw(&revived, &actor, t), &raw(&lives, &actor, t)), "{actor} t={t}：复活过渡结束后没有回到肩位");
            }
            t += 0.25;
        }
        eprintln!("{actor} 倒地 {dead_for} tick 后复活：原始机位每 0.25 tick 最大位移 {:.3} @T{:.2}", worst.0, worst.1);
        assert!(worst.0 < 0.3, "{actor} 倒地 {dead_for} tick 后复活：T{:.2} 原始机位跳了 {:.3} 格", worst.1, worst.0);
    }
}
