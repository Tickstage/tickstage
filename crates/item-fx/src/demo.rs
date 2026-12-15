//! 原创示例资源包「水晶涟漪」（crystal_ripple）的生成器，以及配套时间线。
//!
//! 六帧，每帧是独立的物品定义 + 独立模型，几何（元素数量/位置/旋转）、纹理与 UV 都不同：
//! 点燃 → 裂生 → 绽放 → 波荡 → 飞散 → 消隐。所有纹理均为程序生成。

use crate::texture::encode_png;
use serde_json::{json, Value};
use std::f32::consts::PI;
use std::fs;
use std::io;
use std::path::Path;

pub const NAMESPACE: &str = "crystal_ripple";
pub const FRAME_COUNT: usize = 6;
/// 1.21.11 的资源包版本。
pub const PACK_FORMAT: u32 = 75;

pub fn frame_item_id(i: usize) -> String {
    format!("{NAMESPACE}:ripple/f{i}")
}

fn tex_id(name: &str) -> String {
    format!("{NAMESPACE}:item/crystal_ripple/{name}")
}

// ---------------- 纹理 ----------------

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

fn px(c: [f32; 3], a: f32) -> [u8; 4] {
    [c[0].clamp(0.0, 255.0) as u8, c[1].clamp(0.0, 255.0) as u8, c[2].clamp(0.0, 255.0) as u8, a.clamp(0.0, 255.0).round() as u8]
}

fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| f(x, y)).collect()
}

/// 晶体刻面：自上而下冰蓝→深靛，斜向刻面高光与暗纹，四周描边。完全不透明。
pub fn shard_texture() -> Vec<u8> {
    image(16, 16, |x, y| {
        let t = y as f32 / 15.0;
        let mut c = mix([196.0, 248.0, 255.0], [38.0, 64.0, 148.0], t.powf(0.8));
        if (x + y) % 7 == 0 {
            c = mix(c, [255.0; 3], 0.45);
        }
        if (x + 16 - y) % 9 == 0 {
            c = mix(c, [20.0, 24.0, 70.0], 0.35);
        }
        if x == 0 || x == 15 {
            c = mix(c, [16.0, 20.0, 60.0], 0.45);
        }
        if [(4, 3), (11, 6), (7, 12), (2, 9)].contains(&(x, y)) {
            c = [255.0; 3];
        }
        px(c, 255.0)
    })
}

/// 能量核心：4 帧脉动（16×64 竖条），配 `.png.mcmeta` 插值动画。
pub fn core_texture() -> Vec<u8> {
    let mut out = Vec::new();
    for f in 0..4 {
        let p = f as f32 / 3.0;
        out.extend(image(16, 16, |x, y| {
            let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt();
            let i = (1.0 - d / (6.5 + 2.0 * p)).clamp(0.0, 1.0);
            let mut c = mix([84.0, 52.0, 196.0], [232.0, 255.0, 255.0], i.powf(0.7));
            let ring = (d - (3.0 + 2.5 * p)).abs();
            if ring < 0.8 {
                c = mix(c, [255.0, 255.0, 255.0], 0.6 * (1.0 - ring / 0.8));
            }
            px(c, 255.0)
        }));
    }
    out
}

pub const CORE_MCMETA: &str = "{\n  \"animation\": {\n    \"frametime\": 2,\n    \"interpolate\": true,\n    \"frames\": [0, 1, 2, 3, 2, 1]\n  }\n}\n";

