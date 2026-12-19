
use std::collections::HashMap;

use studio_item_fx as fx;
use studio_render as gpu;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ItemCull {
    #[default]
    Back,
    None,
}

#[derive(Default)]
pub struct ItemFxBridge {
    meshes: HashMap<(String, usize), gpu::ExtMeshId>,
    textures: HashMap<fx::TextureId, (gpu::TextureId, fx::TextureFrame)>,
    pub cull: ItemCull,
    pub world: gpu::Mat4,
    pub order: i32,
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
