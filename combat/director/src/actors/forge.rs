//! 代码创作 `.bbmodel` 的小工具：确定性 PNG（固定 Huffman deflate）、base64、按面自动排布的像素贴图集、
//! 骨骼/立方体/挂点/动画构建器，以及材质轨道 sidecar 导出。
//!
//! 约定与 studio-model 相同：Y 向上，1 格 = 16 像素，模型正面朝 +Z（south 面）。
//! 每个立方体的 6 个面在所属贴图集里各占一块，贴图密度为 1 纹素/模型像素（可按立方体调低），
//! 画笔拿到纹素在模型空间的位置，跨立方体的花纹（纹带、渐变）因此能对齐。

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

// ------------------------------------------------------------------ 编码

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *t = c;
    }
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn put(&mut self, v: u32, bits: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    /// Huffman 码按高位在前写入。
    fn code(&mut self, code: u32, len: u32) {
        let mut r = 0;
        for i in 0..len {
            r |= ((code >> i) & 1) << (len - 1 - i);
        }
        self.put(r, len);
    }
    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

fn lit(b: &mut Bits, v: u32) {
    match v {
        0..=143 => b.code(0x30 + v, 8),
        144..=255 => b.code(0x190 + v - 144, 9),
        256..=279 => b.code(v - 256, 7),
        _ => b.code(0xC0 + v - 280, 8),
    }
}

/// zlib 流：单个固定 Huffman 块 + 贪心 LZ77（哈希链）。确定性。
pub fn zlib(data: &[u8]) -> Vec<u8> {
    const WIN: usize = 32768;
    const HBITS: usize = 15;
    let mut b = Bits { out: vec![0x78, 0x01], acc: 0, n: 0 };
    b.put(1, 1);
    b.put(1, 2);
    let mut head = vec![usize::MAX; 1 << HBITS];
    let mut prev = vec![usize::MAX; data.len()];
    let hash = |i: usize| -> usize {
        let v = (data[i] as u32) << 16 | (data[i + 1] as u32) << 8 | data[i + 2] as u32;
        (v.wrapping_mul(2_654_435_761) >> (32 - HBITS)) as usize
    };
    let insert = |i: usize, head: &mut Vec<usize>, prev: &mut Vec<usize>| {
        if i + 2 < data.len() {
            let h = hash(i);
            prev[i] = head[h];
            head[h] = i;
        }
    };
    let mut i = 0;
    while i < data.len() {
        let (mut best, mut best_d) = (0usize, 0usize);
        if i + 2 < data.len() {
            let mut c = head[hash(i)];
            let mut tries = 48;
            while c != usize::MAX && i - c <= WIN && tries > 0 {
                let max = (data.len() - i).min(258);
                let mut l = 0;
                while l < max && data[c + l] == data[i + l] {
                    l += 1;
                }
                if l > best {
                    best = l;
                    best_d = i - c;
                    if l == max {
                        break;
                    }
                }
                c = prev[c];
                tries -= 1;
            }
        }
        if best >= 3 {
            let li = LEN_BASE.iter().rposition(|&x| x as usize <= best).unwrap();
            lit(&mut b, 257 + li as u32);
            b.put((best - LEN_BASE[li] as usize) as u32, LEN_EXTRA[li] as u32);
            let di = DIST_BASE.iter().rposition(|&x| x as usize <= best_d).unwrap();
            b.code(di as u32, 5);
            b.put((best_d - DIST_BASE[di] as usize) as u32, DIST_EXTRA[di] as u32);
            for k in 0..best {
                insert(i + k, &mut head, &mut prev);
            }
            i += best;
        } else {
            lit(&mut b, data[i] as u32);
            insert(i, &mut head, &mut prev);
            i += 1;
        }
    }
    lit(&mut b, 256);
    let mut out = b.finish();
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// RGBA8 → PNG 字节（逐行 Sub 滤波）。
pub fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let stride = (w * 4) as usize;
    let mut raw = Vec::with_capacity((stride + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(1);
        let row = &rgba[y * stride..(y + 1) * stride];
        for x in 0..stride {
            let left = if x >= 4 { row[x - 4] } else { 0 };
            raw.push(row[x].wrapping_sub(left));
        }
    }
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let mut c = kind.to_vec();
        c.extend_from_slice(body);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &zlib(&raw));
    chunk(b"IEND", &[]);
    out
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

// ------------------------------------------------------------------ 颜色小工具

pub type Rgb = [f32; 3];

pub fn hex(c: u32) -> Rgb {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
pub fn shade(c: Rgb, k: f32) -> Rgb {
    [c[0] * k, c[1] * k, c[2] * k]
}
/// 分段渐变，`stops` 为 (位置, 颜色)。
pub fn ramp(stops: &[(f32, u32)], t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        if t <= w[1].0 {
            return mix(hex(w[0].1), hex(w[1].1), (t - w[0].0) / (w[1].0 - w[0].0).max(1e-6));
        }
    }
    hex(stops.last().map(|s| s.1).unwrap_or(0))
}
/// 确定性整数噪声 → [0,1)。
pub fn noise(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263) ^ seed.wrapping_mul(2_246_822_519) ^ 0x2545_F491;
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65536.0
}
pub fn px(c: Rgb, a: f32) -> [u8; 4] {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [q(c[0]), q(c[1]), q(c[2]), q(a)]
}

// ------------------------------------------------------------------ 构建器

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    North,
    East,
    South,
    West,
    Up,
    Down,
}

