//! 通用程序化骨架：人形（方块人 + 装备词表）、晶体巨像（分层、悬浮、阶段形态）、晶卫（小型召唤物）。
//!
//! 外观完全由绑定里的 `Look`（原型 + 调色 + 装备 + 阶段参数）决定；动作片段由 action/技能绑定选择。

use studio_render::Mat4;

use crate::geom::{align_y, trs, Part, Unit};
use crate::math::{self, lerpf, smooth, vnoise, V3};
use crate::visual::{Look, PhaseLook};

/// 驱动一帧姿态所需的全部输入（由场景层从回放里取出，这里只做纯计算）。
#[derive(Debug, Clone)]
pub struct Drive {
    pub id_seed: u64,
    pub t: f32,
    pub pos: V3,
    pub yaw: f32,
    pub speed: f32,
    pub travel: f32,
    /// 片段名与开始时刻。
    pub clip: String,
    pub clip_age: f32,
    /// 上一次受击后经过的 tick。
    pub hit_age: Option<f32>,
    pub heal_age: Option<f32>,
    pub death_age: Option<f32>,
    pub vanish_age: Option<f32>,
    pub spawn_age: Option<f32>,
    pub phase: u32,
    pub phase_age: f32,
    pub prev_phase: u32,
    /// 正在施放技能的目标点（用于朝向手臂/光束起点），可选。
    pub aim: Option<V3>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Anchors {
    pub hand_r: V3,
    pub hand_l: V3,
    pub head: V3,
    pub eye: V3,
    pub chest: V3,
    pub feet: V3,
    pub overhead: V3,
    pub forward: V3,
    /// 包围球（镜头取景用）。
    pub center: V3,
    pub radius: f32,
}

pub struct Built {
    pub parts: Vec<Part>,
    pub anchors: Anchors,
    /// 0..1：仍可见程度（消散后为 0）。
    pub presence: f32,
}

fn rgb(c: Option<[f32; 3]>, d: [f32; 3]) -> [f32; 3] {
    c.unwrap_or(d)
}

fn tint(c: [f32; 3], k: f32) -> [f32; 3] {
    [(c[0] * k).min(1.0), (c[1] * k).min(1.0), (c[2] * k).min(1.0)]
}

fn mixc(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerpf(a[0], b[0], t), lerpf(a[1], b[1], t), lerpf(a[2], b[2], t)]
}

pub fn build(look: &Look, d: &Drive) -> Built {
    match look.archetype.as_str() {
        "colossus" => colossus(look, d),
        "sentinel" => sentinel(look, d),
        "wisp" => wisp(look, d),
        "totem" => totem(look, d),
        _ => humanoid(look, d),
    }
}

// ------------------------------------------------------------------ 人形

#[derive(Debug, Clone, Copy, Default)]
struct HPose {
    lift: f32,
    pitch: f32,
    roll: f32,
    body: V3,
    head: V3,
    arm_r: V3,
    arm_l: V3,
    leg_r: V3,
    leg_l: V3,
}

impl HPose {
    fn mix(a: &HPose, b: &HPose, t: f32) -> HPose {
        let l = |x: V3, y: V3| math::lerp(x, y, t);
        HPose {
            lift: lerpf(a.lift, b.lift, t),
            pitch: lerpf(a.pitch, b.pitch, t),
            roll: lerpf(a.roll, b.roll, t),
            body: l(a.body, b.body),
            head: l(a.head, b.head),
            arm_r: l(a.arm_r, b.arm_r),
            arm_l: l(a.arm_l, b.arm_l),
            leg_r: l(a.leg_r, b.leg_r),
            leg_l: l(a.leg_l, b.leg_l),
        }
    }
}

/// 内置动作片段（与具体技能无关）。`age` 为片段内 tick。
pub const CLIPS: &[&str] = &[
    "idle", "walk", "cast_up", "cast_forward", "channel", "swing", "shoot", "block", "taunt", "stagger", "dead", "spawn", "hover",
    "awaken", "transform", "slam",
];

fn clip_pose(clip: &str, age: f32, d: &Drive) -> HPose {
    let t = d.t;
    let breathe = (t * 0.12).sin();
    let mut p = HPose {
        body: [breathe * 1.5, 0.0, 0.0],
        arm_r: [-4.0 + breathe * 2.0, 0.0, 6.0],
        arm_l: [-4.0 - breathe * 2.0, 0.0, -6.0],
        ..Default::default()
    };
    let ramp = smooth(age / 5.0);
    match clip {
        "walk" => {
            let ph = d.travel / 1.7 * std::f32::consts::TAU;
            let amp = (d.speed / 0.16).clamp(0.4, 1.3);
            let s = ph.sin();
            p.leg_r = [-38.0 * s * amp, 0.0, 0.0];
            p.leg_l = [38.0 * s * amp, 0.0, 0.0];
            p.arm_r = [32.0 * s * amp, 0.0, 5.0];
            p.arm_l = [-32.0 * s * amp, 0.0, -5.0];
            p.lift = (ph * 2.0).cos().abs() * 0.05 * amp;
            p.pitch = 5.0 * amp;
        }
        "cast_up" => {
            let pulse = (age * 0.5).sin() * 4.0;
            p.arm_r = [-165.0 * ramp + pulse, 0.0, 18.0 * ramp];
            p.arm_l = [-165.0 * ramp - pulse, 0.0, -18.0 * ramp];
            p.body = [-8.0 * ramp, 0.0, 0.0];
            p.head = [-12.0 * ramp, 0.0, 0.0];
        }
        "cast_forward" => {
            let pulse = (age * 0.6).sin() * 3.0;
            p.arm_r = [-95.0 * ramp + pulse, -8.0, 4.0];
            p.arm_l = [-35.0 * ramp, 0.0, -20.0 * ramp];
            p.body = [4.0 * ramp, 12.0 * ramp, 0.0];
            p.leg_r = [-12.0 * ramp, 0.0, 0.0];
            p.leg_l = [10.0 * ramp, 0.0, 0.0];
        }
        "channel" => {
            let w = (age * 0.35).sin();
            p.arm_r = [-75.0 * ramp, 0.0, 38.0 * ramp + w * 5.0];
            p.arm_l = [-75.0 * ramp, 0.0, -38.0 * ramp - w * 5.0];
            p.lift = 0.12 * ramp + 0.04 * w;
            p.head = [-6.0, 0.0, 0.0];
            p.leg_r = [-8.0, 0.0, 4.0];
            p.leg_l = [-2.0, 0.0, -4.0];
        }
        "swing" => {
            // 0-7 蓄力，7-11 斩下，11+ 收势。
            let wind = smooth(age / 7.0);
            let strike = smooth((age - 7.0) / 4.0);
            let recover = smooth((age - 12.0) / 6.0);
            let ax = lerpf(lerpf(0.0, -165.0, wind), -35.0, strike);
            p.arm_r = [lerpf(ax, -10.0, recover), lerpf(-20.0 * wind, 25.0, strike) * (1.0 - recover), 10.0];
            p.arm_l = [-30.0 * wind, 0.0, -15.0];
            p.body = [lerpf(-6.0 * wind, 14.0, strike) * (1.0 - recover), lerpf(25.0 * wind, -28.0, strike) * (1.0 - recover), 0.0];
            p.leg_r = [-20.0 * strike * (1.0 - recover), 0.0, 0.0];
            p.leg_l = [18.0 * strike * (1.0 - recover), 0.0, 0.0];
            p.pitch = 6.0 * strike * (1.0 - recover);
        }
        "shoot" => {
            let draw = smooth(age / 4.0);
            let snap = smooth((age - 5.0) / 2.0);
            p.arm_l = [-90.0 * draw, -12.0 * draw, 0.0];
            p.arm_r = [-88.0 * draw, lerpf(-55.0, -25.0, snap) * draw, 0.0];
            p.body = [0.0, 22.0 * draw, 0.0];
            p.head = [0.0, -18.0 * draw, 0.0];
        }
        "block" => {
            p.arm_l = [-78.0 * ramp, 22.0 * ramp, -8.0];
            p.arm_r = [-30.0 * ramp, 0.0, 12.0];
            p.lift = -0.1 * ramp;
            p.pitch = 8.0 * ramp;
            p.leg_r = [-22.0 * ramp, 0.0, 6.0];
            p.leg_l = [16.0 * ramp, 0.0, -6.0];
        }
        "taunt" => {
            let b = (age * 0.8).sin().abs();
            p.arm_r = [-170.0 * ramp, 0.0, 10.0];
            p.arm_l = [-20.0, 0.0, -30.0 * ramp];
            p.lift = 0.08 * b * ramp;
            p.head = [-10.0 * ramp, 0.0, 0.0];
        }
        "stagger" => {
            let k = 1.0 - smooth(age / 14.0);
            let w = (age * 1.3).sin();
            p.body = [-18.0 * k, 0.0, 8.0 * w * k];
            p.head = [-15.0 * k, 0.0, 0.0];
            p.arm_r = [-40.0 * k, 0.0, 35.0 * k];
            p.arm_l = [-40.0 * k, 0.0, -35.0 * k];
            p.pitch = -10.0 * k;
        }
        "spawn" => {
            p.lift = -1.8 * (1.0 - smooth(age / 16.0));
        }
        _ => {}
    }
    p
}

