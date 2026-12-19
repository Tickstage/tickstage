
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use studio_item_fx as fx;
use studio_render as gpu;

#[derive(Default)]
pub struct GpuCache {
    meshes: HashMap<(String, usize), gpu::MeshId>,
    textures: HashMap<fx::TextureId, (gpu::TextureId, fx::TextureFrame)>,
}

impl GpuCache {
    fn mesh(&mut self, r: &mut gpu::Renderer, layer: &fx::LayerFrame, draw: &fx::DrawCall) -> gpu::Result<gpu::MeshId> {
        let key = (layer.model_id.to_string(), draw.batch);
        if let Some(id) = self.meshes.get(&key) {
            return Ok(*id);
        }
        let b = layer.batch(draw);
        let id = r.create_mesh(&gpu::MeshData { positions: b.positions.clone(), uvs: b.uvs.clone(), indices: b.indices.clone() })?;
        self.meshes.insert(key, id);
        Ok(id)
    }

    fn texture(&mut self, r: &mut gpu::Renderer, lib: &fx::AssetLibrary, id: fx::TextureId, frame: fx::TextureFrame) -> gpu::Result<gpu::TextureId> {
        let asset = lib.texture(id);
        match self.textures.get_mut(&id) {
            Some((gid, cur)) => {
                if *cur != frame {
                    r.update_texture(*gid, &asset.rgba(frame))?;
                    *cur = frame;
                }
                Ok(*gid)
            }
            None => {
                let gid = r.create_texture(asset.width, asset.height, &asset.rgba(frame))?;
                self.textures.insert(id, (gid, frame));
                Ok(gid)
            }
        }
    }

    pub fn clear(&mut self, r: &mut gpu::Renderer) -> gpu::Result<()> {
        for (_, id) in self.meshes.drain() {
            r.remove_mesh(id)?;
        }
        for (_, (id, _)) in self.textures.drain() {
            r.remove_texture(id)?;
        }
        Ok(())
    }
}

pub fn append_frame(frame: &fx::FrameData, lib: &fx::AssetLibrary, r: &mut gpu::Renderer, cache: &mut GpuCache, out: &mut gpu::Frame) -> gpu::Result<()> {
    for e in &frame.entities {
        for layer in &e.layers {
            for d in &layer.draws {
                let mesh = cache.mesh(r, layer, d)?;
                let texture = cache.texture(r, lib, d.texture, d.texture_frame)?;
                out.meshes.push(gpu::MeshInstance {
                    mesh,
                    transform: gpu::Mat4::from_cols(layer.model_to_world.cols),
                    color: [d.color[0] * d.light_factor, d.color[1] * d.light_factor, d.color[2] * d.light_factor, d.color[3]],
                    texture: Some(texture),
                    blend: match d.material {
                        fx::Material::Cutout => gpu::BlendMode::Opaque,
                        fx::Material::Translucent => gpu::BlendMode::Alpha,
                    },
                    emissive: 0.0,
                });
            }
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out_dir = PathBuf::from(args.first().map(String::as_str).unwrap_or("item_fx_frames"));
    let fps: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let slow: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(4);
    std::fs::create_dir_all(&out_dir)?;

    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/item-fx");
    let mut lib = fx::AssetLibrary::open(base.join("crystal_ripple_pack")).map_err(|d| d.to_string())?;
    let spec = fx::Timeline::load_spec(base.join("crystal_ripple.timeline.json")).map_err(|d| d.to_string())?;
    let tl = fx::Timeline::compile(&spec, &mut lib).map_err(|ds| format!("{ds:?}"))?;
    for d in lib.diagnostics() {
        eprintln!("{d}");
    }

    let mut renderer = gpu::Renderer::with_size(480, 480)?;
    let mut cache = GpuCache::default();
    let camera = gpu::Camera::look_at([2.7, 3.7, 3.6], [0.4, 0.9, 0.0], 50.0);
    let total = tl.frame_count(fps, slow);
    for i in 0..=total {
        let data = tl.sample_frame(&lib, i, fps, slow);
        let mut frame = gpu::Frame::new(camera);
        append_frame(&data, &lib, &mut renderer, &mut cache, &mut frame)?;
        renderer.render(&frame)?.save_png(out_dir.join(format!("frame_{i:04}.png")))?;
        if data.time.tick >= tl.duration_ticks() {
            cache.clear(&mut renderer)?;
        }
    }
    println!("{} 帧写入 {}（{}）", total + 1, out_dir.display(), renderer.adapter_summary());
    Ok(())
}