/// 涟漪环：64×64，四个象限（各 32×32）是四种强度/形态的环，带半透明 alpha。
pub fn ripple_texture() -> Vec<u8> {
    // (环宽, 最大 alpha, 颜色, 断续频率, 断续阈值, 内部填充 alpha)
    let q: [(f32, f32, [f32; 3], f32, f32, f32); 4] = [
        (1.4, 235.0, [176.0, 252.0, 255.0], 0.0, -2.0, 0.0),
        (2.8, 220.0, [140.0, 222.0, 255.0], 0.0, -2.0, 56.0),
        (3.8, 220.0, [176.0, 198.0, 255.0], 8.0, 0.55, 30.0),
        (2.8, 200.0, [228.0, 184.0, 255.0], 12.0, 0.15, 0.0),
    ];
    image(64, 64, |x, y| {
        let (qi, lx, ly) = ((x / 32 + (y / 32) * 2) as usize, (x % 32) as f32, (y % 32) as f32);
        let (w, amax, col, freq, thr, fill) = q[qi];
        let (dx, dy) = (lx - 15.5, ly - 15.5);
        let d = (dx * dx + dy * dy).sqrt();
        let ang = dy.atan2(dx);
        let mut a = amax * (-((d - 13.0) / w).powi(2)).exp();
        if freq > 0.0 && (freq * ang).sin() < thr {
            a *= 0.15;
        }
        if d < 13.0 {
            a = a.max(fill * (d / 13.0));
        }
        if d > 15.5 {
            a = 0.0;
        }
        let a = if a < 3.0 { 0.0 } else { a };
        px(mix(col, [255.0; 3], (a / 255.0).powi(3)), a)
    })
}

/// 四芒星火花：镂空（alpha 只有 0/255）。
pub fn spark_texture() -> Vec<u8> {
    image(16, 16, |x, y| {
        let (dx, dy) = ((x as i32 - 7).abs().min((x as i32 - 8).abs()), (y as i32 - 7).abs().min((y as i32 - 8).abs()));
        let on = (dx == 0 && dy <= 6) || (dy == 0 && dx <= 6) || (dx <= 1 && dy <= 1) || (dx == 1 && dy <= 3) || (dy == 1 && dx <= 3);
        if !on {
            return [0, 0, 0, 0];
        }
        let t = (dx.max(dy) as f32 / 6.0).clamp(0.0, 1.0);
        px(mix([255.0, 255.0, 255.0], [120.0, 230.0, 255.0], t), 255.0)
    })
}

// ---------------- 模型几何 ----------------

/// 保留 3 位小数并转为 f64，避免 JSON 里出现 `6.800000190734863` 这类 f32 展宽噪声。
fn r1(v: f32) -> f64 {
    (v as f64 * 1000.0).round() / 1000.0
}

fn v3(a: [f32; 3]) -> Value {
    json!([r1(a[0]), r1(a[1]), r1(a[2])])
}

/// 六面同一纹理，侧面取 `side` 竖条、上下取 `cap` 方块（像素 UV，显式给出以免元素越出 0..16 时自动 UV 越界）。
fn faces(tex: &str, side: [f32; 4], cap: [f32; 4]) -> Value {
    let s = json!({"texture": tex, "uv": side});
    let c = json!({"texture": tex, "uv": cap});
    json!({"down": c, "up": c, "north": s, "south": s, "west": s, "east": s})
}

fn element(from: [f32; 3], to: [f32; 3], faces: Value, emission: u8, rotation: Option<Value>) -> Value {
    let mut e = json!({"from": v3(from), "to": v3(to), "faces": faces});
    if emission > 0 {
        e["light_emission"] = json!(emission);
    }
    if let Some(r) = rotation {
        e["rotation"] = r;
    }
    e
}

/// 竖直晶柱。
/// `band` 选取核心纹理的取样带（逐帧不同，演示 UV 随帧变化）。
fn prism(c: [f32; 3], w: f32, h: f32, emission: u8, rotation: Value, band: f32) -> Value {
    let side = [3.0 + band, 0.0, 13.0 - band, 16.0];
    let cap = [4.0 + band, 4.0 + band, 12.0 - band, 12.0 - band];
    element([c[0] - w / 2.0, c[1], c[2] - w / 2.0], [c[0] + w / 2.0, c[1] + h, c[2] + w / 2.0], faces("#core", side, cap), emission, Some(rotation))
}

