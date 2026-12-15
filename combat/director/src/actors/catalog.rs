//! 本仓库原创的示例角色（全部由代码绘制，逐字节可复现，不引用任何外部或商业素材）：
//!
//! - [`knell_reliquary`]「钟冢圣骸」：悬浮的青铜古钟 Boss。铜绿斑驳的钟身、骨白面具与三只眼、
//!   钟口下悬着被肋笼锁住的心核、两只脱离身体的巨型护手、两盏摇晃的提灯；第二阶段钟裙裂开外翻、
//!   浮现灼光裂纹与背后光轮，心核由青色转为品红-琥珀。
//! - [`kiln_tender`]「窑守者」：背着小熔炉的矮壮锻工小队成员，烟囱、护目镜、炉门盾与热锤。
//! - [`lumen_moth`]「灯蛾」：提灯形小型召唤物，多实例共享资产。
//!
//! 动画名沿用导演内建片段词表（idle/walk/swing/slam/channel/cast_up/cast_forward/transform/
//! stagger/block/taunt/dead/spawn），现有 `anims`/`actions` 映射不改就能驱动；材质脉动在 sidecar。

use super::forge::*;

pub struct Generated {
    /// 文件名主干（`<stem>.bbmodel` / `<stem>.fx.json`）。
    pub stem: &'static str,
    pub bbmodel: String,
    pub sidecar: String,
}

pub fn all() -> Vec<Generated> {
    vec![knell_reliquary(), kiln_tender(), lumen_moth()]
}

// ------------------------------------------------------------------ 画笔

type Pal = [u32; 5];

const BAYER: [[f32; 4]; 4] = [[0.0, 8.0, 2.0, 10.0], [12.0, 4.0, 14.0, 6.0], [3.0, 11.0, 1.0, 9.0], [15.0, 7.0, 13.0, 5.0]];

fn dith(t: &Texel) -> f32 {
    (BAYER[(t.y & 3) as usize][(t.x & 3) as usize] + 0.5) / 16.0 - 0.5
}

/// 有序抖动地在 5 阶色板上取色（0 = 最暗）。
fn pick(p: &Pal, v: f32, t: &Texel) -> Rgb {
    let i = (v * 4.0 + dith(t) * 0.85).round().clamp(0.0, 4.0) as usize;
    hex(p[i])
}

fn vnoise(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let s = |v: f32| v * v * (3.0 - 2.0 * v);
    let (a, b, c, d) = (noise(xi, yi, seed), noise(xi + 1, yi, seed), noise(xi, yi + 1, seed), noise(xi + 1, yi + 1, seed));
    let top = a + (b - a) * s(fx);
    let bot = c + (d - c) * s(fx);
    top + (bot - top) * s(fy)
}

/// 侧面上连续的水平坐标（同一高度的花纹绕一圈不断开）。
fn around(t: &Texel) -> f32 {
    match t.face {
        Face::South => t.p[0],
        Face::East => 40.0 - t.p[2],
        Face::North => 80.0 - t.p[0],
        Face::West => 120.0 + t.p[2],
        _ => t.p[0] + t.p[2] * 0.7,
    }
}

/// 像素风倒角：上/左缘提亮，下/右缘压暗。
fn bevel(t: &Texel) -> f32 {
    if t.edge != 0 {
        return 0.0;
    }
    if t.y == 0 || (t.x == 0 && t.face.is_side()) {
        0.22
    } else {
        -0.2
    }
}

fn solid(c: Rgb) -> [u8; 4] {
    px(c, 1.0)
}

const BRONZE: Pal = [0x2a1810, 0x6e4220, 0xb07434, 0xe6b45e, 0xfff2c4];
const PATINA: Pal = [0x1b4a40, 0x2b7362, 0x48a88e, 0x79d2b4, 0xb4f0da];
const GOLD: Pal = [0x6a4510, 0xb08024, 0xe8bc40, 0xffe07a, 0xfff8c8];
const BONE: Pal = [0x3a2c26, 0x9a8a70, 0xd6c8a8, 0xf2ead4, 0xffffff];
const IRON: Pal = [0x1c1e24, 0x343944, 0x4f5663, 0x737d8c, 0xa9b3c2];
const LEATHER: Pal = [0x3a2214, 0x6a3e22, 0x9a6038, 0xc4884e, 0xe8b070];
const SLATE: Pal = [0x161b2a, 0x262f47, 0x3a4766, 0x566a8e, 0x8299bb];
const SKIN: Pal = [0x5a3220, 0x8a5134, 0xb87650, 0xd99a6c, 0xf2c39a];
const BRASS: Pal = [0x4a3410, 0x86621e, 0xc79a3c, 0xe8c466, 0xfbe8a4];
const WOOD: Pal = [0x2b1a10, 0x4e321d, 0x74502e, 0x9a7044, 0xc49a66];

/// 铜绿青铜：每面自上而下的金属渐变 + 一道高光带，大块铜绿只在斑块与饰带下方的流痕里出现。
fn bronze(patina: f32) -> Paint {
    paint(move |t| {
        let h = around(t);
        let y = t.p[1];
        let grad = if t.face.is_side() { 0.66 - 0.42 * t.v + if (0.1..0.2).contains(&t.v) { 0.26 } else { 0.0 } } else { 0.78 };
        let grain = (vnoise(h / 5.0, y / 5.0, 3) - 0.5) * 0.06;
        let col = (h.floor() as i32).div_euclid(2);
        let drip_len = 3.0 + noise(col, 2, 11) * 9.0;
        let drip_top = (y / 4.0).ceil() * 4.0;
        let drip = noise(col, (y / 4.0).ceil() as i32, 11) > 0.9 && drip_top - y < drip_len;
        let blob = vnoise(h / 8.0 + 17.0, y / 6.0, 7) * 0.9 + patina;
        // 金属感：一道硬高光 + 一道暗反射带 + 背光边。
        let spec = if !t.face.is_side() {
            0.0
        } else if (t.u - 0.24).abs() < 0.04 {
            0.34
        } else if (t.u - 0.24).abs() < 0.09 {
            0.12
        } else if (t.u - 0.62).abs() < 0.07 {
            -0.16
        } else if t.u > 0.9 {
            -0.14
        } else {
            0.0
        };
        let v = grad + grain + spec + bevel(t);
        if blob > 0.78 || (drip && t.face.is_side()) {
            let k = if blob > 0.86 { 0.62 } else { 0.48 };
            return solid(pick(&PATINA, k + grain + bevel(t) * 0.6, t));
        }
        solid(pick(&BRONZE, v, t))
    })
}

/// 镀金饰带：竖向刻线 + 倒角。
fn gold() -> Paint {
    paint(|t| {
        let h = around(t);
        let groove = if (h.floor() as i32).rem_euclid(4) == 0 { -0.18 } else { 0.0 };
        let v = 0.58 + groove + bevel(t) + (noise(t.x, t.y, t.seed) - 0.5) * 0.12;
        solid(pick(&GOLD, v, t))
    })
}

/// 钟内壁：暗铜 + 越往下越被心核照亮。
fn interior() -> Paint {
    paint(|t| {
        let v = 0.15 + (noise(t.x, t.y, t.seed) - 0.5) * 0.12 + ((80.0 - t.p[1]) / 18.0).clamp(0.0, 1.0) * 0.2;
        solid(pick(&BRONZE, v, t))
    })
}

/// 骨白面具：裂纹、眼窝阴影。
fn bone_plate() -> Paint {
    paint(|t| {
        let mut v = 0.68 + (vnoise(t.p[0] / 3.0, t.p[1] / 3.0, 21) - 0.5) * 0.3 + bevel(t);
        if t.face == Face::South {
            let (x, y) = (t.p[0], t.p[1]);
            // 眼窝：两侧椭圆暗区。
            for ex in [-4.0f32, 4.0] {
                let d = ((x - ex) / 3.2).powi(2) + ((y - 97.0) / 1.9).powi(2);
                if d < 1.0 {
                    v = if d < 0.55 { 0.02 } else { 0.25 };
                }
            }
            // 裂纹。
            if (x - 5.5 + (y - 100.0) * 0.4).abs() < 0.45 && y > 98.5 && y < 104.0 {
                v = 0.22;
            }
            // 颊纹。
            if ((x.abs() - 6.0).abs() < 0.5) && y < 95.0 && y > 91.0 {
                v -= 0.25;
            }
        }
        solid(pick(&BONE, v, t))
    })
}

fn jaw_paint() -> Paint {
    paint(|t| {
        let mut v = 0.6 + bevel(t) + (noise(t.x, t.y, 4) - 0.5) * 0.12;
        if t.face == Face::South && t.p[1] > 88.6 {
            v = if (t.p[0].floor() as i32).rem_euclid(2) == 0 { 0.92 } else { 0.08 };
        }
        solid(pick(&BONE, v, t))
    })
}

/// 全亮发光面（贴图接近白色，由材质轨道着色）；`core` 越大中心越亮。
fn glow(tint: u32, core: f32) -> Paint {
    paint(move |t| {
        let d = ((t.u - 0.5).abs().max((t.v - 0.5).abs()) * 2.0).clamp(0.0, 1.0);
        let k = 0.72 + core * (1.0 - d) * 0.35 + (noise(t.x, t.y, t.seed) - 0.5) * 0.08;
        let c = mix(hex(tint), hex(0xffffff), (1.0 - d) * core);
        solid(shade(c, k.min(1.0)))
    })
}

/// 镂空符文（全亮，非符文像素透明）。每 7 列一个 5×5 原创几何字形。
fn runes(tint: u32, band_lo: f32, band_hi: f32) -> Paint {
    const GLYPHS: [[u8; 5]; 6] = [
        [0b00100, 0b01110, 0b10101, 0b00100, 0b00100],
        [0b10001, 0b01010, 0b00100, 0b01010, 0b10001],
        [0b11111, 0b00100, 0b01110, 0b00100, 0b11111],
        [0b01110, 0b10001, 0b10101, 0b10001, 0b01110],
        [0b10101, 0b10101, 0b11111, 0b00100, 0b00100],
        [0b00100, 0b11011, 0b00100, 0b11011, 0b00100],
    ];
    paint(move |t| {
        if !t.face.is_side() {
            return [0, 0, 0, 0];
        }
        let y = t.p[1];
        let h = around(t).floor() as i32;
        let row = ((band_hi - y) / ((band_hi - band_lo) / 5.0)).floor() as i32;
        let cell = h.div_euclid(7);
        let cx = h.rem_euclid(7) - 1;
        let on = (0..5).contains(&row) && (0..5).contains(&cx) && GLYPHS[(cell.rem_euclid(6)) as usize][row as usize] & (1 << (4 - cx)) != 0;
        let line = (y - band_lo).abs() < 0.5 || (y - band_hi).abs() < 0.5;
        if on || line {
            px(mix(hex(tint), hex(0xffffff), 0.35), 1.0)
        } else {
            [0, 0, 0, 0]
        }
    })
}

