use crate::stage::MATERIALS;
use std::path::PathBuf;
use studio_delivery::fidelity::{Overlay, OverlayOptions};
use studio_item_fx::{
    pack::{AssetFallback, AssetKind},
    ResourceLocation,
};
use studio_render::Image;

pub const GRASS_SIDE: usize = MATERIALS.len();
pub const LOG_TOP: usize = GRASS_SIDE + 1;
pub const BASALT_TOP: usize = GRASS_SIDE + 2;
pub const SLATE_TOP: usize = GRASS_SIDE + 3;

fn read(layers: &[std::sync::Arc<Overlay>], name: &str) -> Result<Image, String> {
    let id = ResourceLocation::parse(&format!("minecraft:{name}"))?;
    for layer in layers.iter().rev() {
        if let Some(bytes) = layer
            .read(AssetKind::Texture, &id)
            .map_err(|e| e.to_string())?
        {
            let size = |offset| {
                bytes
                    .get(offset..offset + 4)
                    .map(|v| u32::from_be_bytes(v.try_into().unwrap()))
                    .unwrap_or(0)
            };
            let (w, h) = (size(16), size(20));
            if w == 0 || w > 512 || h < w || h > 16384 || h % w != 0 {
                return Err(format!("{name} 不支持的贴图尺寸 {w}×{h}"));
            }
            let mut image = Image::read_png(&bytes[..]).map_err(|e| format!("{name}: {e}"))?;
            image.data.truncate((w * w * 4) as usize);
            image.height = w;
            return Ok(image);
        }
    }
    Err(format!("缺少 minecraft:textures/{name}.png"))
}

fn pixel(image: &Image, x: u32, y: u32, size: u32) -> &[u8] {
    let w = image.width;
    let i = ((y * w / size * w + x * w / size) * 4) as usize;
    &image.data[i..i + 4]
}

pub fn atlas(paths: &[PathBuf]) -> Result<Image, String> {
    let layers = paths
        .iter()
        .map(|p| {
            Overlay::new(&OverlayOptions {
                client_jar: Some(p),
                geometry_fallback: false,
            })
            .map_err(|e| format!("{}: {e}", p.display()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let load = |name: &str| read(&layers, name);
    let grass = load("colormap/grass")?;
    let leaves = load("colormap/foliage")?;
    let overlay = load("block/grass_block_side_overlay")?;
    let names = MATERIALS.iter().copied().chain([
        "grass_block_side",
        "oak_log_top",
        "basalt_top",
        "deepslate_top",
    ]);
    let tiles = names
        .map(|name| {
            let block = match name {
                "tile" => "stone_bricks",
                "dark_tile" => "deepslate_tiles",
                "rune" => "chiseled_stone_bricks",
                "mossy" => "mossy_stone_bricks",
                "grass" => "grass_block_top",
                "slate" => "deepslate",
                "water" => "water_still",
                "crystal" => "amethyst_block",
                "wood" => "oak_log",
                "leaves" => "oak_leaves",
                "gold" => "gold_block",
                "basalt" => "basalt_side",
                other => other,
            };
            Ok((name, load(&format!("block/{block}"))?))
        })
        .collect::<Result<Vec<_>, String>>()?;
    assert_eq!(tiles.len().div_ceil(8), MATERIALS.len().div_ceil(8));
    let size = tiles
        .iter()
        .map(|(_, img)| img.width)
        .max()
        .unwrap()
        .max(overlay.width);
    let mut out = Image::new(size * 8, size * (tiles.len() as u32).div_ceil(8));
    for (i, (name, img)) in tiles.iter().enumerate() {
        let tint: &[u8] = match *name {
            "grass" | "grass_block_side" => pixel(&grass, 50, 153, 256),
            "leaves" => pixel(&leaves, 50, 153, 256),
            "water" => &[63, 118, 228],
            _ => &[255; 3],
        };
        for y in 0..size {
            for x in 0..size {
                let base = pixel(img, x, y, size);
                let src = if i == GRASS_SIDE {
                    pixel(&overlay, x, y, size)
                } else {
                    base
                };
                let start = (((i as u32 / 8 * size + y) * out.width + i as u32 % 8 * size + x) * 4)
                    as usize;
                for c in 0..3 {
                    let color = src[c] as u32 * tint[c] as u32 / 255;
                    let a = if i == GRASS_SIDE { src[3] as u32 } else { 255 };
                    out.data[start + c] = ((color * a + base[c] as u32 * (255 - a)) / 255) as u8;
                }
                out.data[start + 3] = base[3];
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_delivery::zip::write_zip;

    #[test]
    fn later_pack_wins_and_missing_tiles_use_the_base() {
        let layer = |key: &str, color: u8| {
            let path = std::env::temp_dir()
                .join(format!("director-atlas-{}-{color}.zip", std::process::id()));
            let png = Image::from_rgba(2, 2, vec![color; 16])
                .unwrap()
                .encode_png()
                .unwrap();
            let entries = [(format!("assets/minecraft/textures/block/{key}.png"), png)].into();
            std::fs::write(&path, write_zip(&entries)).unwrap();
            let layer = Overlay::new(&OverlayOptions {
                client_jar: Some(&path),
                geometry_fallback: false,
            })
            .unwrap();
            std::fs::remove_file(path).unwrap();
            layer
        };
        let layers = [layer("stone", 1), layer("dirt", 2), layer("stone", 3)];
        assert_eq!(read(&layers, "block/stone").unwrap().data, vec![3; 16]);
        assert_eq!(read(&layers, "block/dirt").unwrap().data, vec![2; 16]);
        assert!(read(&layers, "block/gold_block").is_err());
    }
}