pub const FACES: [Face; 6] = [Face::North, Face::East, Face::South, Face::West, Face::Up, Face::Down];

impl Face {
    pub fn key(self) -> &'static str {
        match self {
            Face::North => "north",
            Face::East => "east",
            Face::South => "south",
            Face::West => "west",
            Face::Up => "up",
            Face::Down => "down",
        }
    }
    pub fn is_side(self) -> bool {
        !matches!(self, Face::Up | Face::Down)
    }
}

/// 画笔拿到的纹素上下文。`(x, y)` 为面内纹素（左上原点），`(w, h)` 为面尺寸，
/// `p` 为该纹素中心在立方体**未旋转**局部空间中的模型坐标（像素），`u`/`v` 为面内 0..1。
#[derive(Debug, Clone, Copy)]
pub struct Texel {
    pub face: Face,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub u: f32,
    pub v: f32,
    pub p: [f32; 3],
    pub seed: u32,
    /// 离面边缘的纹素距离（0 = 最外圈）。
    pub edge: i32,
}

pub type Paint = std::rc::Rc<dyn Fn(&Texel) -> [u8; 4]>;

pub fn paint(f: impl Fn(&Texel) -> [u8; 4] + 'static) -> Paint {
    std::rc::Rc::new(f)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 受光照（不透明 / 镂空 / 半透明由像素 alpha 推导）。
    Lit,
    /// 全亮（按像素 alpha 推导混合）。
    Emissive,
    /// 加色。
    Additive,
}

struct Atlas {
    name: String,
    mode: Mode,
    width: u32,
    rects: Vec<(u32, u32, u32, u32)>,
    shelf_y: u32,
    shelf_h: u32,
    cursor_x: u32,
}

impl Atlas {
    fn alloc(&mut self, w: u32, h: u32) -> (u32, u32) {
        if self.cursor_x + w > self.width {
            self.shelf_y += self.shelf_h;
            self.shelf_h = 0;
            self.cursor_x = 0;
        }
        let at = (self.cursor_x, self.shelf_y);
        self.cursor_x += w;
        self.shelf_h = self.shelf_h.max(h);
        self.rects.push((at.0, at.1, w, h));
        at
    }
    fn height(&self) -> u32 {
        (self.shelf_y + self.shelf_h).max(1).next_power_of_two().max(16)
    }
}

struct CubeReq {
    from: [f32; 3],
    to: [f32; 3],
    origin: [f32; 3],
    rotation: [f32; 3],
    inflate: f32,
    atlas: usize,
    density: f32,
    paint: Paint,
    seed: u32,
    faces: Vec<Face>,
    name: String,
}