/// 加色光晕：中心亮、四周 0，量化成 4 阶保持像素感。
fn halo(tint: u32, k: f32) -> Paint {
    paint(move |t| {
        let d = (((t.u - 0.5) * 2.0).powi(2) + ((t.v - 0.5) * 2.0).powi(2)).sqrt();
        let i = ((1.0 - d).max(0.0).powi(2) * 4.0).floor() / 4.0 * k;
        solid(shade(hex(tint), i))
    })
}

fn flat(p: Pal, v: f32) -> Paint {
    paint(move |t| solid(pick(&p, v + bevel(t) + (noise(t.x, t.y, t.seed) - 0.5) * 0.14, t)))
}

fn riveted(p: Pal, v: f32, every: i32) -> Paint {
    paint(move |t| {
        let rivet = t.edge == 1 && (t.x + t.y).rem_euclid(every) == 0;
        let vv = if rivet { v + 0.35 } else { v + bevel(t) + (noise(t.x, t.y, t.seed) - 0.5) * 0.12 };
        solid(pick(&p, vv, t))
    })
}

// ------------------------------------------------------------------ 钟冢圣骸

const Z3: [f32; 3] = [0.0; 3];

pub fn knell_reliquary() -> Generated {
    let mut b = Builder::new("knell_reliquary", 0x4b4e_454c);
    let body = b.atlas("knell_body", Mode::Lit, 256);
    let glo = b.atlas("knell_glow", Mode::Emissive, 128);
    let hal = b.atlas("knell_halo", Mode::Additive, 64);
    let br = bronze(0.0);
    let br_old = bronze(0.25);
    let gd = gold();
    let inside = interior();
    let bonep = bone_plate();

    b.bone("body", "root", [0.0, 70.0, 0.0], Z3)
        .bone("bell", "body", [0.0, 80.0, 0.0], Z3)
        .bone("crown", "bell", [0.0, 120.0, 0.0], Z3)
        .bone("runes", "bell", [0.0, 85.0, 0.0], Z3)
        .bone("cracks", "bell", [0.0, 90.0, 0.0], Z3)
        .hidden("cracks")
        .bone("maw", "bell", [0.0, 80.0, 0.0], Z3)
        .bone("mask", "bell", [0.0, 96.0, 18.0], Z3)
        .bone("jaw", "mask", [0.0, 90.0, 19.0], Z3)
        .bone("eyes", "mask", [0.0, 97.0, 20.0], Z3)
        .bone("petal_s", "bell", [0.0, 81.0, 19.0], [-14.0, 0.0, 0.0])
        .bone("petal_n", "bell", [0.0, 81.0, -19.0], [14.0, 0.0, 0.0])
        .bone("petal_e", "bell", [19.0, 81.0, 0.0], [0.0, 0.0, 14.0])
        .bone("petal_w", "bell", [-19.0, 81.0, 0.0], [0.0, 0.0, -14.0])
        .bone("core", "body", [0.0, 79.0, 0.0], Z3)
        .bone("heart", "core", [0.0, 46.0, 0.0], Z3)
        .bone("nimbus", "body", [0.0, 104.0, -27.0], Z3)
        .hidden("nimbus")
        .bone("crown_flame", "crown", [0.0, 120.0, 0.0], Z3)
        .hidden("crown_flame");

    // 钟身：自上而下逐级放大的阶梯轮廓 + 金色饰带。
    b.cube("bell", "cap", [-8.0, 112.0, -8.0], [8.0, 120.0, 8.0], body, &br_old)
        .cube("bell", "cap_ring", [-9.5, 111.0, -9.5], [9.5, 113.0, 9.5], body, &gd)
        .cube("bell", "shoulder", [-13.0, 102.0, -13.0], [13.0, 111.0, 13.0], body, &br)
        .cube("bell", "band_hi", [-14.5, 100.5, -14.5], [14.5, 103.0, 14.5], body, &gd)
        .cube("bell", "waist_hi", [-16.0, 90.0, -16.0], [16.0, 101.0, 16.0], body, &br)
        .cube("bell", "band_lo", [-18.5, 88.0, -18.5], [18.5, 91.0, 18.5], body, &gd)
        .cube("bell", "waist_lo", [-19.0, 80.0, -19.0], [19.0, 88.5, 19.0], body, &br_old);
    // 符文带（第一阶段幽暗青光，第二阶段品红）。
    b.cube_full("runes", "rune_band", [-19.0, 81.0, -19.0], [19.0, 87.5, 19.0], Z3, Z3, 0.25, glo, 1.0, &runes(0xeef4f4, 81.6, 86.9), &[Face::North, Face::East, Face::South, Face::West]);
    // 钟内壁的天花板（从下方仰视可见心核照亮的内腔）。
    b.cube_full("maw", "maw_ceiling", [-17.0, 79.0, -17.0], [17.0, 80.0, 17.0], Z3, Z3, 0.0, glo, 0.5, &glow(0xd8dcdc, 0.6), &[Face::Down]);

    // 四片钟裙：静态外倾形成钟形，第二阶段继续外翻。
    for (name, from, to, lip_from, lip_to) in [
        ("petal_s", [-21.0, 61.0, 18.0], [21.0, 81.0, 21.5], [-22.5, 58.5, 17.0], [22.5, 61.5, 23.0]),
        ("petal_n", [-21.0, 61.0, -21.5], [21.0, 81.0, -18.0], [-22.5, 58.5, -23.0], [22.5, 61.5, -17.0]),
        ("petal_e", [18.0, 61.0, -21.0], [21.5, 81.0, 21.0], [17.0, 58.5, -22.5], [23.0, 61.5, 22.5]),
        ("petal_w", [-21.5, 61.0, -21.0], [-18.0, 81.0, 21.0], [-23.0, 58.5, -22.5], [-17.0, 61.5, 22.5]),
    ] {
        let outer = br.clone();
        let inner = inside.clone();
        let face_out = match name {
            "petal_s" => Face::South,
            "petal_n" => Face::North,
            "petal_e" => Face::East,
            _ => Face::West,
        };
        let skin = paint(move |t| {
            if t.face == Face::Up {
                return outer(t);
            }
            if t.face != face_out {
                return inner(t);
            }
            let c = outer(t);
            let col = (around(t).floor() as i32).rem_euclid(7);
            let k = match col {
                0 => 1.22,
                1 => 0.78,
                _ => 1.0,
            };
            [(c[0] as f32 * k).min(255.0) as u8, (c[1] as f32 * k).min(255.0) as u8, (c[2] as f32 * k).min(255.0) as u8, 255]
        });
        b.cube(name, &format!("{name}_slab"), from, to, body, &skin);
        b.cube(name, &format!("{name}_lip"), lip_from, lip_to, body, &gd);
    }

    // 面具、下颌、三只眼、獠牙。
    b.cube("mask", "mask_plate", [-8.0, 90.0, 17.0], [8.0, 104.0, 20.0], body, &bonep)
        .cube("mask", "brow", [-9.0, 101.5, 18.5], [9.0, 104.5, 21.0], body, &flat(BONE, 0.55))
        .cube_rot("mask", "tusk_r", [-10.0, 86.0, 18.0], [-8.0, 93.0, 20.0], [-9.0, 93.0, 19.0], [0.0, 0.0, -18.0], body, &flat(BONE, 0.82))
        .cube_rot("mask", "tusk_l", [8.0, 86.0, 18.0], [10.0, 93.0, 20.0], [9.0, 93.0, 19.0], [0.0, 0.0, 18.0], body, &flat(BONE, 0.82))
        .cube("jaw", "jaw_plate", [-6.0, 84.5, 17.5], [6.0, 90.0, 20.5], body, &jaw_paint())
        .cube("eyes", "eye_r", [-6.0, 96.0, 19.6], [-2.0, 98.0, 20.4], glo, &glow(0xf2f2f2, 1.0))
        .cube("eyes", "eye_l", [2.0, 96.0, 19.6], [6.0, 98.0, 20.4], glo, &glow(0xf2f2f2, 1.0))
        .cube("eyes", "eye_mid", [-1.5, 102.0, 20.6], [1.5, 104.0, 21.4], glo, &glow(0xffffff, 1.0))
        .locator("mask", "head", [0.0, 97.0, 20.5])
        .locator("eyes", "eye", [0.0, 97.0, 21.0]);

    // 王冠：六根外倾金刺，尖端发光；第二阶段尖端燃起光焰。
    for k in 0..6 {
        let a = 30.0 + 60.0 * k as f32;
        let name = format!("spike_{k}");
        b.bone(&name, "crown", [0.0, 120.0, 0.0], [0.0, a, 0.0]);
        b.cube_rot(&name, &format!("{name}_shaft"), [7.5, 119.0, -1.5], [10.5, 131.0, 1.5], [9.0, 119.0, 0.0], [0.0, 0.0, -16.0], body, &gd);
        b.cube_rot(&name, &format!("{name}_tip"), [8.2, 131.0, -0.8], [9.8, 134.5, 0.8], [9.0, 119.0, 0.0], [0.0, 0.0, -16.0], glo, &glow(0xfff2c0, 0.8));
        let (s, c) = a.to_radians().sin_cos();
        let tip = [9.0 + 14.0 * 16f32.to_radians().sin(), 119.0 + 14.0 * 16f32.to_radians().cos(), 0.0];
        let p = [tip[0] * c, tip[1] + 2.0, -tip[0] * s];
        b.cube_full("crown_flame", &format!("flame_{k}"), [p[0] - 3.0, p[1] - 3.0, p[2] - 3.0], [p[0] + 3.0, p[1] + 5.0, p[2] + 3.0], Z3, Z3, 0.0, hal, 0.5, &halo(0xff9a5a, 1.0), &FACES);
    }
    b.locator("crown", "overhead", [0.0, 140.0, 0.0]);

    // 第二阶段的灼光裂纹（钟身正面与两侧的锯齿线）。
    let crack = glow(0xffd8a0, 0.9);
    let segs: [([f32; 3], [f32; 3], f32); 13] = [
        ([-6.0, 105.0, 13.0], [-5.0, 110.0, 13.6], 22.0),
        ([4.0, 104.0, 13.0], [5.0, 109.0, 13.6], -28.0),
        ([-13.0, 103.0, 13.0], [-12.0, 108.0, 13.6], -15.0),
        ([9.0, 103.0, 13.0], [10.0, 109.0, 13.6], 18.0),
        ([-12.0, 99.0, 17.0], [-11.0, 104.0, 17.6], 18.0),
        ([-10.5, 94.0, 17.0], [-9.5, 99.5, 17.6], -24.0),
        ([-12.5, 89.5, 17.0], [-11.5, 94.5, 17.6], 30.0),
        ([10.0, 98.0, 17.0], [11.0, 103.0, 17.6], -20.0),
        ([12.0, 92.0, 17.0], [13.0, 98.0, 17.6], 26.0),
        ([17.0, 93.0, -6.0], [17.6, 100.0, -5.0], 0.0),
        ([17.0, 86.0, -3.0], [17.6, 93.0, -2.0], 0.0),
        ([-17.6, 92.0, 4.0], [-17.0, 99.0, 5.0], 0.0),
        ([-17.6, 85.0, 1.0], [-17.0, 92.0, 2.0], 0.0),
    ];
    for (i, (f, t, rz)) in segs.iter().enumerate() {
        let o = [(f[0] + t[0]) * 0.5, (f[1] + t[1]) * 0.5, (f[2] + t[2]) * 0.5];
        b.cube_rot("cracks", &format!("crack_{i}"), *f, *t, o, [0.0, 0.0, *rz], glo, &crack);
    }

    // 心核：链条吊着的肋笼与旋转晶心。
    for (i, (y0, y1, w, d)) in [(73.0, 79.0, 2.0, 1.0), (67.0, 73.5, 1.0, 2.0), (61.0, 67.5, 2.0, 1.0), (56.0, 61.5, 1.0, 2.0)].iter().enumerate() {
        b.cube("core", &format!("link_{i}"), [-w, *y0, -d], [*w, *y1, *d], body, &gd);
    }
    b.cube("core", "cage_top", [-6.5, 55.0, -6.5], [6.5, 57.0, 6.5], body, &gd)
        .cube("core", "cage_bottom", [-5.0, 35.0, -5.0], [5.0, 37.0, 5.0], body, &gd)
        .cube("core", "cage_spike", [-1.5, 29.0, -1.5], [1.5, 35.0, 1.5], body, &br_old);
    for (i, (x, z)) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().enumerate() {
        let c = [x * 7.6, 46.0, z * 7.6];
        b.boxr("core", &format!("rib_{i}"), c, [1.8, 19.0, 1.8], [z * 8.0, 0.0, -x * 8.0], body, &br);
    }
    b.boxr("heart", "heart_gem", [0.0, 46.0, 0.0], [9.0, 9.0, 9.0], [35.0, 45.0, 0.0], glo, &glow(0xe6e6e6, 1.0))
        .boxr("heart", "heart_inner", [0.0, 46.0, 0.0], [6.0, 11.0, 6.0], [0.0, 45.0, 0.0], glo, &glow(0xffffff, 1.0))
        .cube_full("heart", "heart_halo", [-11.0, 35.0, -11.0], [11.0, 57.0, 11.0], Z3, Z3, 0.0, hal, 0.4, &halo(0xf0f0f0, 0.9), &FACES)
        .cube_full("heart", "heart_bloom", [-18.0, 28.0, -18.0], [18.0, 64.0, 18.0], Z3, Z3, 0.0, hal, 0.25, &halo(0xc8c8c8, 0.45), &FACES)
        .locator("heart", "chest", [0.0, 46.0, 0.0]);

    // 光轮（第二阶段）：竖直大圆环，框住整口钟——16 枚金片 + 内圈光点 + 背光。
    let ring = glow(0xffe6b0, 0.6);
    let (ny, nz) = (104.0f32, -27.0f32);
    for k in 0..24 {
        let deg = k as f32 * 15.0;
        let a = deg.to_radians();
        b.boxr("nimbus", &format!("arc_{k}"), [40.0 * a.cos(), ny + 40.0 * a.sin(), nz], [10.8, 3.0, 2.0], [0.0, 0.0, deg + 90.0], glo, &ring);
        if k % 3 == 0 {
            b.boxr("nimbus", &format!("spike_{k}"), [49.0 * a.cos(), ny + 49.0 * a.sin(), nz], [2.6, 11.0, 2.0], [0.0, 0.0, deg - 90.0], glo, &ring);
            b.boxr("nimbus", &format!("bead_{k}"), [33.0 * a.cos(), ny + 33.0 * a.sin(), nz], [3.0, 3.0, 2.0], [0.0, 0.0, 45.0], glo, &ring);
        }
    }
    b.cube_full("nimbus", "nimbus_glow", [-50.0, ny - 50.0, nz - 1.0], [50.0, ny + 50.0, nz + 1.0], Z3, Z3, 0.0, hal, 0.16, &halo(0xffd0e0, 0.55), &[Face::South, Face::North]);

    // 两只浮游护手（挂在 root 下，死亡时独立坠地）。以腕心为原点按 1.3 倍放大，剪影更醒目。
    for (side, sx) in [("r", -1.0f32), ("l", 1.0f32)] {
        let hand = format!("hand_{side}");
        let cx = sx * 50.0;
        let o = [cx, 78.0, 6.0];
        let hs = 1.3f32;
        let at = |p: [f32; 3]| [o[0] + (p[0] - o[0]) * hs, o[1] + (p[1] - o[1]) * hs, o[2] + (p[2] - o[2]) * hs];
        let sz = |s: [f32; 3]| [s[0] * hs, s[1] * hs, s[2] * hs];
        b.bone(&hand, "root", o, Z3);
        let rune_bone = format!("hand_{side}_rune");
        b.bone(&rune_bone, &hand, o, Z3);
        b.boxc(&hand, &format!("{hand}_cuff"), at([cx, 89.0, 6.0]), sz([14.0, 6.0, 14.0]), body, &br_old)
            .boxc(&hand, &format!("{hand}_cuff_rim"), at([cx, 86.0, 6.0]), sz([15.0, 2.0, 15.0]), body, &gd)
            .boxc(&hand, &format!("{hand}_back"), at([cx, 78.5, 6.0]), sz([13.0, 13.0, 11.0]), body, &br)
            .boxc(&hand, &format!("{hand}_knuckles"), at([cx, 72.5, 8.0]), sz([14.0, 3.0, 10.0]), body, &gd);
        for i in 0..4 {
            let x = cx + (-4.5 + 3.0 * i as f32);
            let len = if i == 1 || i == 2 { 10.0 } else { 8.5 };
            b.boxr(&hand, &format!("{hand}_finger_{i}"), at([x, 71.0 - len * 0.5, 9.5]), sz([2.6, len, 3.4]), [14.0, 0.0, 0.0], body, &br);
            b.boxr(&hand, &format!("{hand}_claw_{i}"), at([x, 70.0 - len - 1.5, 12.0]), sz([2.0, 4.5, 2.4]), [38.0, 0.0, 0.0], body, &gd);
        }
        b.boxr(&hand, &format!("{hand}_thumb"), at([cx - sx * 8.0, 72.0, 10.0]), sz([3.0, 8.0, 3.5]), [10.0, 0.0, sx * 28.0], body, &br);
        let sg = at([cx + sx * 6.5, 78.5, 6.0]);
        b.cube_full(&rune_bone, &format!("{hand}_sigil"), [sg[0] - 0.35, sg[1] - 5.8, sg[2] - 5.2], [sg[0] + 0.35, sg[1] + 5.8, sg[2] + 5.2], Z3, Z3, 0.0, glo, 1.0, &runes(0xeef4f4, sg[1] - 4.6, sg[1] + 4.6), &FACES);
        let pg = at([cx, 63.0, 11.0]);
        b.cube_full(&rune_bone, &format!("{hand}_palm_glow"), [pg[0] - 11.0, pg[1] - 11.0, pg[2] - 11.0], [pg[0] + 11.0, pg[1] + 11.0, pg[2] + 11.0], Z3, Z3, 0.0, hal, 0.25, &halo(0xe8e8e8, 0.7), &FACES);
        b.locator(&hand, &hand, at([cx, 61.0, 11.0]));
    }

    // 两盏提灯：挂在钟裙后角，随动作晃荡。
    for (side, sx) in [("r", -1.0f32), ("l", 1.0f32)] {
        let ch = format!("chain_{side}");
        let lan = format!("lantern_{side}");
        let x = sx * 15.0;
        b.bone(&ch, "bell", [x, 64.0, -15.0], Z3);
        b.bone(&lan, &ch, [x, 49.0, -15.0], Z3);
        for i in 0..3 {
            let y = 64.0 - 5.0 * i as f32;
            let (w, d) = if i % 2 == 0 { (1.0, 0.5) } else { (0.5, 1.0) };
            b.cube(&ch, &format!("{ch}_link_{i}"), [x - w, y - 5.0, -15.0 - d], [x + w, y, -15.0 + d], body, &gd);
        }
        b.cube(&lan, &format!("{lan}_cap"), [x - 3.5, 46.0, -18.5], [x + 3.5, 49.0, -11.5], body, &br_old)
            .cube(&lan, &format!("{lan}_frame"), [x - 3.0, 38.0, -18.0], [x + 3.0, 46.0, -12.0], body, &riveted(BRONZE, 0.35, 3))
            .cube(&lan, &format!("{lan}_light"), [x - 2.0, 39.0, -18.3], [x + 2.0, 45.0, -11.7], glo, &glow(0xffe8a8, 0.9))
            .cube(&lan, &format!("{lan}_light_side"), [x - 3.3, 39.0, -17.0], [x + 3.3, 45.0, -13.0], glo, &glow(0xffe8a8, 0.9))
            .cube(&lan, &format!("{lan}_foot"), [x - 1.0, 35.0, -16.0], [x + 1.0, 38.0, -14.0], body, &gd)
            .cube_full(&lan, &format!("{lan}_halo"), [x - 6.0, 34.0, -21.0], [x + 6.0, 50.0, -9.0], Z3, Z3, 0.0, hal, 0.3, &halo(0xffc070, 0.6), &FACES);
    }
    b.locator("root", "feet", [0.0, 0.0, 0.0]);

    knell_anims(&mut b);
    let (bbmodel, sidecar) = b.build();
    Generated { stem: "knell_reliquary", bbmodel, sidecar }
}

