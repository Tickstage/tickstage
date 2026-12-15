//! 由 replay 的角色快照、区域对象和投射物事件还原普通 Paper 场地。
//! 不读取世界、不运行服务器。每个尘点按出生时刻求值，跳转与顺播使用相同的历史。
use crate::math::{add, hash01, lerp, mul, V3};
use crate::replay::{ActorDef, Event, ReplayIndex, Sample};
use studio_render::{Cube, Frame, Mat4, Particle, Surface, TextureId};

fn team(actor: &ActorDef) -> V3 {
    match actor.team.as_str() {
        "party" | "keepers" => [0.33, 0.8, 1.],
        "colossus" => [0.75, 0.38, 1.],
        "bramble" => [0.4, 0.8, 0.27],
        _ => [0.8; 3],
    }
}

fn dimensions(actor: &ActorDef) -> (f32, f32, bool) {
    let radius = actor
        .extra
        .get("radius")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.5) as f32;
    let summon = actor.extra.get("owner").is_some_and(|v| v.is_string())
        || matches!(actor.role.as_str(), "summon" | "add");
    (
        (radius * 1.5).max(0.35),
        if summon {
            (radius * 2.2).max(0.5)
        } else {
            (radius * 3.4).clamp(1.2, 4.6)
        },
        summon,
    )
}

pub fn blocks(frame: &mut Frame, actor: &ActorDef, s: &Sample, t: f64) {
    if s.extra.get("bodyHidden").and_then(|v| v.as_bool()) == Some(true) {
        return;
    }
    let (w, h, summon) = dimensions(actor);
    let mut roll = 0.;
    let mut spin = 0.;
    let body = if summon { w } else { h * 0.58 };
    let phase = (t / 3.).floor() as i32;
    let mut lift = if summon {
        0.5 + if phase % 4 < 2 { 0.08 } else { 0. }
    } else {
        0.
    };
    let mut offset = [0.62 * w, 0.35 * h, 0.25 * w];
    let mut size = 0.38 * w;
    let pitch = match if s.alive { s.action } else { "dead" } {
        "move" => {
            if phase % 2 == 0 {
                lift += 0.05;
            }
            6.
        }
        "cast" => {
            offset = [0., h + 0.25, 0.];
            -12.
        }
        "charge" => {
            offset = [0., h + 0.3, 0.];
            size *= 1.
                + 0.8
                    * s.extra
                        .get("progress")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.)
                        .clamp(0., 1.) as f32;
            spin = phase as f32 * 25.;
            -8.
        }
        "stunned" => {
            roll = if phase % 2 == 0 { 14. } else { -14. };
            offset[1] = h * 0.15;
            0.
        }
        "release" => {
            offset = [0., h * 0.5, w * 1.3];
            22.
        }
        "recover" => 4.,
        "transition" => {
            lift += 0.6;
            spin = phase as f32 * 40.;
            offset = [0., h + 0.6, 0.];
            size = w * 0.6;
            0.
        }
        "dead" => {
            size = 0.;
            90.
        }
        _ => 0.,
    };
    let root = Mat4::translation(add(s.pos, [0., lift, 0.]))
        * Mat4::rotation_y(s.yaw)
        * Mat4::rotation_x(pitch)
        * Mat4::rotation_z(roll);
    let (torso, head) = match actor.role.as_str() {
        "guardian" => ([0.84, 0.84, 0.84], [0.58; 3]),
        "healer" => ([0.94; 3], [0.83, 0.76, 0.54]),
        "starcaller" => ([0.18, 0.2, 0.58], [0.13, 0.26, 0.6]),
        "binder" => ([0.3, 0.33, 0.16], [0.36, 0.48, 0.19]),
        "boss" | "add" => ([0.51, 0.36, 0.74], [0.69, 0.49, 0.7]),
        _ if summon => ([0.91, 0.91, 0.89], [0.85; 3]),
        _ => ([0.8; 3], [0.55; 3]),
    };
    let mut part = |pos: V3, scale: V3, rgb: V3, angle: f32| {
        let center = add(pos, [0., scale[1] * 0.5, 0.]);
        frame.cubes.push(
            Cube::centered([0.; 3], scale)
                .with_transform(root * Mat4::translation(center) * Mat4::rotation_y(angle))
                .with_color([rgb[0], rgb[1], rgb[2], 1.])
                .with_surface(Surface::Stone),
        );
    };
    part([0.; 3], [w, body, 0.7 * w], torso, 0.);
    if !summon {
        part([0., body, 0.], [0.72 * w; 3], head, 0.);
    }
    if size > 0. {
        if glass_body(actor) {
            // 紫水晶簇只占方块边界内的几束窄晶体。
            for (x, height) in [(-0.25, 0.48), (0., 0.77), (0.24, 0.54)] {
                let foot = add(offset, [x * size, 0., 0.]);
                part(
                    foot,
                    [size * 0.17, size * height, size * 0.16],
                    [0.54, 0.38, 0.65],
                    spin,
                );
            }
        } else if summon {
            part(
                offset,
                [size * 0.22, size, size * 0.22],
                [0.88, 0.85, 0.82],
                spin,
            );
        } else {
            part(offset, [size; 3], team(actor), spin);
        }
    }
}

