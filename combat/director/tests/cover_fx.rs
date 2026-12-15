//! 被取消的合同投射物：弹道按回放的取消时刻 / 取消点终止，不穿墙、不画墙后命中、不补伤害、不改回放。
//!
//! 全部用合成回放（不依赖 out/ 下的验收产物）。断言里的 tick、位置、障碍都从回放的 object_end / cancel 事件推出，
//! 不写死角色、技能或 tick。GPU 用例在没有可用适配器时打印 SKIP 并返回。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_director::camera::Cam;
use studio_director::fx::{near_fade, part_radius, FxCtx, FxInst, FxOut, FxPlan, NEAR_FADE_END};
use studio_director::geom::{Blend, Unit};
use studio_director::math::{self, V3};
use studio_director::replay::{self, terrain::seg_aabb};
use studio_director::scene::{project, Prepared};
use studio_director::session::{self, Job, Renderer};
use studio_director::{shot, stage, visual};

fn ex(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
}

const STAGE: &str = "examples/director/terrain/stage.pillar_gate.json";
const FLOOR: f64 = 64.0;
const ORANGE: [f32; 4] = [1.0, 0.5, 0.25, 1.0];

/// 可调的合成场景：施法者 c 在 +z，目标 t 在 −z，中间一面沿 x 的墙（z ∈ [−0.5, 0.5]）。
#[derive(Clone)]
struct Spec {
    names: [&'static str; 4], // 施法者、目标、技能、墙
    wall: bool,
    cancel: Option<Option<[f64; 3]>>, // None=不取消（命中）；Some(None)=取消但无 pos；Some(Some(p))=取消于 p
    cancel_tick: f64,
    target_moves: bool,
    caster_moves: bool,
    prims: Value,
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            names: ["c", "t", "orb", "w"],
            wall: true,
            cancel: Some(Some([0.0, FLOOR, 0.5])),
            cancel_tick: 40.0,
            target_moves: false,
            caster_moves: false,
            prims: json!([{"kind": "projectile", "style": "orb", "size": 0.38, "arc": 0.3, "color": ORANGE, "color2": ORANGE}]),
        }
    }
}

const LAUNCH: f64 = 10.0;
const DURATION: f64 = 30.0;

fn replay_json(s: &Spec) -> Value {
    let [c, t, ab, w] = s.names;
    let caster = |tick: f64| -> [f64; 3] {
        if !s.caster_moves || tick <= LAUNCH {
            [0.0, FLOOR, 8.0]
        } else if tick <= 22.0 {
            [8.0 * (tick - LAUNCH) / 12.0, FLOOR, 8.0]
        } else {
            // 绕过墙端走到墙的另一侧。
            [8.0, FLOOR, 8.0 - 11.0 * ((tick - 22.0) / 18.0).min(1.0)]
        }
    };
    let target = |tick: f64| -> [f64; 3] { if s.target_moves { [4.0 * (tick / 15.0).sin(), FLOOR, -8.0 + 2.0 * (tick / 20.0).cos()] } else { [0.0, FLOOR, -8.0] } };
    let frames: Vec<Value> = (0..=80)
        .step_by(2)
        .map(|k| {
            let k = k as f64;
            json!({"tick": k, "actors": [
                {"id": c, "pos": caster(k), "yaw": 0, "hp": 10, "maxHp": 10, "action": "idle", "alive": true},
                {"id": t, "pos": target(k), "yaw": 180, "hp": 10, "maxHp": 10, "action": "idle", "alive": true},
            ]})
        })
        .collect();
    let mut events = vec![json!({"tick": LAUNCH, "type": "projectile", "actor": c, "target": t, "ability": ab, "pos": caster(LAUNCH), "id": 1, "to": target(LAUNCH), "duration": DURATION, "cover": true})];
    match s.cancel {
        None => events.push(json!({"tick": LAUNCH + DURATION, "type": "hit", "actor": c, "target": t, "ability": ab, "amount": 5})),
        Some(pos) => {
            let mut e = json!({"tick": s.cancel_tick, "type": "cancel", "actor": c, "target": t, "ability": ab, "ref": 1, "kind": "projectile", "reason": "obstructed", "obstacle": w});
            match pos {
                Some(p) => e["pos"] = json!(p),
                None => {
                    e["reason"] = json!("target_lost");
                    e.as_object_mut().unwrap().remove("obstacle");
                }
            }
            events.push(e);
        }
    }
    let mut r = json!({
        "format": replay::FORMAT, "version": 1, "id": "cover-fx", "tickRate": 20, "durationTicks": 80,
        "actors": [{"id": c, "team": "x", "role": "boss", "name": "C"}, {"id": t, "team": "y", "role": "caster", "name": "T"}],
        "frames": frames, "events": events,
    });
    if s.wall {
        r["terrain"] = json!({"model": "xz-boxes", "floor": FLOOR, "obstacles": [{"id": w, "min": [-6, 64, -0.5], "max": [6, 68, 0.5]}]});
    }
    r
}