fn k(t: f32, v: [K; 3]) -> (f32, [K; 3]) {
    (t, v)
}

fn knell_anims(b: &mut Builder) {
    const CYAN: [f32; 3] = [0.55, 1.0, 0.95];
    const DEEP: [f32; 3] = [0.35, 0.85, 0.95];
    const MAG: [f32; 3] = [1.0, 0.42, 0.78];
    const AMBER: [f32; 3] = [1.0, 0.72, 0.36];

    let a = b.anim("idle", "loop", 4.0);
    a.pos("body", vec![k(0.0, v3(0.0, "math.sin(q.anim_time*90)*1.6", 0.0))])
        .rot("bell", vec![k(0.0, v3("math.sin(q.anim_time*90+90)*1.2", 0.0, "math.sin(q.anim_time*180)*0.8"))])
        .pos("hand_r", vec![k(0.0, v3("math.sin(q.anim_time*90)*1.2", "math.sin(q.anim_time*90+60)*2.6", "math.cos(q.anim_time*90)*1.5"))])
        .rot("hand_r", vec![k(0.0, v3("math.sin(q.anim_time*90)*5", 0.0, "math.sin(q.anim_time*90+60)*4"))])
        .pos("hand_l", vec![k(0.0, v3("math.sin(q.anim_time*90+150)*1.2", "math.sin(q.anim_time*90+210)*2.6", "math.cos(q.anim_time*90+150)*1.5"))])
        .rot("hand_l", vec![k(0.0, v3("math.sin(q.anim_time*90+150)*5", 0.0, "math.sin(q.anim_time*90+210)*-4"))])
        .rot("chain_r", vec![k(0.0, v3("math.sin(q.anim_time*90+20)*7", 0.0, "math.cos(q.anim_time*90)*4"))])
        .rot("chain_l", vec![k(0.0, v3("math.sin(q.anim_time*90+200)*7", 0.0, "math.cos(q.anim_time*90+180)*4"))])
        .rot("lantern_r", vec![k(0.0, v3("math.sin(q.anim_time*90-30)*10", 0.0, 0.0))])
        .rot("lantern_l", vec![k(0.0, v3("math.sin(q.anim_time*90+150)*10", 0.0, 0.0))])
        .rot_lin("heart", vec![k(0.0, v3(0.0, "q.anim_time*90", 0.0))])
        .pos("heart", vec![k(0.0, v3(0.0, "math.sin(q.anim_time*180)*0.8", 0.0))])
        .rot("jaw", vec![k(0.0, v3("-math.max(0, math.sin(q.anim_time*90))*4", 0.0, 0.0))]);

    let a = b.anim("walk", "loop", 2.0);
    a.pos("body", vec![k(0.0, v3(0.0, "math.sin(q.anim_time*360)*1.4", 0.0))])
        .rot("body", vec![k(0.0, v3(8.0, 0.0, "math.sin(q.anim_time*180)*2"))])
        .pos("hand_r", vec![k(0.0, v3(0.0, "math.sin(q.anim_time*180)*3", "-6+math.cos(q.anim_time*180)*3"))])
        .pos("hand_l", vec![k(0.0, v3(0.0, "math.sin(q.anim_time*180+180)*3", "-6+math.cos(q.anim_time*180+180)*3"))])
        .rot("hand_r", vec![k(0.0, v3(-12.0, 0.0, 0.0))])
        .rot("hand_l", vec![k(0.0, v3(-12.0, 0.0, 0.0))])
        .rot("chain_r", vec![k(0.0, v3("-16+math.sin(q.anim_time*360)*8", 0.0, 0.0))])
        .rot("chain_l", vec![k(0.0, v3("-16+math.sin(q.anim_time*360+90)*8", 0.0, 0.0))])
        .rot_lin("heart", vec![k(0.0, v3(0.0, "q.anim_time*180", 0.0))]);

    let a = b.anim("cast_up", "hold", 1.2);
    a.pos("hand_r", vec![k(0.0, z3()), k(0.35, v3(18.0, 44.0, 2.0)), k(0.9, v3(18.0, 46.0, 2.0)), k(1.2, v3(17.0, 45.0, 2.0))])
        .rot("hand_r", vec![k(0.0, z3()), k(0.35, v3(-24.0, 0.0, -20.0)), k(1.2, v3(-26.0, 0.0, -22.0))])
        .pos("hand_l", vec![k(0.0, z3()), k(0.35, v3(-18.0, 44.0, 2.0)), k(0.9, v3(-18.0, 46.0, 2.0)), k(1.2, v3(-17.0, 45.0, 2.0))])
        .rot("hand_l", vec![k(0.0, z3()), k(0.35, v3(-24.0, 0.0, 20.0)), k(1.2, v3(-26.0, 0.0, 22.0))])
        .rot("bell", vec![k(0.0, z3()), k(0.35, v3(-9.0, 0.0, 0.0)), k(1.2, v3(-8.0, 0.0, 0.0))])
        .rot("jaw", vec![k(0.0, z3()), k(0.35, v3(-20.0, 0.0, 0.0)), k(1.2, v3(-16.0, 0.0, 0.0))])
        .scale("heart", vec![k(0.0, s3(1.0)), k(0.4, s3(1.35)), k(1.2, s3(1.2))])
        .pos("body", vec![k(0.0, z3()), k(0.4, v3(0.0, 4.0, 0.0)), k(1.2, v3(0.0, 3.0, 0.0))]);

    let a = b.anim("cast_forward", "once", 0.9);
    a.pos("hand_r", vec![k(0.0, z3()), k(0.3, v3(12.0, 8.0, 28.0)), k(0.55, v3(12.0, 8.0, 27.0)), k(0.9, z3())])
        .rot("hand_r", vec![k(0.0, z3()), k(0.3, v3(-70.0, 0.0, 0.0)), k(0.55, v3(-68.0, 0.0, 0.0)), k(0.9, z3())])
        .rot("body", vec![k(0.0, z3()), k(0.3, v3(7.0, 12.0, 0.0)), k(0.9, z3())])
        .scale("heart", vec![k(0.0, s3(1.0)), k(0.3, s3(1.3)), k(0.9, s3(1.0))]);

    let a = b.anim("channel", "loop", 1.6);
    a.pos("hand_r", vec![k(0.0, v3(24.0, "4+math.sin(q.anim_time*225)*1.5", 18.0))])
        .rot("hand_r", vec![k(0.0, v3(-35.0, -30.0, "math.sin(q.anim_time*450)*5"))])
        .pos("hand_l", vec![k(0.0, v3(-24.0, "4+math.sin(q.anim_time*225+180)*1.5", 18.0))])
        .rot("hand_l", vec![k(0.0, v3(-35.0, 30.0, "math.sin(q.anim_time*450)*-5"))])
        .scale("heart", vec![k(0.0, v3("1.15+math.sin(q.anim_time*450)*0.12", "1.15+math.sin(q.anim_time*450)*0.12", "1.15+math.sin(q.anim_time*450)*0.12"))])
        .rot_lin("heart", vec![k(0.0, v3(0.0, "q.anim_time*450", 0.0))])
        .rot("bell", vec![k(0.0, v3(-3.0, 0.0, "math.sin(q.anim_time*1350)*0.7"))])
        .pos("body", vec![k(0.0, v3(0.0, "2+math.sin(q.anim_time*225)", 0.0))])
        .color("heart", vec![(0.0, [1.0, 1.0, 1.0]), (0.8, [1.35, 1.35, 1.35]), (1.6, [1.0, 1.0, 1.0])]);

    let a = b.anim("swing", "once", 1.3);
    a.pos("hand_r", vec![k(0.0, z3()), k(0.35, v3(-10.0, 26.0, -14.0)), k(0.55, v3(56.0, -6.0, 32.0)), k(0.9, v3(42.0, -4.0, 20.0)), k(1.3, z3())])
        .rot("hand_r", vec![k(0.0, z3()), k(0.35, v3(-40.0, 30.0, 0.0)), k(0.55, v3(20.0, -70.0, 0.0)), k(1.3, z3())])
        .rot("body", vec![k(0.0, z3()), k(0.35, v3(-4.0, -18.0, 0.0)), k(0.55, v3(6.0, 24.0, 0.0)), k(1.3, z3())])
        .pos("hand_l", vec![k(0.0, z3()), k(0.35, v3(4.0, 6.0, 6.0)), k(0.55, v3(-4.0, -2.0, -8.0)), k(1.3, z3())]);

    let a = b.anim("slam", "once", 1.1);
    for (h, sx) in [("hand_r", 1.0f32), ("hand_l", -1.0f32)] {
        a.pos(h, vec![k(0.0, z3()), k(0.45, v3(sx * 8.0, 40.0, 6.0)), k(0.58, v3(sx * 12.0, -46.0, 22.0)), k(0.8, v3(sx * 12.0, -43.0, 22.0)), k(1.1, z3())])
            .rot(h, vec![k(0.0, z3()), k(0.45, v3(-30.0, 0.0, 0.0)), k(0.58, v3(25.0, 0.0, 0.0)), k(1.1, z3())]);
    }
    a.pos("body", vec![k(0.0, z3()), k(0.45, v3(0.0, 6.0, 0.0)), k(0.58, v3(0.0, -8.0, 2.0)), k(1.1, z3())])
        .rot("bell", vec![k(0.0, z3()), k(0.45, v3(-6.0, 0.0, 0.0)), k(0.58, v3(10.0, 0.0, 0.0)), k(1.1, z3())]);

    let a = b.anim("transform", "once", 2.5);
    let shake = "math.sin(q.anim_time*2200)*2.2";
    a.scale("bell", vec![k(0.0, s3(1.0)), k(0.5, v3(1.06, 0.9, 1.06)), k(0.7, v3(0.96, 1.08, 0.96)), k(1.0, s3(1.0))])
        .key("bell", "rotation", "linear", vec![k(0.0, z3()), k(0.6, v3(0.0, 0.0, shake)), k(2.2, v3(0.0, 0.0, shake)), k(2.5, z3())])
        .pos("hand_r", vec![k(0.0, z3()), k(0.5, v3(-14.0, 26.0, 4.0)), k(2.0, v3(-16.0, 28.0, 4.0)), k(2.5, z3())])
        .rot("hand_r", vec![k(0.0, z3()), k(0.5, v3(-30.0, 0.0, 30.0)), k(2.0, v3(-30.0, 0.0, 34.0)), k(2.5, z3())])
        .pos("hand_l", vec![k(0.0, z3()), k(0.5, v3(14.0, 26.0, 4.0)), k(2.0, v3(16.0, 28.0, 4.0)), k(2.5, z3())])
        .rot("hand_l", vec![k(0.0, z3()), k(0.5, v3(-30.0, 0.0, -30.0)), k(2.0, v3(-30.0, 0.0, -34.0)), k(2.5, z3())])
        .rot("jaw", vec![k(0.0, z3()), k(0.4, v3(-34.0, 0.0, 0.0)), k(2.0, v3(-34.0, 0.0, 0.0)), k(2.5, z3())])
        .scale("heart", vec![k(0.0, s3(1.0)), k(0.5, s3(1.7)), k(1.2, s3(1.3)), k(2.5, s3(1.0))])
        .pos("body", vec![k(0.0, z3()), k(0.5, v3(0.0, 8.0, 0.0)), k(2.5, z3())])
        .rot("crown", vec![k(0.0, z3()), k(2.5, v3(0.0, 60.0, 0.0))])
        .color("heart", vec![(0.0, [1.0, 1.0, 1.0]), (0.5, [1.8, 1.8, 1.8]), (2.5, [1.0, 1.0, 1.0])]);

    let a = b.anim("stagger", "once", 0.9);
    a.rot("bell", vec![k(0.0, z3()), k(0.15, v3(-14.0, 0.0, 4.0)), k(0.45, v3(6.0, 0.0, -2.0)), k(0.9, z3())])
        .pos("body", vec![k(0.0, z3()), k(0.15, v3(0.0, 2.0, -4.0)), k(0.9, z3())])
        .pos("hand_r", vec![k(0.0, z3()), k(0.2, v3(-6.0, 10.0, -4.0)), k(0.9, z3())])
        .pos("hand_l", vec![k(0.0, z3()), k(0.2, v3(6.0, 12.0, -4.0)), k(0.9, z3())])
        .rot("hand_r", vec![k(0.0, z3()), k(0.2, v3(-25.0, 0.0, 15.0)), k(0.9, z3())])
        .rot("hand_l", vec![k(0.0, z3()), k(0.2, v3(-25.0, 0.0, -15.0)), k(0.9, z3())])
        .rot("jaw", vec![k(0.0, z3()), k(0.2, v3(-14.0, 0.0, 0.0)), k(0.9, z3())])
        .opacity("heart", vec![(0.0, K::N(1.0)), (0.1, K::N(0.35)), (0.2, K::N(1.0)), (0.3, K::N(0.5)), (0.5, K::N(1.0))]);

    let a = b.anim("flinch", "once", 0.35);
    a.rot("bell", vec![k(0.0, z3()), k(0.08, v3(-4.0, 0.0, 1.5)), k(0.35, z3())]).pos("body", vec![k(0.0, z3()), k(0.08, v3(0.0, 0.0, -1.5)), k(0.35, z3())]);

    let a = b.anim("dead", "hold", 2.2);
    a.scale("heart", vec![k(0.0, s3(1.0)), k(0.25, s3(1.6)), k(0.5, s3(0.7)), k(1.4, s3(0.55))])
        .rot("jaw", vec![k(0.0, z3()), k(0.25, v3(-30.0, 0.0, 0.0)), k(1.6, v3(-36.0, 0.0, 0.0))])
        .pos("body", vec![k(0.0, z3()), k(0.3, v3(0.0, 6.0, 0.0)), k(1.1, v3(0.0, -48.0, 0.0)), k(1.25, v3(0.0, -44.0, 0.0)), k(1.4, v3(0.0, -48.0, 0.0)), k(2.2, v3(0.0, -48.0, 0.0))])
        .rot("body", vec![k(0.0, z3()), k(0.3, z3()), k(1.1, v3(4.0, 0.0, 10.0)), k(1.3, v3(6.0, 0.0, 17.0)), k(1.6, v3(8.0, 0.0, 20.0)), k(2.2, v3(8.0, 0.0, 20.0))])
        .pos("hand_r", vec![k(0.0, z3()), k(0.4, v3(-4.0, 8.0, 0.0)), k(1.0, v3(-8.0, -58.0, 6.0)), k(1.15, v3(-8.0, -54.0, 6.0)), k(1.3, v3(-8.0, -58.0, 6.0)), k(2.2, v3(-8.0, -58.0, 6.0))])
        .rot("hand_r", vec![k(0.0, z3()), k(0.4, v3(-20.0, 0.0, 0.0)), k(1.0, v3(62.0, 0.0, 25.0)), k(2.2, v3(64.0, 0.0, 25.0))])
        .pos("hand_l", vec![k(0.0, z3()), k(0.5, v3(4.0, 10.0, 0.0)), k(1.1, v3(8.0, -58.0, 2.0)), k(1.25, v3(8.0, -55.0, 2.0)), k(1.4, v3(8.0, -58.0, 2.0)), k(2.2, v3(8.0, -58.0, 2.0))])
        .rot("hand_l", vec![k(0.0, z3()), k(0.5, v3(-20.0, 0.0, 0.0)), k(1.1, v3(58.0, 0.0, -30.0)), k(2.2, v3(60.0, 0.0, -30.0))])
        .rot("petal_s", vec![k(0.0, z3()), k(1.1, v3(-6.0, 0.0, 0.0)), k(1.3, v3(-14.0, 0.0, 0.0))])
        .rot("petal_e", vec![k(0.0, z3()), k(1.1, v3(0.0, 0.0, 6.0)), k(1.3, v3(0.0, 0.0, 16.0))])
        .rot("petal_w", vec![k(0.0, z3()), k(1.1, v3(0.0, 0.0, -6.0)), k(1.3, v3(0.0, 0.0, -10.0))])
        .rot("chain_r", vec![k(0.0, z3()), k(1.2, v3(40.0, 0.0, 20.0))])
        .rot("chain_l", vec![k(0.0, z3()), k(1.2, v3(34.0, 0.0, -10.0))])
        .rot("crown", vec![k(0.0, z3()), k(1.1, z3()), k(1.3, v3(0.0, 0.0, 10.0)), k(1.6, v3(0.0, 0.0, 6.0))])
        .opacity("heart", vec![(0.0, K::N(1.0)), (0.3, K::N(1.0)), (1.4, K::N(0.18)), (2.2, K::N(0.12))])
        .opacity("runes", vec![(0.0, K::N(1.0)), (1.2, K::N(0.0))])
        .opacity("eyes", vec![(0.0, K::N(1.0)), (0.3, K::N(1.0)), (1.6, K::N(0.08))])
        .opacity("cracks", vec![(0.0, K::N(1.0)), (1.6, K::N(0.0))])
        .opacity("nimbus", vec![(0.0, K::N(1.0)), (0.9, K::N(0.0))])
        .opacity("crown_flame", vec![(0.0, K::N(1.0)), (0.8, K::N(0.0))])
        .opacity("hand_r_rune", vec![(0.0, K::N(1.0)), (1.0, K::N(0.0))])
        .opacity("hand_l_rune", vec![(0.0, K::N(1.0)), (1.1, K::N(0.0))])
        .opacity("maw", vec![(0.0, K::N(1.0)), (1.4, K::N(0.1))]);

    // 第一阶段常驻：青色脉动。
    let a = b.anim("aura_calm", "loop", 3.0);
    a.color("heart", vec![(0.0, CYAN), (1.5, [0.7, 1.0, 1.0]), (3.0, CYAN)])
        .color("runes", vec![(0.0, DEEP), (3.0, DEEP)])
        .opacity("runes", vec![(0.0, K::E("0.55+math.sin(q.anim_time*120)*0.3".into()))])
        .color("eyes", vec![(0.0, [0.6, 1.0, 0.95]), (3.0, [0.6, 1.0, 0.95])])
        .color("maw", vec![(0.0, CYAN), (3.0, CYAN)])
        .color("hand_r_rune", vec![(0.0, DEEP), (3.0, DEEP)])
        .color("hand_l_rune", vec![(0.0, DEEP), (3.0, DEEP)]);

    // 第二阶段：钟裙外翻、光轮展开（停在末帧）+ 品红琥珀脉动（循环）。
    let a = b.anim("bloom_open", "hold", 1.6);
    a.rot("petal_s", vec![k(0.0, z3()), k(0.9, v3(-34.0, 0.0, 0.0)), k(1.2, v3(-27.0, 0.0, 0.0)), k(1.6, v3(-30.0, 0.0, 0.0))])
        .rot("petal_n", vec![k(0.0, z3()), k(0.9, v3(34.0, 0.0, 0.0)), k(1.2, v3(27.0, 0.0, 0.0)), k(1.6, v3(30.0, 0.0, 0.0))])
        .rot("petal_e", vec![k(0.0, z3()), k(0.9, v3(0.0, 0.0, 34.0)), k(1.2, v3(0.0, 0.0, 27.0)), k(1.6, v3(0.0, 0.0, 30.0))])
        .rot("petal_w", vec![k(0.0, z3()), k(0.9, v3(0.0, 0.0, -34.0)), k(1.2, v3(0.0, 0.0, -27.0)), k(1.6, v3(0.0, 0.0, -30.0))])
        .scale("nimbus", vec![k(0.0, s3(0.1)), k(1.2, s3(1.08)), k(1.6, s3(1.0))])
        .rot("jaw", vec![k(0.0, z3()), k(1.0, v3(-12.0, 0.0, 0.0)), k(1.6, v3(-12.0, 0.0, 0.0))])
        .scale("crown_flame", vec![k(0.0, s3(0.2)), k(1.0, s3(1.0))]);
    let a = b.anim("aura_wrath", "loop", 2.0);
    a.rot_lin("nimbus", vec![k(0.0, v3(0.0, 0.0, "q.life_time*24"))])
        .scale("heart", vec![k(0.0, v3("1.1+math.sin(q.anim_time*180)*0.1", "1.1+math.sin(q.anim_time*180)*0.1", "1.1+math.sin(q.anim_time*180)*0.1"))])
        .scale("crown_flame", vec![k(0.0, v3(1.0, "1+math.sin(q.anim_time*540)*0.25", 1.0))])
        .color("heart", vec![(0.0, MAG), (1.0, AMBER), (2.0, MAG)])
        .color("runes", vec![(0.0, MAG), (1.0, [1.0, 0.6, 0.5]), (2.0, MAG)])
        .opacity("runes", vec![(0.0, K::E("0.8+math.sin(q.anim_time*360)*0.2".into()))])
        .opacity("cracks", vec![(0.0, K::E("0.75+math.sin(q.anim_time*540)*0.25".into()))])
        .color("eyes", vec![(0.0, [1.0, 0.55, 0.35]), (2.0, [1.0, 0.55, 0.35])])
        .color("maw", vec![(0.0, MAG), (1.0, AMBER), (2.0, MAG)])
        .color("nimbus", vec![(0.0, [1.0, 0.9, 0.7]), (1.0, [1.0, 0.7, 0.85]), (2.0, [1.0, 0.9, 0.7])])
        .color("hand_r_rune", vec![(0.0, MAG), (2.0, MAG)])
        .color("hand_l_rune", vec![(0.0, MAG), (2.0, MAG)]);
}

