//! 接线参考：studio-item-fx（ItemDisplay 逐 tick 换模型）→ studio-render 扩展绘制。
//!
//! 与 `examples/item-fx/wgpu_bridge.rs`（旧 API 版）相比，这里改用扩展网格与材质：
//! - 可选背面剔除（`ItemCull::Back`，对齐原版物品渲染：逆时针为正面，负缩放即“里朝外”）；
//! - `DrawCall::shade == false` 的批次不受方向光（`Shading::Unlit`）；
//! - 半透明批次按包围盒中心从远到近排序、不写深度。
//!
//! 本文件不在 Cargo 自动发现范围内，使用方以模块方式引入，依赖 `studio-render`、`studio-item-fx`。

use std::collections::HashMap;

use studio_item_fx as fx;
use studio_render as gpu;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ItemCull {
    /// 原版行为：剔除背面。
    #[default]
    Back,
    /// 双面（旧 API 的行为，用于对比）。
    None,
}

/// GPU 侧缓存：(模型 ID, 批次下标) → 静态扩展网格；资源包纹理 → GPU 纹理与当前上传的动画帧。
#[derive(Default)]
pub struct ItemFxBridge {
    meshes: HashMap<(String, usize), gpu::ExtMeshId>,
    textures: HashMap<fx::TextureId, (gpu::TextureId, fx::TextureFrame)>,
    pub cull: ItemCull,
    /// 追加在 `model_to_world` 之前的世界变换（把整段时间线摆到场景中的某处）。
    pub world: gpu::Mat4,
    /// 绘制顺序（扩展绘制的 `order`）。`BeforeTransparent` 下与 spatial-fx 同场时应大于其 `sort_order`
    /// （贴花 100..102、拖尾 200），让更靠近相机的半透明物品画在贴花之后。
    pub order: i32,
    /// 半透明批次的绘制阶段。默认 `BeforeTransparent`（只在物品之间按深度排序，整体画在旧帧半透明内容之前）；
    /// `Interleaved` 与旧帧 Alpha 方块 / 网格 / 粒子一起按相机空间深度从远到近排序（CLI 使用，此时 `order` 宜为 0）。
    pub translucent_phase: gpu::DrawPhase,
}

impl ItemFxBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn mesh(
        &mut self,
        r: &mut gpu::Renderer,
        layer: &fx::LayerFrame,
        draw: &fx::DrawCall,
    ) -> gpu::Result<gpu::ExtMeshId> {
        let key = (layer.model_id.to_string(), draw.batch);
        if let Some(id) = self.meshes.get(&key) {
            return Ok(*id);
        }
        let b = layer.batch(draw);
        let id = r.create_ext_mesh(&gpu::ExtMeshData {
            positions: b.positions.clone(),
            uvs: b.uvs.clone(),
            colors: Vec::new(),
            indices: b.indices.clone(),
        })?;
        self.meshes.insert(key, id);
        Ok(id)
    }

    fn texture(
        &mut self,
        r: &mut gpu::Renderer,
        lib: &fx::AssetLibrary,
        id: fx::TextureId,
        frame: fx::TextureFrame,
    ) -> gpu::Result<gpu::TextureId> {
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
                let gid = r.create_mipped_texture(asset.width, asset.height, &asset.rgba(frame))?;
                self.textures.insert(id, (gid, frame));
                Ok(gid)
            }
        }
    }

    /// 把一帧 item-fx 数据追加为扩展绘制。
    pub fn append(
        &mut self,
        r: &mut gpu::Renderer,
        lib: &fx::AssetLibrary,
        frame: &fx::FrameData,
        ext: &mut gpu::ExtFrame,
    ) -> gpu::Result<()> {
        self.append_with_light(r,lib,frame,ext,None)
    }

    pub fn append_with_light(
        &mut self,
        r:&mut gpu::Renderer,
        lib:&fx::AssetLibrary,
        frame:&fx::FrameData,
        ext:&mut gpu::ExtFrame,
        light:Option<&dyn Fn(u8,u8)->[f32;3]>,
    ) -> gpu::Result<()> {
        let cull = match self.cull {
            ItemCull::Back => gpu::CullMode::Back,
            ItemCull::None => gpu::CullMode::None,
        };
        for e in &frame.entities {
            for layer in &e.layers {
                for d in &layer.draws {
                    let mesh = self.mesh(r, layer, d)?;
                    let texture = self.texture(r, lib, d.texture, d.texture_frame)?;
                    let base = match d.material {
                        fx::Material::Cutout => gpu::ExtMaterial::opaque(),
                        fx::Material::Translucent => gpu::ExtMaterial::alpha()
                            .sorted_by_depth(true)
                            .with_phase(self.translucent_phase),
                    };
                    let shading = if light.is_some() { gpu::Shading::Entity } else if d.shade {
                        gpu::Shading::Lit
                    } else {
                        gpu::Shading::Unlit
                    };
                    let k = light.map_or([d.light_factor;3], |lookup|lookup(d.block_light,d.sky_light));
                    // 原版 light_emission 只抬高光照等级（已计入 light_factor），不关闭方向明暗。
                    let mut material = base.with_cull(cull).with_shading(shading);
                    if light.is_some() && d.material == fx::Material::Translucent {
                        material = material.with_depth(true,true).with_alpha_cutoff(0.1).with_coverage_filter();
                    }
                    let transform = self.world * gpu::Mat4::from_cols(layer.model_to_world.cols);
                    ext.draws.push(
                        gpu::ExtDraw::new(mesh, transform, material)
                            .with_color([
                                d.color[0] * k[0],
                                d.color[1] * k[1],
                                d.color[2] * k[2],
                                d.color[3],
                            ])
                            .with_texture(texture)
                            .with_order(self.order),
                    );
                }
            }
        }
        Ok(())
    }

    /// 释放全部 GPU 网格与纹理（时间线结束后调用）。
    pub fn clear(&mut self, r: &mut gpu::Renderer) -> gpu::Result<()> {
        for (_, id) in self.meshes.drain() {
            r.remove_ext_mesh(id)?;
        }
        for (_, (id, _)) in self.textures.drain() {
            r.remove_texture(id)?;
        }
        Ok(())
    }

    pub fn cached(&self) -> (usize, usize) {
        (self.meshes.len(), self.textures.len())
    }
}