struct Rig {
    body: Mat4,
    head: Mat4,
    arm_r: Mat4,
    arm_l: Mat4,
    leg_r: Mat4,
    leg_l: Mat4,
}

fn humanoid(look: &Look, d: &Drive) -> Built {
    let pal = &look.palette;
    let primary = rgb(pal.primary, [0.35, 0.45, 0.7]);
    let secondary = rgb(pal.secondary, [0.25, 0.25, 0.3]);
    let accent = rgb(pal.accent, [0.9, 0.75, 0.3]);
    let skin = rgb(pal.skin, [0.86, 0.68, 0.55]);
    let metal = rgb(pal.metal, [0.72, 0.74, 0.78]);
    let glow = rgb(pal.glow, [0.6, 0.85, 1.0]);
    let dark = rgb(pal.dark, [0.16, 0.14, 0.16]);
    let b = |k: &str, v: f32| look.build.get(k).copied().unwrap_or(v);
    let sc = look.scale;
    let shoulder_w = b("shoulders", 0.5);
    let torso_h = b("torso", 0.72);
    let hip = b("legs", 0.74);
    let head_s = b("head", 0.5);
    let limb = b("limb", 0.24);
    let arm_len = b("arms", 0.72);
    let gear = |g: &str| look.gear.iter().any(|x| x == g);

    // 姿态：片段 + 受击叠加 + 死亡覆盖。
    let mut pose = clip_pose(&d.clip, d.clip_age, d);
    if d.clip != "walk" && d.speed > 0.03 {
        let w = clip_pose("walk", 0.0, d);
        let k = (d.speed / 0.1).min(1.0) * if d.clip == "idle" { 1.0 } else { 0.6 };
        pose.leg_r = math::lerp(pose.leg_r, w.leg_r, k);
        pose.leg_l = math::lerp(pose.leg_l, w.leg_l, k);
        pose.lift += w.lift * k;
        if d.clip == "idle" {
            pose = HPose::mix(&pose, &w, k);
        }
    }
    if let Some(h) = d.hit_age {
        if h < 10.0 {
            let k = 1.0 - smooth(h / 10.0);
            pose.body[0] -= 16.0 * k;
            pose.head[0] -= 14.0 * k;
            pose.pitch -= 6.0 * k;
            pose.arm_r[2] += 20.0 * k;
            pose.arm_l[2] -= 20.0 * k;
        }
    }
    let mut presence = 1.0;
    let mut slide = 0.0;
    if let Some(da) = d.death_age {
        slide = smooth(da / 12.0) * 0.95;
        let fall = smooth(da / 12.0);
        let dead = HPose {
            lift: 0.14,
            pitch: -84.0,
            roll: 6.0,
            body: [0.0, 0.0, 0.0],
            head: [-10.0, 28.0, 0.0],
            arm_r: [-20.0, 0.0, 70.0],
            arm_l: [-170.0, 0.0, -10.0],
            leg_r: [-10.0, 0.0, 8.0],
            leg_l: [12.0, 0.0, -4.0],
        };
        pose = HPose::mix(&pose, &dead, fall);
        if da < 12.0 {
            pose.lift += (da / 12.0 * std::f32::consts::PI).sin() * 0.25;
        }
    }
    let mut shrink = 1.0;
    if let Some(v) = d.vanish_age {
        presence = 1.0 - smooth(v / 18.0);
        shrink = presence.max(0.001);
    }

    // 倒地时向前滑半个身长，让躺倒的身体中心仍落在回放位置上（镜头与诊断都以它为准）。
    let root = Mat4::translation(math::add(math::add(d.pos, [0.0, pose.lift * sc, 0.0]), math::mul(math::yaw_forward(d.yaw), slide * sc)))
        * Mat4::rotation_y(d.yaw)
        * Mat4::rotation_x(pose.pitch)
        * Mat4::rotation_z(pose.roll)
        * Mat4::scale([sc * shrink, sc * shrink, sc * shrink]);
    let body = root * Mat4::translation([0.0, hip, 0.0]) * Mat4::rotation_euler_zyx(pose.body);
    let head = body * Mat4::translation([0.0, torso_h, 0.0]) * Mat4::rotation_euler_zyx(pose.head);
    let sx = shoulder_w * 0.5 + limb * 0.5;
    let arm_r = body * Mat4::translation([-sx, torso_h - limb * 0.5, 0.0]) * Mat4::rotation_euler_zyx(pose.arm_r);
    let arm_l = body * Mat4::translation([sx, torso_h - limb * 0.5, 0.0]) * Mat4::rotation_euler_zyx(pose.arm_l);
    let hx = shoulder_w * 0.25;
    let leg_r = root * Mat4::translation([-hx, hip, 0.0]) * Mat4::rotation_euler_zyx(pose.leg_r);
    let leg_l = root * Mat4::translation([hx, hip, 0.0]) * Mat4::rotation_euler_zyx(pose.leg_l);
    let rig = Rig { body, head, arm_r, arm_l, leg_r, leg_l };

    let flash = d.hit_age.map(|h| 1.0 - smooth(h / 6.0)).unwrap_or(0.0);
    let heal = d.heal_age.map(|h| (1.0 - smooth(h / 14.0)) * 0.6).unwrap_or(0.0);
    let fx = |c: [f32; 3]| -> [f32; 3] {
        let c = mixc(c, [1.0, 0.95, 0.9], flash * 0.7);
        mixc(c, [0.6, 1.0, 0.65], heal * 0.5)
    };
    let mut parts: Vec<Part> = Vec::with_capacity(48);
    let bx = |m: Mat4, c: V3, s: V3, col: [f32; 3]| Part::new(Unit::Cube, m * trs(c, [0.0; 3], s), fx(col));

    // 腿 + 靴。
    for (leg, side) in [(rig.leg_r, -1.0f32), (rig.leg_l, 1.0)] {
        let _ = side;
        parts.push(bx(leg, [0.0, -hip * 0.38, 0.0], [limb, hip * 0.76, limb], secondary));
        parts.push(bx(leg, [0.0, -hip * 0.88, 0.01], [limb * 1.06, hip * 0.24, limb * 1.12], dark));
    }
    // 躯干 + 腰带。
    let robe = gear("robe");
    parts.push(bx(rig.body, [0.0, torso_h * 0.5, 0.0], [shoulder_w, torso_h, limb * 1.05], primary));
    parts.push(bx(rig.body, [0.0, torso_h * 0.08, 0.0], [shoulder_w * 1.04, torso_h * 0.12, limb * 1.12], dark));
    parts.push(bx(rig.body, [0.0, torso_h * 0.08, limb * 0.56], [0.1, 0.1, 0.04], accent));
    if robe {
        let flare = 1.0 + (d.speed * 3.0).min(0.25);
        parts.push(bx(rig.body, [0.0, -hip * 0.42, 0.0], [shoulder_w * 1.12 * flare, hip * 0.86, limb * 1.5 * flare], primary));
        parts.push(bx(rig.body, [0.0, -hip * 0.83, 0.0], [shoulder_w * 1.16 * flare, hip * 0.1, limb * 1.56 * flare], accent));
        parts.push(bx(rig.body, [0.0, torso_h * 0.55, limb * 0.53], [shoulder_w * 0.22, torso_h * 0.8, 0.03], secondary));
    }
    // 头：皮肤 + 发 + 眼。
    let hs = head_s;
    parts.push(bx(rig.head, [0.0, hs * 0.5, 0.0], [hs, hs, hs], skin).fp_hidden());
    parts.push(bx(rig.head, [0.0, hs * 0.92, -hs * 0.06], [hs * 1.04, hs * 0.2, hs * 0.96], dark).fp_hidden());
    parts.push(bx(rig.head, [0.0, hs * 0.55, -hs * 0.44], [hs * 1.04, hs * 0.72, hs * 0.16], dark).fp_hidden());
    for ex in [-0.11f32, 0.11] {
        parts.push(bx(rig.head, [ex * hs * 2.0, hs * 0.5, hs * 0.5], [hs * 0.14, hs * 0.12, 0.02], [0.08, 0.08, 0.12]).fp_hidden());
    }
    // 手臂：袖 + 手。
    for arm in [rig.arm_r, rig.arm_l] {
        parts.push(bx(arm, [0.0, -arm_len * 0.4, 0.0], [limb, arm_len * 0.8, limb], primary));
        parts.push(bx(arm, [0.0, -arm_len * 0.9, 0.0], [limb * 0.92, arm_len * 0.2, limb * 0.92], skin));
    }
    let hand_r = rig.arm_r.transform_point([0.0, -arm_len, 0.0]);
    let hand_l = rig.arm_l.transform_point([0.0, -arm_len, 0.0]);

    // ---- 装备 ----
    let up_body = |m: &Mat4| math::norm(math::sub(m.transform_point([0.0, 1.0, 0.0]), m.transform_point([0.0, 0.0, 0.0])));
    let fwd_body = math::norm(math::sub(rig.body.transform_point([0.0, 0.0, 1.0]), rig.body.transform_point([0.0, 0.0, 0.0])));
    let arm_dir = |m: &Mat4| math::norm(math::sub(m.transform_point([0.0, -1.0, 0.0]), m.transform_point([0.0, 0.0, 0.0])));
    let world = sc * shrink;
    if gear("helmet") {
        parts.push(bx(rig.head, [0.0, hs * 0.55, -0.01], [hs * 1.14, hs * 1.08, hs * 1.12], metal).fp_hidden());
        parts.push(bx(rig.head, [0.0, hs * 0.52, hs * 0.565], [hs * 0.8, hs * 0.1, 0.02], [0.05, 0.05, 0.07]).fp_hidden());
        parts.push(bx(rig.head, [0.0, hs * 0.28, hs * 0.565], [hs * 0.16, hs * 0.5, 0.03], metal).fp_hidden());
    }
    if gear("plume") {
        parts.push(bx(rig.head, [0.0, hs * 1.2, -hs * 0.05], [0.08, hs * 0.5, hs * 0.5], accent).fp_hidden());
        parts.push(bx(rig.head, [0.0, hs * 1.12, -hs * 0.45], [0.08, hs * 0.4, hs * 0.3], accent).fp_hidden());
    }
    if gear("hood") {
        parts.push(bx(rig.head, [0.0, hs * 0.6, -hs * 0.12], [hs * 1.16, hs * 1.14, hs * 0.96], secondary).fp_hidden());
        parts.push(bx(rig.head, [0.0, hs * 0.2, -hs * 0.68], [hs * 0.8, hs * 0.5, hs * 0.3], secondary).fp_hidden());
    }
    if gear("hat") {
        parts.push(bx(rig.head, [0.0, hs * 1.04, 0.0], [hs * 1.9, hs * 0.1, hs * 1.9], secondary).fp_hidden());
        parts.push(bx(rig.head, [0.0, hs * 1.16, 0.0], [hs * 1.1, hs * 0.14, hs * 1.1], accent).fp_hidden());
        let cone = rig.head * Mat4::translation([0.0, hs * 1.2, 0.0]) * Mat4::rotation_x(-14.0);
        parts.push(bx(cone, [0.0, hs * 0.2, 0.0], [hs * 0.9, hs * 0.4, hs * 0.9], secondary).fp_hidden());
        let c2 = cone * Mat4::translation([0.0, hs * 0.4, -0.02]) * Mat4::rotation_x(-16.0);
        parts.push(bx(c2, [0.0, hs * 0.2, 0.0], [hs * 0.6, hs * 0.4, hs * 0.6], secondary).fp_hidden());
        let c3 = c2 * Mat4::translation([0.0, hs * 0.4, -0.02]) * Mat4::rotation_x(-22.0);
        parts.push(bx(c3, [0.0, hs * 0.17, 0.0], [hs * 0.32, hs * 0.34, hs * 0.32], secondary).fp_hidden());
    }
    if gear("crown") {
        for i in 0..5 {
            let a = i as f32 / 5.0 * 360.0;
            let m = rig.head * Mat4::translation([0.0, hs * 1.02, 0.0]) * Mat4::rotation_y(a);
            parts.push(bx(m, [0.0, 0.06, hs * 0.5], [0.08, 0.14, 0.03], accent).fp_hidden());
        }
    }
    if gear("pauldrons") {
        for (s, arm) in [(-1.0f32, rig.arm_r), (1.0, rig.arm_l)] {
            let _ = arm;
            parts.push(bx(rig.body, [s * (sx + 0.02), torso_h - 0.02, 0.0], [limb * 1.6, 0.2, limb * 1.5], metal));
            parts.push(bx(rig.body, [s * (sx + 0.02), torso_h - 0.12, 0.0], [limb * 1.66, 0.05, limb * 1.56], accent));
        }
    }
    if gear("chestplate") {
        parts.push(bx(rig.body, [0.0, torso_h * 0.58, 0.0], [shoulder_w * 1.08, torso_h * 0.62, limb * 1.25], metal));
        parts.push(bx(rig.body, [0.0, torso_h * 0.6, limb * 0.64], [0.12, 0.2, 0.03], accent));
    }
    if gear("cape") {
        let swing = 12.0 + (d.speed * 220.0).min(55.0) + (d.t * 0.21).sin() * 4.0;
        let cape = rig.body * Mat4::translation([0.0, torso_h - 0.04, -limb * 0.6]) * Mat4::rotation_x(swing);
        parts.push(bx(cape, [0.0, -0.62, -0.02], [shoulder_w * 1.1, 1.24, 0.05], secondary));
        parts.push(bx(cape, [0.0, -1.2, -0.02], [shoulder_w * 1.12, 0.1, 0.06], accent));
    }
    if gear("scarf") {
        parts.push(bx(rig.body, [0.0, torso_h - 0.02, 0.0], [shoulder_w * 0.9, 0.12, limb * 1.4], accent).fp_hidden());
        let tail = rig.body * Mat4::translation([0.12, torso_h - 0.05, -limb * 0.7]) * Mat4::rotation_x(25.0 + (d.speed * 200.0).min(50.0));
        parts.push(bx(tail, [0.0, -0.22, 0.0], [0.12, 0.44, 0.04], accent));
    }
    if gear("quiver") {
        let q = rig.body * Mat4::translation([0.1, torso_h * 0.55, -limb * 0.75]) * Mat4::rotation_z(-20.0);
        parts.push(bx(q, [0.0, 0.0, 0.0], [0.16, 0.6, 0.16], [0.45, 0.3, 0.18]));
        for i in 0..3 {
            parts.push(bx(q, [-0.04 + i as f32 * 0.04, 0.36, 0.0], [0.03, 0.14, 0.06], accent));
        }
    }
    if gear("sword") || gear("greatsword") {
        let big = gear("greatsword");
        let len = if big { 1.35 } else { 0.95 };
        let dir = arm_dir(&rig.arm_r);
        let fwd = math::norm(math::add(math::mul(dir, 0.35), math::mul(fwd_body, 0.94)));
        let grip = hand_r;
        let blade_dir = math::norm(math::add(math::mul(fwd, 0.6), math::mul(math::sub([0.0; 3], dir), -0.8)));
        let base = math::add(grip, math::mul(blade_dir, 0.12 * world));
        parts.push(Part::new(Unit::Cube, align_y(math::add(base, math::mul(blade_dir, len * 0.5 * world)), blade_dir, [0.08 * world, len * world, 0.16 * world]), fx(metal)));
        parts.push(Part::new(Unit::Cube, align_y(base, blade_dir, [0.38 * world, 0.06 * world, 0.1 * world]), fx(accent)));
        parts.push(Part::new(Unit::Cube, align_y(math::sub(grip, math::mul(blade_dir, 0.05 * world)), blade_dir, [0.07 * world, 0.24 * world, 0.07 * world]), fx(dark)));
    }
    if gear("dagger") {
        let dir = arm_dir(&rig.arm_l);
        let b = math::add(hand_l, math::mul(dir, 0.18 * world));
        parts.push(Part::new(Unit::Cube, align_y(b, dir, [0.05 * world, 0.38 * world, 0.1 * world]), fx(metal)));
    }
    if gear("tower_shield") || gear("buckler") {
        let tower = gear("tower_shield");
        let (h, w) = if tower { (1.0, 0.72) } else { (0.5, 0.5) };
        let m = rig.arm_l * Mat4::translation([limb * 0.5 + 0.06, -arm_len * 0.62, 0.0]) * Mat4::rotation_x(90.0);
        parts.push(bx(m, [0.0, 0.0, 0.0], [0.08, w, h], metal));
        parts.push(bx(m, [0.05, 0.0, 0.0], [0.04, w * 0.84, h * 0.86], primary));
        parts.push(bx(m, [0.075, 0.0, 0.0], [0.04, w * 0.18, h * 0.6], accent));
        parts.push(bx(m, [0.075, 0.0, 0.0], [0.04, w * 0.6, h * 0.16], accent));
    }
    // 手持长物件在第一人称里会横穿画面，随头部一起隐藏。
    let held_from = parts.len();
    let staff_tip;
    if gear("staff") {
        let up = up_body(&rig.body);
        let reach = math::norm(math::add(math::mul(up, 0.8), math::mul(arm_dir(&rig.arm_r), -0.25)));
        let len = 2.0 * world;
        let bottom = math::sub(hand_r, math::mul(reach, 0.55 * world));
        parts.push(Part::new(Unit::Cube, align_y(math::add(bottom, math::mul(reach, len * 0.5)), reach, [0.08 * world, len, 0.08 * world]), fx([0.42, 0.28, 0.16])));
        let top = math::add(bottom, math::mul(reach, len));
        staff_tip = Some(top);
        let spin = d.t * 4.0;
        parts.push(Part::new(Unit::Octa, trs(math::add(top, math::mul(reach, 0.12 * world)), [0.0, spin, 0.0], [0.14 * world, 0.24 * world, 0.14 * world]), glow).glow(1.0));
        parts.push(Part::new(Unit::Cube, align_y(top, reach, [0.24 * world, 0.06 * world, 0.24 * world]), fx(accent)));
        parts.push(Part::new(Unit::Sphere, trs(math::add(top, math::mul(reach, 0.12 * world)), [0.0; 3], [0.3 * world; 3]), glow).additive(0.35));
    } else {
        staff_tip = None;
    }
    if gear("bow") {
        let up = up_body(&rig.body);
        let fwd = arm_dir(&rig.arm_l);
        let side = math::norm(math::cross(up, fwd));
        let _ = side;
        let c = hand_l;
        let back = math::mul(fwd, -0.18 * world);
        let top = math::add(math::add(c, math::mul(up, 0.62 * world)), back);
        let bot = math::add(math::sub(c, math::mul(up, 0.62 * world)), back);
        let wood = [0.5, 0.32, 0.18];
        for (a, b2) in [(c, top), (c, bot)] {
            let mid = math::mul(math::add(a, b2), 0.5);
            let dir = math::sub(b2, a);
            parts.push(Part::new(Unit::Cube, align_y(mid, dir, [0.07 * world, math::len(dir), 0.07 * world]), fx(wood)));
        }
        parts.push(Part::new(Unit::Cube, align_y(c, up, [0.09 * world, 0.18 * world, 0.09 * world]), fx(accent)));
        let draw = if d.clip == "shoot" { smooth(d.clip_age / 4.0) * (1.0 - smooth((d.clip_age - 5.0) / 2.0)) } else { 0.0 };
        let nock = math::add(math::mul(math::add(top, bot), 0.5), math::mul(fwd, -0.35 * world * draw));
        for b2 in [top, bot] {
            let dir = math::sub(b2, nock);
            parts.push(Part::new(Unit::Cube, align_y(math::mul(math::add(nock, b2), 0.5), dir, [0.02 * world, math::len(dir), 0.02 * world]), [0.95, 0.92, 0.85]).glow(0.6));
        }
    }
    if gear("book") {
        let m = rig.arm_l * Mat4::translation([0.0, -arm_len - 0.05, 0.12]) * Mat4::rotation_x(-60.0);
        parts.push(bx(m, [0.0, 0.0, 0.0], [0.32, 0.06, 0.38], accent));
        parts.push(bx(m, [0.0, 0.035, 0.0], [0.28, 0.02, 0.34], [0.95, 0.92, 0.82]));
    }
    if gear("lantern") {
        let p = math::add(hand_l, [0.0, -0.22 * world, 0.0]);
        parts.push(Part::new(Unit::Cube, trs(p, [0.0, d.t * 2.0, 0.0], [0.2 * world, 0.26 * world, 0.2 * world]), fx(metal)));
        parts.push(Part::new(Unit::Cube, trs(p, [0.0, d.t * 2.0, 0.0], [0.14 * world, 0.2 * world, 0.22 * world]), glow).glow(1.0));
        parts.push(Part::new(Unit::Sphere, trs(p, [0.0; 3], [0.45 * world; 3]), glow).additive(0.22));
    }
    for p in &mut parts[held_from..] {
        p.owner_hidden_fp = true;
    }
    if gear("halo") {
        let c = rig.head.transform_point([0.0, hs * 1.35, -0.05]);
        let m = trs(c, [8.0, d.t * 1.5, 0.0], [0.34 * world, 1.0, 0.34 * world]);
        parts.push(Part::new(Unit::Ring, m, accent).additive(0.9));
        parts.push(Part::new(Unit::Ring, trs(c, [8.0, d.t * 1.5, 0.0], [0.38 * world, 1.0, 0.38 * world]), accent).additive(0.35));
    }
    if gear("orbs") {
        for i in 0..3 {
            let a = d.t * 0.12 + i as f32 * std::f32::consts::TAU / 3.0;
            let c = math::add(rig.body.transform_point([0.0, torso_h * 0.6, 0.0]), [a.sin() * 0.7 * world, (a * 2.0).sin() * 0.15 * world, a.cos() * 0.7 * world]);
            parts.push(Part::new(Unit::Octa, trs(c, [0.0, a.to_degrees(), 0.0], [0.09 * world; 3]), glow).glow(1.0));
        }
    }
    // 角色接地阴影（帮助读空间关系）。
    let shadow_k = if d.death_age.is_some() { 1.25 } else { 1.0 };
    parts.push(
        Part::new(Unit::Disc, trs([d.pos[0], d.pos[1] + 0.02, d.pos[2]], [0.0; 3], [0.48 * sc * shadow_k * shrink, 1.0, 0.48 * sc * shadow_k * shrink]), [0.0, 0.0, 0.0])
            .alpha(0.38 * presence),
    );

    let head_c = rig.head.transform_point([0.0, hs * 0.5, 0.0]);
    let eye = rig.head.transform_point([0.0, hs * 0.55, hs * 0.55]);
    let chest = rig.body.transform_point([0.0, torso_h * 0.6, 0.0]);
    let fwd = math::yaw_forward(d.yaw);
    let height = (hip + torso_h + hs) * sc;
    let mut anchors = Anchors {
        hand_r: staff_tip.unwrap_or(hand_r),
        hand_l,
        head: head_c,
        eye,
        chest,
        feet: d.pos,
        overhead: math::add(d.pos, [0.0, height + 0.45 * sc, 0.0]),
        forward: fwd,
        center: math::add(d.pos, [0.0, height * 0.5, 0.0]),
        radius: height * 0.62,
    };
    if d.death_age.is_some() {
        anchors.center = math::add(d.pos, [0.0, 0.35, 0.0]);
        anchors.overhead = math::add(d.pos, [0.0, 1.0, 0.0]);
    }
    if presence <= 0.0 {
        parts.clear();
    }
    Built { parts, anchors, presence }
}

