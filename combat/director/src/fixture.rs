//! **导演夹具**：手写脚本生成的测试回放，只用来开发和验证导演/渲染层。
//!
//! 这不是 AI 自动战斗，也不是战斗模拟：所有走位、施法、命中、血量都是这里逐条写死的，
//! 输出的 `meta.source = "director-fixture"`、`meta.notCombatAi = true`。渲染路径不依赖本模块。

use serde_json::{json, Map, Value};

use crate::math::{self, V3};
use crate::replay::{ActorDef, ActorState, Event, FrameRec, Replay};
use crate::stage::Stage;

#[derive(Clone, Copy)]
enum Look {
    Actor(usize),
    Dir(f32),
    Point(V3),
}

struct Move {
    t0: f64,
    t1: f64,
    to: [f32; 2],
}

struct Script<'s> {
    stage: &'s Stage,
    actors: Vec<ActorDef>,
    start: Vec<[f32; 2]>,
    spawn: Vec<f64>,
    moves: Vec<Vec<Move>>,
    looks: Vec<Vec<(f64, Look)>>,
    actions: Vec<Vec<(f64, f64, &'static str)>>,
    hp: Vec<Vec<(f64, f64)>>,
    max_hp: Vec<f64>,
    death: Vec<Option<f64>>,
    hover: Vec<bool>,
    events: Vec<Event>,
    duration: f64,
}

fn ev(tick: f64, kind: &str) -> Event {
    Event {
        tick,
        kind: kind.into(),
        actor: None,
        target: None,
        pos: None,
        ability: None,
        radius: None,
        duration: None,
        fx: None,
        extra: Map::new(),
    }
}

trait EvExt {
    fn by(self, a: &str) -> Self;
    fn on(self, t: &str) -> Self;
    fn ab(self, a: &str) -> Self;
    fn at(self, p: V3) -> Self;
    fn r(self, r: f64) -> Self;
    fn dur(self, d: f64) -> Self;
    fn x(self, k: &str, v: Value) -> Self;
}
impl EvExt for Event {
    fn by(mut self, a: &str) -> Self {
        self.actor = Some(a.into());
        self
    }
    fn on(mut self, t: &str) -> Self {
        self.target = Some(t.into());
        self
    }
    fn ab(mut self, a: &str) -> Self {
        self.ability = Some(a.into());
        self
    }
    fn at(mut self, p: V3) -> Self {
        self.pos = Some([p[0] as f64, p[1] as f64, p[2] as f64]);
        self
    }
    fn r(mut self, r: f64) -> Self {
        self.radius = Some(r);
        self
    }
    fn dur(mut self, d: f64) -> Self {
        self.duration = Some(d);
        self
    }
    fn x(mut self, k: &str, v: Value) -> Self {
        self.extra.insert(k.into(), v);
        self
    }
}

impl<'s> Script<'s> {
    fn actor(&mut self, id: &str, team: &str, role: &str, name: &str, at: [f32; 2], max_hp: f64) -> usize {
        self.actors.push(ActorDef { id: id.into(), team: team.into(), role: role.into(), name: name.into(), model: None, extra: Map::new() });
        self.start.push(at);
        self.spawn.push(0.0);
        self.moves.push(Vec::new());
        self.looks.push(Vec::new());
        self.actions.push(Vec::new());
        self.hp.push(vec![(0.0, max_hp)]);
        self.max_hp.push(max_hp);
        self.death.push(None);
        self.hover.push(false);
        self.actors.len() - 1
    }
    fn walk(&mut self, a: usize, t0: f64, t1: f64, to: [f32; 2]) {
        self.moves[a].push(Move { t0, t1, to });
    }
    fn look(&mut self, a: usize, t: f64, l: Look) {
        self.looks[a].push((t, l));
    }
    fn act(&mut self, a: usize, t0: f64, t1: f64, name: &'static str) {
        self.actions[a].push((t0, t1, name));
    }
    fn set_hp(&mut self, a: usize, t: f64, hp: f64) {
        self.hp[a].push((t, hp));
    }
    fn push(&mut self, e: Event) {
        self.events.push(e);
    }