fn prepare_json(r: &Value, s: &Spec) -> Prepared {
    let ix = replay::load_str(&r.to_string()).unwrap();
    let vis = json!({"format": visual::FORMAT, "version": 1, "abilities": {s.names[2]: {"projectile": s.prims}}, "defaults": {"hit": [], "cancel": []}});
    let vis = visual::load_str(&vis.to_string()).unwrap();
    Prepared::new(ix, vis, ex("examples/director/terrain"), stage::load_file(&ex(STAGE)).unwrap())
}

fn prepare(s: &Spec) -> Prepared {
    prepare_json(&replay_json(s), s)
}

fn render(p: &Prepared, t: f64, eye: V3) -> FxOut {
    let anchors = HashMap::new();
    let c = FxCtx { t, index: &p.ix, anchors: &anchors, stage: &p.stage, eye, cam_right: [1.0, 0.0, 0.0], cam_up: [0.0, 1.0, 0.0], particles: true, visuals: &p.vis };
    let mut out = FxOut::default();
    p.fx.render(&c, &mut out);
    out
}

const FAR: V3 = [30.0, 90.0, 0.0];

/// 只画一个实例（同帧其它对象的几何不混进断言）。
fn render_one(p: &Prepared, inst: &FxInst, t: f64, eye: V3) -> FxOut {
    let plan = FxPlan { insts: vec![inst.clone()], slow: Vec::new(), mods: HashMap::new(), max_life: inst.end - inst.start };
    let anchors = HashMap::new();
    let c = FxCtx { t, index: &p.ix, anchors: &anchors, stage: &p.stage, eye, cam_right: [1.0, 0.0, 0.0], cam_up: [0.0, 1.0, 0.0], particles: true, visuals: &p.vis };
    let mut out = FxOut::default();
    plan.render(&c, &mut out);
    out
}

/// 回放里被取消的合同投射物实例（由 object_end 推出，不认 id / tick）。
fn cancelled(p: &Prepared) -> Vec<&FxInst> {
    let ix = &p.ix;
    let v: Vec<&FxInst> = p.fx.insts.iter().filter(|i| matches!(i.kind.as_str(), "projectile" | "beam") && ix.object_end.get(&i.event).is_some_and(|o| o.cancelled)).collect();
    for i in &v {
        let o = ix.object_end[&i.event];
        let s = i.stop.expect("被取消的对象必须带终止信息");
        assert_eq!((s.event, s.tick), (o.event, o.tick), "终止信息来自配对出的 cancel 事件");
        assert_eq!(i.end, o.tick.max(i.start + 1.0), "生命周期在取消时刻结束");
        assert_eq!(i.arrival, None, "被取消的对象没有命中");
    }
    v
}

/// 区间 [a, b) 内的取样 tick：整数、小数，且乱序。
fn ticks(a: f64, b: f64) -> Vec<f64> {
    let mut v: Vec<f64> = (0..).map(|k| a + k as f64 * 0.37).take_while(|t| *t < b).collect();
    v.extend([a, b - 0.5, b - 0.01, (a + b) * 0.5]);
    v.retain(|t| *t >= a && *t < b);
    let n = v.len();
    (0..n).map(|i| v[(i * 7919) % n]).collect()
}

/// 帧里所有特效几何点：部件中心、条带顶点、粒子。
fn fx_points(o: &FxOut) -> Vec<V3> {
    let mut v: Vec<V3> = o.parts.iter().map(|p| p.center()).collect();
    v.extend(o.add.mesh.positions.iter().copied());
    v.extend(o.alpha.mesh.positions.iter().copied());
    v.extend(o.particles.iter().map(|q| q.position));
    v
}

fn head(o: &FxOut) -> V3 {
    // 光球 / 箭头 / 晶片：所有部件中心的平均（它们都贴着弹头）。
    let n = o.parts.len().max(1) as f32;
    let s = o.parts.iter().fold([0.0; 3], |a, p| math::add(a, p.center()));
    math::mul(s, 1.0 / n)
}