// ------------------------------------------------------------------ 窑守者

pub fn kiln_tender() -> Generated {
    let mut b = Builder::new("kiln_tender", 0x4b49_4c4e);
    let body = b.atlas("kiln_body", Mode::Lit, 128);
    let glo = b.atlas("kiln_glow", Mode::Emissive, 64);
    let hal = b.atlas("kiln_halo", Mode::Additive, 32);

    let shirt = paint(|t| {
        let stitch = t.face.is_side() && (t.p[1] - 17.5).abs() < 0.5 && t.x.rem_euclid(2) == 0;
        let v = 0.5 + bevel(t) + (vnoise(t.p[0] / 2.0, t.p[1] / 2.0, 41) - 0.5) * 0.3 - if stitch { 0.3 } else { 0.0 };
        solid(pick(&SLATE, v, t))
    });
    let apron = paint(|t| {
        let mut v = 0.55 + bevel(t) + (vnoise(t.p[0] / 2.0, t.p[1] / 2.0, 9) - 0.5) * 0.18;
        if t.face == Face::South {
            let (x, y) = (t.p[0], t.p[1]);
            // 口袋与烧痕。
            if (x.abs() < 2.5 && (y - 14.5).abs() < 2.0) && !(x.abs() < 2.0 && (y - 14.6).abs() < 1.5) {
                v = 0.25;
            }
            if vnoise(x / 1.5, y / 1.5, 77) > 0.78 {
                v = 0.12;
            }
        }
        solid(pick(&LEATHER, v, t))
    });
    let head = paint(|t| {
        let back = t.face == Face::North || (t.face.is_side() && t.p[2] < -1.0);
        if back {
            return solid(pick(&LEATHER, 0.25 + (noise(t.x, t.y, 3) - 0.5) * 0.3, t));
        }
        let mut v = 0.55 + bevel(t) + (noise(t.x, t.y, 5) - 0.5) * 0.1;
        if t.face == Face::South && t.p[1] < 24.6 {
            // 下巴一圈红褐胡茬。
            return solid(pick(&[0x3a1a10, 0x6a2e18, 0x9a4a24, 0xc06a34, 0xe09050], 0.5 + (noise(t.x, t.y, 8) - 0.5) * 0.5, t));
        }
        if t.face == Face::South && (t.p[1] - 25.0).abs() < 0.6 {
            v -= 0.2;
        }
        solid(pick(&SKIN, v, t))
    });
    let iron = riveted(IRON, 0.45, 4);
    let iron_dark = flat(IRON, 0.28);
    let brass = flat(BRASS, 0.55);
    let leather = flat(LEATHER, 0.4);
    let leather_dark = flat(LEATHER, 0.22);
    let trouser = paint(|t| solid(pick(&SLATE, 0.28 + bevel(t) + (vnoise(t.p[0], t.p[1] / 2.0, 12) - 0.5) * 0.25, t)));
    let wood = paint(|t| solid(pick(&WOOD, 0.5 + bevel(t) + if t.x.rem_euclid(3) == 0 { -0.15 } else { 0.0 }, t)));
    let ember = glow(0xffb050, 0.8);
    let grate = paint(|t| {
        if t.face == Face::North && (t.x.rem_euclid(2) == 1 || t.edge == 0) {
            return solid(hex(0x2a1a14));
        }
        let k = 0.75 + (1.0 - t.v) * 0.25;
        solid(shade(mix(hex(0xff5a20), hex(0xffd070), 1.0 - t.v), k))
    });
    let lens = paint(|t| {
        let c = if t.edge == 0 { hex(0xb86a10) } else if t.x == 1 && t.y == 1 { hex(0xffffff) } else { hex(0xffc040) };
        solid(c)
    });
    let slits = paint(|t| {
        if t.face == Face::East && t.y.rem_euclid(3) == 0 {
            solid(hex(0xffc860))
        } else if t.face == Face::East {
            [0, 0, 0, 0]
        } else {
            solid(hex(0xff8030))
        }
    });

    b.bone("all", "root", [0.0, 0.0, 0.0], Z3)
        .bone("body", "all", [0.0, 12.0, 0.0], Z3)
        .bone("head", "body", [0.0, 23.0, 0.0], Z3)
        .bone("goggles", "head", [0.0, 27.0, 4.0], Z3)
        .bone("kiln", "body", [0.0, 20.0, -4.0], Z3)
        .bone("grate", "kiln", [0.0, 18.0, -10.0], Z3)
        .bone("chimney", "kiln", [4.5, 24.0, -7.0], Z3)
        .bone("smoke", "chimney", [4.5, 37.0, -7.0], Z3)
        .bone("arm_r", "body", [-6.5, 22.0, 0.0], Z3)
        .bone("hammer", "arm_r", [-6.5, 12.0, 0.0], Z3)
        .bone("hammer_hot", "hammer", [-6.5, 12.5, 18.0], Z3)
        .bone("arm_l", "body", [6.5, 22.0, 0.0], Z3)
        .bone("shield", "arm_l", [8.5, 13.0, 0.0], Z3)
        .bone("leg_r", "all", [-2.5, 12.0, 0.0], Z3)
        .bone("leg_l", "all", [2.5, 12.0, 0.0], Z3);

    b.cube("body", "torso", [-5.0, 12.0, -3.5], [5.0, 23.0, 3.5], body, &shirt)
        .cube("body", "apron", [-4.0, 10.5, 3.5], [4.0, 21.0, 4.5], body, &apron)
        .cube("body", "strap_r", [-4.0, 20.0, 3.2], [-2.5, 23.2, 4.2], body, &leather_dark)
        .cube("body", "strap_l", [2.5, 20.0, 3.2], [4.0, 23.2, 4.2], body, &leather_dark)
        .cube("body", "belt", [-5.5, 11.5, -4.0], [5.5, 13.5, 4.0], body, &leather_dark)
        .cube("body", "buckle", [-1.2, 11.8, 4.0], [1.2, 13.2, 4.7], glo, &ember)
        .cube("body", "pouch", [-5.9, 9.5, -1.5], [-4.8, 12.5, 1.5], body, &leather)
        .cube("body", "scarf", [-4.6, 21.8, -4.0], [4.6, 23.6, 4.4], body, &paint(|t| solid(pick(&[0x3a0e0a, 0x6e1a12, 0xa82e1c, 0xd44a2a, 0xf07a4a], 0.55 + bevel(t) + if t.x.rem_euclid(4) == 0 { -0.2 } else { 0.0 }, t))))
        .cube("body", "scarf_tail", [1.5, 17.5, 4.3], [3.5, 22.0, 5.0], body, &paint(|t| solid(pick(&[0x3a0e0a, 0x6e1a12, 0xa82e1c, 0xd44a2a, 0xf07a4a], 0.5 + bevel(t), t))))
        .cube("head", "head_block", [-4.0, 23.0, -4.0], [4.0, 31.0, 4.0], body, &head)
        .cube("head", "helmet", [-4.5, 28.5, -4.5], [4.5, 32.5, 4.5], body, &paint(|t| solid(pick(&BRASS, 0.55 + bevel(t) + if t.p[1] > 31.5 { 0.15 } else { 0.0 }, t))))
        .cube("head", "brim", [-5.0, 28.0, -5.0], [5.0, 29.0, 5.5], body, &brass)
        .cube("head", "crest", [-0.75, 32.5, -3.5], [0.75, 34.0, 3.0], body, &iron)
        .cube("head", "strap", [-4.3, 26.2, -4.3], [4.3, 28.0, 4.3], body, &leather_dark)
        .cube("head", "mask", [-2.5, 23.5, 4.0], [2.5, 26.0, 5.0], body, &leather_dark)
        .cube("head", "filter", [-1.0, 23.8, 5.0], [1.0, 25.6, 6.0], body, &iron)
        .cube("goggles", "lens_r", [-3.3, 26.0, 4.1], [-0.5, 28.4, 5.0], glo, &lens)
        .cube("goggles", "lens_l", [0.5, 26.0, 4.1], [3.3, 28.4, 5.0], glo, &lens)
        .locator("head", "head", [0.0, 27.0, 4.5])
        .locator("goggles", "eye", [0.0, 27.2, 5.2]);

    b.cube("kiln", "furnace", [-5.0, 13.0, -10.0], [5.0, 24.0, -3.5], body, &iron)
        .cube("kiln", "lid", [-5.5, 24.0, -10.5], [5.5, 25.0, -3.0], body, &iron_dark)
        .cube("kiln", "gauge", [-6.0, 19.0, -8.0], [-5.0, 21.0, -6.0], body, &brass)
        .cube("grate", "grate_glow", [-3.5, 15.0, -10.6], [3.5, 21.0, -10.0], glo, &grate)
        .cube("grate", "grate_inner", [-3.4, 15.1, -10.0], [3.4, 20.9, -9.5], glo, &glow(0xff7a30, 0.9))
        .cube("chimney", "pipe", [3.0, 24.0, -8.5], [6.0, 35.0, -5.5], body, &iron)
        .cube("chimney", "pipe_band", [2.7, 29.0, -8.8], [6.3, 30.0, -5.2], body, &brass)
        .cube("chimney", "cap", [2.5, 35.0, -9.0], [6.5, 36.5, -5.0], body, &iron_dark)
        .cube("smoke", "ember_tip", [3.5, 36.5, -8.0], [5.5, 37.5, -6.0], glo, &ember)
        .cube_full("smoke", "ember_halo", [1.0, 34.0, -10.5], [8.0, 42.0, -3.5], Z3, Z3, 0.0, hal, 0.5, &halo(0xff8a3a, 0.9), &FACES);

    for (side, sx) in [("r", -1.0f32), ("l", 1.0f32)] {
        let arm = format!("arm_{side}");
        let x0 = if sx < 0.0 { -8.5 } else { 4.5 };
        b.cube(&arm, &format!("{arm}_sleeve"), [x0, 14.0, -2.0], [x0 + 4.0, 22.0, 2.0], body, &shirt)
            .cube(&arm, &format!("{arm}_pauldron"), [x0 - 0.5, 20.5, -2.5], [x0 + 4.5, 23.5, 2.5], body, &iron)
            .cube(&arm, &format!("{arm}_cuff"), [x0 - 0.7, 14.0, -2.7], [x0 + 4.7, 15.5, 2.7], body, &brass)
            .cube(&arm, &format!("{arm}_mitt"), [x0 - 0.5, 10.0, -2.5], [x0 + 4.5, 14.0, 2.5], body, &leather);
    }
    b.cube("hammer", "handle", [-7.5, 11.0, -2.0], [-5.5, 13.0, 13.0], body, &wood)
        .cube("hammer", "head_block", [-9.5, 9.0, 12.0], [-3.5, 16.0, 18.0], body, &iron)
        .cube("hammer", "head_band", [-9.8, 8.7, 14.0], [-3.2, 16.3, 15.0], body, &brass)
        .cube("hammer_hot", "strike_face", [-9.3, 9.2, 18.0], [-3.7, 15.8, 18.7], glo, &ember)
        .cube_full("hammer_hot", "strike_halo", [-11.0, 7.0, 16.0], [-2.0, 18.0, 23.0], Z3, Z3, 0.0, hal, 0.5, &halo(0xff8a3a, 0.7), &FACES)
        .locator("hammer_hot", "hand_r", [-6.5, 12.5, 19.0]);
    b.cube("shield", "shield_rim", [9.2, 6.5, -5.5], [10.3, 19.5, 5.5], body, &brass)
        .cube("shield", "shield_plate", [9.0, 7.0, -5.0], [10.5, 19.0, 5.0], body, &iron)
        .cube("shield", "shield_grill", [10.5, 9.0, -3.5], [11.0, 17.0, 3.5], glo, &slits)
        .locator("shield", "hand_l", [11.5, 13.0, 0.0]);

    for (side, sx) in [("r", -1.0f32), ("l", 1.0f32)] {
        let leg = format!("leg_{side}");
        let x0 = if sx < 0.0 { -4.5 } else { 0.5 };
        b.cube(&leg, &format!("{leg}_trouser"), [x0, 4.0, -2.0], [x0 + 4.0, 12.0, 2.0], body, &trouser)
            .cube(&leg, &format!("{leg}_boot"), [x0 - 0.3, 0.0, -2.3], [x0 + 4.3, 4.0, 3.5], body, &leather)
            .cube(&leg, &format!("{leg}_toe"), [x0 - 0.4, 0.0, 2.6], [x0 + 4.4, 2.5, 3.8], body, &iron);
    }
    b.locator("body", "chest", [0.0, 18.0, 4.8]).locator("body", "overhead", [0.0, 40.0, 0.0]).locator("root", "feet", [0.0, 0.0, 0.0]);

    kiln_anims(&mut b);
    let (bbmodel, sidecar) = b.build();
    Generated { stem: "kiln_tender", bbmodel, sidecar }
}