/// 环向分布的碎晶：沿 `a` 方向向外倾斜 `tilt` 度。基本方位用旧写法单轴旋转，斜向用 1.21.11 多轴写法。
#[allow(clippy::too_many_arguments)]
fn shard(a_deg: f32, radius: f32, y0: f32, h: f32, w: f32, tilt: f32, emission: u8, col: f32) -> Value {
    let a = a_deg.to_radians();
    let (cx, cz) = (8.0 + radius * a.cos(), 8.0 + radius * a.sin());
    let origin = v3([cx, y0, cz]);
    let k = ((a_deg.rem_euclid(360.0)) / 45.0).round() as i32 % 8;
    let rot = match k {
        0 => json!({"origin": origin, "axis": "z", "angle": -tilt}),
        2 => json!({"origin": origin, "axis": "x", "angle": tilt}),
        4 => json!({"origin": origin, "axis": "z", "angle": tilt}),
        6 => json!({"origin": origin, "axis": "x", "angle": -tilt}),
        _ => json!({"origin": origin, "x": r1(tilt * a.sin() * 0.8), "y": 45, "z": r1(-tilt * a.cos() * 0.8)}),
    };
    element([cx - w / 2.0, y0, cz - w / 2.0], [cx + w / 2.0, y0 + h, cz + w / 2.0], faces("#shard", [col, 0.0, col + 6.0, 16.0], [col, 5.0, col + 6.0, 11.0]), emission, Some(rot))
}

/// 水平涟漪面（上下两面），`quadrant` 选取 ripple 纹理的象限，`uv_rot` 为面 UV 旋转。
fn ripple(r: f32, y: f32, quadrant: usize, uv_rot: u32, emission: u8) -> Value {
    let (u, v) = ((quadrant % 2) as f32 * 8.0, (quadrant / 2) as f32 * 8.0);
    let uv = json!([u, v, u + 8.0, v + 8.0]);
    let face = json!({"texture": "#ripple", "uv": uv, "rotation": uv_rot, "tintindex": 0});
    element([8.0 - r, y, 8.0 - r], [8.0 + r, y, 8.0 + r], json!({"up": face, "down": face}), emission, None)
}

/// 十字交叉的火花面片（两片零厚度面，绕 Y 转 45°）。
fn spark(c: [f32; 3], s: f32) -> Vec<Value> {
    let rot = json!({"origin": v3(c), "axis": "y", "angle": 45});
    let fz = json!({"texture": "#spark", "uv": [0, 0, 16, 16]});
    vec![
        element([c[0] - s, c[1] - s, c[2]], [c[0] + s, c[1] + s, c[2]], json!({"north": fz, "south": fz}), 15, Some(rot.clone())),
        element([c[0], c[1] - s, c[2] - s], [c[0], c[1] + s, c[2] + s], json!({"west": fz, "east": fz}), 15, Some(rot)),
    ]
}

fn ring_points(n: usize, phase: f32) -> impl Iterator<Item = f32> {
    (0..n).map(move |i| phase + 360.0 * i as f32 / n as f32)
}

