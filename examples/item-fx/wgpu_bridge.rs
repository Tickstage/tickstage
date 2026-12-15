//! 二批接入示例：把 studio-item-fx 的逐帧数据交给 studio-render（wgpu）离屏渲染。
//!
//! 启用方式（二批，由集成方操作）：
//! 1. 根 `Cargo.toml` 的 `members` 加入 `crates/item-fx`（以及 `crates/render`）；
//! 2. `crates/render/Cargo.toml` 增加 `[dev-dependencies] studio-item-fx = { path = "../item-fx" }`
//!    与 `[[example]] name = "item_fx_bridge" path = "../../examples/item-fx/wgpu_bridge.rs"`；
//! 3. `cargo run -p studio-render --example item_fx_bridge -- <out_dir> [fps] [slowdown]`。
//!
//! 映射关系：
//! - `MeshBatch`（模型空间、方块单位）→ `MeshData`，按 (模型 ID, 批次下标) 只上传一次；
//! - `LayerFrame::model_to_world` → `MeshInstance::transform`（同为列主序）；
//! - `Material::Cutout` → `BlendMode::Opaque`（着色器 alpha<0.1 丢弃），`Translucent` → `BlendMode::Alpha`；
//! - `DrawCall::color × light_factor` → 实例颜色（物品 tints × 原版光照贴图近似）；emissive 置 0，
//!   因为原版 `light_emission` 只抬高光照等级、不关闭方向明暗（已计入 light_factor）；
//! - 原版物品渲染开启背面剔除，而 studio-render 当前 `cull_mode: None`：单面面片（如涟漪环的 up/down）
//!   会从背面也被看到，半透明面会叠加两次。要像素级对齐需在 render 侧为这些网格开启背面剔除（逆时针为正面）；
//! - 动画纹理：`DrawCall::texture_frame` 变化时用 `TextureAsset::rgba(frame)` 调 `update_texture`；
//! - 时间线结束（或实体全部移除）后释放全部 GPU 网格与纹理。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use studio_item_fx as fx;
use studio_render as gpu;

/// GPU 侧缓存：模型批次 → 网格，资源包纹理 → GPU 纹理（及当前已上传的帧）。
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

    /// 释放全部 GPU 资源（时间线结束后调用）。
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

/// 把一帧 item-fx 数据追加到 render 的 `Frame`。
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