fn kiln_anims(b: &mut Builder) {
    let a = b.anim("idle", "loop", 3.0);
    a.pos("body", vec![k(0.0, v3(0.0, "math.sin(q.anim_time*120)*0.25", 0.0))])
        .rot("head", vec![k(0.0, v3("math.sin(q.anim_time*120+60)*2", "math.sin(q.anim_time*60)*4", 0.0))])
        .rot("arm_r", vec![k(0.0, v3("-10+math.sin(q.anim_time*120)*2", 0.0, -3.0))])
        .rot("arm_l", vec![k(0.0, v3("-4+math.sin(q.anim_time*120+90)*2", 0.0, 4.0))])
        .scale("smoke", vec![k(0.0, v3("1+math.sin(q.anim_time*360)*0.15", "1+math.sin(q.anim_time*480)*0.2", "1+math.sin(q.anim_time*360)*0.15"))])
        .color("grate", vec![(0.0, [1.0, 0.9, 0.8]), (0.4, [1.2, 1.1, 1.0]), (1.1, [0.95, 0.8, 0.7]), (1.9, [1.25, 1.15, 1.0]), (3.0, [1.0, 0.9, 0.8])])
        .opacity("smoke", vec![(0.0, K::E("0.85+math.sin(q.anim_time*720)*0.15".into()))]);

    let a = b.anim("walk", "loop", 1.0);
    a.rot("leg_r", vec![k(0.0, v3("math.sin(q.anim_time*360)*34", 0.0, 0.0))])
        .rot("leg_l", vec![k(0.0, v3("-math.sin(q.anim_time*360)*34", 0.0, 0.0))])
        .rot("arm_r", vec![k(0.0, v3("-10-math.sin(q.anim_time*360)*24", 0.0, -3.0))])
        .rot("arm_l", vec![k(0.0, v3("math.sin(q.anim_time*360)*24", 0.0, 3.0))])
        .pos("body", vec![k(0.0, v3(0.0, "math.abs(math.cos(q.anim_time*360))*0.7", 0.0))])
        .rot("body", vec![k(0.0, v3(5.0, "math.sin(q.anim_time*360)*4", 0.0))])
        .rot("kiln", vec![k(0.0, v3("math.sin(q.anim_time*720)*2.5", 0.0, 0.0))])
        .rot("chimney", vec![k(0.0, v3("math.sin(q.anim_time*720+90)*4", 0.0, 0.0))]);

    let a = b.anim("swing", "once", 1.0);
    a.rot("arm_r", vec![k(0.0, v3(-10.0, 0.0, -3.0)), k(0.35, v3(-170.0, 10.0, -8.0)), k(0.55, v3(-40.0, -10.0, -4.0)), k(0.75, v3(-45.0, -8.0, -4.0)), k(1.0, v3(-10.0, 0.0, -3.0))])
        .rot("arm_l", vec![k(0.0, z3()), k(0.35, v3(-40.0, 0.0, 10.0)), k(0.55, v3(-20.0, 0.0, 6.0)), k(1.0, z3())])
        .rot("body", vec![k(0.0, z3()), k(0.35, v3(-6.0, -20.0, 0.0)), k(0.55, v3(14.0, 16.0, 0.0)), k(1.0, z3())])
        .rot("leg_r", vec![k(0.0, z3()), k(0.55, v3(-22.0, 0.0, 0.0)), k(1.0, z3())])
        .rot("leg_l", vec![k(0.0, z3()), k(0.55, v3(14.0, 0.0, 0.0)), k(1.0, z3())])
        .color("hammer_hot", vec![(0.0, [1.0, 1.0, 1.0]), (0.5, [1.0, 1.0, 1.0]), (0.58, [1.8, 1.6, 1.4]), (1.0, [1.0, 1.0, 1.0])]);

    let a = b.anim("slam", "once", 1.1);
    for arm in ["arm_r", "arm_l"] {
        a.rot(arm, vec![k(0.0, v3(-10.0, 0.0, 0.0)), k(0.45, v3(-178.0, 0.0, 0.0)), k(0.6, v3(-34.0, 0.0, 0.0)), k(0.85, v3(-36.0, 0.0, 0.0)), k(1.1, v3(-10.0, 0.0, 0.0))]);
    }
    a.rot("arm_l", vec![k(0.0, z3()), k(0.45, v3(0.0, 0.0, -18.0)), k(0.6, v3(0.0, 0.0, -26.0)), k(1.1, z3())]);
    a.rot("body", vec![k(0.0, z3()), k(0.45, v3(-12.0, 0.0, 0.0)), k(0.6, v3(22.0, 0.0, 0.0)), k(0.85, v3(20.0, 0.0, 0.0)), k(1.1, z3())])
        .pos("body", vec![k(0.0, z3()), k(0.6, v3(0.0, -1.5, 0.0)), k(1.1, z3())])
        .rot("leg_r", vec![k(0.0, z3()), k(0.6, v3(-26.0, 0.0, 0.0)), k(1.1, z3())])
        .rot("leg_l", vec![k(0.0, z3()), k(0.6, v3(18.0, 0.0, 0.0)), k(1.1, z3())])
        .color("hammer_hot", vec![(0.0, [1.0, 1.0, 1.0]), (0.55, [1.0, 1.0, 1.0]), (0.62, [2.0, 1.7, 1.4]), (1.1, [1.0, 1.0, 1.0])]);

    let a = b.anim("taunt", "once", 1.2);
    a.rot("arm_r", vec![k(0.0, v3(-10.0, 0.0, -3.0)), k(0.3, v3(-175.0, 0.0, -12.0)), k(0.9, v3(-172.0, 0.0, -10.0)), k(1.2, v3(-10.0, 0.0, -3.0))])
        .rot("arm_l", vec![k(0.0, z3()), k(0.3, v3(-20.0, 0.0, 30.0)), k(0.9, v3(-20.0, 0.0, 30.0)), k(1.2, z3())])
        .rot("head", vec![k(0.0, z3()), k(0.3, v3(-18.0, 0.0, 0.0)), k(0.9, v3(-16.0, 0.0, 0.0)), k(1.2, z3())])
        .rot("body", vec![k(0.0, z3()), k(0.3, v3(-6.0, 0.0, 0.0)), k(1.2, z3())])
        .scale("smoke", vec![k(0.0, s3(1.0)), k(0.3, s3(2.2)), k(0.7, s3(1.4)), k(1.2, s3(1.0))])
        .color("grate", vec![(0.0, [1.0, 1.0, 1.0]), (0.3, [1.8, 1.5, 1.2]), (1.2, [1.0, 1.0, 1.0])]);

    let a = b.anim("block", "hold", 0.4);
    a.rot("arm_l", vec![k(0.0, z3()), k(0.25, v3(-80.0, -30.0, 0.0)), k(0.4, v3(-78.0, -30.0, 0.0))])
        .rot("shield", vec![k(0.0, z3()), k(0.25, v3(0.0, -55.0, 0.0)), k(0.4, v3(0.0, -55.0, 0.0))])
        .rot("arm_r", vec![k(0.0, v3(-10.0, 0.0, -3.0)), k(0.25, v3(-30.0, 0.0, -12.0))])
        .pos("body", vec![k(0.0, z3()), k(0.25, v3(0.0, -1.0, 0.0))])
        .rot("body", vec![k(0.0, z3()), k(0.25, v3(8.0, 10.0, 0.0))])
        .rot("leg_r", vec![k(0.0, z3()), k(0.25, v3(-22.0, 0.0, 6.0))])
        .rot("leg_l", vec![k(0.0, z3()), k(0.25, v3(16.0, 0.0, -6.0))]);

    let a = b.anim("cast_forward", "once", 0.8);
    a.rot("arm_r", vec![k(0.0, v3(-10.0, 0.0, -3.0)), k(0.3, v3(-95.0, 0.0, 0.0)), k(0.5, v3(-92.0, 0.0, 0.0)), k(0.8, v3(-10.0, 0.0, -3.0))])
        .rot("body", vec![k(0.0, z3()), k(0.3, v3(6.0, 14.0, 0.0)), k(0.8, z3())]);

    let a = b.anim("cast_up", "once", 1.0);
    for (arm, z) in [("arm_r", -14.0f32), ("arm_l", 14.0)] {
        a.rot(arm, vec![k(0.0, z3()), k(0.35, v3(-165.0, 0.0, z)), k(0.7, v3(-160.0, 0.0, z)), k(1.0, z3())]);
    }
    a.rot("head", vec![k(0.0, z3()), k(0.35, v3(-14.0, 0.0, 0.0)), k(1.0, z3())]);

    let a = b.anim("channel", "loop", 1.2);
    a.rot("arm_r", vec![k(0.0, v3("-72+math.sin(q.anim_time*300)*4", 0.0, -22.0))])
        .rot("arm_l", vec![k(0.0, v3("-72-math.sin(q.anim_time*300)*4", 0.0, 22.0))])
        .rot("body", vec![k(0.0, v3(4.0, "math.sin(q.anim_time*300)*3", 0.0))])
        .color("grate", vec![(0.0, [1.3, 1.2, 1.0]), (0.6, [1.6, 1.4, 1.1]), (1.2, [1.3, 1.2, 1.0])]);

    let a = b.anim("stagger", "once", 0.8);
    a.rot("body", vec![k(0.0, z3()), k(0.15, v3(-18.0, 0.0, 6.0)), k(0.5, v3(6.0, 0.0, -2.0)), k(0.8, z3())])
        .rot("arm_r", vec![k(0.0, v3(-10.0, 0.0, -3.0)), k(0.15, v3(-50.0, 0.0, -35.0)), k(0.8, v3(-10.0, 0.0, -3.0))])
        .rot("arm_l", vec![k(0.0, z3()), k(0.15, v3(-40.0, 0.0, 35.0)), k(0.8, z3())])
        .rot("head", vec![k(0.0, z3()), k(0.15, v3(-20.0, 0.0, 0.0)), k(0.8, z3())]);

    let a = b.anim("flinch", "once", 0.3);
    a.rot("body", vec![k(0.0, z3()), k(0.08, v3(-7.0, 0.0, 0.0)), k(0.3, z3())]).rot("head", vec![k(0.0, z3()), k(0.08, v3(-10.0, 0.0, 0.0)), k(0.3, z3())]);

    let a = b.anim("dead", "hold", 1.6);
    a.rot("all", vec![k(0.0, z3()), k(0.2, v3(10.0, 0.0, 0.0)), k(0.9, v3(-88.0, 0.0, 4.0)), k(1.05, v3(-80.0, 0.0, 4.0)), k(1.2, v3(-88.0, 0.0, 4.0)), k(1.6, v3(-88.0, 0.0, 4.0))])
        .pos("all", vec![k(0.0, z3()), k(0.9, v3(0.0, 3.6, 0.0)), k(1.6, v3(0.0, 3.6, 0.0))])
        .rot("arm_r", vec![k(0.0, v3(-10.0, 0.0, -3.0)), k(0.9, v3(-20.0, 0.0, -60.0)), k(1.6, v3(-20.0, 0.0, -62.0))])
        .rot("arm_l", vec![k(0.0, z3()), k(0.9, v3(-10.0, 0.0, 55.0)), k(1.6, v3(-10.0, 0.0, 56.0))])
        .rot("hammer", vec![k(0.0, z3()), k(0.9, v3(30.0, 40.0, 0.0))])
        .rot("leg_r", vec![k(0.0, z3()), k(0.9, v3(16.0, 0.0, -6.0))])
        .rot("leg_l", vec![k(0.0, z3()), k(0.9, v3(-10.0, 0.0, 8.0))])
        .rot("head", vec![k(0.0, z3()), k(0.9, v3(-14.0, 22.0, 0.0))])
        .opacity("grate", vec![(0.0, K::N(1.0)), (1.6, K::N(0.15))])
        .opacity("smoke", vec![(0.0, K::N(1.0)), (1.0, K::N(0.0))])
        .opacity("hammer_hot", vec![(0.0, K::N(1.0)), (1.6, K::N(0.1))])
        .color("goggles", vec![(0.0, [1.0, 1.0, 1.0]), (1.2, [0.25, 0.2, 0.2])]);

    let a = b.anim("spawn", "once", 0.6);
    a.scale("all", vec![k(0.0, s3(0.2)), k(0.3, s3(1.15)), k(0.45, s3(0.95)), k(0.6, s3(1.0))]);
}