/// 第 `i` 帧的 elements。
pub fn frame_elements(i: usize) -> Vec<Value> {
    let y45 = |c: [f32; 3]| json!({"origin": v3(c), "axis": "y", "angle": 45});
    let mut e = Vec::new();
    match i {
        // 点燃：细高能量核 + 两枚侧晶 + 极小涟漪
        0 => {
            e.push(prism([8.0, 3.0, 8.0], 2.0, 10.0, 15, y45([8.0, 8.0, 8.0]), 0.0));
            e.push(shard(0.0, 2.2, 3.0, 4.0, 1.2, 22.5, 12, 1.0));
            e.push(shard(180.0, 2.2, 3.0, 4.0, 1.2, 22.5, 12, 1.0));
            e.push(ripple(2.5, 3.0, 0, 0, 10));
        }
        // 裂生：核心变粗变高，四枚基本方位碎晶外倾 22.5°
        1 => {
            e.push(prism([8.0, 2.0, 8.0], 3.0, 12.0, 15, y45([8.0, 8.0, 8.0]), 1.0));
            for a in ring_points(4, 0.0) {
                e.push(shard(a, 4.5, 2.5, 5.5, 1.6, 22.5, 12, 3.0));
            }
            e.push(ripple(5.0, 2.5, 0, 0, 12));
        }
        // 绽放：核心收缩并多轴扭转，八枚碎晶外倾 45°，环变厚
        2 => {
            e.push(prism([8.0, 4.0, 8.0], 2.4, 8.0, 15, json!({"origin": [8, 8, 8], "x": 15, "y": 45, "z": 10}), 2.0));
            for a in ring_points(8, 0.0) {
                e.push(shard(a, 7.0, 2.0, 6.0, 1.8, 45.0, 10, 5.0));
            }
            e.push(ripple(8.5, 2.0, 1, 0, 12));
        }
        // 波荡：核心化为悬浮小晶，碎晶贴地大幅外倒，出现火花
        3 => {
            e.push(prism([8.0, 9.0, 8.0], 1.2, 1.6, 15, y45([8.0, 9.8, 8.0]), 3.5));
            for a in ring_points(8, 22.5) {
                e.push(shard(a, 11.0, 1.5, 4.0, 1.2, 67.5, 8, 7.0));
            }
            for a in ring_points(4, 45.0) {
                let r = a.to_radians();
                e.extend(spark([8.0 + 8.5 * r.cos(), 7.5, 8.0 + 8.5 * r.sin()], 1.5));
            }
            e.push(ripple(12.0, 1.5, 2, 0, 13));
        }
        // 飞散：十二枚碎片上抛，环展开并换 UV 旋转
        4 => {
            for (k, a) in ring_points(12, 15.0).enumerate() {
                let y = 3.0 + (k % 3) as f32 * 2.5;
                e.push(shard(a, 14.0 + (k % 2) as f32 * 1.5, y, 1.6, 1.0, 30.0 + (k % 4) as f32 * 15.0, 9, 9.0));
            }
            for a in ring_points(6, 0.0) {
                let r = a.to_radians();
                e.extend(spark([8.0 + 12.0 * r.cos(), 10.0, 8.0 + 12.0 * r.sin()], 1.2));
            }
            e.push(ripple(16.0, 1.0, 2, 90, 12));
        }
        // 消隐：只剩高处余火与最淡的断续环
        _ => {
            for (k, a) in ring_points(6, 30.0).enumerate() {
                let r = a.to_radians();
                let y = 12.0 + (k % 2) as f32 * 2.0;
                e.extend(spark([8.0 + 17.0 * r.cos(), y, 8.0 + 17.0 * r.sin()], 0.9));
            }
            e.push(ripple(20.0, 0.5, 3, 180, 10));
        }
    }
    e
}

pub fn base_model() -> Value {
    json!({
        "textures": {
            "particle": "#shard",
            "shard": tex_id("shard"),
            "core": tex_id("core"),
            "ripple": tex_id("ripple"),
            "spark": tex_id("spark")
        },
        "display": {
            "head": {"rotation": [0, 0, 0], "translation": [0, -2, 0], "scale": [1.6, 1.6, 1.6]},
            "thirdperson_righthand": {"rotation": [-20, 45, 0], "translation": [0, 3, 1.5], "scale": [0.5, 0.5, 0.5]},
            "fixed": {"rotation": [-90, 0, 0], "translation": [0, 0, -2], "scale": [0.6, 0.6, 0.6]},
            "ground": {"translation": [0, 2, 0], "scale": [0.4, 0.4, 0.4]},
            "gui": {"rotation": [30, 225, 0], "scale": [0.45, 0.45, 0.45]}
        }
    })
}