fn outline(e: &Event, yaw: f32, progress: Option<f32>, mut point: impl FnMut(V3)) {
    let Some(p) = e.pos else {
        return;
    };
    let center = add(
        p.map(|v| v as f32),
        [0., if progress.is_some() { 0.12 } else { 0.08 }, 0.],
    );
    let step = if progress.is_some() { 0.75 } else { 0.5 };
    let mut line = |a: V3, b: V3| {
        let n = ((crate::math::dist(a, b) / step).ceil() as usize).clamp(1, 220);
        for i in 0..=n {
            point(lerp(a, b, i as f32 / n as f32));
        }
    };
    let yaw = yaw.to_radians();
    let at = |r: f32, a: f32| add(center, [a.sin() * r, 0., a.cos() * r]);
    let shape = e.text("shape").unwrap_or("circle");
    if matches!(shape, "rect" | "line") {
        let end = at(
            e.num("length").unwrap_or(0.) as f32 * progress.unwrap_or(1.),
            yaw,
        );
        let side = mul(
            [yaw.cos(), 0., -yaw.sin()],
            e.num("width").unwrap_or(0.) as f32 * 0.5,
        );
        let (a, b) = (add(end, side), add(end, mul(side, -1.)));
        line(a, b);
        if progress.is_none() {
            let (c, d) = (add(center, side), add(center, mul(side, -1.)));
            line(c, a);
            line(d, b);
            line(c, d);
        }
        return;
    }
    let r = e.radius.unwrap_or(0.).max(0.) as f32;
    let inner = e.num("innerRadius").unwrap_or(0.).clamp(0., f64::from(r)) as f32;
    let half = if matches!(shape, "sector" | "cone") {
        (e.num("angleDeg").unwrap_or(360.) as f32)
            .clamp(0., 360.)
            .to_radians()
            * 0.5
    } else {
        std::f32::consts::PI
    };
    if progress.is_none() && half < std::f32::consts::PI {
        for a in [yaw - half, yaw + half] {
            line(at(inner, a), at(r, a));
        }
    }
    let mut arc = |rad: f32| {
        let n = ((rad * 2. * half / step).ceil() as usize).clamp(3, 220);
        for i in 0..=n {
            point(at(rad, yaw - half + 2. * half * i as f32 / n as f32));
        }
    };
    arc(progress.map_or(r, |p| (inner + (r - inner) * p).max(0.2)));
    if inner > 0. && progress.is_none() {
        arc(inner);
    }
}