// ------------------------------------------------------------------ 灯蛾

pub fn lumen_moth() -> Generated {
    let mut b = Builder::new("lumen_moth", 0x4c55_4d4e);
    let body = b.atlas("moth_body", Mode::Lit, 64);
    let glo = b.atlas("moth_glow", Mode::Emissive, 32);
    let hal = b.atlas("moth_halo", Mode::Additive, 16);
    let wing = paint(|t| {
        if !matches!(t.face, Face::Up | Face::Down) {
            return [0, 0, 0, 0];
        }
        let (x, z) = (t.p[0].abs(), t.p[2]);
        // 前翼：椭圆，后翼：较小的椭圆；翼根收窄。
        let (cx, cz, rx, rz) = if z > -0.2 { (5.2, 2.8, 4.0, 2.9) } else { (4.3, -2.4, 2.9, 2.2) };
        let d = ((x - cx) / rx).powi(2) + ((z - cz) / rz).powi(2);
        let root = x < 2.4 && (z - cz).abs() > 1.2;
        if d > 1.0 || root {
            return [0, 0, 0, 0];
        }
        let spot = ((x - cx - 0.6).powi(2) + (z - cz).powi(2)).sqrt();
        let c = if d > 0.72 {
            hex(0x2a2246)
        } else if spot < 0.9 {
            hex(0xfff2b8)
        } else if spot < 1.6 {
            hex(0x30244e)
        } else if ((x * 1.7 + z).floor() as i32).rem_euclid(3) == 0 {
            hex(0xc3b4ff)
        } else {
            mix(hex(0x7f69d8), hex(0xcfc2ff), (1.0 - d).clamp(0.0, 1.0))
        };
        px(c, if d > 0.72 { 0.95 } else { 0.8 })
    });
    let br = flat(BRONZE, 0.55);
    b.bone("moth", "root", [0.0, 8.0, 0.0], Z3)
        .bone("core", "moth", [0.0, 8.0, 0.0], Z3)
        .bone("wing_rf", "moth", [-1.5, 9.0, 0.5], [0.0, -12.0, -18.0])
        .bone("wing_rb", "moth", [-1.5, 8.5, -0.5], [0.0, 18.0, -10.0])
        .bone("wing_lf", "moth", [1.5, 9.0, 0.5], [0.0, 12.0, 18.0])
        .bone("wing_lb", "moth", [1.5, 8.5, -0.5], [0.0, -18.0, 10.0]);
    b.cube("core", "lamp", [-1.0, 6.0, -1.0], [1.0, 10.0, 1.0], glo, &glow(0xf4ffc8, 1.0))
        .cube("moth", "cap_top", [-1.8, 10.0, -1.8], [1.8, 11.0, 1.8], body, &br)
        .cube("moth", "cap_bottom", [-1.8, 5.0, -1.8], [1.8, 6.0, 1.8], body, &br)
        .cube("moth", "hook", [-0.5, 11.0, -0.5], [0.5, 12.5, 0.5], body, &br)
        .cube_rot("moth", "antenna_r", [-1.4, 11.0, 0.6], [-0.9, 14.0, 1.1], [-1.15, 11.0, 0.85], [-25.0, 0.0, 20.0], body, &flat(BRONZE, 0.75))
        .cube_rot("moth", "antenna_l", [0.9, 11.0, 0.6], [1.4, 14.0, 1.1], [1.15, 11.0, 0.85], [-25.0, 0.0, -20.0], body, &flat(BRONZE, 0.75))
        .cube("wing_rf", "wing_rf_m", [-9.0, 8.75, 0.0], [-1.5, 9.25, 5.5], body, &wing)
        .cube("wing_rb", "wing_rb_m", [-7.0, 8.25, -4.5], [-1.5, 8.75, -0.5], body, &wing)
        .cube("wing_lf", "wing_lf_m", [1.5, 8.75, 0.0], [9.0, 9.25, 5.5], body, &wing)
        .cube("wing_lb", "wing_lb_m", [1.5, 8.25, -4.5], [7.0, 8.75, -0.5], body, &wing)
        .cube_full("core", "lamp_halo", [-6.0, 2.0, -6.0], [6.0, 14.0, 6.0], Z3, Z3, 0.0, hal, 0.5, &halo(0xe8ff9a, 0.8), &FACES);
    for name in ["chest", "hand_r", "hand_l", "head", "eye"] {
        let p = match name {
            "hand_r" | "hand_l" => [0.0, 8.0, 1.5],
            "head" | "eye" => [0.0, 11.0, 1.0],
            _ => [0.0, 8.0, 0.0],
        };
        b.locator("core", name, p);
    }
    b.locator("root", "feet", [0.0, 0.0, 0.0]).locator("moth", "overhead", [0.0, 17.0, 0.0]);

    let flap = "math.sin(q.anim_time*720)*38";
    let a = b.anim("idle", "loop", 0.5);
    a.rot("wing_rf", vec![k(0.0, v3(0.0, 0.0, flap))])
        .rot("wing_rb", vec![k(0.0, v3(0.0, 0.0, "math.sin(q.anim_time*720-30)*30"))])
        .rot("wing_lf", vec![k(0.0, v3(0.0, 0.0, format!("-({flap})")))])
        .rot("wing_lb", vec![k(0.0, v3(0.0, 0.0, "-math.sin(q.anim_time*720-30)*30"))])
        .pos("moth", vec![k(0.0, v3(0.0, "math.sin(q.anim_time*720+90)*0.6", 0.0))])
        .opacity("core", vec![(0.0, K::E("0.85+math.sin(q.anim_time*1440)*0.15".into()))]);
    let a = b.anim("walk", "loop", 0.4);
    a.rot("wing_rf", vec![k(0.0, v3(0.0, 0.0, "math.sin(q.anim_time*900)*44"))])
        .rot("wing_rb", vec![k(0.0, v3(0.0, 0.0, "math.sin(q.anim_time*900-30)*34"))])
        .rot("wing_lf", vec![k(0.0, v3(0.0, 0.0, "-math.sin(q.anim_time*900)*44"))])
        .rot("wing_lb", vec![k(0.0, v3(0.0, 0.0, "-math.sin(q.anim_time*900-30)*34"))])
        .rot("moth", vec![k(0.0, v3(14.0, 0.0, 0.0))]);
    let a = b.anim("cast_forward", "once", 0.5);
    a.rot("moth", vec![k(0.0, z3()), k(0.15, v3(28.0, 0.0, 0.0)), k(0.5, z3())])
        .scale("core", vec![k(0.0, s3(1.0)), k(0.15, s3(1.5)), k(0.5, s3(1.0))])
        .color("core", vec![(0.0, [1.0, 1.0, 1.0]), (0.15, [1.6, 1.6, 1.4]), (0.5, [1.0, 1.0, 1.0])]);
    let a = b.anim("flinch", "once", 0.25);
    a.pos("moth", vec![k(0.0, z3()), k(0.06, v3(0.0, 1.0, -1.0)), k(0.25, z3())]);
    let a = b.anim("dead", "hold", 1.0);
    a.pos("moth", vec![k(0.0, z3()), k(0.2, v3(0.0, 1.0, 0.0)), k(0.8, v3(0.0, -6.5, 0.0)), k(1.0, v3(0.0, -6.5, 0.0))])
        .rot("moth", vec![k(0.0, z3()), k(0.8, v3(0.0, 30.0, 80.0)), k(1.0, v3(0.0, 30.0, 84.0))])
        .rot("wing_rf", vec![k(0.0, z3()), k(0.6, v3(0.0, 0.0, 50.0))])
        .rot("wing_lf", vec![k(0.0, z3()), k(0.6, v3(0.0, 0.0, -50.0))])
        .opacity("core", vec![(0.0, K::N(1.0)), (0.9, K::N(0.0))]);
    let a = b.anim("spawn", "once", 0.6);
    a.scale("moth", vec![k(0.0, s3(0.05)), k(0.35, s3(1.25)), k(0.6, s3(1.0))])
        .rot("moth", vec![k(0.0, v3(0.0, -180.0, 0.0)), k(0.6, z3())])
        .color("core", vec![(0.0, [2.0, 2.0, 2.0]), (0.6, [1.0, 1.0, 1.0])]);

    let (bbmodel, sidecar) = b.build();
    Generated { stem: "lumen_moth", bbmodel, sidecar }
}