fn frame_tint(i: usize) -> [f64; 3] {
    let t = i as f32 / (FRAME_COUNT - 1) as f32;
    let c = mix([0.72, 1.0, 1.0], [1.0, 0.68, 0.96], t);
    [r1(c[0]), r1(c[1]), r1(c[2])]
}

fn pretty(v: &Value) -> Vec<u8> {
    let mut s = serde_json::to_string_pretty(v).expect("JSON 可序列化");
    s.push('\n');
    s.into_bytes()
}

/// 生成完整资源包的所有文件：(相对路径, 内容)。
pub fn pack_files() -> Vec<(String, Vec<u8>)> {
    let ns = NAMESPACE;
    let mut files = vec![
        (
            "pack.mcmeta".to_string(),
            pretty(&json!({"pack": {"description": "Crystal Ripple：原创六帧水晶涟漪（studio-item-fx 示例，Java 1.21.11）", "min_format": PACK_FORMAT, "max_format": PACK_FORMAT}})),
        ),
        (format!("assets/{ns}/textures/item/crystal_ripple/shard.png"), encode_png(16, 16, &shard_texture())),
        (format!("assets/{ns}/textures/item/crystal_ripple/core.png"), encode_png(16, 64, &core_texture())),
        (format!("assets/{ns}/textures/item/crystal_ripple/core.png.mcmeta"), CORE_MCMETA.as_bytes().to_vec()),
        (format!("assets/{ns}/textures/item/crystal_ripple/ripple.png"), encode_png(64, 64, &ripple_texture())),
        (format!("assets/{ns}/textures/item/crystal_ripple/spark.png"), encode_png(16, 16, &spark_texture())),
        (format!("assets/{ns}/models/item/crystal_ripple/base.json"), pretty(&base_model())),
    ];
    for i in 0..FRAME_COUNT {
        let model = json!({"parent": format!("{ns}:item/crystal_ripple/base"), "elements": frame_elements(i)});
        files.push((format!("assets/{ns}/models/item/crystal_ripple/f{i}.json"), pretty(&model)));
        let t = frame_tint(i);
        let item = json!({"model": {"type": "minecraft:model", "model": format!("{ns}:item/crystal_ripple/f{i}"), "tints": [{"type": "minecraft:constant", "value": [t[0], t[1], t[2]]}]}});
        files.push((format!("assets/{ns}/items/ripple/f{i}.json"), pretty(&item)));
    }
    // 复合模型示例：首帧 + 缩小上移的末帧叠加。
    let halo = json!({"model": {"type": "minecraft:composite", "models": [
        {"type": "minecraft:model", "model": format!("{ns}:item/crystal_ripple/f0")},
        {"type": "minecraft:model", "model": format!("{ns}:item/crystal_ripple/f5"), "transformation": {"translation": [0, 0.25, 0], "left_rotation": [0, 0, 0, 1], "scale": [0.8, 0.8, 0.8], "right_rotation": [0, 0, 0, 1]}}
    ]}});
    files.push((format!("assets/{ns}/items/ripple/halo.json"), pretty(&halo)));
    files
}

/// 把资源包写入 `dir`（覆盖同名文件，不删除其他文件）。
pub fn write_pack(dir: &Path) -> io::Result<()> {
    for (rel, bytes) in pack_files() {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, bytes)?;
    }
    Ok(())
}