// ------------------------------------------------------------------ 晶体巨像

fn phase_look(look: &Look, phase: u32) -> PhaseLook {
    if look.phases.is_empty() {
        return PhaseLook { rings: vec![8], ..Default::default() };
    }
    let i = (phase as usize).saturating_sub(1).min(look.phases.len() - 1);
    look.phases[i].clone()
}

struct ColState {
    shell: [f32; 3],
    core: [f32; 3],
    glow: [f32; 3],
    open: f32,
    fracture: f32,
    rings: Vec<f32>,
    hover: f32,
    scale: f32,
}

fn col_state(look: &Look, d: &Drive) -> ColState {
    let pal = &look.palette;
    let a = phase_look(look, d.prev_phase.max(1));
    let b = phase_look(look, d.phase.max(1));
    let k = smooth(d.phase_age / 30.0);
    let base_shell = rgb(pal.primary, [0.55, 0.75, 0.95]);
    let base_core = rgb(pal.glow, [0.6, 0.95, 1.0]);
    let sh = |p: &PhaseLook| p.shell.unwrap_or(base_shell);
    let co = |p: &PhaseLook| p.core.unwrap_or(base_core);
    let gl = |p: &PhaseLook| p.glow.unwrap_or(co(p));
    let n = a.rings.len().max(b.rings.len());
    let ring = |p: &PhaseLook, i: usize| p.rings.get(i).copied().unwrap_or(0) as f32;
    ColState {
        shell: mixc(sh(&a), sh(&b), k),
        core: mixc(co(&a), co(&b), k),
        glow: mixc(gl(&a), gl(&b), k),
        open: lerpf(a.open, b.open, k),
        fracture: lerpf(a.fracture, b.fracture, k),
        rings: (0..n).map(|i| lerpf(ring(&a, i), ring(&b, i), k)).collect(),
        hover: lerpf(a.hover.unwrap_or(look.hover.max(1.2)), b.hover.unwrap_or(look.hover.max(1.2)), k),
        scale: lerpf(a.scale.unwrap_or(1.0), b.scale.unwrap_or(1.0), k),
    }
}

