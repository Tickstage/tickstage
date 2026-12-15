//! 接线参考：studio-spatial-fx（贴地预警、Ribbon 拖尾、观察者镜头效果）→ studio-render 扩展绘制。
//!
//! 本文件不在 Cargo 自动发现范围内（`examples/` 子目录且不叫 `main.rs`），不会参与 studio-render 自身构建。
//! 使用方把它作为模块引入（`#[path = ".../fx_wiring/spatial.rs"] mod spatial;`），依赖 `studio-render`、
//! `studio-spatial-fx`。用法与映射规则见 `studio/docs/render-fx.md`。
//!
//! 每帧流程（每位观察者各一次）：
//! ```ignore
//! let fx = timeline.evaluate(t, &ViewContext { observer_id, eye: Some(eye) }, &ground);
//! let camera = spatial::camera(&observer.pose(), &fx.camera, &base_camera);
//! frame.camera = camera;
//! bridge.append(&mut renderer, &fx, [0.0; 3], &mut ext)?;   // 网格写入复用的动态网格池 + 叠层
//! renderer.render_ext_into(&frame, &ext, &mut image)?;
//! // 场景结束或切换：bridge.clear(&mut renderer)?;
//! ```

use studio_render as gpu;
use studio_spatial_fx as sfx;

/// 把 spatial-fx 的网格逐帧写进一组复用的动态扩展网格。池只增不减，`trim`/`clear` 释放。
#[derive(Default)]
pub struct SpatialFxBridge {
    pool: Vec<gpu::ExtMeshId>,
    scratch: gpu::ExtMeshData,
}

impl SpatialFxBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// 追加一帧 spatial-fx 输出：每个 `FxMesh` 写入池中一个动态网格并生成一次绘制，叠层写入 `ext.overlay`。
    ///
    /// `render_origin`：相机相对渲染的原点（f64 世界坐标）。网格平移取 `origin - render_origin`，
    /// 相机位置也要同样减去它；世界坐标不大时传 `[0.0; 3]`。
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

    /// 只保留前 `keep` 个池网格，释放其余（例如场景高峰过后回收显存）。
    pub fn trim(&mut self, r: &mut gpu::Renderer, keep: usize) -> gpu::Result<()> {
        while self.pool.len() > keep {
            let id = self.pool.pop().expect("非空");
            r.remove_ext_mesh(id)?;
        }
        Ok(())
    }

    /// 释放全部 GPU 网格（场景结束、切换或渲染器即将复用到别处时调用）。
    pub fn clear(&mut self, r: &mut gpu::Renderer) -> gpu::Result<()> {
        self.trim(r, 0)
    }

    pub fn pool_len(&self) -> usize {
        self.pool.len()
    }
}

/// `RenderHints` → 扩展材质：不受光照；`double_sided=false` 时剔除背面；偏置与排序原样传递。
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

/// 观察者姿态 + 镜头采样 → 渲染相机。采样为恒等时直接返回 `base`（保证效果结束后与无效果逐字节一致）；
/// 否则用 spatial-fx 的 `apply_camera` 合成平移/旋转/FOV，`near/far` 取自 `base`。
/// `base` 应由 `pose` 构造：`Camera::look_at(eye, target, fov)`。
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

/// 观察者的基础相机（无镜头效果）。
pub fn base_camera(pose: &sfx::CameraPose) -> gpu::Camera {
    let f = |v: [f64; 3]| v.map(|x| x as f32);
    gpu::Camera::look_at(f(pose.eye), f(pose.target), pose.fov_deg as f32)
}

/// 样例场景的 `ground` → 旧帧不透明几何（方块列 / 平面），让贴花与真实不透明物体做深度测试。
/// 仅用于样例与预览；正式接入时地面来自真实世界。`half` 为方块列的铺设半径（格）。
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