/// 配套时间线。`copies = 0` 为基础样例；`copies > 0` 时在外圈追加 N 个错峰生成的涟漪（扩展/压力样例）。
///
/// 基础样例：
/// - `ripple`：tick 0 生成，寿命 6 tick；tick 1..=5 每 tick 换一个物品模型；tick 1 起 transformation 用 5 tick
///   放大并旋转 60°（生成同 tick 的插值在客户端无效，所以从 tick 1 开始）；tick 4 起亮度覆盖降为
///   方块光 6、天空光 4（入夜感：普通元素变暗，`light_emission` 高的核心仍亮）。`item_display = head`。
/// - `echo`：tick 2 生成、寿命 4 但在 tick 5 被取消；`item_display = thirdperson_righthand`；
///   tick 3 带 2 tick 传送插值平移，并延迟 1 tick 开始缩放插值。
pub fn timeline_json(copies: u32) -> Value {
    let models: Vec<Value> = (1..FRAME_COUNT).map(|i| json!({"tick": i, "itemModel": frame_item_id(i)})).collect();
    let mut main_updates = vec![json!({
        "tick": 1,
        "interpolationDuration": 5,
        "startInterpolation": 0,
        "transformation": {"translation": [0, 0.1, 0], "left_rotation": {"angle": r1(PI / 3.0), "axis": [0, 1, 0]}, "scale": [1.25, 1.25, 1.25], "right_rotation": [0, 0, 0, 1]}
    })];
    main_updates.extend(models.iter().cloned());
    main_updates.push(json!({"tick": 4, "brightness": {"block": 6, "sky": 4}}));
    let mut entities = vec![
        json!({
            "id": "ripple",
            "spawnTick": 0,
            "lifetime": 6,
            "itemModel": frame_item_id(0),
            "itemDisplay": "head",
            "position": [0, 1.1, 0],
            "transformation": {"translation": [0, 0, 0], "left_rotation": [0, 0, 0, 1], "scale": [0.9, 0.9, 0.9], "right_rotation": [0, 0, 0, 1]},
            "brightness": {"block": 15, "sky": 15},
            "updates": main_updates
        }),
        json!({
            "id": "echo",
            "spawnTick": 2,
            "lifetime": 4,
            "cancelTick": 5,
            "itemModel": frame_item_id(2),
            "itemDisplay": "thirdperson_righthand",
            "position": [1.6, 0.9, 0.4],
            "yaw": 30,
            "brightness": {"block": 12, "sky": 15},
            "updates": [
                {"tick": 3, "itemModel": frame_item_id(3), "position": [1.9, 1.3, 0.4], "teleportDuration": 2,
                 "interpolationDuration": 2, "startInterpolation": 1,
                 "transformation": {"scale": [1.4, 1.4, 1.4]}},
                {"tick": 4, "itemModel": frame_item_id(4)}
            ]
        }),
    ];
    for k in 0..copies {
        let a = 2.0 * PI * k as f32 / copies.max(1) as f32;
        let spawn = 2 + 2 * k;
        let mut ups: Vec<Value> = (1..FRAME_COUNT).map(|i| json!({"tick": spawn as usize + i, "itemModel": frame_item_id(i)})).collect();
        ups.push(json!({"tick": spawn + 1, "interpolationDuration": 5, "transformation": {"scale": [0.9, 0.9, 0.9], "left_rotation": {"angle": r1(a), "axis": [0, 1, 0]}}}));
        entities.push(json!({
            "id": format!("ring{k}"),
            "spawnTick": spawn,
            "lifetime": FRAME_COUNT,
            "itemModel": frame_item_id(0),
            "position": [r1(3.2 * a.cos()), 0.5, r1(3.2 * a.sin())],
            "transformation": {"scale": [0.5, 0.5, 0.5]},
            "brightness": {"block": 13, "sky": 15},
            "updates": ups
        }));
    }
    json!({
        "version": 1,
        "pack": "crystal_ripple_pack",
        "meta": {"title": "水晶涟漪", "note": "6 tick ItemDisplay 逐 tick 切换 item_model；由 studio_item_fx::demo::timeline_json 生成"},
        "entities": entities
    })
}

pub fn timeline_file_bytes(copies: u32) -> Vec<u8> {
    pretty(&timeline_json(copies))
}
