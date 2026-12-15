//! Tickstage 自有粒子贴图。用局部像素坐标构造轮廓、色带和消散序列，
//! 与场景、播放文件、随机种子及任何外部资源均无关。透明区保留在四边形内。

use studio_render::Image;

const WHITE: [u8; 4] = [255; 4];
const CLEAR: [u8; 4] = [0; 4];

/// 返回行优先 RGBA8 帧。顺序与 `Sprite` 一致；非白名单粒子返回空列表。
pub fn original_sprites(kind: &str) -> Vec<Image> {
    let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
    let draw = |count: usize, side: u32, paint: &dyn Fn(usize, f32, f32) -> [u8; 4]| {
        (0..count)
            .map(|i| {
                let mut image = Image::new(side, side);
                let coord = |k: u32| (k as f32 + 0.5) * (16.0 / side as f32) - 8.0;
                for (p, rgba) in image.data.chunks_exact_mut(4).enumerate() {
                    let x = coord(p as u32 % side);
                    let y = coord(p as u32 / side);
                    rgba.copy_from_slice(&paint(i, x, y));
                }
                image
            })
            .collect()
    };
    match kind {
        "dust"
        | "dust_color_transition"
        | "snowflake"
        | "white_ash"
        | "portal"
        | "reverse_portal" => {
            let reverse = matches!(kind, "portal" | "reverse_portal");
            draw(8, 16, &|i, x, y| {
                grain(if reverse { 7 - i } else { i }, x, y)
            })
        }
        "end_rod" | "totem_of_undying" => draw(8, 16, &glint),
        "firework" => draw(8, 16, &|i, x, y| star(x, y, 7.5 - 0.875 * i as f32, 2.0)),
        "glow" | "electric_spark" => draw(1, 16, &|_, x, y| star(x, y, 6.5, 2.5)),
        "crit" | "enchanted_hit" => draw(1, 16, &|_, x, y| {
            let d = (x.abs() - y.abs()).abs();
            if d > 1.0 || x.abs() + y.abs() > 12.0 {
                CLEAR
            } else if kind == "crit" {
                [230, 170, 115, 255]
            } else {
                WHITE
            }
        }),
        "flash" => draw(FLASH_LEVELS - 1, 32, &|i, x, y| {
            // 光晕有柔边。保留中心对称性，负半宽时旋转半圈不会改变外观。
            let v = (1.0 - (x * x + y * y) / 64.0).max(0.0);
            let a = (255.0 * v.powi(3)).round() as u8;
            if f32::from(a) / 255.0 < (i + 1) as f32 / FLASH_LEVELS as f32 {
                CLEAR
            } else {
                [255, 255, 255, a]
            }
        }),
        "flame" | "small_flame" | "soul_fire_flame" => {
            draw(1, 16, &|_, x, y| flame(x, y, kind == "soul_fire_flame"))
        }
        "enchant" => draw(26, 16, &glyph),
        // 以下类型仅有通用运动模型，贴图也只按形态分组。
        "gust" | "small_gust" | "sonic_boom" | "entity_effect" => draw(8, 16, &|i, x, y| {
            let radius = 1.0 + i as f32 * 0.9;
            if (x.hypot(y) - radius).abs() < 1.0 {
                [255, 255, 255, 224 - i as u8 * 24]
            } else {
                CLEAR
            }
        }),
        "cloud" | "squid_ink" | "glow_squid_ink" => draw(8, 16, &|i, x, y| {
            let d = ((x + 2.0).hypot(y - 1.0) - 5.0).min((x - 2.0).hypot(y + 1.0) - 4.5);
            if d > 0.0 {
                return CLEAR;
            }
            let a = 208 - i as u8 * 23;
            match kind {
                "squid_ink" => [27, 23, 43, a],
                "glow_squid_ink" => [37, 162, 146, a],
                _ => [255, 255, 255, a],
            }
        }),
        _ => {
            let rgb = match kind {
                "cherry_leaves" => [255, 165, 193],
                "happy_villager" => [78, 231, 80],
                "scrape" => [86, 188, 152],
                "soul" | "sculk_soul" => [86, 239, 243],
                "trial_spawner_detection" | "wax_on" => [255, 174, 64],
                "wax_off" => [255; 3],
                "ominous_spawning" => [102, 157, 221],
                "witch" => [167, 66, 213],
                _ => return Vec::new(),
            };
            draw(8, 16, &|i, x, y| {
                let alpha = star(x, y, 7.0 - i as f32 * 0.75, 1.5)[3];
                [rgb[0], rgb[1], rgb[2], alpha]
            })
        }
    }
}

