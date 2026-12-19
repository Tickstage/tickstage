
#[path = "vparticles/sprites.rs"]
mod sprites;

pub use sprites::{original_sprites, pack_sprites};

use studio_model::light::LightTable;
use serde_json::Value;

#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn f(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn int(&mut self, n: u32) -> u32 {
        (self.f() * n as f64) as u32 % n.max(1)
    }
    pub fn gauss(&mut self) -> f64 {
        let u = self.f().max(1e-12);
        let v = self.f();
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sprite {
    Age,
    Fixed(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Light {
    World,
    Full,
    AgeLinear,
    SkyAgeQuartic,
}

impl Light {
    pub fn block_level(self, world_block: u8, age: f64, life: f64) -> u8 {
        self.levels(world_block, 15, age, life).0
    }

    pub fn levels(self, world_block: u8, world_sky: u8, age: f64, life: f64) -> (u8, u8) {
        let life = life.max(1.0);
        let ramp = |base: u8, g: f64| ((base as u32 * 16 + (g * 240.0) as u32).min(240) / 16) as u8;
        match self {
            Light::World => (world_block, world_sky),
            Light::Full => (15, 15),
            Light::AgeLinear => (ramp(world_block, (age / life).clamp(0.0, 1.0)), world_sky),
            Light::SkyAgeQuartic => (world_block, ramp(world_sky, (age.floor().max(0.0) / life).powi(4))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Track {
    pub kind: String,
    pub spawn: f64,
    pub lifetime: u32,
    pub pos: Vec<[f64; 3]>,
    pub size: Vec<f32>,
    pub rgba: Vec<[f32; 4]>,
    pub light: Light,
    pub sprite: Sprite,
    pub fallback_tint: Option<[f32; 3]>,
    pub landed: bool,
    pub quad: f64,
    pub color_lerp: Option<([f64; 3], [f64; 3])>,
    pub first_prev: Option<[f64; 3]>,
}

#[derive(Debug, Clone, Copy)]
pub struct Quad {
    pub position: [f32; 3],
    pub size: f32,
    pub color: [f32; 4],
    pub sprite_index: Option<u32>,
    pub kind: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SimOptions {
    pub ground: Option<f64>,
    pub seed: u64,
}


#[derive(Clone, Copy, PartialEq)]
enum Fade {
    None,
    Animated(Option<[f64; 3]>),
}

struct Body {
    p: [f64; 3],
    v: [f64; 3],
    lifetime: u32,
    gravity: f32,
    friction: f32,
    speed_up_y_blocked: bool,
    physics: bool,
    quad: f64,
    rgb: [f64; 3],
    alpha: f64,
    fade: Fade,
    extra_damp: Option<[f32; 3]>,
}

impl Body {
    fn new(p: [f64; 3], v: [f64; 3], lifetime: u32, quad: f64) -> Self {
        Body {
            p,
            v,
            lifetime,
            gravity: 0.0,
            friction: 0.98,
            speed_up_y_blocked: false,
            physics: true,
            quad,
            rgb: [1.0; 3],
            alpha: 1.0,
            fade: Fade::None,
            extra_damp: None,
        }
    }
}

fn base_velocity(v: [f64; 3], r: &mut Rng) -> [f64; 3] {
    let mut d = [0, 1, 2].map(|k| v[k] + f64::from((r.f() as f32 * 2.0 - 1.0) * 0.4));
    let s = f64::from((r.f() as f32 + r.f() as f32 + 1.0) * 0.15);
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
    for x in &mut d {
        *x = *x / len * s * f64::from(0.4_f32);
    }
    d[1] += f64::from(0.1_f32);
    d
}

fn base_quad(r: &mut Rng) -> f64 {
    f64::from(0.1 * (r.f() as f32 * 0.5 + 0.5) * 2.0)
}

fn base_lifetime(r: &mut Rng) -> u32 {
    (4.0 / (r.f() * 0.9 + 0.1)) as u32
}

fn rgb_of(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}

fn packet_rgb(v: &Value) -> Option<[f64; 3]> {
    Some(rgb_of(v)?.map(|c| f64::from((c.clamp(0.0, 1.0) * 255.0).round() as f32 / 255.0)))
}

fn initial_age(kind: &str) -> f64 {
    if matches!(kind, "crit" | "enchanted_hit") { 1.0 } else { 0.0 }
}

fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

pub const MODELED: &[&str] = &[
    "dust", "dust_color_transition", "end_rod", "enchant", "flash", "electric_spark", "glow", "flame", "small_flame",
    "soul_fire_flame", "crit", "enchanted_hit", "firework", "totem_of_undying", "portal", "reverse_portal", "snowflake",
];

fn quad_size(kind: &str, q: f64, age: f64, life: f64) -> f64 {
    match kind {
        "dust" | "dust_color_transition" | "crit" | "enchanted_hit" => q * (age / life * 32.0).clamp(0.0, 1.0),
        "flash" => 7.1 * ((age - 1.0) * 0.25 * std::f64::consts::PI).sin().abs(),
        "flame" | "small_flame" | "soul_fire_flame" => {
            let f = age / life;
            q * (1.0 - f * f * 0.5)
        }
        "portal" => {
            let f = 1.0 - age / life;
            q * (1.0 - f * f)
        }
        "reverse_portal" => q * (1.0 - age / (life * 1.5)),
        _ => q,
    }
}

fn flash_alpha(kind: &str, age: f64) -> Option<f64> {
    (kind == "flash").then(|| (0.6 - (age - 1.0) * 0.25 * 0.5).clamp(0.0, 1.0))
}

fn collide(b: &mut Body, ground: Option<f64>, stopped: &mut bool, on_ground: &mut bool) {
    let d0 = b.v;
    let mut d = d0;
    if b.physics && d[1] < 0.0 && d.iter().map(|v| v * v).sum::<f64>() < 100.0 * 100.0 {
        if let Some(g) = ground {
            let gap = g - b.p[1];
            if gap <= 1e-7 && d[1] < gap {
                d[1] = if d[1].abs() < 1e-7 { 0.0 } else { gap };
            }
        }
    }
    for (p, dk) in b.p.iter_mut().zip(d) {
        *p += dk;
    }
    let eps = f64::from(1e-5_f32);
    if d0[1].abs() >= eps && d[1].abs() < eps {
        *stopped = true;
    }
    *on_ground = d0[1] != d[1] && d0[1] < 0.0;
}

type Integrated = (Vec<[f64; 3]>, Vec<f32>, Vec<[f32; 4]>, bool);

fn integrate(b: &mut Body, kind: &str, to_color: Option<[f64; 3]>, ground: Option<f64>) -> Integrated {
    let n = b.lifetime as usize;
    let mut pos = Vec::with_capacity(n + 1);
    let mut size = Vec::with_capacity(n + 1);
    let mut rgba = Vec::with_capacity(n + 1);
    let start = b.p;
    let jitter_start = b.v;
    let life = b.lifetime.max(1) as f64;
    let (mut stopped, mut on_ground, mut landed) = (false, false, false);
    let mut col = b.rgb;
    let mut alpha = b.alpha;
    for age in 0..=n {
        let a = age as f64;
        let q = quad_size(kind, b.quad, a, life);
        let mut c = col;
        if let Some(fa) = flash_alpha(kind, a) {
            alpha = fa;
        }
        if kind == "dust_color_transition" {
            if let Some(to) = to_color {
                c = lerp3(b.rgb, to, a / (life + 1.0));
            }
        }
        let p = match kind {
            "enchant" => {
                let f = 1.0 - a / life;
                let f1 = (1.0 - f).powi(4);
                [start[0] + jitter_start[0] * f, start[1] + jitter_start[1] * f - f1 * 1.2, start[2] + jitter_start[2] * f]
            }
            "portal" if age > 0 => {
                let f = a as f32 / life as f32;
                let h = f64::from(1.0 - (-f + f * f * 2.0));
                [start[0] + jitter_start[0] * h, start[1] + jitter_start[1] * h + f64::from(1.0 - f), start[2] + jitter_start[2] * h]
            }
            "reverse_portal" => {
                let f = f64::from(a as f32 / life as f32);
                for (axis, speed) in b.p.iter_mut().zip(jitter_start) {
                    *axis += speed * f;
                }
                b.p
            }
            _ => b.p,
        };
        pos.push(p);
        size.push((q * 2.0) as f32);
        rgba.push([c[0] as f32, c[1] as f32, c[2] as f32, alpha as f32]);
        if matches!(kind, "enchant" | "portal" | "reverse_portal" | "flash") {
            continue;
        }
        b.v[1] -= 0.04 * f64::from(b.gravity);
        let y0 = b.p[1];
        if !stopped {
            collide(b, ground, &mut stopped, &mut on_ground);
            landed |= stopped;
        }
        if b.speed_up_y_blocked && b.p[1] == y0 {
            b.v[0] *= 1.1;
            b.v[2] *= 1.1;
        }
        for k in 0..3 {
            b.v[k] *= f64::from(b.friction);
        }
        if on_ground {
            b.v[0] *= f64::from(0.7_f32);
            b.v[2] *= f64::from(0.7_f32);
        }
        if let Some(dmp) = b.extra_damp {
            for (v, m) in b.v.iter_mut().zip(dmp) {
                *v *= f64::from(m);
            }
        }
        if matches!(kind, "crit" | "enchanted_hit") {
            col[1] = f64::from(col[1] as f32 * 0.96);
            col[2] = f64::from(col[2] as f32 * 0.9);
        }
        if let Fade::Animated(target) = b.fade {
            let next = age as u32 + 1;
            if next > b.lifetime / 2 {
                alpha = f64::from(1.0 - (next - b.lifetime / 2) as f32 / life as f32);
                if let Some(to) = target {
                    for k in 0..3 {
                        let c = col[k] as f32;
                        col[k] = f64::from(c + (to[k] as f32 - c) * 0.2);
                    }
                }
            }
        }
    }
    (pos, size, rgba, landed)
}

pub fn spawn_event(ev: &Value, seed: u64, opts: &SimOptions) -> Vec<Track> {
    let key = ev["particle"].as_str().unwrap_or("");
    let kind = key.trim_start_matches("minecraft:").to_string();
    let tick = ev["tick"].as_f64().unwrap_or(0.0);
    let origin = rgb_of(&ev["position"]).unwrap_or([0.0; 3]);
    let count = ev["count"].as_u64().unwrap_or(1);
    let spread = rgb_of(&ev["spread"]).unwrap_or([0.0; 3]).map(|x| x as f32);
    let speed = ev["speed"].as_f64().unwrap_or(0.0) as f32;
    let color = packet_rgb(&ev["color"]);
    let to_color = packet_rgb(&ev["toColor"]);
    let scale = ev["size"].as_f64().unwrap_or(1.0).clamp(0.01, 4.0);
    let salt = opts.seed.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    let mut r = Rng::new(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ tick.to_bits() ^ salt);
    let mut out = Vec::new();
    let n = count.clamp(1, 4096);
    for _ in 0..n {
        let (p, v) = if count == 0 {
            (origin, spread.map(|x| f64::from(x * speed)))
        } else {
            let p = [0, 1, 2].map(|k| origin[k] + r.gauss() * f64::from(spread[k]));
            (p, [0; 3].map(|_| r.gauss() * f64::from(speed)))
        };
        let mut sprite = Sprite::Age;
        let mut light = Light::World;
        let mut fallback_tint = None;
        let mut to = None;
        let mut jitter = None;
        let mut b = match kind.as_str() {
            "dust" | "dust_color_transition" => {
                let mut v2 = base_velocity(v, &mut r);
                let q = base_quad(&mut r);
                for x in &mut v2 {
                    *x *= f64::from(0.1_f32);
                }
                let f = r.f() as f32 * 0.4 + 0.6;
                let mut shade = |c: f64| f64::from((r.f() as f32 * 0.2 + 0.8) * c as f32 * f);
                let rgb = color.unwrap_or([1.0, 0.0, 0.0]).map(&mut shade);
                to = to_color.map(|c| c.map(shade));
                let scale = scale as f32;
                let life = ((8.0 / (r.f() * 0.8 + 0.2)) as u32 as f32 * scale).max(1.0) as u32;
                let quad = f64::from(q as f32 * (0.75 * scale));
                Body { friction: 0.96, speed_up_y_blocked: true, rgb, ..Body::new(p, v2, life, quad) }
            }
            "end_rod" | "totem_of_undying" | "firework" => {
                let q = base_quad(&mut r);
                light = Light::Full;
                let life = (if kind == "firework" { 48 } else { 60 }) + r.int(12);
                let rgb = if kind == "totem_of_undying" {
                    let (red, green) = if r.int(4) == 0 { (0.6, 0.6) } else { (0.1, 0.4) };
                    [red + r.f() * 0.2, green + r.f() * 0.3, r.f() * 0.2]
                } else {
                    [1.0; 3]
                };
                let fade_color = (kind == "end_rod").then_some([242.0 / 255.0, 222.0 / 255.0, 201.0 / 255.0]);
                Body {
                    gravity: if kind == "firework" { 0.1 } else if kind == "end_rod" { 0.0125 } else { 1.25 },
                    friction: if kind == "totem_of_undying" { 0.6 } else { 0.91 },
                    physics: kind != "end_rod",
                    rgb,
                    alpha: if kind == "firework" { 0.99 } else { 1.0 },
                    fade: Fade::Animated(fade_color),
                    ..Body::new(p, v, life, q * 0.75)
                }
            }
            "enchant" => {
                let q = 0.1 * (r.f() * 0.5 + 0.2);
                let f = r.f() * 0.6 + 0.4;
                sprite = Sprite::Fixed(r.int(26));
                light = Light::SkyAgeQuartic;
                Body { friction: 1.0, physics: false, rgb: [0.9 * f, 0.9 * f, f], ..Body::new(p, v, (r.f() * 10.0) as u32 + 30, q) }
            }
            "portal" | "reverse_portal" => {
                let q = 0.1 * (r.f() * 0.2 + 0.5);
                let f = r.f() * 0.6 + 0.4;
                sprite = Sprite::Fixed(r.int(8));
                light = Light::SkyAgeQuartic;
                let (life, q) = if kind == "reverse_portal" { (60 + r.int(2), q * 1.5) } else { (40 + r.int(10), q) };
                Body { friction: 1.0, physics: false, rgb: [f * 0.9, f * 0.3, f], ..Body::new(p, v, life, q) }
            }
            "flash" => {
                sprite = Sprite::Fixed(0);
                Body { friction: 1.0, physics: false, rgb: color.unwrap_or([1.0; 3]), alpha: 0.6, ..Body::new(p, [0.0; 3], 4, 0.0) }
            }
            "electric_spark" => {
                let _ = base_velocity([0.0; 3], &mut r);
                let q = base_quad(&mut r) * 0.75;
                light = Light::AgeLinear;
                sprite = Sprite::Fixed(0);
                Body {
                    friction: 0.96,
                    speed_up_y_blocked: true,
                    physics: false,
                    rgb: [1.0, 0.9, 1.0],
                    ..Body::new(p, [v[0] * 0.25, v[1] * 0.25, v[2] * 0.25], r.int(2) + 2, q)
                }
            }
            "glow" => {
                let mut v2 = base_velocity([0.5 - r.f(), v[1], 0.5 - r.f()], &mut r);
                let q = base_quad(&mut r) * 0.75;
                light = Light::AgeLinear;
                sprite = Sprite::Fixed(0);
                let c = if r.f() < 0.5 { [0.6, 1.0, 0.8] } else { [0.08, 0.4, 0.4] };
                v2[1] *= 0.2;
                if v[0] == 0.0 && v[2] == 0.0 {
                    v2[0] *= 0.1;
                    v2[2] *= 0.1;
                }
                let life = (8.0 / (r.f() * 0.8 + 0.2)) as u32;
                Body { friction: 0.96, speed_up_y_blocked: true, physics: false, rgb: c, ..Body::new(p, v2, life, q) }
            }
            "flame" | "small_flame" | "soul_fire_flame" => {
                let jv = base_velocity(v, &mut r);
                let v2 = [0, 1, 2].map(|k| jv[k] * 0.01 + v[k]);
                let pj = [0, 1, 2].map(|k| p[k] + (r.f() - r.f()) * 0.05);
                let q = base_quad(&mut r) * if kind == "small_flame" { 0.5 } else { 1.0 };
                light = Light::AgeLinear;
                sprite = Sprite::Fixed(0);
                fallback_tint = Some(if kind == "soul_fire_flame" { [0.35, 0.9, 1.0] } else { [1.0, 0.75, 0.35] });
                jitter = Some(pj);
                Body { friction: 0.96, physics: false, ..Body::new(p, v2, (8.0 / (r.f() * 0.8 + 0.2)) as u32 + 4, q) }
            }
            "damage_indicator" | "heart" => {
                let healing=kind=="heart";
                let mut velocity=base_velocity([0.;3],&mut r).map(|v|v*0.11);
                velocity[1]+=if healing {0.1}else{0.17};
                Body { gravity: if healing {0.}else{0.65}, friction:0.86, physics:false,
                    ..Body::new(p, velocity, if healing {16}else{12},base_quad(&mut r)*1.35) }
            }
            "snowflake" => {
                let v2 = v.map(|speed| speed + f64::from((r.f() as f32 * 2.0 - 1.0) * 0.05));
                let q = f64::from(0.1 * (r.f() as f32 * r.f() as f32 + 1.0));
                let life = (16.0 / (r.f() * 0.8 + 0.2)) as u32 + 2;
                Body { gravity: 0.225, friction: 1.0, extra_damp: Some([0.95, 0.9, 0.95]), rgb: [0.923, 0.964, 0.999], ..Body::new(p, v2, life, q) }
            }
            "crit" | "enchanted_hit" => {
                let mut v2 = base_velocity([0.0; 3], &mut r);
                for k in 0..3 {
                    v2[k] = v2[k] * f64::from(0.1_f32) + v[k] * 0.4;
                }
                let g = r.f() * 0.3 + 0.6;
                let rgb = if kind == "crit" { [g, g, g] } else { [g * 0.3, g * 0.8, g] };
                let q = base_quad(&mut r) * 0.75;
                let life = ((6.0 / (r.f() * 0.8 + 0.6)) as u32).max(1);
                Body { gravity: 0.5, friction: 0.7, physics: false, rgb, ..Body::new(p, v2, life, q) }
            }
            _ => {
                let v2 = base_velocity(v, &mut r);
                let q = base_quad(&mut r);
                Body { rgb: color.unwrap_or([1.0; 3]), ..Body::new(p, v2, base_lifetime(&mut r).max(1), q) }
            }
        };
        let from = b.rgb;
        let (mut pos, size, rgba, landed) = integrate(&mut b, &kind, to, opts.ground);
        let first_prev = jitter.map(|pj| std::mem::replace(&mut pos[0], pj));
        let color_lerp = (kind == "dust_color_transition").then_some(()).and(to).map(|t| (from, t));
        out.push(Track {
            kind: kind.clone(),
            spawn: tick,
            lifetime: b.lifetime,
            pos,
            size,
            rgba,
            light,
            sprite,
            fallback_tint,
            landed,
            quad: b.quad,
            color_lerp,
            first_prev,
        });
    }
    out
}

pub struct ParticleSim {
    pub tracks: Vec<Track>,
    pub kinds: Vec<String>,
    pub options: SimOptions,
    kind_ids: Vec<u16>,
}

impl ParticleSim {
    pub fn new(events: &[Value]) -> Self {
        Self::with_options(events, &SimOptions::default())
    }

    pub fn with_options(events: &[Value], opts: &SimOptions) -> Self {
        let mut tracks = Vec::new();
        for (i, ev) in events.iter().enumerate() {
            tracks.extend(spawn_event(ev, i as u64 + 1, opts));
        }
        let mut kinds: Vec<String> = tracks.iter().map(|t| t.kind.clone()).collect();
        kinds.sort();
        kinds.dedup();
        let kind_ids = tracks.iter().map(|t| kinds.binary_search(&t.kind).unwrap() as u16).collect();
        ParticleSim { tracks, kinds, options: *opts, kind_ids }
    }

    pub fn end_tick(&self) -> f64 {
        self.tracks.iter().map(|t| t.spawn + t.lifetime as f64 + 1.0 - initial_age(&t.kind)).fold(0.0, f64::max)
    }

    pub fn quads(&self, t: f64, light: &LightTable, sky: u8, sprite_count: impl Fn(&str) -> u32) -> Vec<Quad> {
        self.sample(t, light, |_| (0, sky), sprite_count, false)
    }

    pub fn render_quads(&self, t: f64, light: &LightTable, sky: u8, sprite_count: impl Fn(&str) -> u32) -> Vec<Quad> {
        self.sample(t, light, |_| (0, sky), sprite_count, true)
    }

    pub fn render_in_world(&self, t:f64, light:&LightTable, at:impl Fn([f32;3])->(u8,u8), sprite_count:impl Fn(&str)->u32) -> Vec<Quad> {
        self.sample(t,light,at,sprite_count,true)
    }

    fn sample(&self, t: f64, light: &LightTable, at: impl Fn([f32;3])->(u8,u8), sprite_count: impl Fn(&str) -> u32, packed: bool) -> Vec<Quad> {
        let mut out = Vec::new();
        for (tr, &kid) in self.tracks.iter().zip(&self.kind_ids) {
            let age = t - tr.spawn + initial_age(&tr.kind);
            if t < tr.spawn || age >= tr.lifetime as f64 + 1.0 {
                continue;
            }
            let a = age.floor() as usize;
            let f = (age - a as f64) as f32;
            let (p0, p1) = if a == 0 { (tr.first_prev.unwrap_or(tr.pos[0]), tr.pos[0]) } else { (tr.pos[a - 1], tr.pos[a]) };
            let p = [0, 1, 2].map(|k| (p0[k] + (p1[k] - p0[k]) * f as f64) as f32);
            let life = tr.lifetime.max(1) as f64;
            let size = (quad_size(&tr.kind, tr.quad, age, life) * 2.0) as f32;
            let mut c = tr.rgba[a];
            if let Some((from, to)) = tr.color_lerp {
                let rgb = lerp3(from, to, age / (tr.lifetime as f64 + 1.0));
                c[..3].copy_from_slice(&rgb.map(|x| x as f32));
            }
            if let Some(fa) = flash_alpha(&tr.kind, age) {
                c[3] = fa as f32;
            }
            if packed {
                c = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).floor() / 255.0);
            }
            let (world, sky) = at(p);
            let (block, sky) = tr.light.levels(world, sky, age, tr.lifetime as f64);
            let lm = light.get(block, sky);
            let n = sprite_count(&tr.kind);
            for k in 0..3 {
                c[k] *= lm[k];
                if n == 0 {
                    c[k] *= tr.fallback_tint.map_or(1.0, |t| t[k]);
                }
            }
            let sprite_index = (n > 0).then(|| match tr.sprite {
                Sprite::Fixed(_) if tr.kind == "flash" => sprites::flash_frame(n, c[3]),
                Sprite::Age => (a as u32 * (n - 1)) / tr.lifetime.max(1),
                Sprite::Fixed(i) => i % n,
            });
            if c[3] > 0.0 && (!packed || (size > 0.0 && c[3] >= 0.1)) {
                out.push(Quad { position: p, size, color: c, sprite_index, kind: kid });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::light::LightEnv;
    use serde_json::json;

    fn white() -> LightTable {
        LightTable([[[1.0; 3]; 16]; 16])
    }

    #[test]
    fn deterministic_and_bounded() {
        let ev = json!({"tick": 5, "particle": "minecraft:end_rod", "position": [0, 2, 0], "count": 30, "spread": [0.2, 0.2, 0.2], "speed": 0.18});
        let a = spawn_event(&ev, 1, &SimOptions::default());
        let b = spawn_event(&ev, 1, &SimOptions::default());
        assert_eq!(a.len(), 30);
        assert_eq!(a[3].pos, b[3].pos);
        let c = spawn_event(&ev, 1, &SimOptions { seed: 7, ..Default::default() });
        assert_ne!(a[3].pos, c[3].pos, "盐值应改变随机序列");
        for t in &a {
            assert!((60..72).contains(&t.lifetime));
            let last = t.pos[t.pos.len() - 1];
            assert!(last.iter().all(|x| x.abs() < 10.0), "{last:?}");
        }
    }

    #[test]
    fn end_rod_fades_like_simple_animated_particle() {
        let ev = json!({"tick": 0, "particle": "minecraft:end_rod", "position": [0, 2, 0], "count": 0, "spread": [0, 0, 0], "speed": 0});
        let t = &spawn_event(&ev, 3, &SimOptions::default())[0];
        let half = (t.lifetime / 2) as usize;
        assert_eq!(t.rgba[half][3], 1.0);
        assert!(t.rgba[half + 2][3] < 1.0);
        let c = t.rgba[(half + 20).min(t.lifetime as usize)];
        assert!((c[2] - 0xC9 as f32 / 255.0).abs() < 0.02, "{c:?}");
    }

    #[test]
    fn dust_grows_then_keeps_size_and_color_transition_moves() {
        let ev = json!({"tick": 0, "particle": "minecraft:dust_color_transition", "position": [0, 0, 0], "count": 1, "spread": [0, 0, 0], "speed": 0,
                        "color": [0.0, 0.0, 1.0], "toColor": [1.0, 1.0, 1.0], "size": 1.0});
        let t = &spawn_event(&ev, 7, &SimOptions::default())[0];
        assert_eq!(t.size[0], 0.0);
        assert!(t.size[t.lifetime as usize] > 0.05);
        assert!(t.rgba[t.lifetime as usize][0] > t.rgba[0][0]);
        let sim = ParticleSim::new(&[ev]);
        assert_eq!(sim.quads(0.5, &white(), 15, |_| 0).len(), 1);
        assert!(sim.quads(sim.end_tick() + 1.0, &white(), 15, |_| 0).is_empty());
    }

    #[test]
    fn snowflakes_fall_and_rest_on_the_ground() {
        let ev = json!({"tick": 0, "particle": "minecraft:snowflake", "position": [0, 1.2, 0], "count": 40, "spread": [0.3, 0.3, 0.3], "speed": 0.2});
        let free = spawn_event(&ev, 1, &SimOptions::default());
        let grounded = spawn_event(&ev, 1, &SimOptions { ground: Some(0.0), seed: 0 });
        for t in &free {
            assert!((18..=82).contains(&t.lifetime), "{}", t.lifetime);
            assert!(t.size[0] >= 0.2 && t.size[0] <= 0.4);
        }
        let low = |ts: &[Track]| ts.iter().map(|t| t.pos.last().unwrap()[1]).fold(f64::INFINITY, f64::min);
        assert!(low(&free) < -0.5, "无地面时会穿地：{}", low(&free));
        assert!(low(&grounded) >= -1e-9, "有地面时不得低于地面：{}", low(&grounded));
        let landed: Vec<&Track> = grounded.iter().filter(|t| t.landed).collect();
        assert!(landed.len() > 10, "大多数长寿命雪花应落地：{}", landed.len());
        for t in landed {
            let k = t.pos.iter().position(|p| p[1].abs() < 1e-9).unwrap();
            for p in &t.pos[(k + 1).min(t.pos.len() - 1)..] {
                assert_eq!(*p, t.pos[(k + 1).min(t.pos.len() - 1)]);
            }
        }
    }

    #[test]
    fn particle_light_uses_lightmap_levels() {
        let night = LightEnv::overworld(LightEnv::NIGHT_TICKS, 0.5).table();
        assert_eq!(Light::World.block_level(0, 5.0, 10.0), 0);
        assert_eq!(Light::Full.block_level(0, 0.0, 10.0), 15);
        assert_eq!(Light::AgeLinear.block_level(0, 5.0, 10.0), 7);
        assert_eq!(Light::SkyAgeQuartic.block_level(0, 9.9, 10.0), 0);
        assert_eq!(Light::SkyAgeQuartic.levels(0, 0, 9.9, 10.0), (0, 9));
        assert_eq!(Light::SkyAgeQuartic.levels(0, 15, 3.0, 10.0), (0, 15));
        assert_eq!(Light::AgeLinear.block_level(0, 10.0, 10.0), 15);
        let ev = json!({"tick": 0, "particle": "minecraft:dust", "position": [0, 0.1, 0], "count": 1, "spread": [0, 0, 0], "speed": 0, "color": [1, 1, 1], "size": 1});
        let sim = ParticleSim::new(&[ev]);
        let q = sim.quads(3.0, &night, 15, |_| 0)[0];
        assert!(q.color[2] > q.color[0] * 1.5, "夜间世界光粒子偏蓝：{:?}", q.color);
    }

    #[test]
    fn flame_sprite_carries_color_and_fallback_only_without_sprites() {
        let ev = json!({"tick": 0, "particle": "minecraft:soul_fire_flame", "position": [0, 0.4, 0], "count": 2, "spread": [0.15, 0.2, 0.15], "speed": 0.01});
        let sim = ParticleSim::new(&[ev]);
        let with = sim.quads(1.0, &white(), 15, |_| 1);
        let without = sim.quads(1.0, &white(), 15, |_| 0);
        assert!(with.iter().all(|q| q.color[..3].iter().all(|&c| c == 1.0)));
        assert!(without.iter().all(|q| q.color[0] < 0.5));
    }
}