fn xz(p: V3) -> V3 {
    [p[0], 0.0, p[2]]
}

/// 核心断言：取消前每个特效点都在发射点一侧，弹头从未越过回放给出的撞墙点；取消后什么都不画；目标没有受击闪光。
fn assert_stops_at_cancel(p: &Prepared, what: &str) -> usize {
    assert_stops(p, what, true)
}

fn assert_stops(p: &Prepared, what: &str, no_flash: bool) -> usize {
    let ix = &p.ix;
    let evs = ix.events();
    let mut checked = 0;
    for inst in cancelled(p) {
        let e = &evs[inst.event];
        let ce = &evs[inst.stop.unwrap().event];
        let launch = math::f3(e.pos.unwrap());
        let stop = math::f3(ce.pos.expect("本断言只用于带 pos 的取消"));
        let dir = math::norm(xz(math::sub(stop, launch)));
        let reach = math::dot(xz(math::sub(stop, launch)), dir);
        let wall = ce.text("obstacle").and_then(|id| ix.terrain.as_ref()?.obstacle(id)).map(|o| (o.min_f(), o.max_f()));
        for t in ticks(inst.start, inst.end) {
            let o = render_one(p, inst, t, FAR);
            assert_eq!(o.active.len(), 1, "{what} t={t} 取消前实例应活跃");
            for q in fx_points(&o) {
                let along = math::dot(xz(math::sub(q, launch)), dir);
                assert!(along <= reach + 1e-3, "{what} t={t} 特效点 {q:?} 越过了撞墙点（{along:.3} > {reach:.3}）");
                if let Some((min, max)) = wall {
                    let a = [launch[0], q[1], launch[2]];
                    assert!(seg_aabb(a, q, [min[0] + 1e-3, min[1], min[2] + 1e-3], [max[0] - 1e-3, max[1], max[2] - 1e-3]).is_none(), "{what} t={t} 特效点 {q:?} 在墙里或墙后");
                }
            }
            checked += 1;
        }
        // 取消前一瞬：弹头贴着撞墙点，离目标很远。
        // 弹头 = 沿飞行方向最靠前的部件（光束取光端，箭取箭尖）。
        let last = render_one(p, inst, inst.end - 0.01, FAR);
        let h = last.parts.iter().map(|q| q.center()).max_by(|a, b| math::dot(xz(math::sub(*a, launch)), dir).total_cmp(&math::dot(xz(math::sub(*b, launch)), dir))).expect("取消前一瞬仍应画出弹头");
        assert!(math::dist(xz(h), xz(stop)) < 0.8, "{what} 取消时刻弹头应在撞墙点（{h:?} vs {stop:?}）");
        if let Some(tg) = e.target.as_deref().and_then(|w| ix.actor(w)) {
            let tp = ix.sample(tg, inst.end).unwrap().pos;
            assert!(math::dist(xz(h), xz(tp)) > 3.0, "{what} 弹头不应到达目标");
        }
        // 取消之后（含任意小数 tick）：这个对象的弹道、光束、目标身上的表现都不再画（发射点 / 字幕类绑定不受影响）。
        for t in [inst.end, inst.end + 0.01, inst.end + 0.5, inst.end + 3.3] {
            let o = render(p, t, FAR);
            for &k in &o.active {
                let x = &p.fx.insts[k];
                if x.event != inst.event {
                    continue;
                }
                let anchor = x.prim.s("anchor").unwrap_or("");
                assert!(
                    !matches!(x.kind.as_str(), "projectile" | "beam" | "flash" | "sparks" | "pillar" | "model" | "bubble") && !anchor.starts_with("target"),
                    "{what} t={t} 取消后仍在画 {} {}",
                    x.kind,
                    x.source
                );
            }
        }
        if let Some(tg) = e.target.as_deref().filter(|_| no_flash) {
            for t in ticks(inst.start, inst.end + 20.0) {
                assert_eq!(p.fx.actor_mods(tg, t).0, None, "{what} 目标不应出现受击闪光");
            }
        }
    }
    checked
}

fn fingerprint(o: &FxOut) -> String {
    let parts: Vec<String> = o.parts.iter().map(|p| format!("{:?}{:?}{:?}{:?}", p.unit, p.blend, p.color, p.m.cols)).collect();
    format!("{}|{:?}|{:?}|{:?}", parts.join(";"), o.add.mesh.positions, o.particles.iter().map(|q| q.position).collect::<Vec<_>>(), o.active)
}

// ------------------------------------------------------------------ 语义