// 通用渲染器仅剔除接近全透明的像素。闪光是在顶点色调制后按 0.1 截断，
// 将贴图 alpha 下限离散到若干档，避免消散时低亮度光晕覆盖整个四边形。
const FLASH_LEVELS: usize = 32;

pub(super) fn flash_frame(count: u32, alpha: f32) -> u32 {
    if count != FLASH_LEVELS as u32 - 1 {
        return 0;
    }
    ((0.1 / alpha * FLASH_LEVELS as f32).round() as u32).clamp(1, count) - 1
}

// 按交错的粗网格在尘粒外缘留孔。各帧共用格点，消散时只收缩半径，不让亮点跳位。
fn grain(i: usize, x: f32, y: f32) -> [u8; 4] {
    let (u, v) = ((x + 8.0) as u32 / 2, (y + 8.0) as u32 / 2);
    let r = x.hypot(y);
    let occupied = r < 1.5 || (u + v) % 2 == 0 || (2 * u + v) % 5 == 0;
    if occupied && r <= 8.0 - i as f32 {
        WHITE
    } else {
        CLEAR
    }
}

// 初始菱形亮斑，逐步收拢为带短光芒的星点，最后只留下中心。
fn glint(i: usize, x: f32, y: f32) -> [u8; 4] {
    let d = match i {
        0 | 1 => x.abs() + y.abs() - (6.0 - i as f32),
        2 | 3 => x.hypot(y) - (5.25 - 0.5 * i as f32),
        _ => return star(x, y, 7.5 - 0.875 * i as f32, 1.25),
    };
    if d <= 0.0 {
        WHITE
    } else {
        CLEAR
    }
}

fn star(x: f32, y: f32, radius: f32, core: f32) -> [u8; 4] {
    let far = x.abs().max(y.abs());
    let near = x.abs().min(y.abs());
    if far <= radius && (near < 1.0 || far + near * 0.5 <= core + 0.5) {
        WHITE
    } else {
        CLEAR
    }
}

fn flame(x: f32, y: f32, soul: bool) -> [u8; 4] {
    let palette = if soul {
        [
            [15, 121, 154, 255],
            [27, 210, 215, 255],
            [149, 255, 246, 255],
            [236, 255, 255, 255],
        ]
    } else {
        [
            [228, 72, 13, 255],
            [255, 149, 16, 255],
            [255, 226, 66, 255],
            [255, 255, 201, 255],
        ]
    };
    // 火舌向上收尖，内焰靠近底部，少量离散火星。
    if (x == -3.5 && y == -5.5) || (x == -2.5 && y == -6.5) {
        return palette[1];
    }
    let center = (y * 0.55).sin() * (2.0 - y).max(0.0) * 0.24;
    let radius = if y < 1.0 {
        (y + 8.0) * 0.56
    } else {
        5.0 - 0.15 * (y - 1.0).powi(2)
    };
    let depth = radius - (x - center).abs();
    if depth <= 0.0 {
        CLEAR
    } else {
        palette[(depth * 0.8).min(3.0) as usize]
    }
}

// 双竖线间按位组合短横、斜笔和悬点，构造一组原创抽象符号。
fn glyph(i: usize, x: f32, y: f32) -> [u8; 4] {
    let (u, v) = (x as i32, y as i32);
    let bits = i + 1;
    let ink = ((-4..=-3).contains(&u) && (-5..=5).contains(&v))
        || ((-3..=3).contains(&u) && (u - v).abs() <= 1)
        || (bits & 1 != 0 && (3..=4).contains(&u) && (-4..=4).contains(&v))
        || (bits & 2 != 0 && (-4..=3).contains(&u) && (-5..=-4).contains(&v))
        || (bits & 4 != 0 && (-3..=4).contains(&u) && (4..=5).contains(&v))
        || (bits & 8 != 0 && (u + v).abs() <= 1 && u.abs() <= 3)
        || (bits & 16 != 0 && (5..=6).contains(&u) && (-6..=-5).contains(&v));
    if ink {
        WHITE
    } else {
        CLEAR
    }
}