/// 巨像的手臂姿态：肩/肘欧拉角，左右镜像。
fn colossus_arms(clip: &str, age: f32, t: f32) -> (V3, V3, f32, f32) {
    // 返回 (右上臂, 右前臂, 身体前倾, 额外升起)；左侧镜像。
    let sway = (t * 0.07).sin() * 6.0;
    let idle = ([-18.0 + sway, 0.0, 22.0], [-35.0, 0.0, -6.0], 0.0, 0.0);
    match clip {
        "cast" | "slam" | "cast_forward" | "cast_up" | "swing" => {
            let wind = smooth(age / 14.0);
            let strike = smooth((age - 24.0) / 5.0);
            let up = ([lerpf(-18.0, -165.0, wind), 0.0, lerpf(22.0, 12.0, wind)], [lerpf(-35.0, -20.0, wind), 0.0, 0.0], -10.0 * wind, 0.5 * wind);
            let down = ([-75.0, 0.0, 16.0], [-25.0, 0.0, 0.0], 22.0, -0.4);
            (math::lerp(up.0, down.0, strike), math::lerp(up.1, down.1, strike), lerpf(up.2, down.2, strike), lerpf(up.3, down.3, strike))
        }
        "channel" => {
            let r = smooth(age / 10.0);
            let w = (age * 0.25).sin() * 5.0;
            ([lerpf(-18.0, -70.0, r), 0.0, lerpf(22.0, 70.0, r) + w], [-15.0 * r - 30.0 * (1.0 - r), 0.0, 0.0], -6.0 * r, 0.4 * r)
        }
        "stagger" => {
            let k = 1.0 - smooth(age / 22.0);
            let w = (age * 0.9).sin();
            ([-10.0 - 30.0 * k, 0.0, 45.0 * k + 22.0], [-60.0 * k - 20.0, 0.0, 0.0], -18.0 * k + 6.0 * w * k, -0.6 * k)
        }
        "transform" | "awaken" => {
            let r = smooth(age / 12.0) * (1.0 - smooth((age - 26.0) / 8.0));
            ([lerpf(-18.0, -120.0, r), 0.0, lerpf(22.0, 85.0, r)], [-10.0, 0.0, 0.0], -14.0 * r, 0.9 * r)
        }
        _ => idle,
    }
}

