//! 原创样例角色生成器（确定性，逐字节可复现）：
//! - `prism_colossus`：分段晶体巨像 Boss，悬浮头颅、断开的晶体臂节与拳、晶腿、环绕晶环、发光晶核；
//! - `hero_*`：四名队员（守卫/治疗/星术/缚灵），同一套人形骨架，各自的装备、配色与法器。
//!
//! 全部只用编译器的已验证子集：cube、骨骼任意静态/动画旋转、cube 旋转仅单轴 ±22.5/±45、
//! 嵌入 PNG（default / emissive），像素贴图逐面手绘规则生成。约定：+Z 为正面，脚底为原点，16 像素 = 1 格。

use serde_json::{json, Map, Value};

type V3 = [f32; 3];
type Rgb = [u8; 3];

#[derive(Clone, Copy, PartialEq)]
pub enum Mat {
    /// 晶体：底色、亮面、暗边。
    Crystal(Rgb, Rgb, Rgb),
    /// 金属甲片。
    Metal(Rgb, Rgb, Rgb),
    /// 布料：底色、滚边。
    Cloth(Rgb, Rgb),
    Leather(Rgb),
    Wood(Rgb),
    Skin(Rgb),
    Hair(Rgb),
    /// 头部：正面（south）画五官，其余面用发色/肤色。
    Face { skin: Rgb, hair: Rgb, eye: Rgb },
    /// 头盔：正面画 T 形目缝。
    Helm(Rgb, Rgb, Rgb),
    /// 自发光（emissive 贴图）。
    Glow(Rgb, Rgb),
}

impl Mat {
    fn emissive(self) -> bool {
        matches!(self, Mat::Glow(..))
    }
}

struct Cube {
    name: String,
    uuid: String,
    bone: usize,
    from: V3,
    to: V3,
    origin: V3,
    rotation: V3,
    mat: Mat,
    seed: u32,
    /// 贴图槽内的岛位置（打包后填）。
    at: (u32, u32),
}

struct Bone {
    name: String,
    uuid: String,
    parent: Option<usize>,
    origin: V3,
    rotation: V3,
}

struct Track {
    bone: usize,
    channel: &'static str,
    keys: Vec<(f32, V3, &'static str)>,
}

struct Anim {
    name: String,
    mode: &'static str,
    length: f32,
    tracks: Vec<Track>,
}

/// Blockbench locator（挂点）：随父骨骼运动，导演层按名字取技能挂点。
struct Locator {
    name: String,
    uuid: String,
    bone: usize,
    position: V3,
}

pub struct Builder {
    name: String,
    n: u64,
    bones: Vec<Bone>,
    cubes: Vec<Cube>,
    anims: Vec<Anim>,
    locators: Vec<Locator>,
}

fn dims(c: &Cube) -> (u32, u32, u32) {
    let d = |k: usize| ((c.to[k] - c.from[k]).abs().ceil() as u32).max(1);
    (d(0), d(1), d(2))
}

fn island(c: &Cube) -> (u32, u32) {
    let (dx, dy, dz) = dims(c);
    (2 * (dx + dz), dz + dy)
}

fn hash(x: u32, y: u32, s: u32) -> u32 {
    let mut h = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263) ^ s.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

fn shade(c: Rgb, d: i32) -> Rgb {
    c.map(|v| (v as i32 + d).clamp(0, 255) as u8)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round().clamp(0.0, 255.0) as u8)
}