    fn pos2(&self, a: usize, t: f64) -> [f32; 2] {
        let mut p = self.start[a];
        for m in &self.moves[a] {
            if t >= m.t1 {
                p = m.to;
            } else if t > m.t0 {
                let u = math::smooth(((t - m.t0) / (m.t1 - m.t0)) as f32);
                return [math::lerpf(p[0], m.to[0], u), math::lerpf(p[1], m.to[1], u)];
            } else {
                break;
            }
        }
        p
    }

    fn moving(&self, a: usize, t: f64) -> bool {
        self.moves[a].iter().any(|m| t > m.t0 && t < m.t1)
    }

    fn pos3(&self, a: usize, t: f64) -> V3 {
        let p = self.pos2(a, t);
        [p[0], self.stage.ground_y(p[0], p[1]), p[1]]
    }

    fn yaw(&self, a: usize, t: f64) -> f32 {
        if self.moving(a, t) {
            let p0 = self.pos2(a, t - 0.5);
            let p1 = self.pos2(a, t + 0.5);
            let d = [p1[0] - p0[0], 0.0, p1[1] - p0[1]];
            if math::len(d) > 1e-3 {
                return math::yaw_of(d);
            }
        }
        let me = self.pos3(a, t);
        let look = self.looks[a].iter().rev().find(|(lt, _)| *lt <= t).map(|x| x.1);
        match look {
            Some(Look::Actor(o)) => math::yaw_of(math::sub(self.pos3(o, t), me)),
            Some(Look::Dir(y)) => y,
            Some(Look::Point(p)) => math::yaw_of(math::sub(p, me)),
            None => 180.0,
        }
    }

    fn hp_at(&self, a: usize, t: f64) -> f64 {
        self.hp[a].iter().filter(|(ht, _)| *ht <= t).last().map(|x| x.1).unwrap_or(self.max_hp[a])
    }

    fn action_at(&self, a: usize, t: f64) -> &'static str {
        if self.death[a].is_some_and(|d| t >= d) {
            return "dead";
        }
        if let Some((_, _, n)) = self.actions[a].iter().rev().find(|(t0, t1, _)| t >= *t0 && t < *t1) {
            return n;
        }
        if self.hover[a] {
            return "hover";
        }
        if self.moving(a, t) {
            "walk"
        } else {
            "idle"
        }
    }

    fn finish(mut self, id: &str) -> Replay {
        let mut frames = Vec::new();
        let n = self.duration as i64;
        for tick in 0..=n {
            let t = tick as f64;
            let mut states = Vec::new();
            for a in 0..self.actors.len() {
                if t < self.spawn[a] {
                    continue;
                }
                let p = self.pos3(a, t);
                let alive = !self.death[a].is_some_and(|d| t >= d);
                let mut extra = Map::new();
                if self.actors[a].role == "boss" {
                    let ph = self
                        .events
                        .iter()
                        .filter(|e| e.kind == "phase" && e.tick <= t)
                        .filter_map(|e| e.num("phase"))
                        .last()
                        .unwrap_or(1.0);
                    extra.insert("phase".into(), json!(ph as u32));
                }
                states.push(ActorState {
                    id: self.actors[a].id.clone(),
                    pos: [round3(p[0]), round3(p[1]), round3(p[2])],
                    yaw: round3(math::wrap_deg(-self.yaw(a, t))),
                    hp: self.hp_at(a, t).max(0.0),
                    max_hp: self.max_hp[a],
                    action: self.action_at(a, t).into(),
                    alive,
                    extra,
                });
            }
            frames.push(FrameRec { tick: t, actors: states });
        }
        self.events.sort_by(|a, b| a.tick.total_cmp(&b.tick));
        let mut extra = Map::new();
        extra.insert(
            "conventions".into(),
            json!({
                "units": "blocks; Y up; positions are feet (ground contact) points",
                "yaw": "Minecraft yaw in degrees: 0 faces +Z, 90 faces -X; forward = (-sin(yaw), 0, cos(yaw))",
            }),
        );
        extra.insert(
            "meta".into(),
            json!({
                "source": "director-fixture",
                "notCombatAi": true,
                "note": "导演夹具：手写脚本生成的测试轨迹，仅用于开发导演/渲染层；不是 AI 自动战斗，也不是战斗模拟结果。",
                "stage": self.stage.doc.id,
            }),
        );
        Replay {
            format: crate::replay::FORMAT.into(),
            version: 1,
            id: id.into(),
            seed: json!(4127),
            tick_rate: 20,
            duration_ticks: self.duration,
            actors: self.actors,
            frames,
            events: self.events,
            extra,
        }
    }
}

