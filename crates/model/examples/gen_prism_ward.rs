//! 生成原创样例「棱光守护」五片晶体护盾：`studio/examples/models/prism_ward.bbmodel`，
//! 以及同一批材质轨道的中立 sidecar `prism_ward.fx.json`（Blockbench 重存后可用它找回材质动画）。
//!
//! 确定性：同一份代码总是生成逐字节相同的文件（uuid 由计数器派生，贴图由公式绘制）。
//! 用法：`cargo run -p studio-model --example gen_prism_ward [bbmodel 输出路径] [sidecar 输出路径]`

use serde_json::{json, Map, Value};
use std::f32::consts::TAU;

const SHARDS: usize = 5;
const RING_R: f32 = 22.0;
const CENTER_Y: f32 = 22.0;
const SIGIL_Y: f32 = 11.0;

// ------------------------------------------------------------ 小工具

struct Ids(u64);
impl Ids {
    fn next(&mut self) -> String {
        self.0 += 1;
        let mut h = self.0.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66_D1CE_4E5B;
        let mut s = String::new();
        for i in 0..32 {
            if i % 8 == 0 {
                h = h.rotate_left(29).wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ (i as u64);
            }
            s.push(char::from_digit(((h >> ((i % 8) * 4)) & 0xF) as u32, 16).unwrap());
        }
        format!("{}-{}-4{}-a{}-{}", &s[0..8], &s[8..12], &s[13..16], &s[17..20], &s[20..32])
    }
}

fn r3(v: f32) -> f64 {
    ((v as f64) * 1000.0).round() / 1000.0
}
fn arr3(v: [f32; 3]) -> Value {
    json!([r3(v[0]), r3(v[1]), r3(v[2])])
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn png_data_url(w: u32, h: u32, rgba: &[u8]) -> String {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().unwrap();
        wr.write_image_data(rgba).unwrap();
    }
    format!("data:image/png;base64,{}", base64(&buf))
}