pub fn particles(ix: &ReplayIndex, t: f64, sprites: &[TextureId], frame: &mut Frame) {
    let light = frame.environment.light.ambient;
    for (i, e) in ix
        .events()
        .iter()
        .enumerate()
        .take_while(|(_, e)| e.tick <= t)
    {
        let span = e.duration.unwrap_or(1.).max(1.);
        let end = ix
            .object_end
            .get(&i)
            .map_or(e.tick + span, |o| o.tick.min(e.tick + span));
        if end + 60. < t {
            continue;
        }
        let actor = e.actor.as_ref().and_then(|id| ix.actor(id));
        let color = actor.map_or([1.; 3], |j| team(&ix.actors()[j]));
        let mut seq = 0;
        let mut last = None;
        let mut emit = |p: V3, when: f64, rgb: V3, scale: f32| {
            if last != Some(when) {
                last = Some(when);
                seq = 0;
            }
            seq += 1;
            let seed = ((i as u64) << 32) ^ ((when as u64) << 12) ^ seq;
            let age = (t - when) as f32;
            let life = (8. / (0.2 + hash01(seed) * 0.8)).floor() * scale;
            if age >= life {
                return;
            }
            let f = age / life;
            let j = |k| hash01(seed ^ k) - 0.5;
            let drift = 0.025 * (1. - 0.96f32.powf(age)) / 0.04;
            let at = add(p, mul([j(179), j(331), j(743)], drift));
            let value = 0.54 + 0.36 * hash01(seed ^ 927);
            let rgba = [
                rgb[0] * value * light[0],
                rgb[1] * value * light[1],
                rgb[2] * value * light[2],
                1.,
            ];
            let growth = (age / life * 32.).min(1.);
            if growth <= 0. {
                return;
            }
            let mut particle =
                Particle::new(at, (0.15 + hash01(seed ^ 43) * 0.15) * scale * growth, rgba);
            particle.texture = Some(sprites[(f * 7.) as usize]);
            frame.particles.push(particle);
        };
        if matches!(e.kind.as_str(), "telegraph" | "projectile") {
            let first = e.tick + (t - e.tick - 60.).ceil().max(0.);
            for n in 0..=60 {
                let tick = first + f64::from(n);
                if tick >= end || tick > t {
                    break;
                }
                let f = ((tick - e.tick) / span) as f32;
                if e.kind == "telegraph" && (tick == e.tick || tick as u64 % 2 == 0) {
                    let c = match e.text("affects") {
                        Some("allies") => [0.33, 1., 0.47],
                        Some("all") => [1., 0.27, 1.],
                        _ if actor.is_some_and(|j| ix.actors()[j].role == "boss") => [1., 0.2, 0.2],
                        _ => color,
                    };
                    let yaw = ix.event_yaw(e).unwrap_or(0.);
                    outline(e, yaw, None, |p| emit(p, tick, c, 1.1));
                    outline(e, yaw, Some(f), |p| emit(p, tick, [1.; 3], 0.8));
                } else if e.kind == "projectile" {
                    let to = e
                        .target
                        .as_ref()
                        .and_then(|id| ix.actor(id))
                        .and_then(|j| ix.sample(j, tick))
                        .filter(|s| s.alive)
                        .map(|s| s.pos)
                        .or_else(|| serde_json::from_value(e.extra.get("to")?.clone()).ok());
                    if let (Some(start), Some(end)) = (e.pos, to) {
                        for k in 0..3 {
                            let pos = lerp(
                                add(start.map(|x| x as f32), [0., 1.2, 0.]),
                                add(end, [0., 1., 0.]),
                                (f - k as f32 * 0.33 / span as f32).max(0.),
                            );
                            emit(pos, tick, color, 1.3);
                        }
                    }
                }
            }
        } else if e.kind == "area" {
            let tint = if e.text("affects") == Some("allies") {
                [0.33, 1., 0.47]
            } else {
                [1., 0.2, 0.2]
            };
            fill(e, ix.event_yaw(e).unwrap_or(0.), |p| {
                emit(p, e.tick, tint, 1.5)
            });
        } else if e.kind == "phase" || (e.kind == "shield" && e.text("op") == Some("gain")) {
            let (r, n, c) = if e.kind == "phase" {
                (2.5, 40, [1., 0.27, 1.])
            } else {
                (0.8, 14, [0.4, 0.87, 1.])
            };
            if let Some(p) = ix.event_anchor(e, e.tick) {
                for k in 0..n {
                    let angle = std::f32::consts::TAU * k as f32 / n as f32;
                    emit(
                        add(p, [angle.cos() * r, 0.2, angle.sin() * r]),
                        e.tick,
                        c,
                        1.2,
                    );
                }
            }
        }
    }
}

/// 命中和治疗的描边保持五个 tick，事件优先于动作本身。
pub fn glow(ix: &ReplayIndex, actor: &ActorDef, state: &Sample, t: f64) -> Option<V3> {
    for i in ix.events_in(t.floor() - 5., t.floor() + 1.).rev() {
        let e = &ix.events()[i];
        if e.tick > t || e.target.as_deref() != Some(actor.id.as_str()) {
            continue;
        }
        match e.kind.as_str() {
            "hit" if e.extra.get("immune").and_then(|v| v.as_bool()) == Some(true) => {
                return Some([1.; 3])
            }
            "hit" => return Some([1., 0.2, 0.2]),
            "heal" => return Some([0.33, 1., 0.47]),
            _ => {}
        }
    }
    match state.action {
        "charge" => Some(team(actor)),
        "stunned" => Some([1., 0.8, 0.2]),
        "transition" => Some([1.; 3]),
        _ => None,
    }
}

