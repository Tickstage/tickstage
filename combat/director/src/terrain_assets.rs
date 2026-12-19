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

pub type Layers = Vec<std::sync::Arc<Overlay>>;
pub const CLUSTER: usize = SHORT_GRASS + 1;
pub const SHORT_GRASS: usize = SLATE_TOP + 1;
pub fn open(paths: &[PathBuf]) -> Result<Layers, String> {
    paths
        .iter()
        .map(|p| {
            Overlay::new(&OverlayOptions {
                client_jar: Some(p),
                geometry_fallback: false,
            })
            .map_err(|e| format!("{}: {e}", p.display()))
        })
        .collect()
}

fn lookup(
    layers: &Layers,
    mut f: impl FnMut(&Overlay) -> Result<Option<Vec<u8>>, String>,
) -> Result<Option<Vec<u8>>, String> {
    for layer in layers.iter().rev() {
        if let Some(data) = f(layer)? {
            return Ok(Some(data));
        }
    }
    Ok(None)
}

pub fn sprites(layers: &Layers, kind: &str) -> Result<Vec<Image>, String> {
    studio_delivery::vparticles::pack_sprites(None, kind, |rel| {
        lookup(layers, |l| l.particle_file(rel))
    })
}

fn face_texture(layers: &Layers, block: &str, dir: usize, overlay: bool) -> Result<String, String> {
    use studio_item_fx::model::{parse_model, RawTexture};
    let bytes =
        lookup(layers, |l| l.blockstate(block))?.ok_or_else(|| format!("缺少方块状态 {block}"))?;
    let state: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let variant = ["", "axis=y", "snowy=false"]
        .iter()
        .find_map(|key| state["variants"].get(key))
        .ok_or_else(|| format!("不支持的方块状态 {block}"))?;
    let mut model = variant.get(0).unwrap_or(variant)["model"]
        .as_str()
        .ok_or("缺少方块模型")?
        .to_owned();
    let mut textures = std::collections::HashMap::new();
    let mut face = None;
    for _ in 0..16 {
        let id = ResourceLocation::parse(&model)?;
        let bytes = lookup(layers, |l| {
            l.read(AssetKind::Model, &id).map_err(|e| e.to_string())
        })?
        .ok_or_else(|| format!("缺少模型 {model}"))?;
        let raw = parse_model(&serde_json::from_slice(&bytes).map_err(|e| e.to_string())?)?;
        for (key, value) in raw.textures {
            textures.entry(key).or_insert(value);
        }
        if let Some(elements) = raw.elements {
            let element = elements
                .iter()
                .filter(|el| el.from == [0.; 3] && el.to == [16.; 3])
                .flat_map(|el| &el.faces)
                .filter(|f| f.dir == dir)
                .nth(overlay as usize);
            face = Some(
                element
                    .ok_or_else(|| format!("缺少完整方块面 {model} {dir}"))?
                    .texture
                    .clone(),
            );
            break;
        }
        model = raw.parent.ok_or_else(|| format!("无法解析 {model}"))?;
    }
    let key = face.as_deref().ok_or("模型继承过深")?;
    let Some(mut alias) = key.strip_prefix('#') else {
        return Ok(key.trim_start_matches("minecraft:").to_string());
    };
    for _ in 0..16 {
        match textures
            .get(alias)
            .ok_or_else(|| format!("缺少纹理变量 {alias}"))?
        {
            RawTexture::Sprite { id, .. } => {
                return Ok(id.trim_start_matches("minecraft:").to_string())
            }
            RawTexture::Alias(next) => alias = next,
        }
    }
    Err("循环纹理引用".into())
}

pub fn atlas(layers: &Layers) -> Result<Image, String> {
    let load = |name: &str| read(layers, name);
    let grass = load("colormap/grass")?;
    let leaves = load("colormap/foliage")?;
    let overlay = load(&face_texture(layers, "grass_block", 2, true)?)?;
    let names = MATERIALS.iter().copied().chain([
        "grass_block_side",
        "oak_log_top",
        "basalt_top",
        "deepslate_top",
        "short_grass",
        "amethyst_cluster",
    ]);
    let tiles = names
        .map(|name| {
            let block = match name {
                "tile" => "stone_bricks",
                "dark_tile" => "deepslate_tiles",
                "rune" => "chiseled_stone_bricks",
                "mossy" => "mossy_stone_bricks",
                "grass" | "grass_block_side" => "grass_block",
                "slate" => "deepslate",
                "water" => return Ok((name, load("block/water_still")?)),
                "amethyst_cluster" => return Ok((name, load("block/amethyst_cluster")?)),
                "short_grass" => return Ok((name, load("block/short_grass")?)),
                "crystal" => "amethyst_block",
                "wood" | "oak_log_top" => "oak_log",
                "deepslate_top" => "deepslate",
                "leaves" => "oak_leaves",
                "gold" => "gold_block",
                "basalt" | "basalt_top" => "basalt",
                other => other,
            };
            let dir = if matches!(name, "grass_block_side" | "wood" | "basalt" | "slate") {
                2
            } else {
                1
            };
            Ok((name, load(&face_texture(layers, block, dir, false)?)?))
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
            "grass" | "grass_block_side" | "short_grass" => pixel(&grass, 50, 153, 256),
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
    fn state_inherits_parent_faces_and_overrides_textures() {
        let path = std::env::temp_dir().join(format!("director-state-{}.zip", std::process::id()));
        let png = Image::from_rgba(1, 1, vec![12, 23, 34, 255])
            .unwrap()
            .encode_png()
            .unwrap();
        let entries=[
            ("assets/minecraft/blockstates/log.json".into(),br##"{"variants":{"axis=y":[{"model":"block/log"}]}}"##.to_vec()),
            ("assets/minecraft/models/block/log.json".into(),br##"{"parent":"block/base","textures":{"end":"minecraft:block/cap"}}"##.to_vec()),
            ("assets/minecraft/models/block/base.json".into(),br##"{"textures":{"up":"#end","end":"block/default","loop":"#loop"},"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"#up"},"north":{"texture":"#loop"}}}]}"##.to_vec()),
            ("assets/minecraft/particles/dust.json".into(),br##"{"textures":["minecraft:speck"]}"##.to_vec()),
            ("assets/minecraft/textures/particle/speck.png".into(),png),
        ].into();
        std::fs::write(&path, write_zip(&entries)).unwrap();
        let layers = open(std::slice::from_ref(&path)).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(face_texture(&layers, "log", 1, false).unwrap(), "block/cap");
        assert!(face_texture(&layers, "log", 2, false)
            .unwrap_err()
            .contains("循环"));
        assert_eq!(
            sprites(&layers, "dust").unwrap()[0].data,
            vec![12, 23, 34, 255]
        );
    }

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