#[test]
fn cancelled_orb_stops_at_the_wall_at_the_cancel_tick() {
    let p = prepare(&Spec::default());
    assert_eq!(cancelled(&p).len(), 1);
    assert!(assert_stops_at_cancel(&p, "orb") > 50);
    // 回放本身没有被改：规范化输出里仍然只有原来的事件，没有新增 hit。
    let r = replay_json(&Spec::default());
    let canon: Value = serde_json::from_str(&p.ix.canonical_json()).unwrap();
    assert_eq!(canon["events"].as_array().unwrap().len(), r["events"].as_array().unwrap().len());
    assert!(!canon["events"].as_array().unwrap().iter().any(|e| e["type"] == "hit"));
}

#[test]
fn uncancelled_twin_still_reaches_the_target_on_schedule() {
    let s = Spec { cancel: None, ..Spec::default() };
    let p = prepare(&s);
    let ix = &p.ix;
    assert!(cancelled(&p).is_empty());
    let inst = p.fx.insts.iter().find(|i| i.kind == "projectile").unwrap();
    assert!(inst.stop.is_none());
    let hit = ix.events().iter().position(|e| e.kind == "hit").unwrap();
    assert_eq!(inst.arrival, Some(hit), "命中仍按对象匹配");
    assert_eq!(inst.end, ix.events()[hit].tick);
    let tg = ix.actor(ix.events()[inst.event].target.as_deref().unwrap()).unwrap();
    let h = head(&render(&p, inst.end - 0.01, FAR));
    assert!(math::dist(h, math::add(ix.sample(tg, inst.end).unwrap().pos, [0.0, 1.1, 0.0])) < 0.3, "未取消：弹头到达目标胸口 {h:?}");
    // 序列化：未取消的实例不带 stop 字段（旧报告字节不变）。
    assert!(serde_json::to_value(inst).unwrap().get("stop").is_none());
}

#[test]
fn cancel_without_pos_stops_midflight_on_the_nominal_schedule() {
    let s = Spec { cancel: Some(None), cancel_tick: 25.0, ..Spec::default() };
    let p = prepare(&s);
    let inst = cancelled(&p)[0];
    let st = inst.stop.unwrap();
    assert!(st.pos.is_none());
    assert_eq!(st.planned, LAUNCH + DURATION);
    let ix = &p.ix;
    let e = &ix.events()[inst.event];
    let launch = math::add(math::f3(e.pos.unwrap()), [0.0, 1.1, 0.0]);
    let tg = math::add(ix.sample(ix.actor(e.target.as_deref().unwrap()).unwrap(), inst.end).unwrap().pos, [0.0, 1.1, 0.0]);
    let total = math::dist(xz(launch), xz(tg));
    let mut last = 0.0;
    for t in [11.0, 15.0, 20.0, 24.99] {
        let h = head(&render(&p, t, FAR));
        let k = math::dist(xz(launch), xz(h)) / total;
        assert!(k >= last - 1e-4, "单调前进");
        last = k;
        // 名义时长 30 tick，取消在第 15 tick：最多走到一半多一点（含缓动），绝不到目标。
        assert!(k < 0.7, "t={t} 无 pos 的取消不应压缩时间飞到目标（进度 {k:.2}）");
    }
    assert!(render(&p, 25.0, FAR).active.is_empty(), "取消时刻结束");
}

#[test]
fn moving_target_and_moving_caster_do_not_bend_a_cancelled_flight() {
    let base = prepare(&Spec::default());
    let moved = prepare(&Spec { target_moves: true, caster_moves: true, ..Spec::default() });
    assert!(assert_stops_at_cancel(&moved, "移动") > 50);
    let inst = cancelled(&base)[0];
    for t in ticks(inst.start, inst.end) {
        let (a, b) = (head(&render(&base, t, FAR)), head(&render(&moved, t, FAR)));
        assert!(math::dist(a, b) < 1e-3, "t={t} 已发出的弹体不随施法者 / 目标移动而改道：{a:?} vs {b:?}");
    }
}

#[test]
fn moving_target_uncancelled_still_tracks_the_target() {
    let p = prepare(&Spec { cancel: None, target_moves: true, ..Spec::default() });
    let ix = &p.ix;
    let inst = p.fx.insts.iter().find(|i| i.kind == "projectile").unwrap();
    let tg = ix.actor(ix.events()[inst.event].target.as_deref().unwrap()).unwrap();
    let h = head(&render(&p, inst.end - 0.01, FAR));
    assert!(math::dist(h, math::add(ix.sample(tg, inst.end - 0.01).unwrap().pos, [0.0, 1.1, 0.0])) < 0.3, "未取消的追踪弹仍落在移动目标身上");
}