/// 在视线方向上把剪影放到实体背后，以视口像素为单位描边。仍由主深度缓冲遮挡。
pub fn outline_transforms(cam: crate::camera::Cam, at: V3, height: u32, outer: bool) -> [Mat4; 4] {
    use crate::math::{cross, dist, norm, sub};
    let dir = norm(sub(cam.target, cam.eye));
    let right = norm(cross(dir, [0., 1., 0.]));
    let up = norm(cross(right, dir));
    let depth = dist(cam.eye, at).max(0.1);
    let scale = 1. + (if outer { 1.6 } else { 1.5 }) / depth;
    let behind =
        Mat4::translation(cam.eye) * Mat4::scale([scale; 3]) * Mat4::translation(mul(cam.eye, -1.));
    let line = if outer { 5. } else { 3. };
    let px = (cam.fov.to_radians() * 0.5).tan()
        * depth
        * scale
        * 2.
        * line
        * (1. / 1440_f32).max(0.5 / height.max(1) as f32);
    [right, mul(right, -1.), up, mul(up, -1.)].map(|d| Mat4::translation(mul(d, px)) * behind)
}

#[allow(dead_code)]
#[path = "../../../delivery/packer/src/vparticles.rs"]
pub(crate) mod vparticles;

use std::collections::HashMap;
use studio_model::light::{LightEnv, LightTable};
use studio_render::{ParticleBlend, Renderer};

/// 非持续事件按 Presenter.burst 的位置分布生成一次。时钟与交付物共用，
/// 不依赖上一帧是否渲染，也不为每个预警点保存整段轨迹。
pub struct Bursts {
    sim: vparticles::ParticleSim,
    table: LightTable,
}
impl Bursts {
    pub fn build(ix: &ReplayIndex, stage: &crate::stage::Stage, sun: LightEnv) -> Self {
        let mut packets = Vec::new();
        for e in ix.events() {
            let (kind, height, spread, count) = match e.kind.as_str() {
                "phase" => ("flash", 1.5, 0.1, 1),
                "cast" => ("enchant", 1.6, 0.6, 10),
                "release" => ("firework", 1.2, 0.5, 10),
                "cue" => ("firework", 1., 0.8, 12),
                "spawn" => ("end_rod", 0.5, 0.4, 10),
                "death" => ("cloud", 0.6, 0.5, 12),
                "displace" => ("cloud", 0.2, 0.3, 6),
                "despawn" => ("cloud", 0.5, 0.4, 8),
                "interrupt" => ("crit", 1.4, 0.5, 14),
                "charge" => ("witch", 1.2, 0.5, 8),
                "shield" if e.text("op") == Some("break") => ("crit", 1., 0.5, 8),
                "status" if e.text("op") == Some("apply") => ("electric_spark", 2., 0.3, 6),
                "hit" if e.extra.get("immune").and_then(|v| v.as_bool()) == Some(true) => {
                    ("end_rod", 1.2, 0.4, 4)
                }
                "hit" => (
                    "damage_indicator",
                    1.2,
                    0.4,
                    2 + (e.num("amount").unwrap_or(0.) / 40.).clamp(0., 6.) as usize,
                ),
                "heal" => ("heart", 1.8, 0.4, 3),
                _ => continue,
            };
            let owner = match e.kind.as_str() {
                "hit" | "heal" | "shield" | "status" => e.target.as_deref(),
                "cue" => None,
                _ => e.actor.as_deref(),
            };
            let Some(p) = owner
                .and_then(|id| ix.actor(id))
                .and_then(|a| ix.sample(a, e.tick))
                .map(|s| s.pos)
                .or_else(|| ix.event_anchor(e, e.tick))
            else {
                continue;
            };
            for k in 0..count {
                let a = k as f32 * 2.399963;
                let r = spread * ((k as f32 + 0.5) / count as f32).sqrt();
                let position = add(
                    p,
                    [r * a.cos(), height + (k % 3) as f32 * 0.15, r * a.sin()],
                );
                packets
                    .push(serde_json::json!({"particle":kind,"tick":e.tick,"position":position}));
            }
        }
        let sim = vparticles::ParticleSim::with_options(
            &packets,
            &vparticles::SimOptions {
                ground: Some(stage.doc.base_y as f64),
                seed: 0,
            },
        );
        Self {
            sim,
            table: sun.table(),
        }
    }
    pub fn draw(
        &self,
        t: f64,
        r: &mut Renderer,
        sprites: &mut HashMap<String, Vec<TextureId>>,
        frame: &mut Frame,
    ) {
        draw_particles(&self.sim, &self.table, Mat4::IDENTITY, t, r, sprites, frame);
    }
}
pub fn draw_particles(
    sim: &vparticles::ParticleSim,
    table: &LightTable,
    world: Mat4,
    t: f64,
    r: &mut Renderer,
    sprites: &mut HashMap<String, Vec<TextureId>>,
    frame: &mut Frame,
) {
    for kind in &sim.kinds {
        if !sprites.contains_key(kind) {
            let images = vparticles::original_sprites(kind);
            let ids = images
                .iter()
                .filter_map(|image| r.create_texture_from_image(image).ok())
                .collect();
            sprites.insert(kind.clone(), ids);
        }
    }
    for quad in sim.render_quads(t, table, 15, |k| sprites[k].len() as u32) {
        let mut particle =
            Particle::new(world.transform_point(quad.position), quad.size, quad.color);
        particle.blend = ParticleBlend::TranslucentCutout;
        particle.texture = quad
            .sprite_index
            .map(|j| sprites[&sim.kinds[quad.kind as usize]][j as usize]);
        frame.particles.push(particle);
    }
}