fn round3(v: f32) -> f64 {
    ((v as f64) * 1000.0).round() / 1000.0
}

/// 主演示夹具：四人小队对晶体巨灵（40 秒，800 tick）。
pub fn crystal_colossus(stage: &Stage) -> Replay {
    let mut s = Script {
        stage,
        actors: vec![],
        start: vec![],
        spawn: vec![],
        moves: vec![],
        looks: vec![],
        actions: vec![],
        hp: vec![],
        max_hp: vec![],
        death: vec![],
        hover: vec![],
        events: vec![],
        duration: 800.0,
    };
    let boss = s.actor("colossus", "enemy", "boss", "Prism Colossus", [0.0, -7.5], 3000.0);
    let tank = s.actor("warden", "party", "tank", "Warden", [0.0, 15.0], 900.0);
    let mage = s.actor("arcanist", "party", "mage", "Arcanist", [-2.5, 16.5], 420.0);
    let rng = s.actor("ranger", "party", "ranger", "Ranger", [2.5, 16.5], 460.0);
    let clr = s.actor("cleric", "party", "healer", "Cleric", [0.0, 18.0], 480.0);
    s.hover[boss] = true;
    s.look(boss, 0.0, Look::Dir(0.0));
    for a in [tank, mage, rng, clr] {
        s.look(a, 0.0, Look::Actor(boss));
    }
    // 入场。
    s.walk(tank, 6.0, 70.0, [0.0, -2.0]);
    s.walk(mage, 12.0, 74.0, [-5.0, 3.5]);
    s.walk(rng, 10.0, 78.0, [7.5, 4.5]);
    s.walk(clr, 16.0, 80.0, [0.5, 6.0]);
    s.act(boss, 30.0, 60.0, "awaken");
    s.look(boss, 60.0, Look::Actor(tank));

    // 嘲讽 + 棱晶重击（圆形预警）。
    s.push(ev(76.0, "taunt").by("warden").on("colossus"));
    s.act(tank, 76.0, 88.0, "taunt");
    let slam_at = s.pos3(tank, 80.0);
    s.push(ev(80.0, "telegraph").by("colossus").ab("prism_slam").at(slam_at).r(2.6).x("shape", json!("circle")));
    s.push(ev(80.0, "cast").by("colossus").ab("prism_slam").on("warden"));
    s.act(boss, 80.0, 112.0, "cast");
    s.act(tank, 96.0, 116.0, "block");
    s.push(ev(110.0, "release").by("colossus").ab("prism_slam").at(slam_at).r(2.6));
    s.push(ev(110.0, "hit").by("colossus").on("warden").ab("prism_slam").x("amount", json!(140)));
    s.set_hp(tank, 110.0, 760.0);

    // 秘法长枪（光束）+ 齐射（弹道）。
    s.push(ev(88.0, "cast").by("arcanist").ab("arc_lance").on("colossus"));
    s.act(mage, 88.0, 108.0, "cast");
    s.push(ev(104.0, "release").by("arcanist").ab("arc_lance").on("colossus"));
    s.push(ev(106.0, "hit").by("arcanist").on("colossus").ab("arc_lance").x("amount", json!(160)));
    s.set_hp(boss, 106.0, 2840.0);
    for (i, t) in [94.0, 108.0, 122.0].into_iter().enumerate() {
        s.push(ev(t, "cast").by("ranger").ab("volley").on("colossus").x("castId", json!(format!("volley-a{i}"))));
        s.push(ev(t + 5.0, "release").by("ranger").ab("volley").on("colossus").x("castId", json!(format!("volley-a{i}"))));
        s.push(ev(t + 11.0, "hit").by("ranger").on("colossus").ab("volley").x("amount", json!(40)));
        s.act(rng, t, t + 10.0, "shoot");
    }
    s.set_hp(boss, 133.0, 2720.0);
    // 治疗。
    s.push(ev(116.0, "cast").by("cleric").ab("mend").on("warden"));
    s.act(clr, 116.0, 130.0, "cast");
    s.push(ev(124.0, "release").by("cleric").ab("mend").on("warden"));
    s.push(ev(125.0, "heal").by("cleric").on("warden").ab("mend").x("amount", json!(120)));
    s.set_hp(tank, 125.0, 880.0);

    // 碎晶雨：三处圆形预警，按 castId 区分；奶妈和法师躲开，游侠被砸中。
    let rain_ids = ["rain-a", "rain-b", "rain-c"];
    let rain_tgt = [mage, clr, rng];
    for (k, &who) in rain_tgt.iter().enumerate() {
        let p = s.pos3(who, 150.0);
        s.push(ev(150.0 + k as f64 * 4.0, "telegraph").by("colossus").ab("shard_rain").at(p).r(2.3).x("castId", json!(rain_ids[k])));
        s.push(ev(196.0 + k as f64 * 4.0, "release").by("colossus").ab("shard_rain").at(p).r(2.3).x("castId", json!(rain_ids[k])));
    }
    s.push(ev(150.0, "cast").by("colossus").ab("shard_rain").x("castId", json!("rain-cast")).dur(46.0));
    s.act(boss, 150.0, 200.0, "channel");
    s.walk(mage, 162.0, 182.0, [-8.0, 0.5]);
    s.walk(clr, 166.0, 186.0, [3.5, 8.5]);
    s.push(ev(205.0, "hit").by("colossus").on("ranger").ab("shard_rain").x("amount", json!(110)));
    s.act(rng, 205.0, 222.0, "stagger");
    s.set_hp(rng, 205.0, 350.0);
    s.look(mage, 182.0, Look::Actor(boss));
    s.look(clr, 186.0, Look::Actor(tank));

    // 战士顺劈。
    s.push(ev(214.0, "cast").by("warden").ab("cleave").on("colossus"));
    s.push(ev(222.0, "release").by("warden").ab("cleave").on("colossus"));
    s.push(ev(223.0, "hit").by("warden").on("colossus").ab("cleave").x("amount", json!(120)));
    s.act(tank, 214.0, 230.0, "attack");
    s.set_hp(boss, 223.0, 2600.0);

    // 晶刃横扫（扇形）被法师沉默打断。
    let sweep_yaw = math::yaw_of(math::sub(s.pos3(tank, 240.0), s.pos3(boss, 240.0)));
    let bp = s.pos3(boss, 240.0);
    s.push(ev(240.0, "telegraph").by("colossus").ab("crystal_sweep").at(bp).r(8.0).x("shape", json!("sector")).x("angleDeg", json!(110)).x("yaw", json!(-sweep_yaw)));
    s.push(ev(240.0, "cast").by("colossus").ab("crystal_sweep").dur(40.0));
    s.act(boss, 240.0, 262.0, "cast");
    s.push(ev(248.0, "cast").by("arcanist").ab("silence").on("colossus"));
    s.act(mage, 248.0, 262.0, "cast");
    s.push(ev(258.0, "release").by("arcanist").ab("silence").on("colossus"));
    s.push(ev(262.0, "interrupt").by("colossus").ab("crystal_sweep").x("by", json!("arcanist")));
    s.act(boss, 262.0, 284.0, "stagger");

    // 护盾。
    s.push(ev(282.0, "cast").by("cleric").ab("aegis").on("ranger"));
    s.act(clr, 282.0, 296.0, "cast");
    s.push(ev(290.0, "release").by("cleric").ab("aegis").on("ranger"));
    s.push(ev(291.0, "shield").by("cleric").on("ranger").ab("aegis").dur(120.0).x("amount", json!(200)));
    s.push(ev(292.0, "heal").by("cleric").on("ranger").ab("aegis").x("amount", json!(60)));
    s.set_hp(rng, 292.0, 410.0);

    // 第二阶段：外壳裂开 + 召唤两只晶卫。
    s.push(ev(310.0, "phase").by("colossus").x("phase", json!(2)));
    s.act(boss, 310.0, 345.0, "transform");
    s.set_hp(boss, 310.0, 1900.0);
    let sa = s.actor("sentinel_a", "enemy", "summon", "Shard Sentinel", [-4.5, -5.0], 300.0);
    let sb = s.actor("sentinel_b", "enemy", "summon", "Shard Sentinel", [4.5, -5.0], 300.0);
    for (a, id) in [(sa, "sentinel_a"), (sb, "sentinel_b")] {
        s.spawn[a] = 334.0;
        let p = s.pos3(a, 334.0);
        s.push(ev(330.0, "summon").by("colossus").on(id).at(p).ab("shard_call"));
        s.act(a, 334.0, 350.0, "spawn");
    }
    s.look(sa, 334.0, Look::Actor(mage));
    s.look(sb, 334.0, Look::Actor(clr));
    s.walk(sa, 350.0, 395.0, [-6.5, 0.0]);
    s.walk(sb, 350.0, 380.0, [2.0, 4.0]);
    // 游侠集火 A。
    for (i, t) in [352.0, 366.0, 380.0].into_iter().enumerate() {
        s.push(ev(t, "cast").by("ranger").ab("volley").on("sentinel_a").x("castId", json!(format!("volley-b{i}"))));
        s.push(ev(t + 5.0, "release").by("ranger").ab("volley").on("sentinel_a").x("castId", json!(format!("volley-b{i}"))));
        s.push(ev(t + 10.0, "hit").by("ranger").on("sentinel_a").ab("volley").x("amount", json!(100)));
        s.act(rng, t, t + 10.0, "shoot");
        s.set_hp(sa, t + 10.0, 300.0 - 100.0 * (i as f64 + 1.0));
    }
    s.look(rng, 352.0, Look::Actor(sa));
    s.death[sa] = Some(392.0);
    s.push(ev(392.0, "death").by("sentinel_a"));
    s.push(ev(396.0, "dissipate").by("sentinel_a"));
    s.look(rng, 396.0, Look::Actor(boss));
    // 战士拦截 B。
    s.push(ev(352.0, "taunt").by("warden").on("sentinel_b"));
    s.walk(tank, 354.0, 376.0, [2.0, 2.4]);
    s.look(tank, 376.0, Look::Actor(sb));
    s.look(sb, 360.0, Look::Actor(tank));
    for (i, t) in [382.0, 400.0].into_iter().enumerate() {
        s.push(ev(t, "cast").by("warden").ab("cleave").on("sentinel_b"));
        s.push(ev(t + 8.0, "release").by("warden").ab("cleave").on("sentinel_b"));
        s.push(ev(t + 9.0, "hit").by("warden").on("sentinel_b").ab("cleave").x("amount", json!(150)));
        s.act(tank, t, t + 16.0, "attack");
        s.set_hp(sb, t + 9.0, 300.0 - 150.0 * (i as f64 + 1.0));
    }
    s.push(ev(392.0, "hit").by("sentinel_b").on("warden").x("amount", json!(50)));
    s.set_hp(tank, 392.0, 830.0);
    s.death[sb] = Some(410.0);
    s.push(ev(410.0, "death").by("sentinel_b"));
    s.push(ev(414.0, "dissipate").by("sentinel_b"));
    s.walk(tank, 416.0, 432.0, [0.0, -2.5]);
    s.look(tank, 432.0, Look::Actor(boss));

    // 棱光新星（环形）：贴近巨灵躲避，奶妈慢了一步。
    let bp = s.pos3(boss, 440.0);
    s.push(ev(440.0, "telegraph").by("colossus").ab("prism_nova").at(bp).r(10.0).x("shape", json!("ring")).x("innerRadius", json!(4.0)));
    s.push(ev(440.0, "cast").by("colossus").ab("prism_nova").dur(50.0));
    s.act(boss, 440.0, 492.0, "channel");
    s.walk(mage, 448.0, 474.0, [-2.6, -4.6]);
    s.walk(rng, 446.0, 476.0, [2.8, -4.4]);
    s.walk(clr, 452.0, 492.0, [0.8, -3.8]);
    s.push(ev(490.0, "release").by("colossus").ab("prism_nova").at(bp).r(10.0));
    s.push(ev(491.0, "hit").by("colossus").on("cleric").ab("prism_nova").x("amount", json!(90)));
    s.set_hp(clr, 491.0, 390.0);
    s.act(clr, 491.0, 504.0, "stagger");

    // 输出窗口。
    s.push(ev(506.0, "cast").by("arcanist").ab("arc_lance").on("colossus"));
    s.act(mage, 506.0, 526.0, "cast");
    s.push(ev(522.0, "release").by("arcanist").ab("arc_lance").on("colossus"));
    s.push(ev(524.0, "hit").by("arcanist").on("colossus").ab("arc_lance").x("amount", json!(220)));
    s.push(ev(512.0, "cast").by("warden").ab("cleave").on("colossus"));
    s.push(ev(520.0, "release").by("warden").ab("cleave").on("colossus"));
    s.push(ev(521.0, "hit").by("warden").on("colossus").ab("cleave").x("amount", json!(160)));
    s.act(tank, 512.0, 528.0, "attack");
    s.set_hp(boss, 524.0, 1400.0);

    // 第三阶段：核心外露。
    s.push(ev(540.0, "phase").by("colossus").x("phase", json!(3)));
    s.act(boss, 540.0, 566.0, "transform");
    s.set_hp(boss, 540.0, 900.0);
    // 散开。
    s.walk(mage, 548.0, 570.0, [-6.0, 2.0]);
    s.walk(rng, 548.0, 572.0, [6.5, 3.5]);
    s.walk(clr, 550.0, 574.0, [0.5, 6.5]);

    // 棱光冲锋（长条）指向奶妈，奶妈侧闪，游侠没有躲开而倒下。
    let bp = s.pos3(boss, 580.0);
    let lane_target = [3.2, 0.0, 7.5];
    let lane_yaw = math::yaw_of(math::sub(lane_target, bp));
    s.look(boss, 570.0, Look::Point(lane_target));
    s.push(ev(580.0, "telegraph").by("colossus").ab("lance_charge").at(bp).x("shape", json!("line")).x("width", json!(3.2)).x("length", json!(17.0)).x("yaw", json!(-lane_yaw)));
    s.push(ev(580.0, "cast").by("colossus").ab("lance_charge").dur(36.0));
    s.act(boss, 580.0, 618.0, "cast");
    s.walk(clr, 584.0, 600.0, [-3.5, 6.0]);
    s.walk(rng, 590.0, 612.0, [3.6, 5.2]);
    s.push(ev(616.0, "release").by("colossus").ab("lance_charge").at(bp).x("yaw", json!(-lane_yaw)));
    s.push(ev(618.0, "hit").by("colossus").on("ranger").ab("lance_charge").x("amount", json!(420)));
    s.push(ev(619.0, "shield_break").on("ranger"));
    s.set_hp(rng, 618.0, 0.0);
    s.death[rng] = Some(622.0);
    s.push(ev(622.0, "death").by("ranger"));

    // 收尾：星陨（友方预警）+ 壁垒重击。
    s.push(ev(640.0, "cast").by("cleric").ab("mend").on("warden"));
    s.act(clr, 640.0, 652.0, "cast");
    s.push(ev(648.0, "release").by("cleric").ab("mend").on("warden"));
    s.push(ev(649.0, "heal").by("cleric").on("warden").ab("mend").x("amount", json!(90)));
    let bp = s.pos3(boss, 650.0);
    s.push(ev(650.0, "telegraph").by("arcanist").ab("starfall").at(bp).r(3.6).x("shape", json!("circle")));
    s.push(ev(650.0, "channel").by("arcanist").ab("starfall").on("colossus").dur(40.0));
    s.act(mage, 650.0, 692.0, "channel");
    s.push(ev(690.0, "release").by("arcanist").ab("starfall").at(bp).r(3.6));
    s.push(ev(692.0, "hit").by("arcanist").on("colossus").ab("starfall").x("amount", json!(500)));
    s.set_hp(boss, 692.0, 400.0);
    s.push(ev(676.0, "cast").by("warden").ab("bulwark_smash").on("colossus"));
    s.act(tank, 676.0, 702.0, "attack");
    s.push(ev(694.0, "release").by("warden").ab("bulwark_smash").on("colossus"));
    s.push(ev(696.0, "hit").by("warden").on("colossus").ab("bulwark_smash").x("amount", json!(400)));
    s.set_hp(boss, 696.0, 0.0);
    s.death[boss] = Some(700.0);
    s.push(ev(700.0, "death").by("colossus"));
    s.push(ev(712.0, "dissipate").by("colossus"));

    // 余韵：集合。
    s.walk(mage, 720.0, 760.0, [-2.0, -1.0]);
    s.walk(clr, 712.0, 756.0, [2.5, 2.0]);
    s.walk(tank, 724.0, 760.0, [0.5, -0.5]);
    for a in [tank, mage, clr] {
        s.look(a, 760.0, Look::Actor(rng));
    }
    s.finish("fixture-crystal-colossus")
}

