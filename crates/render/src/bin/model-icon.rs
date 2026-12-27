use std::collections::BTreeMap;
use std::io::{BufReader, Read};
use studio_render::{BlendMode, Camera, Frame, Image, Mat4, MeshData, MeshInstance, Renderer};

fn word(r: &mut impl Read) -> std::io::Result<u32> {
    let mut bytes = [0; 4];
    r.read_exact(&mut bytes)?;
    Ok(u32::from_be_bytes(bytes))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 7 {
        return Err("model-icon mesh output size yaw pitch ambient outline".into());
    }
    let size: u32 = args[2].parse()?;
    if !(16..=2048).contains(&size) {
        return Err("size outside 16..2048".into());
    }
    let mut reader = BufReader::new(std::fs::File::open(&args[0])?);
    let mut renderer = Renderer::with_size(size, size)?;
    let mut textures = Vec::new();
    let count = word(&mut reader)?;
    if count > 256 {
        return Err("too many textures".into());
    }
    for _ in 0..count {
        let n = word(&mut reader)?;
        if n > 16 << 20 {
            return Err("texture too large".into());
        }
        let mut data = vec![0; n as usize];
        reader.read_exact(&mut data)?;
        textures.push(renderer.create_texture_from_image(&Image::read_png(&data[..])?)?);
    }
    let mut batches = BTreeMap::new();
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let count = word(&mut reader)?;
    if !(1..=65536).contains(&count) {
        return Err("invalid face count".into());
    }
    for _ in 0..count {
        let key = (word(&mut reader)?, word(&mut reader)?, word(&mut reader)?);
        let mesh = batches.entry(key).or_insert_with(MeshData::default);
        let base = mesh.positions.len() as u32;
        for _ in 0..4 {
            let mut pos = [0.; 3];
            for i in 0..3 {
                pos[i] = f32::from_bits(word(&mut reader)?);
                min[i] = min[i].min(pos[i]);
                max[i] = max[i].max(pos[i]);
            }
            mesh.positions.push(pos);
            mesh.uvs.push([
                f32::from_bits(word(&mut reader)?),
                f32::from_bits(word(&mut reader)?),
            ]);
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|v| base + v));
    }
    let center = std::array::from_fn(|i| (min[i] + max[i]) * 0.5);
    let radius = batches
        .values()
        .flat_map(|m| &m.positions)
        .map(|p| {
            (0..3)
                .map(|i| (p[i] - center[i]).powi(2))
                .sum::<f32>()
                .sqrt()
        })
        .fold(0.01, f32::max);
    let mut frame = Frame::new(Camera::orbit(
        center,
        radius * 4.3,
        args[3].parse()?,
        args[4].parse()?,
        30.,
    ));
    frame.camera.near = radius * 0.1;
    frame.camera.far = radius * 10.;
    frame.environment.fog = None;
    frame.environment.light.ambient = [args[5].parse()?; 3];
    for ((index, color, glow), mesh) in batches {
        let mut part = MeshInstance::new(renderer.create_mesh(&mesh)?, Mat4::IDENTITY);
        part.texture = Some(*textures.get(index as usize).ok_or("invalid texture")?);
        part.color = [16, 8, 0, 24].map(|shift| ((color >> shift) & 255u32) as f32 / 255.);
        part.emissive = f32::from_bits(glow);
        if part.color[3] < 1. {
            part.blend = BlendMode::Alpha;
        }
        frame.meshes.push(part);
    }
    let mut image = renderer.render_transparent(&frame)?;
    if args[6] == "true" {
        let original = image.data.clone();
        let w = size as usize;
        for i in w..w * w - w {
            if original[i * 4 + 3] == 0
                && [i - 1, i + 1, i - w, i + w]
                    .iter()
                    .any(|j| original[j * 4 + 3] > 100)
            {
                image.data[i * 4..i * 4 + 4].copy_from_slice(&[15, 21, 38, 220]);
            }
        }
    }
    image.save_png(&args[1])?;
    Ok(())
}