fn hex(c: u32) -> [f32; 3] {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}
fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn gradient(stops: &[(f32, u32)], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        if t <= w[1].0 {
            return mix(hex(w[0].1), hex(w[1].1), (t - w[0].0) / (w[1].0 - w[0].0));
        }
    }
    hex(stops.last().unwrap().1)
}
fn put(img: &mut [u8], w: u32, x: u32, y: u32, c: [f32; 3], a: f32) {
    let i = ((y * w + x) * 4) as usize;
    img[i] = (c[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    img[i + 1] = (c[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    img[i + 2] = (c[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    img[i + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
}
fn hash2(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263) ^ 0x2545_F491;
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65535.0
}

// ------------------------------------------------------------ 贴图

/// 晶体：左半 16 列为 6 个晶面的竖向渐变（0..8 顶尖，8..22 柱身，22..32 底尖）；右半为碎片。
fn crystal_texture() -> Vec<u8> {
    let (w, h) = (32u32, 32u32);
    let mut img = vec![0u8; (w * h * 4) as usize];
    let stops = [(0.0, 0xf4feff), (0.22, 0xa8f2f6), (0.48, 0x45c8de), (0.74, 0x2b6cb4), (1.0, 0x1f2a66)];
    for y in 0..h {
        for x in 0..w {
            let n = hash2(x, y);
            if x < 16 {
                let t = (y as f32 + 0.5) / 32.0;
                let col = (x as f32 + 0.5) / (16.0 / 6.0);
                let edge = (col - col.floor()) < 0.38;
                let mut c = gradient(&stops, t + (n - 0.5) * 0.05);
                let mut a = 0.58 + 0.18 * (1.0 - t) * 0.5;
                if edge {
                    c = mix(c, hex(0xffffff), 0.35);
                    a = 0.86;
                }
                // 顶尖与柱身交界的一圈淡金色。
                if y == 8 || y == 9 {
                    c = mix(c, hex(0xf6d98a), if y == 8 { 0.85 } else { 0.4 });
                    a = 0.95;
                }
                if n > 0.965 && y < 22 {
                    c = hex(0xffffff);
                    a = 1.0;
                }
                put(&mut img, w, x, y, c, a);
            } else {
                // 碎片：更亮更实的冰晶，带斜向裂纹。
                let t = ((y % 16) as f32 + 0.5) / 16.0;
                let mut c = gradient(&stops, 0.15 + t * 0.6);
                let mut a = 0.78;
                if (x + y) % 7 == 0 {
                    c = mix(c, hex(0xffffff), 0.5);
                    a = 0.95;
                }
                if y >= 16 {
                    c = mix(c, hex(0xf6d98a), 0.25);
                }
                put(&mut img, w, x, y, c, a);
            }
        }
    }
    img
}

/// 能量流：16×16 无缝平铺，加色（alpha 全 255，亮度即强度）。
fn flow_texture() -> Vec<u8> {
    let (w, h) = (16u32, 16u32);
    let mut img = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / 16.0, y as f32 / 16.0);
            let wave = (TAU * (fy + 0.18 * (TAU * fx).sin())).sin() * 0.5 + 0.5;
            let streak = (TAU * (fx * 2.0 + 0.12 * (TAU * fy).cos())).sin() * 0.5 + 0.5;
            let i = (0.22 + 0.66 * wave * wave * (0.7 + 0.3 * streak)).clamp(0.0, 1.0);
            let c = mix(hex(0x0e3550), mix(hex(0x5fe8ff), hex(0xfff3d6), (i - 0.55).max(0.0) / 0.45), (i / 0.7).min(1.0));
            put(&mut img, w, x, y, [c[0] * i * 1.25, c[1] * i * 1.25, c[2] * i * 1.25], 1.0);
        }
    }
    img
}

/// 法印：32×32 = 4 帧 32×8，全亮、镂空（alpha 只有 0/255）。每帧高亮一个符文。
fn sigil_texture() -> Vec<u8> {
    let (w, h) = (32u32, 32u32);
    let mut img = vec![0u8; (w * h * 4) as usize];
    // 4 个 5×4 的原创几何符文（1 = 点亮）。
    let glyphs: [[u8; 4]; 4] = [
        [0b10001, 0b01010, 0b00100, 0b01010],
        [0b00100, 0b01110, 0b10101, 0b00100],
        [0b11011, 0b00100, 0b00100, 0b11011],
        [0b01110, 0b10001, 0b10101, 0b01110],
    ];
    for f in 0..4u32 {
        let oy = f * 8;
        for x in 0..w {
            put(&mut img, w, x, oy, hex(0x52d9e8), 1.0);
            put(&mut img, w, x, oy + 7, hex(0x52d9e8), 1.0);
            if x % 4 == (f % 4) {
                put(&mut img, w, x, oy + 1, hex(0xb9f6ff), 1.0);
            }
        }
        for (g, rows) in glyphs.iter().enumerate() {
            let gx = 2 + g as u32 * 8;
            let lit = g as u32 == f;
            let col = if lit { hex(0xf7d98c) } else { hex(0x3fb6cf) };
            for (r, bits) in rows.iter().enumerate() {
                for b in 0..5u32 {
                    if bits & (1 << (4 - b)) != 0 {
                        put(&mut img, w, gx + b, oy + 2 + r as u32, col, 1.0);
                    }
                }
            }
        }
    }
    img
}

// ------------------------------------------------------------ 几何

struct MeshBuild {
    verts: Vec<[f32; 3]>,
    faces: Vec<(Vec<usize>, Vec<[f32; 2]>, usize)>,
}

impl MeshBuild {
    fn new() -> Self {
        Self { verts: Vec::new(), faces: Vec::new() }
    }
    fn v(&mut self, p: [f32; 3]) -> usize {
        self.verts.push(p);
        self.verts.len() - 1
    }
    /// 添加面，并保证从中心向外看是逆时针（法线朝外）。
    fn face(&mut self, mut idx: Vec<usize>, mut uv: Vec<[f32; 2]>, tex: usize, center: [f32; 3]) {
        let p = |i: usize| self.verts[idx[i]];
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let (a, b) = (sub(p(1), p(0)), sub(p(2), p(0)));
        let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let k = idx.len() as f32;
        let c = idx.iter().fold([0.0; 3], |s, &i| [s[0] + self.verts[i][0] / k, s[1] + self.verts[i][1] / k, s[2] + self.verts[i][2] / k]);
        let out = sub(c, center);
        if n[0] * out[0] + n[1] * out[1] + n[2] * out[2] < 0.0 {
            idx.reverse();
            uv.reverse();
        }
        self.faces.push((idx, uv, tex));
    }
    fn to_json(&self, name: &str, uuid: String, origin: [f32; 3], rotation: [f32; 3]) -> Value {
        let mut verts = Map::new();
        for (i, v) in self.verts.iter().enumerate() {
            verts.insert(format!("v{i}"), arr3(*v));
        }
        let mut faces = Map::new();
        for (i, (idx, uv, tex)) in self.faces.iter().enumerate() {
            let mut uvm = Map::new();
            for (k, &vi) in idx.iter().enumerate() {
                uvm.insert(format!("v{vi}"), json!([r3(uv[k][0]), r3(uv[k][1])]));
            }
            faces.insert(
                format!("f{i}"),
                json!({ "uv": uvm, "vertices": idx.iter().map(|v| format!("v{v}")).collect::<Vec<_>>(), "texture": tex }),
            );
        }
        json!({
            "name": name, "type": "mesh", "uuid": uuid, "color": 4, "visibility": true, "export": true,
            "origin": arr3(origin), "rotation": arr3(rotation), "vertices": verts, "faces": faces
        })
    }
}

/// 压扁的六棱双锥晶体（相对原点），`lean` 让尖端略微偏移，显得自然。
fn crystal_mesh(rx: f32, rz: f32, y_lo: f32, y_hi: f32, top: f32, bottom: f32, lean: f32) -> MeshBuild {
    let mut m = MeshBuild::new();
    let mut lo = Vec::new();
    let mut hi = Vec::new();
    for i in 0..6 {
        let a = (90.0f32 + 60.0 * i as f32).to_radians();
        lo.push(m.v([rx * a.cos(), y_lo, rz * a.sin()]));
        hi.push(m.v([rx * 0.86 * a.cos(), y_hi, rz * 0.86 * a.sin()]));
    }
    let t = m.v([lean, top, 0.0]);
    let b = m.v([-lean * 0.5, bottom, 0.0]);
    let center = [0.0, (y_lo + y_hi) * 0.5, 0.0];
    for i in 0..6 {
        let j = (i + 1) % 6;
        let (u0, u1) = (i as f32 * 16.0 / 6.0, (i + 1) as f32 * 16.0 / 6.0);
        let um = (u0 + u1) * 0.5;
        m.face(vec![lo[i], lo[j], hi[j], hi[i]], vec![[u0, 22.0], [u1, 22.0], [u1, 8.0], [u0, 8.0]], 0, center);
        m.face(vec![hi[i], hi[j], t], vec![[u0, 8.0], [u1, 8.0], [um, 0.0]], 0, center);
        m.face(vec![lo[j], lo[i], b], vec![[u1, 22.0], [u0, 22.0], [um, 32.0]], 0, center);
    }
    m
}

/// 碎片：三角双锥小晶片，`s` 为尺寸，`seed` 决定形变。
fn fragment_mesh(s: f32, seed: u32) -> MeshBuild {
    let mut m = MeshBuild::new();
    let j = |k: u32| (hash2(seed, k) - 0.5) * 0.5;
    let eq: Vec<usize> = (0..3)
        .map(|i| {
            let a = (i as f32 * 120.0 + 20.0 * j(i)).to_radians();
            m.v([s * (0.8 + j(i + 3)) * a.cos(), s * 0.15 * j(i + 6), s * (0.55 + j(i + 9)) * a.sin()])
        })
        .collect();
    let top = m.v([s * j(20), s * (1.2 + j(21)), s * j(22) * 0.4]);
    let bot = m.v([s * j(23), -s * (0.8 + j(24)), s * j(25) * 0.4]);
    let c = [0.0, 0.1 * s, 0.0];
    let (ox, oy) = (16.0 + (seed % 2) as f32 * 8.0, ((seed / 2) % 2) as f32 * 16.0);
    for i in 0..3 {
        let k = (i + 1) % 3;
        m.face(vec![eq[i], eq[k], top], vec![[ox, oy + 8.0], [ox + 8.0, oy + 8.0], [ox + 4.0, oy]], 0, c);
        m.face(vec![eq[k], eq[i], bot], vec![[ox + 8.0, oy + 8.0], [ox, oy + 8.0], [ox + 4.0, oy + 16.0]], 0, c);
    }
    m
}

fn cube(ids: &mut Ids, name: &str, from: [f32; 3], to: [f32; 3], origin: [f32; 3], rotation: [f32; 3], faces: Value) -> Value {
    json!({
        "name": name, "type": "cube", "uuid": ids.next(), "box_uv": false, "color": 2, "visibility": true, "export": true,
        "rescale": false, "locked": false, "inflate": 0,
        "from": arr3(from), "to": arr3(to), "origin": arr3(origin), "rotation": arr3(rotation), "autouv": 0, "faces": faces
    })
}

fn face(uv: [f32; 4], tex: usize) -> Value {
    json!({ "uv": [r3(uv[0]), r3(uv[1]), r3(uv[2]), r3(uv[3])], "texture": tex })
}

// ------------------------------------------------------------ 动画

#[derive(Clone)]
enum V {
    N(f32),
    E(&'static str),
}
fn jv(v: &V) -> Value {
    match v {
        V::N(x) => json!(r3(*x)),
        V::E(s) => json!(s),
    }
}

struct Anim {
    name: &'static str,
    looping: &'static str,
    length: f32,
    tracks: Vec<(String, Vec<Value>)>,
    effects: Vec<Value>,
}

impl Anim {
    fn new(name: &'static str, looping: &'static str, length: f32) -> Self {
        Self { name, looping, length, tracks: Vec::new(), effects: Vec::new() }
    }
    fn keys(&mut self, ids: &mut Ids, bone: &str, channel: &str, interp: &str, keys: &[(f32, [V; 3])]) {
        let idx = match self.tracks.iter().position(|(b, _)| b == bone) {
            Some(i) => i,
            None => {
                self.tracks.push((bone.to_string(), Vec::new()));
                self.tracks.len() - 1
            }
        };
        for (t, v) in keys {
            self.tracks[idx].1.push(json!({
                "channel": channel,
                "data_points": [{ "x": jv(&v[0]), "y": jv(&v[1]), "z": jv(&v[2]) }],
                "uuid": ids.next(), "time": r3(*t), "color": -1, "interpolation": interp
            }));
        }
    }
    fn effect(&mut self, ids: &mut Ids, channel: &str, t: f32, effect: &str, locator: &str) {
        self.effects.push(json!({
            "channel": channel, "data_points": [{ "effect": effect, "locator": locator, "script": "" }],
            "uuid": ids.next(), "time": r3(t), "color": -1, "interpolation": "linear"
        }));
    }
    fn to_json(&self, ids: &mut Ids, bones: &[(String, String)]) -> Value {
        let mut animators = Map::new();
        for (bone, kfs) in &self.tracks {
            let uuid = &bones.iter().find(|(n, _)| n == bone).unwrap_or_else(|| panic!("骨骼 {bone} 不存在")).1;
            animators.insert(uuid.clone(), json!({ "name": bone, "type": "bone", "keyframes": kfs }));
        }
        if !self.effects.is_empty() {
            animators.insert("effects".into(), json!({ "name": "Effects", "type": "effect", "keyframes": self.effects }));
        }
        json!({
            "uuid": ids.next(), "name": self.name, "loop": self.looping, "override": false, "length": self.length,
            "snapping": 20, "selected": false, "anim_time_update": "", "blend_weight": "", "start_delay": "", "loop_delay": "",
            "animators": animators
        })
    }
}

fn n3(x: f32, y: f32, z: f32) -> [V; 3] {
    [V::N(x), V::N(y), V::N(z)]
}
fn u3(s: f32) -> [V; 3] {
    n3(s, s, s)
}
fn o1(a: f32) -> [V; 3] {
    n3(a, 0.0, 0.0)
}

// ------------------------------------------------------------ 组装

struct Group {
    name: String,
    uuid: String,
    origin: [f32; 3],
    rotation: [f32; 3],
    visible: bool,
    children: Vec<Value>,
}

impl Group {
    fn new(ids: &mut Ids, name: impl Into<String>, origin: [f32; 3], rotation: [f32; 3]) -> Self {
        Self { name: name.into(), uuid: ids.next(), origin, rotation, visible: true, children: Vec::new() }
    }
    fn add_el(&mut self, elements: &mut Vec<Value>, e: Value) {
        self.children.push(e["uuid"].clone());
        elements.push(e);
    }
    fn finish(self, bones: &mut Vec<(String, String)>) -> Value {
        bones.push((self.name.clone(), self.uuid.clone()));
        json!({
            "name": self.name, "origin": arr3(self.origin), "rotation": arr3(self.rotation), "color": 0,
            "uuid": self.uuid, "export": true, "mirror_uv": false, "isOpen": true, "locked": false,
            "visibility": self.visible, "autouv": 0, "children": self.children
        })
    }
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/models/prism_ward.bbmodel").to_string());
    let mut ids = Ids(0);
    let mut elements: Vec<Value> = Vec::new();
    let mut bones: Vec<(String, String)> = Vec::new();
    let c = [0.0, CENTER_Y, 0.0];

    let mut ward = Group::new(&mut ids, "ward", c, [0.0; 3]);

    // 法印：五条全亮镂空的符文带拼成五边形，位于护盾下方。
    let mut sigil = Group::new(&mut ids, "sigil", [0.0, SIGIL_Y, 0.0], [0.0; 3]);
    let apothem = RING_R * 36f32.to_radians().cos();
    let half = RING_R * 36f32.to_radians().sin();
    for k in 0..SHARDS {
        let band = |uv: [f32; 4]| face(uv, 2);
        let e = cube(
            &mut ids,
            &format!("sigil_band_{k}"),
            [-half, SIGIL_Y - 0.15, apothem - 1.3],
            [half, SIGIL_Y + 0.15, apothem + 1.3],
            [0.0, SIGIL_Y, 0.0],
            [0.0, 36.0 + 72.0 * k as f32, 0.0],
            json!({
                "north": band([0.0, 0.0, 32.0, 1.0]), "south": band([0.0, 7.0, 32.0, 8.0]),
                "east": band([0.0, 0.0, 1.0, 8.0]), "west": band([31.0, 0.0, 32.0, 8.0]),
                "up": band([0.0, 0.0, 32.0, 8.0]), "down": band([0.0, 8.0, 32.0, 0.0])
            }),
        );
        sigil.add_el(&mut elements, e);
    }
    let sigil_json = sigil.finish(&mut bones);
    ward.children.push(sigil_json);

    let shard_pos = [0.0, CENTER_Y, RING_R];
    for k in 0..SHARDS {
        let mut orbit = Group::new(&mut ids, format!("orbit_{k}"), c, [0.0, 72.0 * k as f32, 0.0]);
        let mut shard = Group::new(&mut ids, format!("shard_{k}"), shard_pos, [10.0, 0.0, 0.0]);

        let mut body = Group::new(&mut ids, format!("shard_{k}_body"), shard_pos, [0.0; 3]);
        let lean = 0.35 + 0.1 * k as f32;
        let e = crystal_mesh(3.3, 1.8, -3.6, 3.2, 9.2, -7.6, lean).to_json(&format!("shard_{k}_crystal"), ids.next(), shard_pos, [0.0; 3]);
        body.add_el(&mut elements, e);
        let e = crystal_mesh(1.25, 0.9, -1.4, 1.2, 4.0, -2.6, 0.2).to_json(
            &format!("shard_{k}_spur_l"),
            ids.next(),
            [shard_pos[0] - 3.3, shard_pos[1] - 4.2, shard_pos[2] + 0.2],
            [0.0, 15.0, 26.0],
        );
        body.add_el(&mut elements, e);
        let e = crystal_mesh(1.0, 0.8, -1.1, 1.0, 3.2, -2.2, -0.15).to_json(
            &format!("shard_{k}_spur_r"),
            ids.next(),
            [shard_pos[0] + 3.1, shard_pos[1] - 4.8, shard_pos[2] + 0.1],
            [0.0, -10.0, -22.0],
        );
        body.add_el(&mut elements, e);
        let body_json = body.finish(&mut bones);

        // 内核：加色能量流，竖向滚动。
        let mut core = Group::new(&mut ids, format!("shard_{k}_core"), shard_pos, [0.0; 3]);
        let fl = |uv: [f32; 4]| face(uv, 1);
        let e = cube(
            &mut ids,
            &format!("shard_{k}_core_cube"),
            [-0.75, CENTER_Y - 4.6, RING_R - 0.75],
            [0.75, CENTER_Y + 6.2, RING_R + 0.75],
            shard_pos,
            [0.0, 45.0, 0.0],
            json!({
                "north": fl([0.0, 0.0, 4.0, 16.0]), "east": fl([4.0, 0.0, 8.0, 16.0]),
                "south": fl([8.0, 0.0, 12.0, 16.0]), "west": fl([12.0, 0.0, 16.0, 16.0]),
                "up": fl([0.0, 0.0, 4.0, 4.0]), "down": fl([4.0, 0.0, 8.0, 4.0])
            }),
        );
        core.add_el(&mut elements, e);
        let core_json = core.finish(&mut bones);

        // 碎片：默认隐藏，碎裂时由导演显示。
        let mut frags = Group::new(&mut ids, format!("shard_{k}_frags"), shard_pos, [0.0; 3]);
        frags.visible = false;
        let frag_offsets = [[-1.6, 3.6, 0.2], [1.7, 4.2, 0.0], [-1.5, -3.2, 0.1], [1.6, -3.9, 0.0]];
        let frag_size = [2.6, 2.2, 2.3, 2.0];
        for (j, off) in frag_offsets.iter().enumerate() {
            let fo = [shard_pos[0] + off[0], shard_pos[1] + off[1], shard_pos[2] + off[2]];
            let tag = ["a", "b", "c", "d"][j];
            let mut fg = Group::new(&mut ids, format!("shard_{k}_frag_{tag}"), fo, [0.0; 3]);
            let e = fragment_mesh(frag_size[j], (k * 4 + j) as u32).to_json(&format!("shard_{k}_chip_{tag}"), ids.next(), fo, [0.0, 37.0 * j as f32, 0.0]);
            fg.add_el(&mut elements, e);
            frags.children.push(fg.finish(&mut bones));
        }
        let frags_json = frags.finish(&mut bones);

        let tip = json!({
            "name": format!("shard_{k}_tip"), "type": "locator", "uuid": ids.next(), "export": true,
            "position": arr3([shard_pos[0] + lean, shard_pos[1] + 9.6, shard_pos[2]]), "rotation": [0, 0, 0], "ignore_inherited_scale": false
        });
        shard.children.push(body_json);
        shard.children.push(core_json);
        shard.children.push(tip["uuid"].clone());
        elements.push(tip);
        shard.children.push(frags_json);
        let shard_json = shard.finish(&mut bones);

        // 光幕：连接本片与下一片的加色能量面（零厚度）。
        let mut veil = Group::new(&mut ids, format!("veil_{k}"), c, [0.0; 3]);
        let vf = |uv: [f32; 4]| face(uv, 1);
        let e = cube(
            &mut ids,
            &format!("veil_{k}_pane"),
            [-half + 2.6, CENTER_Y - 4.0, apothem],
            [half - 2.6, CENTER_Y + 4.5, apothem],
            c,
            [0.0, 36.0, 0.0],
            json!({ "north": vf([16.0, 0.0, 0.0, 16.0]), "south": vf([0.0, 0.0, 16.0, 16.0]) }),
        );
        veil.add_el(&mut elements, e);
        let veil_json = veil.finish(&mut bones);

        orbit.children.push(shard_json);
        orbit.children.push(veil_json);
        ward.children.push(orbit.finish(&mut bones));
    }
    let core_loc = json!({
        "name": "core", "type": "locator", "uuid": ids.next(), "export": true,
        "position": arr3(c), "rotation": [0, 0, 0], "ignore_inherited_scale": false
    });
    ward.children.push(core_loc["uuid"].clone());
    elements.push(core_loc);
    let outliner = vec![ward.finish(&mut bones)];

    // ---------------- 动画
    let mut anims: Vec<Anim> = Vec::new();

    // 展开：1.0s。各片从中心依次飞出，整体由小放大、转正。
    let mut a = Anim::new("deploy", "once", 1.0);
    a.keys(&mut ids, "ward", "scale", "catmullrom", &[(0.0, u3(0.25)), (0.45, u3(1.08)), (0.7, u3(0.97)), (1.0, u3(1.0))]);
    a.keys(&mut ids, "ward", "rotation", "catmullrom", &[(0.0, n3(0.0, -120.0, 0.0)), (0.7, n3(0.0, 6.0, 0.0)), (1.0, n3(0.0, 0.0, 0.0))]);
    a.keys(&mut ids, "ward", "ember_opacity", "linear", &[(0.0, o1(0.0)), (0.3, o1(1.0))]);
    a.keys(&mut ids, "sigil", "scale", "catmullrom", &[(0.0, n3(0.1, 1.0, 0.1)), (0.55, n3(1.06, 1.0, 1.06)), (0.8, u3(1.0))]);
    for k in 0..SHARDS {
        let d = 0.06 * k as f32;
        let s = format!("shard_{k}");
        a.keys(&mut ids, &s, "position", "catmullrom", &[(0.0, n3(0.0, -4.0, -20.0)), (0.1 + d, n3(0.0, -4.0, -20.0)), (0.55 + d, n3(0.0, 0.8, 1.2)), (0.75 + d, n3(0.0, 0.0, 0.0))]);
        a.keys(&mut ids, &s, "rotation", "catmullrom", &[(0.0, n3(0.0, -180.0, 0.0)), (0.1 + d, n3(0.0, -180.0, 0.0)), (0.7 + d, n3(0.0, 0.0, 0.0))]);
        a.keys(&mut ids, &s, "scale", "linear", &[(0.0, u3(0.15)), (0.1 + d, u3(0.15)), (0.5 + d, u3(1.0))]);
        a.keys(&mut ids, &format!("veil_{k}"), "ember_opacity", "linear", &[(0.0, o1(0.0)), (0.6 + d, o1(0.0)), (0.95, o1(1.0))]);
    }
    a.effect(&mut ids, "particle", 0.0, "prism_bloom", "core");
    a.effect(&mut ids, "sound", 0.0, "prism_chime", "core");
    anims.push(a);

    // 待机：4s 循环。整体以寿命时间匀速旋转，上下漂浮；各片相位错开摆动；内核与光幕脉动并滚动 UV。
    let mut a = Anim::new("idle", "loop", 4.0);
    a.keys(&mut ids, "ward", "rotation", "linear", &[(0.0, [V::N(0.0), V::E("q.life_time * 15"), V::N(0.0)])]);
    a.keys(&mut ids, "ward", "position", "catmullrom", &[(0.0, n3(0.0, 0.0, 0.0)), (1.0, n3(0.0, 1.2, 0.0)), (2.0, n3(0.0, 0.0, 0.0)), (3.0, n3(0.0, -1.2, 0.0)), (4.0, n3(0.0, 0.0, 0.0))]);
    a.keys(&mut ids, "sigil", "rotation", "linear", &[(0.0, [V::N(0.0), V::E("q.life_time * -24"), V::N(0.0)])]);
    a.keys(&mut ids, "sigil", "ember_opacity", "catmullrom", &[(0.0, o1(0.8)), (1.0, o1(1.0)), (2.0, o1(0.8)), (3.0, o1(1.0)), (4.0, o1(0.8))]);
    for k in 0..SHARDS {
        let ph = TAU * k as f32 / SHARDS as f32;
        let bob: Vec<(f32, [V; 3])> = (0..=8).map(|i| (i as f32 * 0.5, n3(0.0, 0.9 * (TAU * i as f32 / 8.0 + ph).sin(), 0.0))).collect();
        let sway: Vec<(f32, [V; 3])> = (0..=4).map(|i| (i as f32, n3(0.0, 0.0, 3.5 * (TAU * i as f32 / 4.0 + ph + 1.0).sin()))).collect();
        let pulse: Vec<(f32, [V; 3])> = (0..=8).map(|i| (i as f32 * 0.5, o1(0.78 + 0.22 * (0.5 + 0.5 * (TAU * i as f32 / 4.0 + ph).sin())))).collect();
        let veil: Vec<(f32, [V; 3])> = (0..=4).map(|i| (i as f32, o1(0.26 + 0.08 * (TAU * i as f32 / 4.0 + ph).cos()))).collect();
        a.keys(&mut ids, &format!("shard_{k}"), "position", "catmullrom", &bob);
        a.keys(&mut ids, &format!("shard_{k}"), "rotation", "catmullrom", &sway);
        a.keys(&mut ids, &format!("shard_{k}_core"), "ember_opacity", "catmullrom", &pulse);
        a.keys(&mut ids, &format!("shard_{k}_core"), "ember_uv", "linear", &[(0.0, [V::N(0.0), V::E("q.life_time * -14"), V::N(0.0)])]);
        a.keys(&mut ids, &format!("veil_{k}"), "ember_opacity", "catmullrom", &veil);
        a.keys(&mut ids, &format!("veil_{k}"), "ember_uv", "linear", &[(0.0, [V::E("q.life_time * 6"), V::N(0.0), V::N(0.0)])]);
    }
    anims.push(a);

    // 受击：碎裂（0.8s）与熄灭（0.7s），每片一套。
    let dirs = [[-1.0, 0.7, 0.5], [1.0, 0.8, 0.4], [-0.9, -0.5, 0.6], [0.8, -0.6, 0.5]];
    let spins = [[140.0, 60.0, -120.0], [-110.0, -80.0, 150.0], [90.0, 140.0, 100.0], [-150.0, 40.0, -90.0]];
    for k in 0..SHARDS {
        let prev = (k + SHARDS - 1) % SHARDS;
        let mut a = Anim::new(Box::leak(format!("shard_{k}_shatter").into_boxed_str()), "once", 0.8);
        let body = format!("shard_{k}_body");
        a.keys(&mut ids, &body, "scale", "linear", &[(0.0, u3(1.0)), (0.06, u3(1.18))]);
        a.keys(&mut ids, &body, "scale", "step", &[(0.12, u3(1.18))]);
        a.keys(&mut ids, &body, "scale", "linear", &[(0.14, u3(0.0)), (0.8, u3(0.0))]);
        a.keys(&mut ids, &body, "ember_color", "linear", &[(0.0, n3(1.0, 1.0, 1.0)), (0.12, n3(0.75, 0.95, 1.0))]);
        let core = format!("shard_{k}_core");
        a.keys(&mut ids, &core, "scale", "linear", &[(0.0, u3(1.0)), (0.12, n3(2.2, 1.3, 2.2)), (0.3, u3(0.2))]);
        a.keys(&mut ids, &core, "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.12, o1(1.0)), (0.3, o1(0.0))]);
        for (j, tag) in ["a", "b", "c", "d"].iter().enumerate() {
            let f = format!("shard_{k}_frag_{tag}");
            let dv = dirs[j];
            a.keys(&mut ids, &f, "position", "catmullrom", &[
                (0.0, n3(0.0, 0.0, 0.0)),
                (0.1, n3(0.0, 0.0, 0.0)),
                (0.35, n3(dv[0] * 5.0, dv[1] * 5.0 + 1.0, dv[2] * 5.0)),
                (0.8, n3(dv[0] * 9.0, dv[1] * 9.0 - 5.0, dv[2] * 9.0)),
            ]);
            let sp = spins[j];
            a.keys(&mut ids, &f, "rotation", "linear", &[(0.1, n3(0.0, 0.0, 0.0)), (0.8, n3(sp[0], sp[1], sp[2]))]);
            a.keys(&mut ids, &f, "scale", "catmullrom", &[(0.0, u3(0.6)), (0.1, u3(1.0)), (0.5, u3(0.9)), (0.8, u3(0.25))]);
            a.keys(&mut ids, &f, "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.45, o1(1.0)), (0.8, o1(0.0))]);
        }
        for v in [k, prev] {
            a.keys(&mut ids, &format!("veil_{v}"), "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.25, o1(0.0))]);
        }
        a.effect(&mut ids, "particle", 0.0, "prism_shatter", &format!("shard_{k}_tip"));
        a.effect(&mut ids, "sound", 0.0, "prism_crack", &format!("shard_{k}_tip"));
        anims.push(a);

        let mut a = Anim::new(Box::leak(format!("shard_{k}_dim").into_boxed_str()), "once", 0.7);
        let s = format!("shard_{k}");
        a.keys(&mut ids, &s, "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.15, o1(0.85)), (0.7, o1(0.0))]);
        a.keys(&mut ids, &s, "ember_color", "linear", &[(0.0, n3(1.0, 1.0, 1.0)), (0.5, n3(0.36, 0.42, 0.78))]);
        a.keys(&mut ids, &s, "position", "catmullrom", &[(0.0, n3(0.0, 0.0, 0.0)), (0.7, n3(0.0, -4.0, 0.0))]);
        a.keys(&mut ids, &s, "scale", "linear", &[(0.0, u3(1.0)), (0.7, n3(0.8, 0.55, 0.8))]);
        a.keys(&mut ids, &core, "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.3, o1(0.0))]);
        for v in [k, prev] {
            a.keys(&mut ids, &format!("veil_{v}"), "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.35, o1(0.0))]);
        }
        a.effect(&mut ids, "particle", 0.0, "prism_wisp", &format!("shard_{k}_tip"));
        anims.push(a);
    }

    // 消散：1.4s。整体上升、旋转、先胀后缩并淡出；各片向外散开。
    let mut a = Anim::new("dissipate", "once", 1.4);
    a.keys(&mut ids, "ward", "position", "catmullrom", &[(0.0, n3(0.0, 0.0, 0.0)), (0.4, n3(0.0, 1.5, 0.0)), (1.4, n3(0.0, 14.0, 0.0))]);
    a.keys(&mut ids, "ward", "rotation", "catmullrom", &[(0.0, n3(0.0, 0.0, 0.0)), (1.4, n3(0.0, 160.0, 0.0))]);
    a.keys(&mut ids, "ward", "scale", "catmullrom", &[(0.0, u3(1.0)), (0.2, u3(1.12)), (1.4, u3(0.4))]);
    a.keys(&mut ids, "ward", "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.35, o1(1.0)), (1.4, o1(0.0))]);
    a.keys(&mut ids, "sigil", "scale", "catmullrom", &[(0.0, u3(1.0)), (0.5, n3(1.5, 1.0, 1.5)), (1.0, n3(2.0, 1.0, 2.0))]);
    a.keys(&mut ids, "sigil", "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.8, o1(0.0))]);
    for k in 0..SHARDS {
        a.keys(&mut ids, &format!("shard_{k}"), "position", "catmullrom", &[(0.0, n3(0.0, 0.0, 0.0)), (1.4, n3(0.0, 2.0, 8.0))]);
        a.keys(&mut ids, &format!("shard_{k}"), "rotation", "catmullrom", &[(0.0, n3(0.0, 0.0, 0.0)), (1.4, n3(-40.0, 0.0, 0.0))]);
        a.keys(&mut ids, &format!("veil_{k}"), "ember_opacity", "linear", &[(0.0, o1(1.0)), (0.3, o1(0.0))]);
    }
    a.effect(&mut ids, "particle", 0.0, "prism_release", "core");
    anims.push(a);

    let textures = vec![
        texture_json(&mut ids, "prism_crystal", 0, 32, 32, 32, 32, "default", 1, &crystal_texture()),
        texture_json(&mut ids, "prism_flow", 1, 16, 16, 16, 16, "additive", 1, &flow_texture()),
        texture_json(&mut ids, "prism_sigil", 2, 32, 32, 32, 8, "emissive", 4, &sigil_texture()),
    ];
    let animations: Vec<Value> = anims.iter().map(|a| a.to_json(&mut ids, &bones)).collect();
    let sidecar = material_sidecar(&anims);

    let doc = json!({
        "meta": { "format_version": "4.10", "model_format": "free", "box_uv": false },
        "name": "prism_ward",
        "model_identifier": "prism_ward",
        "visible_box": [4, 4, 1],
        "variable_placeholders": "",
        "variable_placeholder_buttons": [],
        "timeline_setups": [],
        "unhandled_root_fields": {},
        "resolution": { "width": 32, "height": 32 },
        "elements": elements,
        "outliner": outliner,
        "textures": textures,
        "animations": animations
    });
    let text = serde_json::to_string(&doc).unwrap() + "\n";
    std::fs::write(&out, text).unwrap_or_else(|e| panic!("写入 {out} 失败：{e}"));
    eprintln!("已写入 {out}");

    let side_out = std::env::args().nth(2).unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/models/prism_ward.fx.json").to_string());
    let side_text = sidecar_text(&sidecar);
    std::fs::write(&side_out, side_text).unwrap_or_else(|e| panic!("写入 {side_out} 失败：{e}"));
    eprintln!("已写入 {side_out}");
}

/// 便于手改的排版：每个关键帧一行。
fn sidecar_text(v: &Value) -> String {
    let mut s = format!("{{\n  \"format\": {},\n  \"version\": {},\n  \"animations\": {{", v["format"], v["version"]);
    for (ai, (anim, bones)) in v["animations"].as_object().unwrap().iter().enumerate() {
        s += &format!("{}\n    {}: {{", if ai > 0 { "," } else { "" }, json!(anim));
        for (bi, (bone, kfs)) in bones.as_object().unwrap().iter().enumerate() {
            s += &format!("{}\n      {}: [", if bi > 0 { "," } else { "" }, json!(bone));
            for (ki, k) in kfs.as_array().unwrap().iter().enumerate() {
                s += &format!("{}\n        {}", if ki > 0 { "," } else { "" }, serde_json::to_string(k).unwrap());
            }
            s += "\n      ]";
        }
        s += "\n    }";
    }
    s + "\n  }\n}\n"
}

/// 把 bbmodel 里 `ember_*` 材质关键帧转成中立通道名的 sidecar（不消耗 uuid，bbmodel 字节不变）。
fn material_sidecar(anims: &[Anim]) -> Value {
    let mut out = Map::new();
    for a in anims {
        let mut bones = Map::new();
        for (bone, kfs) in &a.tracks {
            let mut keys = Vec::new();
            for k in kfs {
                let (name, axes): (&str, &[&str]) = match k["channel"].as_str().unwrap() {
                    "ember_color" => ("color", &["x", "y", "z"]),
                    "ember_opacity" => ("opacity", &["x"]),
                    "ember_uv" => ("uv_offset", &["x", "y"]),
                    _ => continue,
                };
                let dp = &k["data_points"][0];
                let point: Map<String, Value> = axes.iter().map(|ax| (ax.to_string(), dp[*ax].clone())).collect();
                keys.push(json!({ "channel": name, "time": k["time"], "interpolation": k["interpolation"], "data_points": [point] }));
            }
            if !keys.is_empty() {
                bones.insert(bone.clone(), Value::Array(keys));
            }
        }
        if !bones.is_empty() {
            out.insert(a.name.to_string(), Value::Object(bones));
        }
    }
    json!({ "format": "studio-model/material-tracks", "version": 1, "animations": out })
}

#[allow(clippy::too_many_arguments)]
fn texture_json(ids: &mut Ids, name: &str, id: usize, w: u32, h: u32, uv_w: u32, uv_h: u32, mode: &str, frame_time: u32, rgba: &[u8]) -> Value {
    json!({
        "path": "", "name": format!("{name}.png"), "folder": "", "namespace": "", "id": id.to_string(), "group": "",
        "width": w, "height": h, "uv_width": uv_w, "uv_height": uv_h, "particle": false, "use_as_default": false,
        "layers_enabled": false, "sync_to_project": "", "render_mode": mode, "render_sides": "auto",
        "frame_time": frame_time, "frame_order_type": "loop", "frame_order": "", "frame_interpolate": false,
        "visible": true, "internal": true, "saved": false, "uuid": ids.next(), "relative_path": "",
        "source": png_data_url(w, h, rgba)
    })
}