/// 第二份夹具：完全不同的技能名、演员与事件组合，用来证明"不改 Rust 只换绑定"即可出片。
pub fn ember_duel(stage: &Stage) -> Replay {
    let mut s = Script {
        stage,
        actors: vec![],
        start: vec![],
        spawn: vec![],
        moves: vec![],
        looks: vec![],
        actions: vec![],
        hp: vec![],
        max_hp: vec![],
        death: vec![],
        hover: vec![],
        events: vec![],
        duration: 160.0,
    };
    let a = s.actor("knight_x", "blue", "duelist", "Blue", [-4.0, 2.0], 500.0);
    let b = s.actor("golem_y", "red", "brute", "Red", [4.0, -2.0], 800.0);
    s.look(a, 0.0, Look::Actor(b));
    s.look(b, 0.0, Look::Actor(a));
    s.walk(a, 10.0, 40.0, [-1.5, 0.5]);
    let p = s.pos3(a, 50.0);
    s.push(ev(50.0, "telegraph").by("golem_y").ab("magma_ring").at(p).r(2.0));
    s.push(ev(80.0, "release").by("golem_y").ab("magma_ring").at(p).r(2.0));
    s.walk(a, 56.0, 76.0, [-4.5, 3.5]);
    s.push(ev(90.0, "cast").by("knight_x").ab("frost_spear").on("golem_y"));
    s.push(ev(100.0, "release").by("knight_x").ab("frost_spear").on("golem_y"));
    s.push(ev(104.0, "hit").by("knight_x").on("golem_y").ab("frost_spear").x("amount", json!(800)));
    s.set_hp(b, 104.0, 0.0);
    s.death[b] = Some(110.0);
    s.push(ev(110.0, "death").by("golem_y"));
    s.finish("fixture-ember-duel")
}