struct Canvas {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

impl Canvas {
    fn set(&mut self, x: u32, y: u32, c: Rgb) {
        if x < self.w && y < self.h {
            let i = ((y * self.w + x) * 4) as usize;
            self.px[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
}

/// 面类型：0 north 1 east 2 south 3 west 4 up 5 down（与 bbmodel 面名顺序一致）。
fn paint_face(cv: &mut Canvas, x0: u32, y0: u32, w: u32, h: u32, face: usize, mat: Mat, seed: u32) {
    for j in 0..h {
        for i in 0..w {
            let (x, y) = (x0 + i, y0 + j);
            let edge = i == 0 || j == 0 || i + 1 == w || j + 1 == h;
            let n = hash(x, y, seed);
            let c = match mat {
                Mat::Crystal(base, hi, lo) => {
                    let t = j as f32 / h.max(2) as f32;
                    let mut c = mix(hi, base, (t * 1.4).min(1.0));
                    if (i + j + seed) % 7 == 0 {
                        c = mix(c, hi, 0.65);
                    }
                    if (i + 2 * h - j + seed) % 11 == 0 {
                        c = mix(c, lo, 0.5);
                    }
                    if face == 5 {
                        c = mix(c, lo, 0.45);
                    }
                    if edge {
                        c = lo;
                    } else if j == 1 || i == 1 {
                        c = mix(c, [255, 255, 255], 0.35);
                    }
                    if !edge && n % 41 == 0 {
                        c = [255, 255, 255];
                    }
                    c
                }
                Mat::Metal(base, hi, lo) => {
                    let mut c = mix(hi, base, (j as f32 / h.max(2) as f32 * 1.6).min(1.0));
                    if j % 5 == 4 {
                        c = lo;
                    }
                    if (j % 5 == 1) && (i == 1 || i + 2 == w) {
                        c = [235, 235, 225];
                    }
                    if edge {
                        c = lo;
                    }
                    shade(c, (n % 7) as i32 - 3)
                }
                Mat::Cloth(base, trim) => {
                    let mut c = shade(base, (n % 13) as i32 - 6 + if (i + j) % 2 == 0 { 3 } else { -3 });
                    if face < 4 && j + 2 >= h {
                        c = trim;
                    }
                    if edge && face < 4 && (i == 0 || i + 1 == w) {
                        c = shade(c, -18);
                    }
                    c
                }
                Mat::Leather(base) => {
                    let mut c = shade(base, (n % 11) as i32 - 5);
                    if j % 4 == 0 && (i + j / 4) % 3 != 0 {
                        c = shade(c, -14);
                    }
                    if edge {
                        c = shade(base, -30);
                    }
                    c
                }
                Mat::Wood(base) => {
                    let mut c = shade(base, ((i * 3 + n % 5) % 9) as i32 - 4);
                    if i % 3 == 0 {
                        c = shade(c, -12);
                    }
                    c
                }
                Mat::Skin(base) => shade(base, (n % 7) as i32 - 3),
                Mat::Hair(base) => {
                    let mut c = shade(base, ((i * 5 + j) % 7) as i32 * 3 - 9);
                    if n % 9 == 0 {
                        c = shade(c, 18);
                    }
                    c
                }
                Mat::Face { skin, hair, eye } => {
                    if face == 2 {
                        let fy = j as f32 / h as f32;
                        let fx = i as f32 / w as f32;
                        if fy < 0.25 {
                            shade(hair, ((i + j) % 3) as i32 * 6 - 6)
                        } else if (0.44..0.62).contains(&fy) && ((0.12..0.38).contains(&fx) || (0.62..0.88).contains(&fx)) {
                            let inner = (0.12..0.25).contains(&fx) || (0.75..0.88).contains(&fx);
                            if inner { [245, 245, 245] } else { eye }
                        } else if (0.78..0.88).contains(&fy) && (0.38..0.62).contains(&fx) {
                            shade(skin, -45)
                        } else {
                            shade(skin, (n % 5) as i32 - 2)
                        }
                    } else if face == 5 {
                        shade(skin, -20)
                    } else if face == 4 || j < h * 2 / 3 || face == 0 {
                        shade(hair, ((i * 3 + j) % 7) as i32 * 3 - 9)
                    } else {
                        shade(skin, -8)
                    }
                }
                Mat::Helm(base, hi, slit) => {
                    let mut c = mix(hi, base, (j as f32 / h.max(2) as f32 * 1.5).min(1.0));
                    if face == 2 {
                        let fx = i as f32 / w as f32;
                        let fy = j as f32 / h as f32;
                        if (0.4..0.55).contains(&fy) && (0.12..0.88).contains(&fx) || (0.45..0.55).contains(&fx) && (0.4..0.85).contains(&fy) {
                            c = slit;
                        }
                    }
                    if edge {
                        c = shade(base, -40);
                    }
                    c
                }
                Mat::Glow(core, rim) => {
                    let cx = (i as f32 + 0.5) / w as f32 - 0.5;
                    let cy = (j as f32 + 0.5) / h as f32 - 0.5;
                    let r = (cx * cx + cy * cy).sqrt() * 2.0;
                    let mut c = mix([255, 255, 255], core, (r * 1.6).min(1.0));
                    if r > 0.8 || edge {
                        c = mix(c, rim, 0.6);
                    }
                    if (i + j + seed) % 5 == 0 && !edge {
                        c = mix(c, [255, 255, 255], 0.4);
                    }
                    c
                }
            };
            cv.set(x, y, c);
        }
    }
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for ch in data.chunks(3) {
        let b = [ch[0], *ch.get(1).unwrap_or(&0), *ch.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for k in 0..4 {
            if k <= ch.len() {
                s.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn r4(x: f32) -> Value {
    let v = (x as f64 * 1e4).round() / 1e4;
    if v.fract() == 0.0 { json!(v as i64) } else { json!(v) }
}

fn v3(v: V3) -> Value {
    Value::Array(v.iter().map(|x| r4(*x)).collect())
}

pub struct AnimRef<'a> {
    b: &'a mut Builder,
    i: usize,
}

impl AnimRef<'_> {
    /// 关键帧 `(秒, 值)`，catmullrom 平滑。
    pub fn rot(self, bone: usize, keys: &[(f32, V3)]) -> Self {
        self.track(bone, "rotation", keys, "catmullrom")
    }
    pub fn pos(self, bone: usize, keys: &[(f32, V3)]) -> Self {
        self.track(bone, "position", keys, "catmullrom")
    }
    pub fn scale(self, bone: usize, keys: &[(f32, V3)]) -> Self {
        self.track(bone, "scale", keys, "catmullrom")
    }
    pub fn rot_lin(self, bone: usize, keys: &[(f32, V3)]) -> Self {
        self.track(bone, "rotation", keys, "linear")
    }
    fn track(self, bone: usize, channel: &'static str, keys: &[(f32, V3)], interp: &'static str) -> Self {
        self.b.anims[self.i].tracks.push(Track { bone, channel, keys: keys.iter().map(|(t, v)| (*t, *v, interp)).collect() });
        self
    }
}

impl Builder {
    pub fn new(name: &str) -> Self {
        Self { name: name.into(), n: 0, bones: vec![], cubes: vec![], anims: vec![], locators: vec![] }
    }

    /// 挂点（模型绝对像素坐标），挂在 `bone` 下随动画运动。没有挂点时 `finish()` 输出与旧版逐字节相同。
    pub fn locator(&mut self, bone: usize, name: &str, position: V3) {
        let uuid = self.uuid();
        self.locators.push(Locator { name: name.into(), uuid, bone, position });
    }

    fn uuid(&mut self) -> String {
        self.n += 1;
        let h = hash(self.n as u32, self.name.len() as u32, self.name.bytes().map(u32::from).sum());
        format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}", h, self.n & 0xffff, (h >> 8) & 0xfff, self.n & 0xfff, self.n)
    }

    pub fn bone(&mut self, name: &str, parent: Option<usize>, origin: V3) -> usize {
        self.bone_r(name, parent, origin, [0.0; 3])
    }

    pub fn bone_r(&mut self, name: &str, parent: Option<usize>, origin: V3, rotation: V3) -> usize {
        let uuid = self.uuid();
        self.bones.push(Bone { name: name.into(), uuid, parent, origin, rotation });
        self.bones.len() - 1
    }

    /// cube；`rot` 为单轴旋转（轴, 角度），绕 `origin`（缺省为 cube 中心）。
    pub fn cube(&mut self, bone: usize, name: &str, from: V3, to: V3, mat: Mat) -> usize {
        let origin = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0, (from[2] + to[2]) / 2.0];
        let uuid = self.uuid();
        let seed = self.cubes.len() as u32 * 7 + 3;
        self.cubes.push(Cube { name: name.into(), uuid, bone, from, to, origin, rotation: [0.0; 3], mat, seed, at: (0, 0) });
        self.cubes.len() - 1
    }

    pub fn tilt(&mut self, cube: usize, axis: usize, angle: f32) {
        self.cubes[cube].rotation[axis] = angle;
    }

    /// 左右对称的一对 cube（以 X=0 镜像）。
    pub fn pair(&mut self, bone_l: usize, bone_r: usize, name: &str, from: V3, to: V3, mat: Mat) -> (usize, usize) {
        let a = self.cube(bone_l, &format!("{name}_l"), from, to, mat);
        let b = self.cube(bone_r, &format!("{name}_r"), [-to[0], from[1], from[2]], [-from[0], to[1], to[2]], mat);
        (a, b)
    }

    pub fn anim(&mut self, name: &str, mode: &'static str, length: f32) -> AnimRef<'_> {
        self.anims.push(Anim { name: name.into(), mode, length, tracks: vec![] });
        let i = self.anims.len() - 1;
        AnimRef { b: self, i }
    }

    /// 架子式打包：返回贴图边长（2 的幂，正方形）。
    fn pack(&mut self, emissive: bool) -> u32 {
        let mut idx: Vec<usize> = (0..self.cubes.len()).filter(|&i| self.cubes[i].mat.emissive() == emissive).collect();
        idx.sort_by_key(|&i| std::cmp::Reverse(island(&self.cubes[i]).1));
        for size in [32u32, 64, 128, 256, 512] {
            let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
            let mut ok = true;
            let mut at = Vec::new();
            for &i in &idx {
                let (w, h) = island(&self.cubes[i]);
                if w > size {
                    ok = false;
                    break;
                }
                if x + w > size {
                    x = 0;
                    y += row;
                    row = 0;
                }
                at.push((i, (x, y)));
                x += w;
                row = row.max(h);
            }
            if ok && y + row <= size {
                for (i, p) in at {
                    self.cubes[i].at = p;
                }
                return size;
            }
        }
        panic!("样例贴图超过 512×512");
    }

    fn face_rects(c: &Cube) -> [[u32; 4]; 6] {
        let (dx, dy, dz) = dims(c);
        let (u, v) = c.at;
        [
            [u + dz, v + dz, u + dz + dx, v + dz + dy],                  // north
            [u, v + dz, u + dz, v + dz + dy],                            // east
            [u + 2 * dz + dx, v + dz, u + 2 * dz + 2 * dx, v + dz + dy], // south
            [u + dz + dx, v + dz, u + 2 * dz + dx, v + dz + dy],         // west
            [u + dz, v, u + dz + dx, v + dz],                            // up
            [u + dz + dx, v, u + dz + 2 * dx, v + dz],                   // down
        ]
    }

    fn texture(&self, emissive: bool, size: u32, slot: usize) -> Value {
        let mut cv = Canvas { w: size, h: size, px: vec![0; (size * size * 4) as usize] };
        for c in self.cubes.iter().filter(|c| c.mat.emissive() == emissive) {
            for (fi, r) in Self::face_rects(c).iter().enumerate() {
                paint_face(&mut cv, r[0], r[1], r[2] - r[0], r[3] - r[1], fi, c.mat, c.seed);
            }
        }
        let png = studio_delivery::png::encode_rgba(size, size, &cv.px);
        let name = if emissive { format!("{}_glow.png", self.name) } else { format!("{}.png", self.name) };
        json!({
            "name": name,
            "id": slot.to_string(),
            "uuid": format!("{:08x}-0000-4000-8000-{:012x}", hash(slot as u32, size, 99), slot + 1),
            "width": size, "height": size, "uv_width": size, "uv_height": size,
            "render_mode": if emissive { "emissive" } else { "default" },
            "render_sides": "auto",
            "frame_time": 1, "frame_order_type": "loop", "frame_interpolate": false,
            "internal": true, "visible": true,
            "source": format!("data:image/png;base64,{}", b64(&png)),
        })
    }

    pub fn finish(mut self) -> Value {
        let has_glow = self.cubes.iter().any(|c| c.mat.emissive());
        let opaque = self.pack(false);
        let glow = if has_glow { self.pack(true) } else { 0 };
        let mut textures = vec![self.texture(false, opaque, 0)];
        if has_glow {
            textures.push(self.texture(true, glow, 1));
        }
        let elements: Vec<Value> = self
            .cubes
            .iter()
            .map(|c| {
                let slot = if c.mat.emissive() { 1 } else { 0 };
                let mut faces = Map::new();
                for (fi, r) in Self::face_rects(c).iter().enumerate() {
                    faces.insert(
                        studio_model::model::FACE_NAMES[fi].into(),
                        json!({ "uv": [r[0], r[1], r[2], r[3]], "texture": slot }),
                    );
                }
                json!({
                    "name": c.name, "uuid": c.uuid, "type": "cube", "box_uv": false, "rescale": false,
                    "from": v3(c.from), "to": v3(c.to), "origin": v3(c.origin), "rotation": v3(c.rotation),
                    "inflate": 0, "visibility": true, "faces": faces,
                })
            })
            .chain(self.locators.iter().map(|l| {
                json!({
                    "name": l.name, "uuid": l.uuid, "type": "locator", "position": v3(l.position), "rotation": [0, 0, 0],
                    "ignore_inherited_scale": false, "visibility": true, "locked": false,
                })
            }))
            .collect();
        fn group(b: &Builder, i: usize) -> Value {
            let bone = &b.bones[i];
            let mut children: Vec<Value> = b.cubes.iter().filter(|c| c.bone == i).map(|c| json!(c.uuid)).collect();
            children.extend(b.locators.iter().filter(|l| l.bone == i).map(|l| json!(l.uuid)));
            children.extend((0..b.bones.len()).filter(|&k| b.bones[k].parent == Some(i)).map(|k| group(b, k)));
            json!({
                "name": bone.name, "uuid": bone.uuid, "origin": v3(bone.origin), "rotation": v3(bone.rotation),
                "visibility": true, "export": true, "isOpen": true, "children": children,
            })
        }
        let outliner: Vec<Value> = (0..self.bones.len()).filter(|&i| self.bones[i].parent.is_none()).map(|i| group(&self, i)).collect();
        let mut k = 1000u32;
        let animations: Vec<Value> = self
            .anims
            .iter()
            .map(|a| {
                let mut animators = Map::new();
                for (bi, bone) in self.bones.iter().enumerate() {
                    let mut kfs = Vec::new();
                    for t in a.tracks.iter().filter(|t| t.bone == bi) {
                        for (time, v, interp) in &t.keys {
                            k += 1;
                            kfs.push(json!({
                                "channel": t.channel, "time": r4(*time), "interpolation": interp,
                                "data_points": [{ "x": r4(v[0]), "y": r4(v[1]), "z": r4(v[2]) }],
                                "uuid": format!("{:08x}-0000-4000-8000-{:012x}", hash(k, 1, 7), k),
                            }));
                        }
                    }
                    if !kfs.is_empty() {
                        animators.insert(bone.uuid.clone(), json!({ "name": bone.name, "type": "bone", "keyframes": kfs }));
                    }
                }
                json!({
                    "uuid": format!("{:08x}-0000-4000-8000-{:012x}", hash(a.name.len() as u32, k, 3), k),
                    "name": a.name, "loop": a.mode, "length": r4(a.length), "override": false, "snapping": 20,
                    "animators": animators,
                })
            })
            .collect();
        json!({
            "meta": { "format_version": "4.10", "model_format": "free", "box_uv": false },
            "name": self.name,
            "resolution": { "width": opaque, "height": opaque },
            "elements": elements,
            "outliner": outliner,
            "textures": textures,
            "animations": animations,
        })
    }
}

// ------------------------------------------------------------------ 晶体巨像 Boss

pub fn prism_colossus() -> Value {
    prism_colossus_ex(false)
}

/// `locators = true`：附带导演层通用挂点（交接样例用）；false 与旧样例逐字节相同。
pub fn prism_colossus_ex(locators: bool) -> Value {
    let mut b = Builder::new("prism_colossus");
    let amethyst = Mat::Crystal([150, 92, 214], [226, 190, 255], [58, 28, 96]);
    let deep = Mat::Crystal([96, 58, 168], [176, 130, 236], [36, 16, 70]);
    let ice = Mat::Crystal([96, 196, 228], [214, 250, 255], [24, 70, 110]);
    let core = Mat::Glow([255, 120, 230], [190, 60, 255]);
    let eye = Mat::Glow([120, 255, 250], [40, 170, 220]);

    let root = b.bone("root", None, [0.0, 0.0, 0.0]);
    let hips = b.bone("hips", Some(root), [0.0, 22.0, 0.0]);
    b.cube(hips, "pelvis", [-8.0, 17.0, -5.0], [8.0, 25.0, 5.0], deep);
    b.cube(hips, "belt_gem", [-3.0, 19.0, 5.0], [3.0, 23.0, 6.0], core);
    let torso = b.bone("torso", Some(hips), [0.0, 26.0, 0.0]);
    b.cube(torso, "chest", [-11.0, 27.0, -7.0], [11.0, 46.0, 7.0], amethyst);
    b.cube(torso, "chest_plate", [-8.0, 30.0, 7.0], [8.0, 44.0, 8.0], deep);
    b.cube(torso, "heart_core", [-4.0, 33.0, 8.0], [4.0, 41.0, 9.5], core);
    let s = b.cube(torso, "shoulder_spike_l", [9.0, 44.0, -3.0], [14.0, 55.0, 3.0], ice);
    b.tilt(s, 2, -22.5);
    let s = b.cube(torso, "shoulder_spike_r", [-14.0, 44.0, -3.0], [-9.0, 55.0, 3.0], ice);
    b.tilt(s, 2, 22.5);
    for (i, x) in [-6.0f32, 0.0, 6.0].iter().enumerate() {
        let h = if i == 1 { 14.0 } else { 10.0 };
        let c = b.cube(torso, &format!("back_spine_{i}"), [x - 2.0, 38.0, -11.0], [x + 2.0, 38.0 + h, -7.0], ice);
        b.tilt(c, 0, -22.5);
    }
    let head = b.bone("head", Some(torso), [0.0, 50.0, 0.0]);
    b.cube(head, "skull", [-5.0, 50.0, -5.0], [5.0, 60.0, 5.0], deep);
    b.cube(head, "brow", [-6.0, 57.0, -4.0], [6.0, 59.0, 6.0], amethyst);
    b.cube(head, "eye_slit", [-4.0, 54.0, 5.0], [4.0, 56.0, 6.0], eye);
    b.cube(head, "crown", [-1.5, 60.0, -1.5], [1.5, 68.0, 1.5], ice);
    let c = b.cube(head, "crown_l", [2.0, 59.0, -1.0], [4.0, 65.0, 1.0], ice);
    b.tilt(c, 2, -22.5);
    let c = b.cube(head, "crown_r", [-4.0, 59.0, -1.0], [-2.0, 65.0, 1.0], ice);
    b.tilt(c, 2, 22.5);
    let halo = b.bone("halo", Some(torso), [0.0, 52.0, 0.0]);
    for (i, (x, z)) in [(17.0f32, 0.0f32), (-17.0, 0.0), (0.0, 17.0), (0.0, -17.0)].iter().enumerate() {
        let c = b.cube(halo, &format!("halo_shard_{i}"), [x - 2.0, 48.0, z - 2.0], [x + 2.0, 58.0, z + 2.0], ice);
        b.tilt(c, 1, 45.0);
    }
    let arm_l = b.bone("arm_l", Some(torso), [15.0, 45.0, 0.0]);
    let arm_r = b.bone("arm_r", Some(torso), [-15.0, 45.0, 0.0]);
    b.pair(arm_l, arm_r, "shoulder", [12.0, 39.0, -5.0], [22.0, 50.0, 5.0], amethyst);
    b.pair(arm_l, arm_r, "shoulder_gem", [22.0, 42.0, -2.0], [23.0, 47.0, 2.0], core);
    let fore_l = b.bone("forearm_l", Some(arm_l), [17.0, 35.0, 0.0]);
    let fore_r = b.bone("forearm_r", Some(arm_r), [-17.0, 35.0, 0.0]);
    b.pair(fore_l, fore_r, "forearm", [13.5, 23.0, -4.0], [20.5, 35.0, 4.0], deep);
    b.pair(fore_l, fore_r, "fist", [12.0, 12.0, -6.0], [22.0, 22.0, 6.0], amethyst);
    b.pair(fore_l, fore_r, "knuckle", [13.0, 13.0, 6.0], [21.0, 16.0, 7.0], ice);
    let leg_l = b.bone("leg_l", Some(hips), [6.0, 18.0, 0.0]);
    let leg_r = b.bone("leg_r", Some(hips), [-6.0, 18.0, 0.0]);
    b.pair(leg_l, leg_r, "thigh", [2.5, 9.0, -4.0], [9.5, 17.0, 4.0], deep);
    let shin_l = b.bone("shin_l", Some(leg_l), [6.0, 8.0, 0.0]);
    let shin_r = b.bone("shin_r", Some(leg_r), [-6.0, 8.0, 0.0]);
    b.pair(shin_l, shin_r, "shin", [2.0, 0.0, -5.0], [10.0, 8.0, 6.0], amethyst);
    b.pair(shin_l, shin_r, "toe", [3.0, 0.0, 6.0], [9.0, 3.0, 8.0], ice);

    // 动画（关键帧值按 Blockbench 约定：四肢 +X 前摆，躯干 -X 前倾；Z 正值使 +X 侧向外抬）。
    // 循环片段首尾必须一致（自转取 360° 整数倍），否则客户端插值在回绕时会倒转一下（编译器报 loop_not_seamless）。
    let z = [0.0; 3];
    b.anim("idle", "loop", 2.0)
        .pos(hips, &[(0.0, z), (1.0, [0.0, 1.0, 0.0]), (2.0, z)])
        .rot(torso, &[(0.0, z), (1.0, [3.0, 0.0, 0.0]), (2.0, z)])
        .pos(head, &[(0.0, [0.0, 0.5, 0.0]), (1.0, [0.0, 2.0, 0.0]), (2.0, [0.0, 0.5, 0.0])])
        .rot(arm_l, &[(0.0, [0.0, 0.0, 4.0]), (1.0, [0.0, 0.0, 8.0]), (2.0, [0.0, 0.0, 4.0])])
        .rot(arm_r, &[(0.0, [0.0, 0.0, -4.0]), (1.0, [0.0, 0.0, -8.0]), (2.0, [0.0, 0.0, -4.0])])
        .pos(fore_l, &[(0.0, z), (1.0, [0.0, -1.5, 0.0]), (2.0, z)])
        .pos(fore_r, &[(0.0, z), (1.0, [0.0, -1.5, 0.0]), (2.0, z)])
        .rot(halo, &[(0.0, z), (1.0, [0.0, 14.0, 0.0]), (2.0, z)]);
    b.anim("walk", "loop", 1.2)
        .pos(hips, &[(0.0, z), (0.3, [0.0, 1.5, 0.0]), (0.6, z), (0.9, [0.0, 1.5, 0.0]), (1.2, z)])
        .rot(torso, &[(0.0, [-6.0, 5.0, 0.0]), (0.6, [-6.0, -5.0, 0.0]), (1.2, [-6.0, 5.0, 0.0])])
        .rot(leg_l, &[(0.0, [24.0, 0.0, 0.0]), (0.6, [-24.0, 0.0, 0.0]), (1.2, [24.0, 0.0, 0.0])])
        .rot(leg_r, &[(0.0, [-24.0, 0.0, 0.0]), (0.6, [24.0, 0.0, 0.0]), (1.2, [-24.0, 0.0, 0.0])])
        .rot(shin_l, &[(0.0, z), (0.3, [-20.0, 0.0, 0.0]), (0.6, z), (1.2, z)])
        .rot(shin_r, &[(0.0, z), (0.6, z), (0.9, [-20.0, 0.0, 0.0]), (1.2, z)])
        .rot(arm_l, &[(0.0, [-18.0, 0.0, 6.0]), (0.6, [18.0, 0.0, 6.0]), (1.2, [-18.0, 0.0, 6.0])])
        .rot(arm_r, &[(0.0, [18.0, 0.0, -6.0]), (0.6, [-18.0, 0.0, -6.0]), (1.2, [18.0, 0.0, -6.0])])
        .rot(halo, &[(0.0, [0.0, -8.0, 0.0]), (0.6, [0.0, 8.0, 0.0]), (1.2, [0.0, -8.0, 0.0])]);
    b.anim("cast", "hold", 1.5)
        .rot(torso, &[(0.0, z), (1.0, [12.0, 0.0, 0.0]), (1.5, [10.0, 0.0, 0.0])])
        .rot(head, &[(0.0, z), (1.0, [18.0, 0.0, 0.0]), (1.5, [15.0, 0.0, 0.0])])
        .rot(arm_l, &[(0.0, z), (1.0, [0.0, 0.0, 115.0]), (1.5, [0.0, 0.0, 120.0])])
        .rot(arm_r, &[(0.0, z), (1.0, [0.0, 0.0, -115.0]), (1.5, [0.0, 0.0, -120.0])])
        .pos(fore_l, &[(0.0, z), (1.5, [0.0, -4.0, 0.0])])
        .pos(fore_r, &[(0.0, z), (1.5, [0.0, -4.0, 0.0])])
        .pos(halo, &[(0.0, z), (1.5, [0.0, 10.0, 0.0])])
        .rot_lin(halo, &[(0.0, z), (1.5, [0.0, 270.0, 0.0])])
        .scale(halo, &[(0.0, [1.0, 1.0, 1.0]), (1.5, [1.35, 1.0, 1.35])]);
    b.anim("charge", "loop", 0.6)
        .rot(torso, &[(0.0, [-10.0, 0.0, 0.0]), (0.3, [-12.0, 0.0, 1.5]), (0.6, [-10.0, 0.0, 0.0])])
        .rot(arm_l, &[(0.0, [-40.0, 0.0, 30.0]), (0.15, [-42.0, 0.0, 33.0]), (0.3, [-40.0, 0.0, 30.0]), (0.45, [-42.0, 0.0, 28.0]), (0.6, [-40.0, 0.0, 30.0])])
        .rot(arm_r, &[(0.0, [-40.0, 0.0, -30.0]), (0.15, [-42.0, 0.0, -28.0]), (0.3, [-40.0, 0.0, -30.0]), (0.45, [-42.0, 0.0, -33.0]), (0.6, [-40.0, 0.0, -30.0])])
        .rot_lin(halo, &[(0.0, z), (0.6, [0.0, 360.0, 0.0])])
        .scale(halo, &[(0.0, [1.2, 1.0, 1.2]), (0.3, [1.45, 1.1, 1.45]), (0.6, [1.2, 1.0, 1.2])]);
    b.anim("release", "hold", 0.6)
        .pos(hips, &[(0.0, z), (0.2, [0.0, -3.0, 2.0]), (0.6, [0.0, -2.0, 2.0])])
        .rot(torso, &[(0.0, [8.0, 0.0, 0.0]), (0.2, [-24.0, 0.0, 0.0]), (0.6, [-20.0, 0.0, 0.0])])
        .rot(arm_l, &[(0.0, [0.0, 0.0, 60.0]), (0.2, [95.0, 0.0, 10.0]), (0.6, [80.0, 0.0, 8.0])])
        .rot(arm_r, &[(0.0, [0.0, 0.0, -60.0]), (0.2, [95.0, 0.0, -10.0]), (0.6, [80.0, 0.0, -8.0])])
        .pos(fore_l, &[(0.0, z), (0.2, [0.0, 0.0, 4.0]), (0.6, [0.0, 0.0, 3.0])])
        .pos(fore_r, &[(0.0, z), (0.2, [0.0, 0.0, 4.0]), (0.6, [0.0, 0.0, 3.0])]);
    b.anim("recover", "hold", 0.8)
        .rot(torso, &[(0.0, [-16.0, 0.0, 0.0]), (0.8, [-2.0, 0.0, 0.0])])
        .rot(arm_l, &[(0.0, [60.0, 0.0, 8.0]), (0.8, [0.0, 0.0, 5.0])])
        .rot(arm_r, &[(0.0, [60.0, 0.0, -8.0]), (0.8, [0.0, 0.0, -5.0])]);
    b.anim("stunned", "loop", 0.8)
        .rot(head, &[(0.0, [-10.0, 0.0, 14.0]), (0.4, [-10.0, 0.0, -14.0]), (0.8, [-10.0, 0.0, 14.0])])
        .rot(torso, &[(0.0, [-8.0, 0.0, -5.0]), (0.4, [-8.0, 0.0, 5.0]), (0.8, [-8.0, 0.0, -5.0])])
        .rot(arm_l, &[(0.0, [-10.0, 0.0, -6.0]), (0.4, [-10.0, 0.0, 2.0]), (0.8, [-10.0, 0.0, -6.0])])
        .rot(arm_r, &[(0.0, [-10.0, 0.0, -2.0]), (0.4, [-10.0, 0.0, 6.0]), (0.8, [-10.0, 0.0, -2.0])])
        .pos(fore_l, &[(0.0, [0.0, -3.0, 0.0]), (0.8, [0.0, -3.0, 0.0])])
        .pos(fore_r, &[(0.0, [0.0, -3.0, 0.0]), (0.8, [0.0, -3.0, 0.0])]);
    b.anim("transition", "loop", 1.6)
        .pos(root, &[(0.0, [0.0, 6.0, 0.0]), (0.8, [0.0, 9.0, 0.0]), (1.6, [0.0, 6.0, 0.0])])
        .pos(head, &[(0.0, [0.0, 4.0, 0.0]), (0.8, [0.0, 6.0, 0.0]), (1.6, [0.0, 4.0, 0.0])])
        .rot(arm_l, &[(0.0, [0.0, 0.0, 55.0]), (0.8, [0.0, 0.0, 65.0]), (1.6, [0.0, 0.0, 55.0])])
        .rot(arm_r, &[(0.0, [0.0, 0.0, -55.0]), (0.8, [0.0, 0.0, -65.0]), (1.6, [0.0, 0.0, -55.0])])
        .pos(fore_l, &[(0.0, [-3.0, -4.0, 0.0]), (1.6, [-3.0, -4.0, 0.0])])
        .pos(fore_r, &[(0.0, [3.0, -4.0, 0.0]), (1.6, [3.0, -4.0, 0.0])])
        .rot(leg_l, &[(0.0, [0.0, 0.0, 12.0]), (1.6, [0.0, 0.0, 12.0])])
        .rot(leg_r, &[(0.0, [0.0, 0.0, -12.0]), (1.6, [0.0, 0.0, -12.0])])
        .rot_lin(halo, &[(0.0, z), (1.6, [0.0, 360.0, 0.0])])
        .scale(halo, &[(0.0, [1.6, 1.2, 1.6]), (0.8, [1.8, 1.3, 1.8]), (1.6, [1.6, 1.2, 1.6])]);
    b.anim("death", "hold", 2.0)
        .pos(root, &[(0.0, z), (1.2, [0.0, -6.0, 0.0]), (2.0, [0.0, -8.0, 0.0])])
        .rot(torso, &[(0.0, z), (1.2, [-40.0, 0.0, 6.0]), (2.0, [-55.0, 0.0, 8.0])])
        .pos(head, &[(0.0, z), (0.8, [0.0, 3.0, 4.0]), (2.0, [2.0, -22.0, 18.0])])
        .rot(head, &[(0.0, z), (2.0, [-70.0, 30.0, 25.0])])
        .rot(arm_l, &[(0.0, z), (1.0, [20.0, 0.0, 70.0]), (2.0, [10.0, 0.0, 95.0])])
        .rot(arm_r, &[(0.0, z), (1.0, [20.0, 0.0, -70.0]), (2.0, [10.0, 0.0, -95.0])])
        .pos(fore_l, &[(0.0, z), (2.0, [-6.0, -10.0, 0.0])])
        .pos(fore_r, &[(0.0, z), (2.0, [6.0, -10.0, 0.0])])
        .rot(leg_l, &[(0.0, z), (2.0, [-10.0, 0.0, 20.0])])
        .rot(leg_r, &[(0.0, z), (2.0, [-10.0, 0.0, -20.0])])
        .pos(halo, &[(0.0, z), (2.0, [0.0, -40.0, 0.0])])
        .scale(halo, &[(0.0, [1.0, 1.0, 1.0]), (2.0, [1.6, 0.4, 1.6])]);
    if locators {
        // 拳心、眼缝、胸口晶核、头顶冠尖上方；右手在 -X（模型正面 +Z）。
        b.locator(fore_r, "hand_r", [-17.0, 17.0, 0.0]);
        b.locator(fore_l, "hand_l", [17.0, 17.0, 0.0]);
        b.locator(head, "head", [0.0, 55.0, 0.0]);
        b.locator(head, "eye", [0.0, 55.0, 6.0]);
        b.locator(torso, "chest", [0.0, 37.0, 9.5]);
        b.locator(root, "feet", [0.0, 0.0, 0.0]);
        b.locator(head, "overhead", [0.0, 71.0, 0.0]);
    }
    b.finish()
}

// ------------------------------------------------------------------ 队员

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Guardian,
    Healer,
    Starcaller,
    Binder,
}

impl Role {
    pub const ALL: [Role; 4] = [Role::Guardian, Role::Healer, Role::Starcaller, Role::Binder];
    pub fn id(self) -> &'static str {
        match self {
            Role::Guardian => "hero_guardian",
            Role::Healer => "hero_healer",
            Role::Starcaller => "hero_starcaller",
            Role::Binder => "hero_binder",
        }
    }
}

pub fn hero(role: Role) -> Value {
    hero_ex(role, false)
}

/// `locators = true`：附带导演层通用挂点（交接样例用）；false 与旧样例逐字节相同。
pub fn hero_ex(role: Role, locators: bool) -> Value {
    let mut b = Builder::new(role.id());
    let skin = [226, 176, 138];
    let (body, trim, legs, arm, hair, eye) = match role {
        Role::Guardian => (Mat::Metal([92, 118, 178], [178, 196, 236], [34, 44, 78]), [222, 180, 70], Mat::Metal([70, 86, 128], [140, 156, 196], [30, 36, 60]), Mat::Metal([92, 118, 178], [178, 196, 236], [34, 44, 78]), [96, 64, 40], [40, 70, 140]),
        Role::Healer => (Mat::Cloth([236, 230, 214], [224, 186, 84]), [224, 186, 84], Mat::Cloth([206, 200, 186], [150, 180, 210]), Mat::Cloth([236, 230, 214], [150, 180, 210]), [236, 214, 150], [60, 130, 90]),
        Role::Starcaller => (Mat::Cloth([44, 62, 140], [250, 214, 90]), [250, 214, 90], Mat::Cloth([30, 40, 96], [110, 150, 255]), Mat::Cloth([44, 62, 140], [110, 150, 255]), [210, 220, 240], [90, 160, 255]),
        Role::Binder => (Mat::Leather([74, 116, 58]), [150, 210, 90], Mat::Leather([70, 58, 44]), Mat::Leather([74, 116, 58]), [40, 34, 30], [120, 200, 80]),
    };
    let root = b.bone("root", None, [0.0, 0.0, 0.0]);
    let torso = b.bone("body", Some(root), [0.0, 12.0, 0.0]);
    b.cube(torso, "torso", [-4.0, 12.0, -2.0], [4.0, 24.0, 2.0], body);
    b.cube(torso, "belt", [-4.5, 12.0, -2.5], [4.5, 14.0, 2.5], Mat::Leather(shade(trim, -60)));
    let head = b.bone("head", Some(torso), [0.0, 24.0, 0.0]);
    let face = Mat::Face { skin, hair, eye };
    let arm_r = b.bone("arm_r", Some(torso), [-5.0, 22.0, 0.0]);
    let arm_l = b.bone("arm_l", Some(torso), [5.0, 22.0, 0.0]);
    b.cube(arm_l, "arm_l", [4.0, 12.0, -2.0], [7.0, 24.0, 2.0], arm);
    b.cube(arm_r, "arm_r", [-7.0, 12.0, -2.0], [-4.0, 24.0, 2.0], arm);
    b.cube(arm_l, "hand_l", [4.0, 11.0, -1.5], [7.0, 12.0, 1.5], Mat::Skin(skin));
    b.cube(arm_r, "hand_r", [-7.0, 11.0, -1.5], [-4.0, 12.0, 1.5], Mat::Skin(skin));
    let leg_r = b.bone("leg_r", Some(root), [-2.0, 12.0, 0.0]);
    let leg_l = b.bone("leg_l", Some(root), [2.0, 12.0, 0.0]);
    b.cube(leg_l, "leg_l", [0.1, 0.0, -2.0], [4.0, 12.0, 2.0], legs);
    b.cube(leg_r, "leg_r", [-4.0, 0.0, -2.0], [-0.1, 12.0, 2.0], legs);
    b.cube(leg_l, "boot_l", [-0.0, 0.0, -2.5], [4.5, 3.0, 2.8], Mat::Leather([60, 44, 34]));
    b.cube(leg_r, "boot_r", [-4.5, 0.0, -2.5], [0.0, 3.0, 2.8], Mat::Leather([60, 44, 34]));
    let cape = b.bone("cape", Some(torso), [0.0, 24.0, -2.5]);
    let cape_mat = match role {
        Role::Guardian => Mat::Cloth([170, 40, 48], [222, 180, 70]),
        Role::Healer => Mat::Cloth([150, 180, 210], [236, 230, 214]),
        Role::Starcaller => Mat::Cloth([26, 30, 70], [250, 214, 90]),
        Role::Binder => Mat::Cloth([56, 84, 44], [150, 210, 90]),
    };
    b.cube(cape, "cape", [-4.5, 5.0, -3.5], [4.5, 24.0, -2.5], cape_mat);
    let focus = b.bone("focus", Some(torso), [0.0, 30.0, 0.0]);
    match role {
        Role::Guardian => {
            b.cube(head, "helm", [-4.5, 24.0, -4.5], [4.5, 33.0, 4.5], Mat::Helm([92, 118, 178], [200, 214, 244], [18, 20, 30]));
            b.cube(head, "plume", [-1.0, 33.0, -4.0], [1.0, 36.0, 4.0], Mat::Cloth([200, 44, 52], [140, 20, 30]));
            b.cube(head, "plume_tail", [-1.0, 30.0, -6.0], [1.0, 35.0, -4.0], Mat::Cloth([200, 44, 52], [140, 20, 30]));
            b.pair(arm_l, arm_r, "pauldron", [3.5, 21.0, -3.0], [8.0, 25.0, 3.0], Mat::Metal([210, 170, 70], [250, 226, 140], [110, 80, 24]));
            b.cube(arm_l, "shield", [7.0, 7.0, -5.5], [8.5, 23.0, 5.5], Mat::Metal([60, 84, 150], [222, 180, 70], [28, 34, 64]));
            b.cube(arm_l, "shield_boss", [8.5, 12.0, -1.5], [9.5, 18.0, 1.5], Mat::Metal([222, 180, 70], [255, 236, 160], [120, 84, 20]));
            b.cube(arm_r, "sword_grip", [-6.0, 9.0, -0.5], [-5.0, 13.0, 0.5], Mat::Leather([80, 50, 30]));
            b.cube(arm_r, "sword_guard", [-7.5, 9.0, -2.5], [-3.5, 10.0, 2.5], Mat::Metal([222, 180, 70], [255, 236, 160], [120, 84, 20]));
            b.cube(arm_r, "sword_blade", [-6.25, 9.0, 2.5], [-4.75, 10.0, 16.0], Mat::Metal([206, 220, 236], [255, 255, 255], [96, 110, 130]));
            b.cube(focus, "aegis_rune", [-1.5, 36.0, -1.5], [1.5, 37.0, 1.5], Mat::Glow([255, 220, 120], [230, 160, 40]));
        }
        Role::Healer => {
            b.cube(head, "head", [-4.0, 24.0, -4.0], [4.0, 32.0, 4.0], face);
            b.cube(head, "hood", [-4.5, 26.0, -4.6], [4.5, 33.0, -2.0], Mat::Cloth([236, 230, 214], [224, 186, 84]));
            b.cube(head, "hood_top", [-4.5, 32.0, -4.5], [4.5, 33.0, 3.5], Mat::Cloth([236, 230, 214], [224, 186, 84]));
            b.cube(torso, "robe_skirt", [-4.5, 5.0, -2.6], [4.5, 12.0, 2.6], Mat::Cloth([236, 230, 214], [224, 186, 84]));
            b.cube(arm_r, "staff", [-6.0, 2.0, 3.0], [-5.0, 30.0, 4.0], Mat::Wood([150, 104, 60]));
            b.cube(arm_r, "staff_crystal", [-7.0, 30.0, 2.0], [-4.0, 34.0, 5.0], Mat::Glow([255, 240, 150], [240, 190, 70]));
            for (i, (x, zz)) in [(5.5f32, 0.0f32), (-5.5, 0.0), (0.0, 5.5), (0.0, -5.5)].iter().enumerate() {
                let c = b.cube(focus, &format!("halo_{i}"), [x - 1.0, 35.5, zz - 1.0], [x + 1.0, 36.5, zz + 1.0], Mat::Glow([255, 250, 200], [240, 200, 90]));
                b.tilt(c, 1, 45.0);
            }
        }
        Role::Starcaller => {
            b.cube(head, "head", [-4.0, 24.0, -4.0], [4.0, 32.0, 4.0], face);
            b.cube(head, "hat_brim", [-6.0, 31.0, -6.0], [6.0, 32.0, 6.0], Mat::Cloth([30, 40, 96], [250, 214, 90]));
            b.cube(head, "hat_mid", [-3.5, 32.0, -3.5], [3.5, 36.0, 3.5], Mat::Cloth([44, 62, 140], [250, 214, 90]));
            let tip = b.cube(head, "hat_tip", [-1.5, 35.0, -2.5], [1.5, 40.0, 0.5], Mat::Cloth([44, 62, 140], [250, 214, 90]));
            b.tilt(tip, 0, -22.5);
            b.cube(torso, "robe_skirt", [-4.5, 5.0, -2.6], [4.5, 12.0, 2.6], Mat::Cloth([30, 40, 96], [110, 150, 255]));
            b.cube(focus, "star_orb", [9.0, 30.0, -1.0], [13.0, 34.0, 3.0], Mat::Glow([150, 210, 255], [70, 110, 255]));
            let s = b.cube(focus, "star_spark", [10.0, 29.0, 0.0], [12.0, 35.0, 2.0], Mat::Glow([255, 255, 220], [150, 210, 255]));
            b.tilt(s, 2, 45.0);
        }
        Role::Binder => {
            b.cube(head, "head", [-4.0, 24.0, -4.0], [4.0, 32.0, 4.0], face);
            b.cube(head, "hood", [-4.6, 25.0, -4.6], [4.6, 33.0, -1.0], Mat::Leather([56, 84, 44]));
            b.cube(head, "hood_top", [-4.6, 32.0, -4.6], [4.6, 33.2, 3.0], Mat::Leather([56, 84, 44]));
            b.pair(arm_l, arm_r, "gauntlet", [3.6, 11.0, -2.4], [7.4, 16.0, 2.4], Mat::Metal([90, 96, 104], [170, 176, 186], [40, 42, 48]));
            b.cube(arm_l, "chain", [6.5, 4.0, -0.5], [7.5, 11.0, 0.5], Mat::Metal([150, 156, 166], [220, 224, 230], [60, 62, 70]));
            for (i, y) in [33.0f32, 36.5].iter().enumerate() {
                let c = b.cube(focus, &format!("rune_{i}"), [-7.5, *y, 3.0], [-4.5, y + 3.0, 4.0], Mat::Glow([170, 255, 120], [60, 180, 60]));
                b.tilt(c, 2, if i == 0 { 22.5 } else { -22.5 });
            }
        }
    }

    let z = [0.0; 3];
    b.anim("idle", "loop", 2.0)
        .pos(torso, &[(0.0, z), (1.0, [0.0, -0.4, 0.0]), (2.0, z)])
        .rot(head, &[(0.0, z), (1.0, [3.0, 4.0, 0.0]), (2.0, z)])
        .rot(arm_l, &[(0.0, [0.0, 0.0, 3.0]), (1.0, [3.0, 0.0, 5.0]), (2.0, [0.0, 0.0, 3.0])])
        .rot(arm_r, &[(0.0, [8.0, 0.0, -3.0]), (1.0, [5.0, 0.0, -5.0]), (2.0, [8.0, 0.0, -3.0])])
        .rot(cape, &[(0.0, [-4.0, 0.0, 0.0]), (1.0, [-8.0, 0.0, 0.0]), (2.0, [-4.0, 0.0, 0.0])])
        .pos(focus, &[(0.0, z), (1.0, [0.0, 1.0, 0.0]), (2.0, z)])
        .rot_lin(focus, &[(0.0, z), (2.0, [0.0, 360.0, 0.0])]);
    b.anim("walk", "loop", 0.8)
        .pos(torso, &[(0.0, z), (0.2, [0.0, 0.6, 0.0]), (0.4, z), (0.6, [0.0, 0.6, 0.0]), (0.8, z)])
        .rot(leg_l, &[(0.0, [30.0, 0.0, 0.0]), (0.4, [-30.0, 0.0, 0.0]), (0.8, [30.0, 0.0, 0.0])])
        .rot(leg_r, &[(0.0, [-30.0, 0.0, 0.0]), (0.4, [30.0, 0.0, 0.0]), (0.8, [-30.0, 0.0, 0.0])])
        .rot(arm_l, &[(0.0, [-26.0, 0.0, 3.0]), (0.4, [26.0, 0.0, 3.0]), (0.8, [-26.0, 0.0, 3.0])])
        .rot(arm_r, &[(0.0, [26.0, 0.0, -3.0]), (0.4, [-26.0, 0.0, -3.0]), (0.8, [26.0, 0.0, -3.0])])
        .rot(cape, &[(0.0, [-18.0, 0.0, 0.0]), (0.4, [-24.0, 0.0, 0.0]), (0.8, [-18.0, 0.0, 0.0])])
        .rot(focus, &[(0.0, [0.0, -10.0, 0.0]), (0.4, [0.0, 10.0, 0.0]), (0.8, [0.0, -10.0, 0.0])]);
    b.anim("cast", "hold", 1.2)
        .rot(torso, &[(0.0, z), (1.2, [6.0, 0.0, 0.0])])
        .rot(head, &[(0.0, z), (1.2, [10.0, 0.0, 0.0])])
        .rot(arm_r, &[(0.0, z), (0.8, [150.0, 0.0, -10.0]), (1.2, [160.0, 0.0, -12.0])])
        .rot(arm_l, &[(0.0, z), (0.8, [70.0, 0.0, 20.0]), (1.2, [80.0, 0.0, 24.0])])
        .pos(focus, &[(0.0, z), (1.2, [0.0, 6.0, 2.0])])
        .rot_lin(focus, &[(0.0, z), (1.2, [0.0, 360.0, 0.0])])
        .scale(focus, &[(0.0, [1.0, 1.0, 1.0]), (1.2, [1.4, 1.4, 1.4])]);
    b.anim("charge", "loop", 0.6)
        .rot(torso, &[(0.0, [-6.0, 0.0, 0.0]), (0.3, [-7.0, 0.0, 1.0]), (0.6, [-6.0, 0.0, 0.0])])
        .rot(arm_r, &[(0.0, [90.0, 0.0, -6.0]), (0.15, [93.0, 0.0, -8.0]), (0.3, [90.0, 0.0, -6.0]), (0.45, [87.0, 0.0, -4.0]), (0.6, [90.0, 0.0, -6.0])])
        .rot(arm_l, &[(0.0, [90.0, 0.0, 6.0]), (0.15, [87.0, 0.0, 4.0]), (0.3, [90.0, 0.0, 6.0]), (0.45, [93.0, 0.0, 8.0]), (0.6, [90.0, 0.0, 6.0])])
        .pos(focus, &[(0.0, [0.0, 2.0, 5.0]), (0.6, [0.0, 2.0, 5.0])])
        .rot_lin(focus, &[(0.0, z), (0.6, [0.0, 360.0, 0.0])])
        .scale(focus, &[(0.0, [1.2, 1.2, 1.2]), (0.3, [1.6, 1.6, 1.6]), (0.6, [1.2, 1.2, 1.2])]);
    b.anim("release", "hold", 0.5)
        .rot(torso, &[(0.0, [6.0, 0.0, 0.0]), (0.15, [-14.0, 0.0, 0.0]), (0.5, [-10.0, 0.0, 0.0])])
        .rot(arm_r, &[(0.0, [150.0, 0.0, -10.0]), (0.15, [70.0, 0.0, -4.0]), (0.5, [60.0, 0.0, -4.0])])
        .rot(arm_l, &[(0.0, [40.0, 0.0, 10.0]), (0.15, [80.0, 0.0, 6.0]), (0.5, [70.0, 0.0, 6.0])])
        .pos(focus, &[(0.0, [0.0, 6.0, 2.0]), (0.15, [0.0, 2.0, 10.0]), (0.5, [0.0, 1.0, 6.0])]);
    b.anim("recover", "hold", 0.6)
        .rot(torso, &[(0.0, [-8.0, 0.0, 0.0]), (0.6, z)])
        .rot(arm_r, &[(0.0, [50.0, 0.0, -4.0]), (0.6, [8.0, 0.0, -3.0])])
        .rot(arm_l, &[(0.0, [50.0, 0.0, 4.0]), (0.6, [0.0, 0.0, 3.0])]);
    b.anim("stunned", "loop", 0.8)
        .rot(head, &[(0.0, [-12.0, 0.0, 12.0]), (0.4, [-12.0, 0.0, -12.0]), (0.8, [-12.0, 0.0, 12.0])])
        .rot(torso, &[(0.0, [-6.0, 0.0, -4.0]), (0.4, [-6.0, 0.0, 4.0]), (0.8, [-6.0, 0.0, -4.0])])
        .rot(arm_l, &[(0.0, [-6.0, 0.0, 8.0]), (0.8, [-6.0, 0.0, 8.0])])
        .rot(arm_r, &[(0.0, [-6.0, 0.0, -8.0]), (0.8, [-6.0, 0.0, -8.0])]);
    b.anim("transition", "loop", 1.0)
        .pos(root, &[(0.0, z), (0.5, [0.0, 2.0, 0.0]), (1.0, z)])
        .rot(arm_l, &[(0.0, [0.0, 0.0, 40.0]), (1.0, [0.0, 0.0, 40.0])])
        .rot(arm_r, &[(0.0, [0.0, 0.0, -40.0]), (1.0, [0.0, 0.0, -40.0])]);
    b.anim("death", "hold", 1.4)
        .rot(root, &[(0.0, z), (0.6, [30.0, 0.0, 0.0]), (1.1, [88.0, 0.0, 0.0]), (1.4, [84.0, 0.0, 0.0])])
        .pos(root, &[(0.0, z), (1.1, [0.0, 1.5, 0.0]), (1.4, [0.0, 1.0, 0.0])])
        .rot(head, &[(0.0, z), (1.4, [20.0, 25.0, 0.0])])
        .rot(arm_l, &[(0.0, z), (1.4, [-20.0, 0.0, 60.0])])
        .rot(arm_r, &[(0.0, z), (1.4, [-20.0, 0.0, -60.0])])
        .pos(focus, &[(0.0, z), (1.4, [0.0, -24.0, -8.0])])
        .scale(focus, &[(0.0, [1.0, 1.0, 1.0]), (1.4, [0.3, 0.3, 0.3])]);
    if locators {
        let top = match role {
            Role::Starcaller => 42.0,
            _ => 38.0,
        };
        b.locator(arm_r, "hand_r", [-5.5, 11.0, 0.0]);
        b.locator(arm_l, "hand_l", [5.5, 11.0, 0.0]);
        b.locator(head, "head", [0.0, 28.5, 0.0]);
        b.locator(head, "eye", [0.0, 28.5, 4.5]);
        b.locator(torso, "chest", [0.0, 19.0, 2.5]);
        b.locator(root, "feet", [0.0, 0.0, 0.0]);
        b.locator(head, "overhead", [0.0, top, 0.0]);
    }
    b.finish()
}

/// 全部样例：(文件名, bbmodel JSON)。
// ------------------------------------------------------------------ 召唤物（交接样例）
//
// 两种召唤物都把飞行高度烘进模型（导演 hover = 0），这样导演与 Paper 的离地高度来自同一份数据。
// 部件少（4 个 + 名牌），同时多只在场也不挤占预算。退场 = `death`（坠落、收拢、缩小，停在末帧）；
// `spawn` 只有导演层能播（Paper 没有出生动作），交接报告里列为 director-only。

/// 流明精灵（小队缚灵师的召唤物）：发光灯芯躯干、晶帽、两片晶翼、环绕光点。
pub fn lumen_sprite() -> Value {
    let mut b = Builder::new("lumen_sprite");
    let shell = Mat::Crystal([236, 214, 140], [255, 246, 200], [140, 104, 40]);
    let wing = Mat::Crystal([176, 226, 255], [236, 250, 255], [70, 130, 190]);
    let core = Mat::Glow([255, 244, 170], [255, 186, 80]);
    let mote = Mat::Glow([255, 255, 220], [150, 230, 255]);

    let root = b.bone("root", None, [0.0, 0.0, 0.0]);
    let body = b.bone("body", Some(root), [0.0, 20.0, 0.0]);
    b.cube(body, "core", [-2.0, 18.0, -2.0], [2.0, 22.0, 2.0], core);
    b.cube(body, "cap", [-2.5, 22.0, -2.5], [2.5, 23.5, 2.5], shell);
    let c = b.cube(body, "crown", [-1.0, 23.5, -1.0], [1.0, 26.0, 1.0], shell);
    b.tilt(c, 1, 45.0);
    let c = b.cube(body, "tail", [-1.0, 14.5, -1.0], [1.0, 18.0, 1.0], shell);
    b.tilt(c, 1, 45.0);
    b.cube(body, "eye_l", [0.5, 20.0, 2.0], [1.5, 21.0, 2.5], Mat::Leather([40, 30, 64]));
    b.cube(body, "eye_r", [-1.5, 20.0, 2.0], [-0.5, 21.0, 2.5], Mat::Leather([40, 30, 64]));
    let wing_l = b.bone("wing_l", Some(body), [2.0, 21.0, 0.0]);
    let wing_r = b.bone("wing_r", Some(body), [-2.0, 21.0, 0.0]);
    b.pair(wing_l, wing_r, "wing", [2.0, 19.0, -0.5], [8.0, 25.0, 0.5], wing);
    b.pair(wing_l, wing_r, "wing_tip", [7.5, 23.5, -0.75], [9.0, 25.5, 0.75], mote);
    let halo = b.bone("halo", Some(body), [0.0, 20.0, 0.0]);
    for (i, (x, zz)) in [(6.0f32, 0.0f32), (-6.0, 0.0), (0.0, 6.0), (0.0, -6.0)].iter().enumerate() {
        let c = b.cube(halo, &format!("mote_{i}"), [x - 0.75, 19.25, zz - 0.75], [x + 0.75, 20.75, zz + 0.75], mote);
        b.tilt(c, 1, 45.0);
    }

    let z = [0.0; 3];
    let flap = |a: f32| [(0.0, [0.0, 0.0, -a]), (0.25, [0.0, 0.0, a]), (0.5, [0.0, 0.0, -a]), (0.75, [0.0, 0.0, a]), (1.0, [0.0, 0.0, -a])];
    let mirror = |k: [(f32, V3); 5]| k.map(|(t, v)| (t, [v[0], -v[1], -v[2]]));
    let fast = |k: [(f32, V3); 5]| k.map(|(t, v)| (t * 0.5, v));
    b.anim("idle", "loop", 1.0)
        .pos(body, &[(0.0, z), (0.5, [0.0, 1.5, 0.0]), (1.0, z)])
        .rot(wing_l, &flap(25.0))
        .rot(wing_r, &mirror(flap(25.0)))
        .rot_lin(halo, &[(0.0, z), (1.0, [0.0, 360.0, 0.0])]);
    b.anim("walk", "loop", 0.5)
        .rot(body, &[(0.0, [-18.0, 0.0, 0.0]), (0.25, [-22.0, 0.0, 0.0]), (0.5, [-18.0, 0.0, 0.0])])
        .pos(body, &[(0.0, [0.0, 1.0, 0.0]), (0.25, [0.0, 2.0, 0.0]), (0.5, [0.0, 1.0, 0.0])])
        .rot(wing_l, &fast(flap(35.0)))
        .rot(wing_r, &mirror(fast(flap(35.0))))
        .rot_lin(halo, &[(0.0, z), (0.5, [0.0, 360.0, 0.0])]);
    b.anim("cast", "hold", 0.8)
        .pos(body, &[(0.0, z), (0.8, [0.0, 3.0, 0.0])])
        .rot(wing_l, &[(0.0, z), (0.8, [0.0, 0.0, -50.0])])
        .rot(wing_r, &[(0.0, z), (0.8, [0.0, 0.0, 50.0])])
        .rot_lin(halo, &[(0.0, z), (0.8, [0.0, 360.0, 0.0])])
        .scale(halo, &[(0.0, [1.0, 1.0, 1.0]), (0.8, [1.6, 1.6, 1.6])]);
    b.anim("release", "hold", 0.4)
        .pos(body, &[(0.0, [0.0, 3.0, 0.0]), (0.1, [0.0, 1.0, 4.0]), (0.4, [0.0, 1.0, 2.0])])
        .scale(body, &[(0.0, [1.0, 1.0, 1.0]), (0.1, [1.3, 1.3, 1.3]), (0.4, [1.0, 1.0, 1.0])])
        .scale(halo, &[(0.0, [1.6, 1.6, 1.6]), (0.1, [2.0, 0.6, 2.0]), (0.4, [1.0, 1.0, 1.0])]);
    b.anim("recover", "hold", 0.5).pos(body, &[(0.0, [0.0, 1.0, 2.0]), (0.5, z)]);
    b.anim("stunned", "loop", 0.6)
        .rot(body, &[(0.0, [0.0, 0.0, -20.0]), (0.3, [0.0, 0.0, 20.0]), (0.6, [0.0, 0.0, -20.0])])
        .pos(body, &[(0.0, [0.0, -3.0, 0.0]), (0.6, [0.0, -3.0, 0.0])])
        .rot(wing_l, &[(0.0, [0.0, 0.0, 40.0]), (0.6, [0.0, 0.0, 40.0])])
        .rot(wing_r, &[(0.0, [0.0, 0.0, -40.0]), (0.6, [0.0, 0.0, -40.0])]);
    b.anim("death", "hold", 1.0)
        .pos(root, &[(0.0, z), (0.6, [0.0, -12.0, 0.0]), (1.0, [0.0, -16.0, 0.0])])
        .rot(body, &[(0.0, z), (1.0, [60.0, 0.0, 90.0])])
        .scale(body, &[(0.0, [1.0, 1.0, 1.0]), (1.0, [0.2, 0.2, 0.2])])
        .rot(wing_l, &[(0.0, z), (0.4, [0.0, 0.0, 60.0]), (1.0, [0.0, 0.0, 80.0])])
        .rot(wing_r, &[(0.0, z), (0.4, [0.0, 0.0, -60.0]), (1.0, [0.0, 0.0, -80.0])])
        .scale(halo, &[(0.0, [1.0, 1.0, 1.0]), (0.5, [2.2, 0.3, 2.2]), (1.0, [0.05, 0.05, 0.05])]);
    b.anim("spawn", "hold", 0.6)
        .pos(root, &[(0.0, [0.0, -12.0, 0.0]), (0.6, z)])
        .scale(body, &[(0.0, [0.2, 0.2, 0.2]), (0.6, [1.0, 1.0, 1.0])])
        .rot_lin(halo, &[(0.0, z), (0.6, [0.0, 360.0, 0.0])])
        .scale(halo, &[(0.0, [2.5, 0.3, 2.5]), (0.6, [1.0, 1.0, 1.0])]);
    // 右手 = 右翼尖（-X），左手 = 左翼尖；胸口 = 灯芯；脚 = 地面投影点。
    b.locator(wing_r, "hand_r", [-8.25, 24.5, 0.0]);
    b.locator(wing_l, "hand_l", [8.25, 24.5, 0.0]);
    b.locator(body, "head", [0.0, 23.5, 0.0]);
    b.locator(body, "eye", [0.0, 20.5, 2.5]);
    b.locator(body, "chest", [0.0, 20.0, 0.0]);
    b.locator(root, "feet", [0.0, 0.0, 0.0]);
    b.locator(body, "overhead", [0.0, 29.0, 0.0]);
    b.finish()
}

/// 碎晶游魂（Boss 二阶段召唤物）：洋红心核、上下晶刺与侧鳍、三枚环绕碎晶、前伸的晶鞭（两节）。
pub fn shard_wisp() -> Value {
    let mut b = Builder::new("shard_wisp");
    let ice = Mat::Crystal([96, 196, 228], [214, 250, 255], [24, 70, 110]);
    let amethyst = Mat::Crystal([150, 92, 214], [226, 190, 255], [58, 28, 96]);
    let heart = Mat::Glow([255, 120, 230], [190, 60, 255]);
    let eye = Mat::Glow([120, 255, 250], [40, 170, 220]);

    let root = b.bone("root", None, [0.0, 0.0, 0.0]);
    let core = b.bone("core", Some(root), [0.0, 24.0, 0.0]);
    b.cube(core, "heart", [-2.5, 21.5, -2.5], [2.5, 26.5, 2.5], heart);
    let c = b.cube(core, "spike_top", [-1.5, 26.5, -1.5], [1.5, 33.0, 1.5], ice);
    b.tilt(c, 1, 45.0);
    let c = b.cube(core, "spike_bottom", [-1.25, 15.0, -1.25], [1.25, 21.5, 1.25], ice);
    b.tilt(c, 1, 45.0);
    let (fl, fr) = b.pair(core, core, "fin", [2.5, 22.0, -1.0], [6.0, 28.0, 1.0], amethyst);
    b.tilt(fl, 2, -22.5);
    b.tilt(fr, 2, 22.5);
    b.cube(core, "eye", [-1.5, 24.0, 2.5], [1.5, 25.0, 3.25], eye);
    let shards = b.bone("shards", Some(core), [0.0, 24.0, 0.0]);
    for (i, (x, zz)) in [(8.0f32, 0.0f32), (-4.0, 6.93), (-4.0, -6.93)].iter().enumerate() {
        let c = b.cube(shards, &format!("shard_{i}"), [x - 1.0, 21.5, zz - 1.0], [x + 1.0, 26.5, zz + 1.0], if i == 0 { amethyst } else { ice });
        b.tilt(c, 1, 45.0);
    }
    let lash = b.bone("lash", Some(core), [0.0, 23.0, 2.5]);
    b.cube(lash, "lash", [-0.75, 22.25, 2.5], [0.75, 23.75, 9.0], amethyst);
    let tip = b.bone("lash_tip", Some(lash), [0.0, 23.0, 9.0]);
    b.cube(tip, "lash_tip", [-1.25, 21.75, 9.0], [1.25, 24.25, 12.5], heart);

    let z = [0.0; 3];
    b.anim("idle", "loop", 1.6)
        .pos(core, &[(0.0, z), (0.8, [0.0, 1.5, 0.0]), (1.6, z)])
        .rot_lin(shards, &[(0.0, z), (1.6, [0.0, 360.0, 0.0])])
        .rot(lash, &[(0.0, [10.0, -12.0, 0.0]), (0.8, [14.0, 12.0, 0.0]), (1.6, [10.0, -12.0, 0.0])])
        .rot(tip, &[(0.0, [0.0, 15.0, 0.0]), (0.8, [0.0, -15.0, 0.0]), (1.6, [0.0, 15.0, 0.0])]);
    b.anim("walk", "loop", 0.8)
        .rot(core, &[(0.0, [-15.0, 0.0, 0.0]), (0.4, [-18.0, 0.0, 0.0]), (0.8, [-15.0, 0.0, 0.0])])
        .pos(core, &[(0.0, [0.0, 1.0, 0.0]), (0.4, [0.0, 2.0, 0.0]), (0.8, [0.0, 1.0, 0.0])])
        .rot_lin(shards, &[(0.0, z), (0.8, [0.0, 360.0, 0.0])])
        .rot(lash, &[(0.0, [30.0, 0.0, 0.0]), (0.4, [36.0, 0.0, 0.0]), (0.8, [30.0, 0.0, 0.0])]);
    b.anim("cast", "hold", 1.0)
        .pos(core, &[(0.0, z), (1.0, [0.0, 3.0, 0.0])])
        .rot(lash, &[(0.0, z), (1.0, [-70.0, 0.0, 0.0])])
        .rot(tip, &[(0.0, z), (1.0, [-60.0, 0.0, 0.0])])
        .rot_lin(shards, &[(0.0, z), (1.0, [0.0, 360.0, 0.0])])
        .scale(shards, &[(0.0, [1.0, 1.0, 1.0]), (1.0, [1.5, 1.0, 1.5])]);
    b.anim("release", "hold", 0.5)
        .rot(lash, &[(0.0, [-70.0, 0.0, 0.0]), (0.1, [40.0, 0.0, 0.0]), (0.5, [25.0, 0.0, 0.0])])
        .rot(tip, &[(0.0, [-60.0, 0.0, 0.0]), (0.1, [30.0, 0.0, 0.0]), (0.5, [10.0, 0.0, 0.0])])
        .pos(core, &[(0.0, [0.0, 3.0, 0.0]), (0.1, [0.0, 0.0, 3.0]), (0.5, [0.0, 1.0, 1.0])])
        .scale(shards, &[(0.0, [1.5, 1.0, 1.5]), (0.1, [1.8, 1.2, 1.8]), (0.5, [1.0, 1.0, 1.0])]);
    b.anim("recover", "hold", 0.6)
        .rot(lash, &[(0.0, [25.0, 0.0, 0.0]), (0.6, [10.0, 0.0, 0.0])])
        .pos(core, &[(0.0, [0.0, 1.0, 1.0]), (0.6, z)]);
    b.anim("stunned", "loop", 0.8)
        .rot(core, &[(0.0, [0.0, 0.0, -18.0]), (0.4, [0.0, 0.0, 18.0]), (0.8, [0.0, 0.0, -18.0])])
        .pos(core, &[(0.0, [0.0, -2.0, 0.0]), (0.8, [0.0, -2.0, 0.0])])
        .rot(lash, &[(0.0, [60.0, 0.0, 0.0]), (0.8, [60.0, 0.0, 0.0])]);
    b.anim("death", "hold", 1.2)
        .pos(root, &[(0.0, z), (0.8, [0.0, -14.0, 0.0]), (1.2, [0.0, -18.0, 0.0])])
        .rot(core, &[(0.0, z), (1.2, [0.0, 90.0, 70.0])])
        .scale(core, &[(0.0, [1.0, 1.0, 1.0]), (1.2, [0.3, 0.3, 0.3])])
        .scale(shards, &[(0.0, [1.0, 1.0, 1.0]), (0.4, [2.6, 1.0, 2.6]), (1.2, [3.2, 0.2, 3.2])])
        .pos(shards, &[(0.0, z), (1.2, [0.0, -6.0, 0.0])])
        .rot(lash, &[(0.0, z), (1.2, [80.0, 0.0, 0.0])]);
    b.anim("spawn", "hold", 0.8)
        .pos(root, &[(0.0, [0.0, -16.0, 0.0]), (0.8, z)])
        .scale(core, &[(0.0, [0.3, 0.3, 0.3]), (0.8, [1.0, 1.0, 1.0])])
        .scale(shards, &[(0.0, [3.0, 0.2, 3.0]), (0.8, [1.0, 1.0, 1.0])]);
    // 右手 = 晶鞭尖（主攻击点），左手 = 左鳍尖；胸口 = 心核。
    b.locator(tip, "hand_r", [0.0, 23.0, 11.5]);
    b.locator(core, "hand_l", [5.5, 27.5, 0.0]);
    b.locator(core, "head", [0.0, 31.0, 0.0]);
    b.locator(core, "eye", [0.0, 24.5, 3.25]);
    b.locator(core, "chest", [0.0, 24.0, 0.0]);
    b.locator(root, "feet", [0.0, 0.0, 0.0]);
    b.locator(core, "overhead", [0.0, 36.0, 0.0]);
    b.finish()
}

/// 交接样例（`examples/actor-pack/handoff/`）：5 人带挂点的版本 + 两种召唤物。旧样例 [`all`] 不变。
pub fn handoff_all() -> Vec<(String, Value)> {
    let mut v = vec![("prism_colossus.bbmodel".to_string(), prism_colossus_ex(true))];
    for r in Role::ALL {
        v.push((format!("{}.bbmodel", r.id()), hero_ex(r, true)));
    }
    v.push(("lumen_sprite.bbmodel".to_string(), lumen_sprite()));
    v.push(("shard_wisp.bbmodel".to_string(), shard_wisp()));
    v
}

pub fn all() -> Vec<(String, Value)> {
    let mut v = vec![("prism_colossus.bbmodel".to_string(), prism_colossus())];
    for r in Role::ALL {
        v.push((format!("{}.bbmodel", r.id()), hero(r)));
    }
    v
}

pub fn to_bytes(v: &Value) -> Vec<u8> {
    let mut s = serde_json::to_vec_pretty(v).expect("json");
    s.push(b'\n');
    s
}
