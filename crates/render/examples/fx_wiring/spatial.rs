
use studio_render as gpu;
use studio_spatial_fx as sfx;

#[derive(Default)]
pub struct SpatialFxBridge {
    pool: Vec<gpu::ExtMeshId>,
    scratch: gpu::ExtMeshData,
}

impl SpatialFxBridge {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn append(
        &mut self,
        r: &mut gpu::Renderer,
        fx: &sfx::FxFrame,
        render_origin: [f64; 3],
        ext: &mut gpu::ExtFrame,
    ) -> gpu::Result<()> {
        for (i, mesh) in fx.meshes.iter().enumerate() {
            if i == self.pool.len() {
                let id = r.create_ext_mesh(&gpu::ExtMeshData::new())?;
                self.pool.push(id);
            }
            let id = self.pool[i];
            let s = &mut self.scratch;
            s.clear();
            for v in &mesh.vertices {
                s.positions.push(v.position);
                s.uvs.push(v.uv);
                s.colors.push(v.color);
            }
            s.indices.extend_from_slice(&mesh.indices);
            r.update_ext_mesh(id, s)?;
            let t = [0, 1, 2].map(|k| (mesh.origin[k] - render_origin[k]) as f32);
            ext.draws.push(
                gpu::ExtDraw::new(id, gpu::Mat4::translation(t), material(&mesh.hints))
                    .with_order(mesh.hints.sort_order),
            );
        }
        ext.overlay = overlay(&fx.overlay);
        Ok(())
    }

    pub fn trim(&mut self, r: &mut gpu::Renderer, keep: usize) -> gpu::Result<()> {
        while self.pool.len() > keep {
            let id = self.pool.pop().expect("非空");
            r.remove_ext_mesh(id)?;
        }
        Ok(())
    }

    pub fn clear(&mut self, r: &mut gpu::Renderer) -> gpu::Result<()> {
        self.trim(r, 0)
    }

    pub fn pool_len(&self) -> usize {
        self.pool.len()
    }
}

pub fn material(h: &sfx::RenderHints) -> gpu::ExtMaterial {
    let base = match h.blend {
        sfx::BlendMode::Alpha => gpu::ExtMaterial::alpha(),
        sfx::BlendMode::Additive => gpu::ExtMaterial::additive(),
    };
    base.with_depth(h.depth_test, h.depth_write)
        .with_depth_bias(h.depth_bias_constant, h.depth_bias_slope_scale)
        .with_cull(if h.double_sided {
            gpu::CullMode::None
        } else {
            gpu::CullMode::Back
        })
        .with_phase(gpu::DrawPhase::BeforeTransparent)
}

pub fn overlay(o: &sfx::OverlaySample) -> gpu::ScreenOverlay {
    if o.is_identity() {
        return gpu::ScreenOverlay::NONE;
    }
    let v = &o.vignette;
    gpu::ScreenOverlay {
        flash: o.flash.map(|x| x as f32),
        vignette: gpu::Vignette {
            color: v.color.map(|x| x as f32),
            intensity: v.intensity as f32,
            radius: v.radius as f32,
            softness: v.softness as f32,
        },
    }
}

pub fn camera(pose: &sfx::CameraPose, s: &sfx::CameraSample, base: &gpu::Camera) -> gpu::Camera {
    if s.is_identity() {
        return *base;
    }
    let (eye, target, up, fov) = sfx::apply_camera(pose, s);
    let f = |v: sfx::Vec3| v.to_array().map(|x| x as f32);
    gpu::Camera {
        position: f(eye),
        target: f(target),
        up: f(up),
        fov_y_deg: fov as f32,
        ..*base
    }
}

pub fn base_camera(pose: &sfx::CameraPose) -> gpu::Camera {
    let f = |v: [f64; 3]| v.map(|x| x as f32);
    gpu::Camera::look_at(f(pose.eye), f(pose.target), pose.fov_deg as f32)
}

pub fn ground_geometry(
    r: &mut gpu::Renderer,
    cfg: &sfx::GroundConfig,
    half: i32,
) -> gpu::Result<(Vec<gpu::Cube>, Vec<gpu::MeshInstance>)> {
    let shade = |x: i32, z: i32, top: f64| {
        let k = if (x + z).rem_euclid(2) == 0 {
            1.0
        } else {
            0.92
        };
        let lift = (top as f32 * 0.06).clamp(-0.2, 0.25);
        [(0.42 + lift) * k, (0.55 + lift) * k, (0.38 + lift) * k, 1.0]
    };
    let ground = cfg.build();
    let mut cubes = Vec::new();
    let mut meshes = Vec::new();
    match cfg {
        sfx::GroundConfig::Plane { .. } => {
            let h = half as f64;
            let corners = [[-h, -h], [h, -h], [h, h], [-h, h]];
            let positions: Vec<[f32; 3]> = corners
                .iter()
                .map(|c| {
                    let y = ground.height_at(c[0], c[1]).unwrap_or(0.0);
                    [c[0] as f32, y as f32, c[1] as f32]
                })
                .collect();
            let mesh = r.create_mesh(&gpu::MeshData {
                positions,
                uvs: vec![],
                indices: vec![0, 2, 1, 0, 3, 2],
            })?;
            meshes.push(gpu::MeshInstance {
                color: [0.45, 0.58, 0.4, 1.0],
                ..gpu::MeshInstance::new(mesh, gpu::Mat4::IDENTITY)
            });
        }
        _ => {
            for x in -half..half {
                for z in -half..half {
                    let Some(top) = ground.height_at(x as f64 + 0.5, z as f64 + 0.5) else {
                        continue;
                    };
                    cubes.push(
                        gpu::Cube::new(
                            [x as f32, top as f32 - 3.0, z as f32],
                            [x as f32 + 1.0, top as f32, z as f32 + 1.0],
                        )
                        .with_color(shade(x, z, top)),
                    );
                }
            }
        }
    }
    Ok((cubes, meshes))
}