fn colossus(look: &Look, d: &Drive) -> Built {
    let st = col_state(look, d);
    let s = look.scale * st.scale;
    let t = d.t;
    let mut parts = Vec::with_capacity(120);
    let mut extra: Vec<Part> = Vec::new();
    let (arm_r, fore_r, lean, rise) = colossus_arms(&d.clip, d.clip_age, t);
    let flash = d.hit_age.map(|h| 1.0 - smooth(h / 7.0)).unwrap_or(0.0);
    let awaken = if d.clip == "awaken" { smooth(d.clip_age / 20.0) } else { 1.0 };
    let death = d.death_age.map(|a| smooth(a / 40.0)).unwrap_or(0.0);
    let vanish = d.vanish_age.map(|a| smooth(a / 30.0)).unwrap_or(0.0);
    let presence = 1.0 - vanish;
    if presence <= 0.001 {
        return Built { parts, anchors: Anchors { feet: d.pos, center: d.pos, radius: 1.0, ..Default::default() }, presence: 0.0 };
    }
    let bob = (t * 0.09).sin() * 0.18;
    let hover = (st.hover + bob + rise) * (1.0 - death * 0.7) - if d.clip == "awaken" { 1.0 - awaken } else { 0.0 } * 1.0;
    let base = Mat4::translation(math::add(d.pos, [0.0, hover * s, 0.0])) * Mat4::rotation_y(d.yaw) * Mat4::scale([s, s, s]);
    let body = base * Mat4::translation([0.0, 1.9, 0.0]) * Mat4::rotation_x(lean) * Mat4::translation([0.0, -1.9, 0.0]);
    let shell = mixc(st.shell, [1.0, 1.0, 1.0], flash * 0.6);
    let dark = tint(st.shell, 0.45);
    let core = st.core;
    let glow = st.glow;
    let w = |m: Mat4, c: V3| m.transform_point(c);
    // 死亡时：各部件沿离心方向飞散并缩小。
    let core_c = w(body, [0.0, 3.0, 0.0]);
    let scatter = |p: &mut Part, seed: u64| {
        if death > 0.0 {
            let c = p.center();
            let dir = math::norm(math::add(math::sub(c, core_c), [0.0, 0.6, 0.0]));
            let k = death;
            let spin = (crate::math::hash01(seed) - 0.5) * 360.0 * k;
            let fly = math::add(math::mul(dir, k * 3.5 * s), [0.0, -k * k * 2.5 * s, 0.0]);
            let shrink = (1.0 - k * 0.7) * presence;
            p.m = Mat4::translation(math::add(c, fly)) * Mat4::rotation_axis(math::norm(dir), spin) * Mat4::scale([shrink; 3]) * Mat4::translation(math::mul(c, -1.0)) * p.m;
        } else if presence < 1.0 {
            let c = p.center();
            p.m = Mat4::translation(c) * Mat4::scale([presence; 3]) * Mat4::translation(math::mul(c, -1.0)) * p.m;
        }
    };
    let mut push = |mut p: Part, seed: u64| {
        scatter(&mut p, seed);
        parts.push(p);
    };
    let ldir = |m: &Mat4, v: V3| math::norm(math::sub(m.transform_point(v), m.transform_point([0.0; 3])));
    let mut seed = d.id_seed;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        seed
    };

    // 下摆：倒悬晶刺。
    for i in 0..7 {
        let a = i as f32 / 7.0 * 360.0 + 12.0;
        let r = Mat4::rotation_y(a) * Mat4::translation([0.0, 1.55, 0.62]) * Mat4::rotation_x(180.0 - 14.0);
        let len = 1.0 + 0.35 * ((i * 3 % 5) as f32 / 4.0);
        push(Part::new(Unit::Crystal, body * r * Mat4::scale([0.22, len, 0.22]), tint(shell, 0.85)), next());
    }
    push(Part::new(Unit::Crystal, body * Mat4::translation([0.0, 1.8, 0.0]) * Mat4::rotation_x(180.0) * Mat4::scale([0.42, 1.6, 0.42]), tint(shell, 0.75)), next());
    // 腰。
    push(Part::new(Unit::Octa, body * trs([0.0, 1.95, 0.0], [0.0, t * 0.6, 0.0], [0.95, 0.42, 0.8]), dark), next());
    // 核心 + 光晕。
    let core_pulse = 1.0 + (t * 0.3).sin() * 0.06 + flash * 0.15;
    let core_r = (0.5 + 0.22 * st.open + 0.12 * st.fracture) * core_pulse;
    push(Part::new(Unit::Sphere, body * trs([0.0, 3.0, 0.0], [t * 3.0, t * 5.0, 0.0], [core_r; 3]), core).glow(awaken), next());
    let halo = core_r * (1.7 + 0.25 * (t * 0.21).sin());
    extra.push(Part::new(Unit::Sphere, Mat4::translation(core_c) * Mat4::scale([halo * s * (1.0 - death * 0.5) * presence; 3]), glow).additive((0.16 + 0.22 * st.open) * awaken * (1.0 - death * 0.6)));
    if st.fracture > 0.05 {
        // 核心外的八面体笼。
        for i in 0..3 {
            let m = body * trs([0.0, 3.0, 0.0], [t * (2.0 + i as f32), t * (3.0 - i as f32 * 2.0), i as f32 * 60.0], [core_r * 1.5; 3]);
            push(Part::new(Unit::Ring, m, glow).additive(0.55 * st.fracture), next());
        }
    }
    // 胸甲：八片晶板，open 张开、fracture 离散。
    let plates = 8;
    for i in 0..plates {
        let a = i as f32 / plates as f32 * 360.0 + 22.5;
        let drift = st.fracture * (0.35 + 0.25 * vnoise(d.id_seed ^ i as u64, t * 0.05));
        let tilt = 12.0 + 42.0 * st.open + 18.0 * st.fracture * vnoise(d.id_seed ^ (i as u64 + 40), t * 0.07);
        let rad = 0.62 + 0.5 * st.open + drift;
        let front = (a - 0.0).to_radians().cos() > 0.3;
        let h = if front { 1.25 } else { 1.45 };
        let m = body
            * Mat4::translation([0.0, 2.45, 0.0])
            * Mat4::rotation_y(a)
            * Mat4::translation([0.0, 0.0, rad])
            * Mat4::rotation_x(tilt)
            * Mat4::translation([0.0, 0.55, 0.0])
            * Mat4::rotation_y(st.fracture * 40.0 * vnoise(d.id_seed ^ (i as u64 + 9), t * 0.04))
            * Mat4::scale([0.48, h, 0.28]);
        push(Part::new(Unit::Bipyramid, m, if i % 2 == 0 { shell } else { tint(shell, 0.82) }), next());
        // 晶板内缘光线。
        if st.open > 0.1 {
            let e = body * Mat4::translation([0.0, 2.45, 0.0]) * Mat4::rotation_y(a) * Mat4::translation([0.0, 0.0, rad - 0.12]) * Mat4::rotation_x(tilt) * Mat4::translation([0.0, 0.55, 0.0]) * Mat4::scale([0.1, h * 0.8, 0.1]);
            push(Part::new(Unit::Bipyramid, e, glow).glow(1.0), next());
        }
    }
    // 背脊晶冠。
    for i in 0..3 {
        let x = (i as f32 - 1.0) * 0.55;
        let m = body * Mat4::translation([x, 3.6, -0.55]) * Mat4::rotation_z(-x * 25.0) * Mat4::rotation_x(-28.0 - st.open * 12.0) * Mat4::scale([0.32, 1.7 - (x.abs() * 0.6), 0.32]);
        push(Part::new(Unit::Crystal, m, tint(shell, 0.92)), next());
    }
    // 头。
    let head = body * Mat4::translation([0.0, 4.55, 0.1]) * Mat4::rotation_x(-lean * 0.5);
    push(Part::new(Unit::Octa, head * Mat4::scale([0.52, 0.66, 0.5]), shell), next());
    push(Part::new(Unit::Cube, head * trs([0.0, 0.12, 0.36], [0.0; 3], [0.62, 0.12, 0.16]), dark), next());
    for ex in [-0.17f32, 0.17] {
        push(Part::new(Unit::Cube, head * trs([ex, -0.02, 0.42], [0.0, 0.0, ex * 60.0], [0.16, 0.07, 0.06]), core).glow(awaken), next());
    }
    for i in 0..5 {
        let a = (i as f32 - 2.0) * 24.0;
        let m = head * Mat4::rotation_z(a) * Mat4::translation([0.0, 0.5, -0.08]) * Mat4::rotation_x(-15.0) * Mat4::scale([0.12, 0.9 - (a.abs() / 120.0), 0.12]);
        push(Part::new(Unit::Crystal, m, tint(shell, 1.05)), next());
    }
    // 肩甲 + 手臂（分段悬浮）。
    let mut hands = [[0.0f32; 3]; 2];
    for (k, side) in [(0usize, -1.0f32), (1, 1.0)] {
        let sh = body * Mat4::translation([side * 1.55, 3.85, 0.0]);
        push(Part::new(Unit::Octa, sh * trs([side * 0.15, 0.1, 0.0], [0.0, t * 1.5 * side, side * 15.0], [0.72, 0.85, 0.72]), shell), next());
        push(Part::new(Unit::Crystal, sh * trs([side * 0.35, 0.55, -0.1], [0.0, 0.0, -side * 30.0], [0.18, 0.9, 0.18]), tint(shell, 0.95)), next());
        let ar = [arm_r[0], arm_r[1] * side, arm_r[2] * -side];
        let upper = sh * Mat4::translation([side * 0.2, -0.35, 0.0]) * Mat4::rotation_euler_zyx(ar);
        push(Part::new(Unit::Bipyramid, upper * trs([0.0, -0.75, 0.0], [0.0; 3], [0.3, 0.72, 0.3]), tint(shell, 0.9)), next());
        let elbow = upper * Mat4::translation([0.0, -1.6, 0.0]);
        push(Part::new(Unit::Octa, elbow * Mat4::scale([0.2; 3]), glow).glow(awaken), next());
        let fr = [fore_r[0], fore_r[1] * side, fore_r[2] * -side];
        let fore = elbow * Mat4::rotation_euler_zyx(fr);
        push(Part::new(Unit::Bipyramid, fore * trs([0.0, -0.85, 0.0], [0.0; 3], [0.36, 0.8, 0.36]), shell), next());
        let wrist = fore * Mat4::translation([0.0, -1.75, 0.0]);
        for c in 0..3 {
            let a = (c as f32 - 1.0) * 28.0;
            push(Part::new(Unit::Crystal, wrist * Mat4::rotation_y(c as f32 * 120.0) * Mat4::rotation_x(180.0 + a * 0.3 + 18.0) * Mat4::scale([0.14, 0.6, 0.14]), tint(shell, 1.08)), next());
        }
        hands[k] = w(wrist, [0.0, -0.3, 0.0]);
        if d.clip == "channel" || d.clip == "cast" {
            let g = smooth(d.clip_age / 8.0);
            extra.push(Part::new(Unit::Sphere, Mat4::translation(hands[k]) * Mat4::scale([0.55 * s * g; 3]), glow).additive(0.45 * g * (1.0 - death)));
        }
    }
    // 环绕晶阵。
    let center = w(base, [0.0, 2.8, 0.0]);
    for (ri, &count) in st.rings.iter().enumerate() {
        let n = count.round() as i32;
        if n <= 0 {
            continue;
        }
        let rr = 2.5 + ri as f32 * 0.95 + st.fracture * 0.4;
        let tilt = if ri % 2 == 0 { 14.0 } else { -22.0 } + st.fracture * 25.0 * if ri == 2 { 3.0 } else { 1.0 };
        let dir = if ri % 2 == 0 { 1.0 } else { -1.3 };
        let spin = t * 1.4 * dir * (1.0 + if d.clip == "transform" { 3.0 } else { 0.0 } + if d.clip == "channel" { 1.0 } else { 0.0 });
        let ring_m = base * Mat4::translation([0.0, 2.6 + ri as f32 * 0.55, 0.0]) * Mat4::rotation_x(tilt) * Mat4::rotation_z(ri as f32 * 30.0);
        for j in 0..n {
            let a = spin + j as f32 * 360.0 / n as f32;
            let grow = count - j as f32;
            let k = grow.clamp(0.0, 1.0);
            if k <= 0.01 {
                continue;
            }
            let m = ring_m * Mat4::rotation_y(a) * Mat4::translation([0.0, 0.0, rr]) * Mat4::rotation_x(90.0) * Mat4::scale([0.15 * k, 0.42 * k, 0.15 * k]);
            let col = if j % 3 == 0 { glow } else { shell };
            let mut p = Part::new(Unit::Bipyramid, m, col);
            if j % 3 == 0 {
                p = p.glow(0.9 * awaken);
            }
            push(p, next());
        }
        let _ = ldir(&ring_m, [0.0, 1.0, 0.0]);
    }
    // 地面符文环与阴影。
    let ground = [d.pos[0], d.pos[1] + 0.04, d.pos[2]];
    let gr = (2.6 + st.open * 0.8) * s;
    let fade = (1.0 - death) * presence * awaken;
    extra.push(Part::new(Unit::Ring, trs(ground, [0.0, t * 1.2, 0.0], [gr, 1.0, gr]), glow).additive(0.55 * fade));
    extra.push(Part::new(Unit::Ring, trs([ground[0], ground[1] + 0.01, ground[2]], [0.0, -t * 2.0, 0.0], [gr * 0.62, 1.0, gr * 0.62]), glow).additive(0.35 * fade));
    extra.push(Part::new(Unit::Disc, trs([ground[0], ground[1] - 0.01, ground[2]], [0.0; 3], [1.6 * s, 1.0, 1.6 * s]), [0.0, 0.0, 0.0]).alpha(0.45 * presence));

    drop(push);
    parts.extend(extra);
    let top = w(head, [0.0, 1.2, 0.0]);
    let fwd = math::yaw_forward(d.yaw);
    let anchors = Anchors {
        hand_r: hands[0],
        hand_l: hands[1],
        head: w(head, [0.0, 0.0, 0.0]),
        eye: w(head, [0.0, 0.0, 0.5]),
        chest: core_c,
        feet: d.pos,
        overhead: math::add(top, [0.0, 0.5, 0.0]),
        forward: fwd,
        center: w(base, [0.0, 2.6, 0.0]),
        radius: 3.4 * s,
    };
    let _ = center;
    Built { parts, anchors, presence }
}