pub fn move_display(ix: &ReplayIndex, a: usize, t: f64, s: &mut Sample) {
    let mut p = s.pos;
    let mut yaw = s.yaw;
    // 顺序重放有限的两 tick 位移，12 次后最早样本的权重已小于 1/2000。
    let mut found = false;
    for age in (1..=12).rev() {
        let Some(prev) = ix.sample(a, t.floor() - age as f64).filter(|p| p.present) else {
            found = false;
            continue;
        };
        let k = if found { 0.5 } else { 1. };
        p = lerp(p, prev.pos, k);
        yaw = crate::math::lerp_yaw(yaw, prev.yaw, k);
        found = true;
    }
    if !found {
        return;
    }
    p = lerp(p, s.pos, t.fract() as f32 * 0.5);
    yaw = crate::math::lerp_yaw(yaw, s.yaw, t.fract() as f32 * 0.5);
    s.pos = p;
    s.yaw = yaw;
}

pub fn plate_position(actor: &ActorDef, s: &Sample) -> V3 {
    let (_, h, summon) = dimensions(actor);
    add(s.pos, [0., h + if summon { 0.3 } else { 0.55 }, 0.])
}

/// 区域结算撒满命中范围。预警只画边界，不能用它代替结算。
fn fill(e: &Event, yaw: f32, mut point: impl FnMut(V3)) {
    let Some(p) = e.pos else { return };
    let p = p.map(|v| v as f32);
    let (sn, cs) = yaw.to_radians().sin_cos();
    let shape = e.text("shape").unwrap_or("circle");
    let radius = e.radius.unwrap_or(0.) as f32;
    let inner = e.num("innerRadius").unwrap_or(0.) as f32;
    let width = e.num("width").unwrap_or(0.) as f32;
    let length = e.num("length").unwrap_or(0.) as f32;
    let cos = (0.5 * e.num("angleDeg").unwrap_or(360.) as f32)
        .to_radians()
        .cos();
    let rect = matches!(shape, "rect" | "line");
    let extent = if rect {
        width.max(length) + 1.
    } else {
        radius + 0.5
    };
    let step = 1.4_f32.max(extent / 32.);
    let n = (2. * extent / step).floor().clamp(0., 64.) as i32;
    let mut hits = Vec::new();
    for i in 0..=n {
        for j in 0..=n {
            let (x, z) = (i as f32 * step - extent, j as f32 * step - extent);
            let r = x.hypot(z);
            let f = x * sn + z * cs;
            let inside = if rect {
                (0.0..=length).contains(&f) && (x * cs - z * sn).abs() <= width * 0.5
            } else {
                r >= inner && r <= radius && (shape != "sector" || f >= cos * r)
            };
            if inside {
                hits.push(add(p, [x, 0.25, z]));
            }
        }
    }
    let count = hits.len().min(220);
    for j in 0..count {
        point(hits[j * hits.len() / count]);
    }
}