#[test]
fn every_flight_kind_on_the_same_mechanism_stops() {
    let kinds = [
        json!([{"kind": "projectile", "style": "arrow", "size": 0.3, "color": ORANGE, "color2": ORANGE}]),
        json!([{"kind": "projectile", "style": "shard", "size": 0.5, "color": ORANGE, "color2": ORANGE}]),
        json!([{"kind": "beam", "width": 0.3, "color": ORANGE, "color2": ORANGE}]),
        json!([{"kind": "beam", "toForward": 30.0, "width": 0.3, "color": ORANGE, "color2": ORANGE}]),
        json!([{"kind": "projectile", "from": "actorHead", "to": "targetFeet", "arc": 1.5, "size": 0.4, "color": ORANGE, "color2": ORANGE}]),
    ];
    for (i, prims) in kinds.into_iter().enumerate() {
        let p = prepare(&Spec { prims: prims.clone(), caster_moves: i % 2 == 0, target_moves: true, ..Spec::default() });
        assert!(assert_stops_at_cancel(&p, &format!("kinds[{i}] {prims}")) > 50);
    }
}

#[test]
fn objects_launched_on_the_same_tick_settle_independently() {
    let s = Spec::default();
    let mut r = replay_json(&s);
    let ev = r["events"].as_array().unwrap().clone();
    let shot = ev[0].clone();
    let mk = |id: i64, z: f64| {
        let mut e = shot.clone();
        e["id"] = json!(id);
        e["pos"] = json!([z, FLOOR, 8.0]);
        e["to"] = json!([z, FLOOR, -8.0]);
        e
    };
    let cancel = |id: i64, x: f64, tick: f64| {
        let mut c = ev[1].clone();
        c["ref"] = json!(id);
        c["pos"] = json!([x, FLOOR, 0.5]);
        c["tick"] = json!(tick);
        c
    };
    // 同一 tick、同施法者 / 目标 / 技能的三发：1 命中，2 与 3 在同一 tick 被不同位置的墙挡下（cancel 逆序给出）。
    let hit = json!({"tick": LAUNCH + DURATION, "type": "hit", "actor": "c", "target": "t", "ability": "orb", "amount": 5});
    r["events"] = json!([mk(1, 0.0), mk(2, -3.0), mk(3, 3.0), cancel(3, 3.0, 38.0), cancel(2, -3.0, 38.0), hit]);
    r["terrain"]["obstacles"] = json!([{"id": "w", "min": [-6, 64, -0.5], "max": [-1, 68, 0.5]}, {"id": "w2", "min": [1, 64, -0.5], "max": [6, 68, 0.5]}]);
    r["events"][3]["obstacle"] = json!("w2");
    let p = prepare_json(&r, &s);
    let evs = p.ix.events();
    let c = cancelled(&p);
    assert_eq!(c.len(), 2);
    for inst in &c {
        let id = evs[inst.event].key("id").unwrap();
        let ce = &evs[inst.stop.unwrap().event];
        assert_eq!(ce.key("ref").unwrap(), id, "每发只认自己 id 的 cancel");
        assert_eq!(inst.stop.unwrap().pos.map(|q| q[0]), ce.pos.map(|q| q[0] as f32));
    }
    let ok = p.fx.insts.iter().find(|i| i.kind == "projectile" && i.stop.is_none()).unwrap();
    assert_eq!(evs[ok.event].key("id").as_deref(), Some("1"));
    assert_eq!(ok.arrival.map(|h| evs[h].kind.as_str()), Some("hit"), "命中只归给没被取消的那一发");
    assert!(assert_stops_at_cancel(&p, "同刻多对象") > 100);
}