struct BoneDef {
    name: String,
    origin: [f32; 3],
    rotation: [f32; 3],
    visible: bool,
    /// 子项：('b', 骨骼) / ('e', 元素) 按加入顺序。
    children: Vec<(char, usize)>,
}

pub struct Locator {
    name: String,
    pos: [f32; 3],
}

pub struct Builder {
    pub name: String,
    uuid_seed: u64,
    counter: u64,
    bones: Vec<BoneDef>,
    cubes: Vec<CubeReq>,
    locators: Vec<Locator>,
    elements_order: Vec<(char, usize)>,
    atlases: Vec<Atlas>,
    anims: Vec<Anim>,
}

fn r3(v: f32) -> f64 {
    ((v as f64) * 1000.0).round() / 1000.0
}
fn arr3(v: [f32; 3]) -> Value {
    json!([r3(v[0]), r3(v[1]), r3(v[2])])
}

/// 关键帧值：数字或受限 Molang 表达式。
#[derive(Debug, Clone)]
pub enum K {
    N(f32),
    E(String),
}

impl From<f32> for K {
    fn from(v: f32) -> K {
        K::N(v)
    }
}
impl From<&str> for K {
    fn from(v: &str) -> K {
        K::E(v.to_string())
    }
}
impl From<String> for K {
    fn from(v: String) -> K {
        K::E(v)
    }
}

fn kv(k: &K) -> Value {
    match k {
        K::N(x) => json!(r3(*x)),
        K::E(s) => json!(s),
    }
}

pub fn v3(x: impl Into<K>, y: impl Into<K>, z: impl Into<K>) -> [K; 3] {
    [x.into(), y.into(), z.into()]
}
pub fn s3(s: f32) -> [K; 3] {
    v3(s, s, s)
}
pub fn z3() -> [K; 3] {
    v3(0.0, 0.0, 0.0)
}

pub struct Anim {
    pub name: String,
    pub looping: &'static str,
    pub length: f32,
    tracks: Vec<Track>,
}

/// (骨骼, 通道, 插值, [(秒, 值)])
type Track = (String, String, String, Vec<(f32, [K; 3])>);
type FaceRect = (Face, u32, u32, u32, u32);

fn neg(k: K) -> K {
    match k {
        K::N(x) => K::N(-x),
        K::E(s) => K::E(format!("-({s})")),
    }
}

impl Anim {
    /// 关键帧按**模型空间**书写（与静态旋转同一约定：Rz·Ry·Rx，+X 旋转使 +Y 倒向 +Z）；
    /// 写入 bbmodel 时换算成 Blockbench 的动画符号（旋转 X/Y 取反、位移 X 取反）。
    pub fn key(&mut self, bone: &str, channel: &str, interp: &str, keys: Vec<(f32, [K; 3])>) -> &mut Self {
        let keys = keys
            .into_iter()
            .map(|(t, [x, y, z])| match channel {
                "rotation" => (t, [neg(x), neg(y), z]),
                "position" => (t, [neg(x), y, z]),
                _ => (t, [x, y, z]),
            })
            .collect();
        self.tracks.push((bone.into(), channel.into(), interp.into(), keys));
        self
    }
    pub fn rot(&mut self, bone: &str, keys: Vec<(f32, [K; 3])>) -> &mut Self {
        self.key(bone, "rotation", "catmullrom", keys)
    }
    pub fn pos(&mut self, bone: &str, keys: Vec<(f32, [K; 3])>) -> &mut Self {
        self.key(bone, "position", "catmullrom", keys)
    }
    pub fn scale(&mut self, bone: &str, keys: Vec<(f32, [K; 3])>) -> &mut Self {
        self.key(bone, "scale", "catmullrom", keys)
    }
    pub fn rot_lin(&mut self, bone: &str, keys: Vec<(f32, [K; 3])>) -> &mut Self {
        self.key(bone, "rotation", "linear", keys)
    }
    pub fn pos_lin(&mut self, bone: &str, keys: Vec<(f32, [K; 3])>) -> &mut Self {
        self.key(bone, "position", "linear", keys)
    }
    /// 材质：颜色乘数（导出到 sidecar）。
    pub fn color(&mut self, bone: &str, keys: Vec<(f32, [f32; 3])>) -> &mut Self {
        let k = keys.into_iter().map(|(t, c)| (t, v3(c[0], c[1], c[2]))).collect();
        self.key(bone, "color", "linear", k)
    }
    /// 材质：透明度乘数（导出到 sidecar）。
    pub fn opacity(&mut self, bone: &str, keys: Vec<(f32, K)>) -> &mut Self {
        let k = keys.into_iter().map(|(t, a)| (t, [a, K::N(0.0), K::N(0.0)])).collect();
        self.key(bone, "opacity", "linear", k)
    }
}