// ------------------------------------------------------------------ 晶卫

fn sentinel(look: &Look, d: &Drive) -> Built {
    let pal = &look.palette;
    let shell = rgb(pal.primary, [0.7, 0.55, 0.95]);
    let glow = rgb(pal.glow, [0.95, 0.6, 1.0]);
    let dark = rgb(pal.dark, [0.25, 0.18, 0.35]);
    let s = look.scale;
    let t = d.t;
    let spawn = d.spawn_age.map(|a| smooth(a / 16.0)).unwrap_or(1.0);
    let death = d.death_age.map(|a| smooth(a / 10.0)).unwrap_or(0.0);
    let vanish = d.vanish_age.map(|a| smooth(a / 14.0)).unwrap_or(0.0);
    let presence = (1.0 - vanish) * spawn.max(0.05);
    let mut parts = Vec::new();
    let flash = d.hit_age.map(|h| 1.0 - smooth(h / 6.0)).unwrap_or(0.0);
    let shell = mixc(shell, [1.0, 1.0, 1.0], flash * 0.7);
    let hover = (look.hover.max(0.35) + (t * 0.2).sin() * 0.08) * (1.0 - death) - (1.0 - spawn) * 1.6;
    let lean = d.speed.min(0.2) * 80.0 + death * 60.0;
    let k = s * (1.0 - vanish).max(0.001);
    let root = Mat4::translation(math::add(d.pos, [0.0, hover * s, 0.0])) * Mat4::rotation_y(d.yaw) * Mat4::rotation_x(lean) * Mat4::scale([k, k, k]);
    if presence > 0.01 {
        parts.push(Part::new(Unit::Crystal, root * Mat4::translation([0.0, 0.25, 0.0]) * Mat4::scale([0.36, 1.35, 0.36]), shell));
        parts.push(Part::new(Unit::Crystal, root * Mat4::translation([0.0, 0.3, 0.0]) * Mat4::rotation_x(180.0) * Mat4::scale([0.26, 0.55, 0.26]), tint(shell, 0.8)));
        parts.push(Part::new(Unit::Cube, root * trs([0.0, 0.95, 0.3], [0.0; 3], [0.2, 0.09, 0.08]), glow).glow(1.0 - death));
        let arm_swing = if d.clip == "swing" || d.hit_age.is_some_and(|h| h < 8.0) { (t * 0.8).sin() * 25.0 } else { (t * 0.15).sin() * 8.0 };
        for side in [-1.0f32, 1.0] {
            let m = root * Mat4::translation([side * 0.48, 0.8, 0.0]) * Mat4::rotation_z(side * (20.0 + arm_swing)) * Mat4::rotation_x(160.0) * Mat4::scale([0.13, 0.7, 0.13]);
            parts.push(Part::new(Unit::Crystal, m, tint(shell, 0.92)));
        }
        let ring = Mat4::translation(math::add(d.pos, [0.0, 0.05, 0.0])) * Mat4::rotation_y(t * 3.0) * Mat4::scale([0.7 * s * presence, 1.0, 0.7 * s * presence]);
        parts.push(Part::new(Unit::Ring, ring, glow).additive(0.6 * (1.0 - death)));
        parts.push(Part::new(Unit::Disc, trs([d.pos[0], d.pos[1] + 0.02, d.pos[2]], [0.0; 3], [0.5 * s * presence, 1.0, 0.5 * s * presence]), dark).alpha(0.4));
    }
    let c = root.transform_point([0.0, 0.8, 0.0]);
    Built {
        parts,
        anchors: Anchors {
            hand_r: root.transform_point([-0.5, 0.4, 0.2]),
            hand_l: root.transform_point([0.5, 0.4, 0.2]),
            head: root.transform_point([0.0, 1.2, 0.0]),
            eye: root.transform_point([0.0, 0.95, 0.4]),
            chest: c,
            feet: d.pos,
            overhead: math::add(d.pos, [0.0, (hover + 1.9) * s, 0.0]),
            forward: math::yaw_forward(d.yaw),
            center: c,
            radius: 1.0 * s,
        },
        presence,
    }
}