#[test]
fn hits_are_claimed_per_object_not_per_primitive() {
    // 一发绑两个弹道基元（光球 + 光束），连发两发、各有自己的 hit：同一发的两个基元指向同一个 hit，第二发拿到自己的。
    let s = Spec { cancel: None, prims: json!([{"kind": "projectile", "size": 0.3}, {"kind": "beam", "width": 0.2}]), ..Spec::default() };
    let mut r = replay_json(&s);
    let ev = r["events"].as_array().unwrap().clone();
    let mut second = ev[0].clone();
    second["id"] = json!(2);
    second["tick"] = json!(LAUNCH + 6.0);
    let mut hit2 = ev[1].clone();
    hit2["tick"] = json!(LAUNCH + 6.0 + DURATION);
    r["events"] = json!([ev[0], second, ev[1], hit2]);
    let p = prepare_json(&r, &s);
    let evs = p.ix.events();
    let mut by_event: std::collections::BTreeMap<usize, Vec<Option<usize>>> = Default::default();
    for i in p.fx.insts.iter().filter(|i| matches!(i.kind.as_str(), "projectile" | "beam")) {
        by_event.entry(i.event).or_default().push(i.arrival);
    }
    assert_eq!(by_event.len(), 2);
    let mut got = Vec::new();
    for (ei, arr) in &by_event {
        assert_eq!(arr.len(), 2);
        assert!(arr.iter().all(|a| *a == arr[0]), "同一发的两个基元共用命中");
        let h = arr[0].expect("每发都有自己的 hit");
        assert_eq!(evs[h].tick, evs[*ei].tick + DURATION, "命中是这一发名义到达时刻的那次");
        got.push(h);
    }
    assert_ne!(got[0], got[1]);
}

#[test]
fn target_side_prims_after_the_cancel_are_not_drawn() {
    // 绑定作者用 delay 在名义到达时刻画"命中"：取消后这些都不能出现；发射时的表现照常。
    let impact = DURATION;
    let prims = json!([
        {"kind": "projectile", "style": "orb", "size": 0.38, "color": ORANGE, "color2": ORANGE},
        {"kind": "flash", "delay": impact},
        {"kind": "burst", "anchor": "targetChest", "delay": impact, "radius": 0.8},
        {"kind": "sparks", "delay": impact},
        {"kind": "pillar", "delay": impact + 2.0},
        {"kind": "burst", "anchor": "pos", "radius": 0.8},
        {"kind": "caption", "text": "orb", "delay": impact},
    ]);
    let cancelled_p = prepare(&Spec { prims: prims.clone(), ..Spec::default() });
    let hit_p = prepare(&Spec { prims, cancel: None, ..Spec::default() });
    let kinds = |p: &Prepared| p.fx.insts.iter().map(|i| i.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&hit_p).len(), 7, "未取消：全部绑定都在");
    let kc = kinds(&cancelled_p);
    assert_eq!(kc.len(), 3, "取消：只剩弹体、发射点爆闪和字幕 {kc:?}");
    assert!(kc.contains(&"projectile".into()) && kc.contains(&"burst".into()) && kc.contains(&"caption".into()));
    assert!(cancelled_p.diags.0.iter().filter(|d| d.code == "fx.cancelled").count() == 4);
    assert!(hit_p.fx.actor_mods("t", LAUNCH + impact + 1.0).0.is_some(), "未取消：目标受击闪光照常");
    assert!(assert_stops_at_cancel(&cancelled_p, "带命中绑定") > 50);
}

#[test]
fn sampling_is_pure_and_order_independent() {
    let p = prepare(&Spec { target_moves: true, caster_moves: true, ..Spec::default() });
    let ts: Vec<f64> = vec![10.0, 12.5, 17.333, 24.0, 31.7, 39.0, 39.99, 40.0, 41.0];
    let a: Vec<String> = ts.iter().map(|&t| fingerprint(&render(&p, t, FAR))).collect();
    let mut rev = ts.clone();
    rev.reverse();
    let b: Vec<String> = rev.iter().map(|&t| fingerprint(&render(&p, t, FAR))).rev().collect();
    assert_eq!(a, b, "乱序 / 回跳取样一致");
    // 重新构建（例如镜头只取 [0, 30) 的片段）不影响任一时刻的几何。
    let q = prepare(&Spec { target_moves: true, caster_moves: true, ..Spec::default() });
    for (t, f) in ts.iter().zip(&a) {
        assert_eq!(&fingerprint(&render(&q, *t, FAR)), f, "t={t}");
    }
}

#[test]
fn names_and_ids_do_not_matter() {
    let a = prepare(&Spec::default());
    let b = prepare(&Spec { names: ["zz.boss.9", "back_line_3", "renamed_bolt", "some_wall"], ..Spec::default() });
    let inst = cancelled(&a)[0];
    for t in ticks(inst.start, inst.end + 2.0) {
        assert_eq!(fingerprint(&render(&a, t, FAR)), fingerprint(&render(&b, t, FAR)), "t={t}");
    }
}