/// 与服务端 ActorLook 的材质选择顺序相同。展示体未绑定骨架时才走这条路径。
pub fn glass_body(actor: &ActorDef) -> bool {
    let key = format!("{} {}", actor.role, actor.model.as_deref().unwrap_or("")).to_lowercase();
    ![
        "guardian",
        "warden",
        "healer",
        "mender",
        "starcaller",
        "star",
        "binder",
        "lumen",
    ]
    .iter()
    .any(|s| key.contains(s))
        && ["shard", "wisp"].iter().any(|s| key.contains(s))
}

pub fn stained_glass() -> studio_render::Image {
    let mut image = studio_render::Image::new(16, 16);
    for (i, rgba) in image.data.chunks_exact_mut(4).enumerate() {
        let x = i % 16;
        let y = i / 16;
        let pixel = if x == 0 || y == 0 || x == 15 || y == 15 {
            [135, 87, 165, 142]
        } else if (x + y == 8 && x > 2) || (x + y == 10 && y > 4) || (x + y == 21 && x > 9) {
            [176, 140, 194, 90]
        } else {
            [132, 80, 170, 53]
        };
        rgba.copy_from_slice(&pixel);
    }
    image
}

/// 对透明物体只画轮廓边。相邻两面一前一后时是剪影，不能在玻璃背面放实心替身。
pub fn glass_border(cube: &Cube, eye: V3, tint: V3) -> Vec<Cube> {
    use crate::math::{dot, sub};
    let half = mul(sub(cube.to, cube.from), 0.5);
    let center = mul(add(cube.from, cube.to), 0.5);
    let toward = sub(eye, cube.transform.transform_point(center));
    let side = [0, 1, 2].map(|i| {
        let v = cube.transform.cols[i];
        dot(toward, [v[0], v[1], v[2]])
    });
    let mut edges = Vec::new();
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for a in [-1., 1.] {
            for b in [-1., 1.] {
                if (a * side[u] > half[u]) == (b * side[v] > half[v]) {
                    continue;
                }
                let mut pos = center;
                pos[u] += a * half[u];
                pos[v] += b * half[v];
                let mut size = [0.028; 3];
                size[axis] = half[axis] * 2. + 0.025;
                let outer = size.map(|k| k + 0.026);
                let offset = mul(crate::math::norm(side), -0.038);
                edges.push(
                    Cube::centered(add(pos, offset), outer)
                        .with_transform(cube.transform)
                        .with_color([0.055, 0.035, 0.065, 1.])
                        .with_emissive(1.),
                );
                edges.push(
                    Cube::centered(pos, size)
                        .with_transform(cube.transform)
                        .with_emissive(1.)
                        .with_color([tint[0], tint[1], tint[2], 1.]),
                );
            }
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stained_body_preserves_the_background_and_outline_has_no_fill() {
        let actor: ActorDef = serde_json::from_value(
            serde_json::json!({"id":"a","role":"add","model":"custom:shard"}),
        )
        .unwrap();
        assert!(glass_body(&actor));
        assert!(stained_glass()
            .data
            .chunks_exact(4)
            .all(|c| c[3] > 0 && c[3] < 255));
        let body = Cube::centered([0.; 3], [1.; 3]);
        let edges = glass_border(&body, [0., 0., 5.], [1., 0., 0.]);
        assert_eq!(edges.len(), 8);
        for edge in edges {
            assert!((0..2).any(|i| edge.from[i] > 0. || edge.to[i] < 0.));
        }
    }
    #[test]
    fn filled_ring_leaves_the_center_empty() {
        let event:Event=serde_json::from_value(serde_json::json!({"type":"area","tick":0,"shape":"ring","radius":8,"innerRadius":4,"pos":[0,0,0]})).unwrap();
        let mut hits = Vec::new();
        fill(&event, 0., |p| hits.push(p));
        assert!(hits.len() > 4);
        assert!(hits.iter().all(|p| (4.0..=8.0).contains(&p[0].hypot(p[2]))));
    }
}