/// 小型漂浮体（光灵 / 飞蛾）：发光核心 + 环绕碎晶；gear 含 `wings` 时加一对扑动的翅膀。
fn wisp(look: &Look, d: &Drive) -> Built {
    let pal = &look.palette;
    let body = rgb(pal.primary, [1.0, 0.88, 0.5]);
    let glow = rgb(pal.glow, [1.0, 0.95, 0.7]);
    let wing_c = rgb(pal.secondary, tint(body, 0.8));
    let s = look.scale;
    let t = d.t + (d.id_seed % 97) as f32;
    let spawn = d.spawn_age.map(|a| smooth(a / 12.0)).unwrap_or(1.0);
    let death = d.death_age.map(|a| smooth(a / 12.0)).unwrap_or(0.0);
    let vanish = d.vanish_age.map(|a| smooth(a / 14.0)).unwrap_or(0.0);
    let presence = (1.0 - vanish) * (1.0 - death * 0.7) * spawn.max(0.05);
    let flash = d.hit_age.map(|h| 1.0 - smooth(h / 6.0)).unwrap_or(0.0);
    let body = mixc(body, [1.0, 1.0, 1.0], flash * 0.7);
    let active = !matches!(d.clip.as_str(), "idle" | "walk" | "dead");
    let pulse = 1.0 + 0.12 * (t * 0.5).sin() + if active { 0.25 * (1.0 - smooth(d.clip_age / 8.0)) } else { 0.0 };
    let hover = (look.hover.max(0.6) + (t * 0.18).sin() * 0.15) * (1.0 - death) + 0.2 * death;
    let k = s * presence.max(0.001);
    let c = math::add(d.pos, [0.0, hover * s + 0.35 * s, 0.0]);
    let root = Mat4::translation(c) * Mat4::rotation_y(d.yaw) * Mat4::scale([k, k, k]);
    let mut parts = Vec::new();
    if presence > 0.01 {
        parts.push(Part::new(Unit::Octa, root * Mat4::rotation_y(t * 4.0) * Mat4::scale([0.24 * pulse, 0.32 * pulse, 0.24 * pulse]), body).glow(0.9));
        parts.push(Part::new(Unit::Sphere, root * Mat4::scale([0.42 * pulse; 3]), glow).additive(0.35));
        for j in 0..3 {
            let a = (t * 6.0 + j as f32 * 120.0).to_radians();
            let p = [a.sin() * 0.42, 0.08 * (t * 0.3 + j as f32).sin(), a.cos() * 0.42];
            parts.push(Part::new(Unit::Bipyramid, root * trs(p, [0.0, t * 9.0, 20.0], [0.06, 0.14, 0.06]), glow).glow(1.0));
        }
        if look.gear.iter().any(|g| g == "wings") {
            let flap = (t * 1.9).sin() * 38.0;
            for side in [-1.0f32, 1.0] {
                let m = root * Mat4::translation([side * 0.12, 0.05, -0.05]) * Mat4::rotation_z(side * (15.0 + flap)) * Mat4::translation([side * 0.34, 0.0, 0.0]) * Mat4::scale([0.62, 0.03, 0.46]);
                parts.push(Part::new(Unit::Cube, m, wing_c).alpha(0.85));
            }
        }
        parts.push(Part::new(Unit::Disc, trs([d.pos[0], d.pos[1] + 0.02, d.pos[2]], [0.0; 3], [0.3 * k, 1.0, 0.3 * k]), [0.1, 0.1, 0.12]).alpha(0.35));
    }
    Built {
        parts,
        anchors: Anchors {
            hand_r: c,
            hand_l: c,
            head: c,
            eye: c,
            chest: c,
            feet: d.pos,
            overhead: math::add(c, [0.0, 0.7 * s, 0.0]),
            forward: math::yaw_forward(d.yaw),
            center: c,
            radius: 0.6 * s,
        },
        presence,
    }
}