#[test]
fn near_camera_guard_still_applies_to_a_stopped_orb() {
    let p = prepare(&Spec::default());
    let inst = cancelled(&p)[0];
    let mut checked = 0;
    for t in [inst.end - 6.0, inst.end - 1.0, inst.end - 0.01] {
        let far = render(&p, t, FAR);
        for f in far.parts.iter().filter(|q| q.unit == Unit::Sphere && q.blend == Blend::Opaque) {
            let eye = math::add(f.center(), [0.05, 0.02, 0.03]);
            let near = render(&p, t, eye);
            for q in near.parts.iter().filter(|q| q.unit == Unit::Sphere) {
                let ang = part_radius(q) / math::dist(eye, q.center()).max(1e-4);
                if ang >= NEAR_FADE_END {
                    assert!(q.color[3] <= 0.004, "t={t} 贴脸弹体未淡出");
                }
                assert!(near_fade(eye, q.center(), part_radius(q)) >= 0.0);
            }
            assert_eq!(near.active, far.active, "近镜保护不影响实例活跃（事件同步）");
            checked += 1;
        }
    }
    assert!(checked >= 3);
}

#[test]
fn legacy_replays_are_untouched() {
    // 无 id 的旧式弹道（release → hit）与没有地形的合同投射物：没有 stop，生命周期与命中照旧。
    let legacy = json!({
        "format": replay::FORMAT, "version": 1, "id": "legacy", "tickRate": 20, "durationTicks": 40,
        "actors": [{"id": "a", "team": "x", "role": "r", "name": "A"}, {"id": "b", "team": "y", "role": "r", "name": "B"}],
        "frames": [{"tick": 0, "actors": [{"id": "a", "pos": [0, 64, 4], "hp": 1, "maxHp": 1}, {"id": "b", "pos": [0, 64, -4], "hp": 1, "maxHp": 1}]}],
        "events": [{"tick": 5, "type": "release", "actor": "a", "target": "b", "ability": "m"}, {"tick": 13, "type": "hit", "actor": "a", "target": "b", "ability": "m", "amount": 1}],
    });
    let ix = replay::load_str(&legacy.to_string()).unwrap();
    let vis = visual::load_str(&json!({"format": visual::FORMAT, "version": 1, "abilities": {"m": {"release": [{"kind": "projectile"}, {"kind": "beam"}]}}}).to_string()).unwrap();
    let p = Prepared::new(ix, vis, ex("examples/director/terrain"), stage::load_file(&ex(STAGE)).unwrap());
    for i in &p.fx.insts {
        assert!(i.stop.is_none());
        assert_eq!(i.arrival, Some(1));
        assert!(serde_json::to_value(i).unwrap().get("stop").is_none());
    }
    assert_eq!(p.fx.insts.iter().find(|i| i.kind == "projectile").unwrap().end, 13.0);
    let s = Spec { wall: false, cancel: None, ..Spec::default() };
    let q = prepare(&s);
    assert!(q.fx.insts.iter().all(|i| i.stop.is_none()));
}

// ------------------------------------------------------------------ GPU：真实出片

const W: u32 = 480;
const H: u32 = 270;

/// 机位在 +x 上方看向墙：墙平面 z=0 投到画面正中竖线，发射点一侧（+z）在左，墙后（−z）在右。
fn gate_shot() -> shot::ShotDoc {
    shot::load_str(&json!({"format": "studio.director.shot", "version": 1, "output": {"width": W, "height": H, "fps": 20}, "range": {"fromTick": 0, "toTick": 60}, "hud": false, "autoSlowmo": false,
        "camera": {"mode": "fixed", "eye": [16.0, 82.0, 0.0], "target": [0.0, 64.0, 0.0], "fov": 45}}).to_string()).unwrap()
}

/// 某帧与"不画这个技能"的同场景之差：特效像素的列号（以及这一帧的真实机位）。
fn fx_columns(r: &mut Renderer, bare: &mut Renderer, job: &Job, bare_job: &Job, t: f64) -> (Vec<u32>, Cam) {
    let (info, _) = r.render(job, t, false, true).unwrap();
    bare.render(bare_job, t, false, true).unwrap();
    let (a, b) = (&r.img.data, &bare.img.data);
    let mut cols = Vec::new();
    for (i, (pa, pb)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        let d: i32 = (0..3).map(|k| (pa[k] as i32 - pb[k] as i32).abs()).sum();
        if d > 36 {
            cols.push(i as u32 % W);
        }
    }
    (cols, info.cam)
}

/// 墙背面再往后 0.5 格（z = −1）在飞行线深度处的屏幕列：其右侧就是"墙后"。
fn beyond_column(cam: &Cam) -> f32 {
    let ndc = project(cam, W as f32 / H as f32, [0.0, 65.1, -1.0]).unwrap();
    (ndc[0] + 1.0) * 0.5 * W as f32
}

