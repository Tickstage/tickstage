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
            studio_render::dust_sprites(reverse)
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
            let a = (255.0 * v * v * v.sqrt()).round() as u8;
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
        "damage_indicator" | "heart" => draw(1, 12, &|_, x, y| {
            let u = x.abs();
            let lobes = (u - 3.2).hypot(y + 2.4);
            if lobes > 3.7 && !(y >= -1. && u + y < 6.6) {
                return CLEAR;
            }
            let light = if x < 0. && y < -2. && lobes < 1.6 {
                1.3
            } else if lobes > 2.7 && y < 0. || u + y > 5. {
                0.43
            } else {
                1.
            };
            let rgb = if kind == "damage_indicator" {
                [93., 31., 22.]
            } else {
                [236., 45., 60.]
            };
            let [r, g, b] = rgb.map(|c| (c * light) as u8);
            [r, g, b, 255]
        }),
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

// 初生亮斑收为有棱角的星点，末帧留下方形余烬。
fn glint(i: usize, x: f32, y: f32) -> [u8; 4] {
    // 亮点逐渐收成紧凑的菱形，余辉不留细十字。
    let radius = [6., 5., 4., 3., 3., 2., 2., 1.][i];
    if x.abs() + y.abs() <= radius {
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
        (y + 8.0) * 0.64
    } else {
        5.7 - 0.14 * (y - 1.0).powi(2)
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

/// 解析一个完整的粒子序列。作者包始终优先，单帧缺失时由调用端显式决定回退策略。
/// read_missing 只接收校验过的逻辑路径。常规场景使用空回调，不会查找本机文件。
pub fn pack_sprites(
    root: Option<&std::path::Path>,
    kind: &str,
    mut read_missing: impl FnMut(&str) -> Result<Option<Vec<u8>>, String>,
) -> Result<Vec<Image>, String> {
    use studio_item_fx::ResourceLocation;
    let root = root
        .map(std::path::Path::canonicalize)
        .transpose()
        .map_err(|e| e.to_string())?;
    let mut read = |name: &str| -> Result<Option<Vec<u8>>, String> {
        if let Some(root) = &root {
            match root.join(name).canonicalize() {
                Ok(path) => {
                    if !path.starts_with(root)
                        || !path.is_file()
                        || path.metadata().map_err(|e| e.to_string())?.len()
                            > studio_item_fx::pack::MAX_FILE_BYTES
                    {
                        return Err(format!("粒子资源无效或越界：{name}"));
                    }
                    return std::fs::read(path)
                        .map(Some)
                        .map_err(|e| format!("{name}: {e}"));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{name}: {e}")),
            }
        }
        read_missing(name)
    };
    let id = ResourceLocation::parse(kind)?;
    let Some(def) = read(&format!(
        "assets/{}/particles/{}.json",
        id.namespace, id.path
    ))?
    else {
        return Ok(Vec::new());
    };
    let def: serde_json::Value =
        serde_json::from_slice(&def).map_err(|e| format!("particles/{kind}.json: {e}"))?;
    let mut frames = Vec::new();
    for name in def["textures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
    {
        let id = ResourceLocation::parse(name)?;
        let rel = format!("assets/{}/textures/particle/{}.png", id.namespace, id.path);
        let Some(data) = read(&rel)? else {
            return Ok(Vec::new());
        };
        frames.push(Image::read_png(&data[..]).map_err(|e| format!("{rel}: {e}"))?);
    }
    Ok(frames)
}