/// 扎根的图腾 / 心核：根须底座 + 层叠外鞘 + 脉动核心；不移动，施法时外鞘张开。
fn totem(look: &Look, d: &Drive) -> Built {
    let pal = &look.palette;
    let bark = rgb(pal.primary, [0.36, 0.26, 0.18]);
    let leaf = rgb(pal.secondary, [0.30, 0.52, 0.24]);
    let core = rgb(pal.glow, [1.0, 0.45, 0.32]);
    let thorn = rgb(pal.accent, [0.72, 0.62, 0.42]);
    let s = look.scale;
    let t = d.t;
    let death = d.death_age.map(|a| smooth(a / 30.0)).unwrap_or(0.0);
    let vanish = d.vanish_age.map(|a| smooth(a / 30.0)).unwrap_or(0.0);
    let presence = 1.0 - vanish;
    let flash = d.hit_age.map(|h| 1.0 - smooth(h / 6.0)).unwrap_or(0.0);
    let bark = mixc(bark, [1.0, 0.9, 0.85], flash * 0.5);
    let active = !matches!(d.clip.as_str(), "idle" | "walk" | "dead");
    let open = if active { smooth(d.clip_age / 8.0) } else { 0.0 } * (1.0 - death);
    let beat = (t * 0.35).sin().max(0.0).powi(4);
    let root = Mat4::translation(d.pos) * Mat4::rotation_y(d.yaw) * Mat4::scale([s, s * (1.0 - 0.45 * death), s]);
    let mut parts = Vec::new();
    if presence > 0.01 {
        for j in 0..6 {
            let a = j as f32 * 60.0 + 15.0;
            let m = root * Mat4::rotation_y(a) * Mat4::translation([0.0, 0.1, 0.55]) * Mat4::rotation_x(70.0) * Mat4::scale([0.22, 0.9, 0.22]);
            parts.push(Part::new(Unit::Cylinder, m, tint(bark, 0.8)));
        }
        parts.push(Part::new(Unit::Cylinder, root * trs([0.0, 0.7, 0.0], [0.0; 3], [0.62, 1.4, 0.62]), bark));
        let cy = 1.8 + 0.1 * (t * 0.1).sin();
        let ck = 0.42 * (1.0 + 0.15 * beat + 0.2 * open) * (1.0 - death * 0.8);
        parts.push(Part::new(Unit::Sphere, root * trs([0.0, cy, 0.0], [0.0; 3], [ck; 3]), core).glow(1.0 - death));
        parts.push(Part::new(Unit::Sphere, root * trs([0.0, cy, 0.0], [0.0; 3], [ck * 2.0; 3]), core).additive(0.25 * (1.0 - death)));
        for j in 0..5 {
            let a = j as f32 * 72.0 + t * 0.6;
            let tilt = 18.0 + 40.0 * open + 8.0 * (t * 0.2 + j as f32).sin() * (1.0 - death) + 50.0 * death;
            let m = root * Mat4::translation([0.0, 1.2, 0.0]) * Mat4::rotation_y(a) * Mat4::rotation_x(tilt) * Mat4::translation([0.0, 0.7, 0.3]) * Mat4::scale([0.4, 1.5, 0.14]);
            parts.push(Part::new(Unit::Cube, m, if j % 2 == 0 { leaf } else { tint(leaf, 0.8) }));
            let tm = root * Mat4::translation([0.0, 1.2, 0.0]) * Mat4::rotation_y(a + 36.0) * Mat4::rotation_x(tilt + 10.0) * Mat4::translation([0.0, 1.3, 0.42]) * Mat4::scale([0.1, 0.5, 0.1]);
            parts.push(Part::new(Unit::Cone, tm, thorn));
        }
        parts.push(Part::new(Unit::Ring, Mat4::translation(math::add(d.pos, [0.0, 0.06, 0.0])) * Mat4::rotation_y(t * 1.5) * Mat4::scale([1.5 * s, 1.0, 1.5 * s]), core).additive(0.35 * (1.0 - death)));
    }
    let c = root.transform_point([0.0, 1.5, 0.0]);
    let hand = root.transform_point([0.0, 1.8, 0.4]);
    Built {
        parts,
        anchors: Anchors {
            hand_r: hand,
            hand_l: hand,
            head: root.transform_point([0.0, 2.6, 0.0]),
            eye: root.transform_point([0.0, 2.4, 0.5]),
            chest: root.transform_point([0.0, 1.8, 0.0]),
            feet: d.pos,
            overhead: math::add(d.pos, [0.0, 3.4 * s, 0.0]),
            forward: math::yaw_forward(d.yaw),
            center: c,
            radius: 1.7 * s,
        },
        presence,
    }
}

/// 第一人称视角高度（格）。
pub fn eye_height(look: &Look) -> f32 {
    look.eye_height.unwrap_or(match look.archetype.as_str() {
        "colossus" => 6.0,
        "sentinel" => 1.2,
        "wisp" => 1.0,
        "totem" => 2.4,
        _ => 1.72,
    }) * look.scale
}