fn bare_of(s: &Spec) -> Prepared {
    prepare(&Spec { prims: json!([]), ..s.clone() })
}

#[test]
fn gpu_cancelled_orb_never_shows_behind_the_wall_while_the_hit_control_does() {
    gpu_case(Spec::default());
}

#[test]
fn gpu_moving_caster_and_target_still_stop_at_the_wall() {
    // 出片时锚点来自真实骨架（而不是语义用例里的采样兜底）。
    gpu_case(Spec { target_moves: true, caster_moves: true, ..Spec::default() });
}

fn gpu_case(cover: Spec) {
    let open = Spec { wall: false, cancel: None, ..cover.clone() };
    let (pc, pcb, po, pob) = (prepare(&cover), bare_of(&cover), prepare(&open), bare_of(&open));
    let mut rc = match Renderer::new(&pc, W, H) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("SKIP：没有可用 GPU 适配器（{e}）");
            return;
        }
    };
    let (mut rcb, mut ro, mut rob) = (Renderer::new(&pcb, W, H).unwrap(), Renderer::new(&po, W, H).unwrap(), Renderer::new(&pob, W, H).unwrap());
    let (jc, jcb, jo, job) = (Job::plan(&pc, gate_shot()), Job::plan(&pcb, gate_shot()), Job::plan(&po, gate_shot()), Job::plan(&pob, gate_shot()));
    let inst = cancelled(&pc)[0];
    let limit = beyond_column(&fx_columns(&mut rc, &mut rcb, &jc, &jcb, inst.start).1);
    assert!(limit > W as f32 * 0.5 && limit < W as f32 * 0.75, "墙后边界列 {limit}");
    let (mut seen_cover, mut seen_open_beyond) = (0usize, 0usize);
    let mut hashes = Vec::new();
    let samples: Vec<f64> = (0..12).map(|k| inst.start + (inst.end - inst.start) * k as f64 / 12.0 + 0.13).chain([inst.end - 3.0, inst.end - 0.01]).collect();
    for t in samples {
        let (cols, _) = fx_columns(&mut rc, &mut rcb, &jc, &jcb, t);
        let beyond = cols.iter().filter(|&&c| c as f32 > limit + 1.0).count();
        assert_eq!(beyond, 0, "t={t} 有掩体：墙后出现 {beyond} 个特效像素");
        seen_cover += cols.len();
        hashes.push((t, session::sha256_hex(&rc.img.data)));
        // 对照（无墙、命中）：同机位、同 tick，弹体按名义时间越过 z=−1。
        let (ocols, _) = fx_columns(&mut ro, &mut rob, &jo, &job, t);
        seen_open_beyond += ocols.iter().filter(|&&c| c as f32 > limit + 1.0).count();
    }
    assert!(seen_cover > 200, "有掩体：取消前弹体必须可见（{seen_cover} 像素）");
    assert!(seen_open_beyond > 200, "对照组应能在墙后看到弹体（检测有效性），实际 {seen_open_beyond}");
    // 取消之后：与"不画技能"逐字节相同。
    for t in [inst.end, inst.end + 0.5, inst.end + 4.0] {
        assert!(fx_columns(&mut rc, &mut rcb, &jc, &jcb, t).0.is_empty(), "t={t} 取消后仍有特效像素");
    }
    // 乱序回跳重渲染逐字节一致。
    for (t, h) in hashes.iter().rev() {
        rc.render(&jc, *t, false, true).unwrap();
        assert_eq!(&session::sha256_hex(&rc.img.data), h, "t={t} 重渲染不一致");
    }
}

/// 手动 QA：COVER_FX_REPLAY / VISUALS / STAGE / SHOT 指定输入，打印每个被取消对象的取消前弹头位置与是否越过撞墙点。
#[test]
#[ignore]
fn probe_real_replay() {
    let var = |k: &str| PathBuf::from(std::env::var(k).unwrap_or_else(|_| panic!("需要环境变量 {k}")));
    let p = studio_director::prepare(&var("COVER_FX_REPLAY"), &var("COVER_FX_VISUALS"), &var("COVER_FX_STAGE")).unwrap();
    let n = cancelled(&p).iter().filter(|i| i.stop.and_then(|s| s.pos).is_some()).count();
    println!("cancelled with pos: {n}");
    println!("checked samples: {}", assert_stops(&p, "real", false));
}