fn is_material(ch: &str) -> bool {
    matches!(ch, "color" | "opacity" | "uv_offset")
}

impl Builder {
    pub fn new(name: &str, uuid_seed: u64) -> Builder {
        let mut b = Builder { name: name.into(), uuid_seed, counter: 0, bones: Vec::new(), cubes: Vec::new(), locators: Vec::new(), elements_order: Vec::new(), atlases: Vec::new(), anims: Vec::new() };
        b.bones.push(BoneDef { name: "root".into(), origin: [0.0; 3], rotation: [0.0; 3], visible: true, children: Vec::new() });
        b
    }

    fn uuid(&mut self) -> String {
        self.counter += 1;
        format!("{:08x}-{:04x}-4{:03x}-8000-{:012x}", (self.uuid_seed >> 16) as u32, self.uuid_seed & 0xFFFF, (self.counter >> 48) & 0xFFF, self.counter & 0xFFFF_FFFF_FFFF)
    }

    /// 新贴图集（宽度固定，高度按排布结果取 2 的幂）。返回贴图槽。
    pub fn atlas(&mut self, name: &str, mode: Mode, width: u32) -> usize {
        self.atlases.push(Atlas { name: name.into(), mode, width, rects: Vec::new(), shelf_y: 0, shelf_h: 0, cursor_x: 0 });
        self.atlases.len() - 1
    }

    pub fn bone_index(&self, name: &str) -> usize {
        self.bones.iter().position(|b| b.name == name).unwrap_or_else(|| panic!("骨骼 {name} 不存在"))
    }

    /// 新骨骼（pivot 与静态旋转，模型像素）。
    pub fn bone(&mut self, name: &str, parent: &str, origin: [f32; 3], rotation: [f32; 3]) -> &mut Self {
        let p = self.bone_index(parent);
        self.bones.push(BoneDef { name: name.into(), origin, rotation, visible: true, children: Vec::new() });
        let i = self.bones.len() - 1;
        self.bones[p].children.push(('b', i));
        self
    }

    pub fn hidden(&mut self, name: &str) -> &mut Self {
        let i = self.bone_index(name);
        self.bones[i].visible = false;
        self
    }

    /// 立方体（6 面全画）。`origin`/`rotation` 为元素自身的旋转中心与角度。
    #[allow(clippy::too_many_arguments)]
    pub fn cube_rot(&mut self, bone: &str, name: &str, from: [f32; 3], to: [f32; 3], origin: [f32; 3], rotation: [f32; 3], atlas: usize, paint: &Paint) -> &mut Self {
        self.cube_full(bone, name, from, to, origin, rotation, 0.0, atlas, 1.0, paint, &FACES)
    }

    pub fn cube(&mut self, bone: &str, name: &str, from: [f32; 3], to: [f32; 3], atlas: usize, paint: &Paint) -> &mut Self {
        self.cube_full(bone, name, from, to, [0.0; 3], [0.0; 3], 0.0, atlas, 1.0, paint, &FACES)
    }

    /// 以中心 + 尺寸给出的立方体。
    pub fn boxc(&mut self, bone: &str, name: &str, c: [f32; 3], size: [f32; 3], atlas: usize, paint: &Paint) -> &mut Self {
        let h = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
        self.cube(bone, name, [c[0] - h[0], c[1] - h[1], c[2] - h[2]], [c[0] + h[0], c[1] + h[1], c[2] + h[2]], atlas, paint)
    }

    /// 绕自身中心旋转的立方体。
    #[allow(clippy::too_many_arguments)]
    pub fn boxr(&mut self, bone: &str, name: &str, c: [f32; 3], size: [f32; 3], rot: [f32; 3], atlas: usize, paint: &Paint) -> &mut Self {
        let h = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
        self.cube_rot(bone, name, [c[0] - h[0], c[1] - h[1], c[2] - h[2]], [c[0] + h[0], c[1] + h[1], c[2] + h[2]], c, rot, atlas, paint)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn cube_full(&mut self, bone: &str, name: &str, from: [f32; 3], to: [f32; 3], origin: [f32; 3], rotation: [f32; 3], inflate: f32, atlas: usize, density: f32, paint: &Paint, faces: &[Face]) -> &mut Self {
        let b = self.bone_index(bone);
        let seed = self.cubes.len() as u32 * 7919 + 13;
        self.cubes.push(CubeReq { from, to, origin, rotation, inflate, atlas, density, paint: paint.clone(), seed, faces: faces.to_vec(), name: name.into() });
        let i = self.cubes.len() - 1;
        self.bones[b].children.push(('e', i));
        self.elements_order.push(('e', i));
        self
    }

    pub fn locator(&mut self, bone: &str, name: &str, pos: [f32; 3]) -> &mut Self {
        let b = self.bone_index(bone);
        self.locators.push(Locator { name: name.into(), pos });
        let i = self.locators.len() - 1;
        self.bones[b].children.push(('l', i));
        self
    }

    pub fn anim(&mut self, name: &str, looping: &'static str, length: f32) -> &mut Anim {
        self.anims.push(Anim { name: name.into(), looping, length, tracks: Vec::new() });
        self.anims.last_mut().unwrap()
    }

    /// 生成 (bbmodel 文本, 材质轨道 sidecar 文本)。材质通道只进 sidecar，bbmodel 保持 Blockbench 原生通道。
    pub fn build(mut self) -> (String, String) {
        // 1. 排布贴图：每个立方体的每个面。
        let mut face_rects: Vec<Vec<FaceRect>> = Vec::new();
        for c in &self.cubes {
            let size = [(c.to[0] - c.from[0]).abs(), (c.to[1] - c.from[1]).abs(), (c.to[2] - c.from[2]).abs()];
            let t = |v: f32| ((v * c.density).round() as u32).max(1);
            let mut rects = Vec::new();
            for &f in &c.faces {
                let (w, h) = match f {
                    Face::North | Face::South => (t(size[0]), t(size[1])),
                    Face::East | Face::West => (t(size[2]), t(size[1])),
                    Face::Up | Face::Down => (t(size[0]), t(size[2])),
                };
                let (x, y) = self.atlases[c.atlas].alloc(w, h);
                rects.push((f, x, y, w, h));
            }
            face_rects.push(rects);
        }
        // 2. 绘制。
        let mut images: Vec<Vec<u8>> = self.atlases.iter().map(|a| vec![0u8; (a.width * a.height() * 4) as usize]).collect();
        for (ci, c) in self.cubes.iter().enumerate() {
            let a = &self.atlases[c.atlas];
            let img = &mut images[c.atlas];
            for &(f, x0, y0, w, h) in &face_rects[ci] {
                for y in 0..h {
                    for x in 0..w {
                        let u = (x as f32 + 0.5) / w as f32;
                        let v = (y as f32 + 0.5) / h as f32;
                        let (lo, hi) = (c.from, c.to);
                        let l = |i: usize, k: f32| lo[i] + (hi[i] - lo[i]) * k;
                        // 从面外看：左上为 (u,v)=(0,0)。
                        let p = match f {
                            Face::North => [l(0, 1.0 - u), l(1, 1.0 - v), lo[2]],
                            Face::South => [l(0, u), l(1, 1.0 - v), hi[2]],
                            Face::East => [hi[0], l(1, 1.0 - v), l(2, 1.0 - u)],
                            Face::West => [lo[0], l(1, 1.0 - v), l(2, u)],
                            Face::Up => [l(0, u), hi[1], l(2, v)],
                            Face::Down => [l(0, u), lo[1], l(2, 1.0 - v)],
                        };
                        let edge = (x as i32).min(y as i32).min(w as i32 - 1 - x as i32).min(h as i32 - 1 - y as i32);
                        let tx = Texel { face: f, x: x as i32, y: y as i32, w: w as i32, h: h as i32, u, v, p, seed: c.seed, edge };
                        let col = (c.paint)(&tx);
                        let i = (((y0 + y) * a.width + x0 + x) * 4) as usize;
                        img[i..i + 4].copy_from_slice(&col);
                    }
                }
            }
        }
        // 3. 元素 JSON。
        let mut elements = Vec::new();
        let el_uuid: Vec<String> = (0..self.cubes.len()).map(|_| self.uuid()).collect();
        for (ci, c) in self.cubes.iter().enumerate() {
            let mut faces = Map::new();
            for &(f, x, y, w, h) in &face_rects[ci] {
                let (x, y, w, h) = (x as f64, y as f64, w as f64, h as f64);
                let uv = match f {
                    Face::Down => json!([x, y + h, x + w, y]),
                    _ => json!([x, y, x + w, y + h]),
                };
                faces.insert(f.key().into(), json!({"uv": uv, "texture": c.atlas}));
            }
            for f in FACES {
                if !c.faces.contains(&f) {
                    faces.insert(f.key().into(), json!({"uv": [0, 0, 0, 0], "texture": null}));
                }
            }
            let id = el_uuid[ci].clone();
            elements.push(json!({
                "name": c.name, "type": "cube", "uuid": id, "box_uv": false, "color": (ci % 8), "visibility": true, "export": true,
                "rescale": false, "locked": false, "inflate": r3(c.inflate), "from": arr3(c.from), "to": arr3(c.to),
                "origin": arr3(c.origin), "rotation": arr3(c.rotation), "autouv": 0, "faces": faces
            }));
        }
        let mut loc_uuid = Vec::new();
        for i in 0..self.locators.len() {
            let id = self.uuid();
            let l = &self.locators[i];
            elements.push(json!({"name": l.name, "type": "locator", "uuid": id, "export": true, "position": arr3(l.pos), "rotation": [0, 0, 0], "ignore_inherited_scale": false}));
            loc_uuid.push(id);
        }
        // 4. 大纲。
        let bone_uuid: Vec<String> = (0..self.bones.len()).map(|_| self.uuid()).collect();
        fn outline(b: usize, bones: &[BoneDef], bu: &[String], eu: &[String], lu: &[String]) -> Value {
            let d = &bones[b];
            let children: Vec<Value> = d
                .children
                .iter()
                .map(|(k, i)| match k {
                    'b' => outline(*i, bones, bu, eu, lu),
                    'e' => json!(eu[*i]),
                    _ => json!(lu[*i]),
                })
                .collect();
            json!({
                "name": d.name, "origin": arr3(d.origin), "rotation": arr3(d.rotation), "color": 0, "uuid": bu[b], "export": true,
                "mirror_uv": false, "isOpen": true, "locked": false, "visibility": d.visible, "autouv": 0, "children": children
            })
        }
        let outliner = vec![outline(0, &self.bones, &bone_uuid, &el_uuid, &loc_uuid)];
        // 5. 贴图。
        let tex_ids: Vec<String> = (0..self.atlases.len()).map(|_| self.uuid()).collect();
        let mut textures = Vec::new();
        for (i, a) in self.atlases.iter().enumerate() {
            let h = a.height();
            let mode = match a.mode {
                Mode::Lit => "default",
                Mode::Emissive => "emissive",
                Mode::Additive => "additive",
            };
            let id = tex_ids[i].clone();
            textures.push(json!({
                "path": "", "name": format!("{}.png", a.name), "folder": "", "namespace": "", "id": i.to_string(), "group": "",
                "width": a.width, "height": h, "uv_width": a.width, "uv_height": h, "particle": false, "use_as_default": false,
                "layers_enabled": false, "sync_to_project": "", "render_mode": mode, "render_sides": "auto",
                "frame_time": 1, "frame_order_type": "loop", "frame_order": "", "frame_interpolate": false,
                "visible": true, "internal": true, "saved": false, "uuid": id, "relative_path": "",
                "source": format!("data:image/png;base64,{}", base64(&png(a.width, h, &images[i])))
            }));
        }
        // 6. 动画（骨骼通道进 bbmodel，材质通道进 sidecar）。
        let mut animations = Vec::new();
        let mut side = Map::new();
        let anims = std::mem::take(&mut self.anims);
        for a in &anims {
            let mut animators: BTreeMap<usize, Vec<Value>> = BTreeMap::new();
            let mut side_bones: Map<String, Value> = Map::new();
            for (bone, ch, interp, keys) in &a.tracks {
                let bi = self.bone_index(bone);
                for (t, v) in keys {
                    if is_material(ch) {
                        let point = match ch.as_str() {
                            "opacity" => json!({"x": kv(&v[0])}),
                            "uv_offset" => json!({"x": kv(&v[0]), "y": kv(&v[1])}),
                            _ => json!({"x": kv(&v[0]), "y": kv(&v[1]), "z": kv(&v[2])}),
                        };
                        side_bones.entry(bone.clone()).or_insert_with(|| json!([])).as_array_mut().unwrap().push(json!({"channel": ch, "time": r3(*t), "interpolation": interp, "data_points": [point]}));
                    } else {
                        let id = self.uuid();
                        animators.entry(bi).or_default().push(json!({
                            "channel": ch, "data_points": [{"x": kv(&v[0]), "y": kv(&v[1]), "z": kv(&v[2])}],
                            "uuid": id, "time": r3(*t), "color": -1, "interpolation": interp
                        }));
                    }
                }
            }
            let mut am = Map::new();
            for (bi, kfs) in animators {
                am.insert(bone_uuid[bi].clone(), json!({"name": self.bones[bi].name, "type": "bone", "keyframes": kfs}));
            }
            let id = self.uuid();
            animations.push(json!({
                "uuid": id, "name": a.name, "loop": a.looping, "override": false, "length": r3(a.length),
                "snapping": 20, "selected": false, "anim_time_update": "", "blend_weight": "", "start_delay": "", "loop_delay": "",
                "animators": am
            }));
            if !side_bones.is_empty() {
                side.insert(a.name.clone(), Value::Object(side_bones));
            }
        }
        let (rw, rh) = self.atlases.first().map(|a| (a.width, a.height())).unwrap_or((16, 16));
        let doc = json!({
            "meta": {"format_version": "4.10", "model_format": "free", "box_uv": false},
            "name": self.name, "model_identifier": self.name, "visible_box": [4, 4, 1],
            "variable_placeholders": "", "variable_placeholder_buttons": [], "timeline_setups": [], "unhandled_root_fields": {},
            "resolution": {"width": rw, "height": rh},
            "elements": elements, "outliner": outliner, "textures": textures, "animations": animations
        });
        let bb = serde_json::to_string(&doc).unwrap() + "\n";
        let sidecar = sidecar_text(&json!({"format": "studio-model/material-tracks", "version": 1, "animations": side}));
        (bb, sidecar)
    }
}

/// sidecar 排版：每个关键帧一行，便于手改与 diff。
fn sidecar_text(v: &Value) -> String {
    let mut s = format!("{{\n  \"format\": {},\n  \"version\": {},\n  \"animations\": {{", v["format"], v["version"]);
    if let Some(anims) = v["animations"].as_object() {
        for (ai, (anim, bones)) in anims.iter().enumerate() {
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
    }
    s + "\n  }\n}\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_and_checksums() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }
}
