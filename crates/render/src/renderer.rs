use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::error::{RenderError, Result};
use crate::image::Image;
use crate::math::{self, Mat4};
use crate::scene::{
    BlendMode, Cube, Frame, MeshData, MeshId, MeshInstance, ParticleBlend, TextureId,
};
use crate::video::{VideoEncoder, VideoInfo, VideoOptions};

mod ext;

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// 渲染器创建参数。
#[derive(Debug, Clone)]
pub struct RendererConfig {
    pub width: u32,
    pub height: u32,
    /// 多重采样数，1 或 4。4 边缘更平滑，1 便于像素精确测试。
    pub msaa_samples: u32,
    /// 限定图形后端；`None` 时读取 `WGPU_BACKEND` 环境变量，否则尝试全部后端。
    pub backends: Option<wgpu::Backends>,
    pub power_preference: wgpu::PowerPreference,
}

impl Default for RendererConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            msaa_samples: 4,
            backends: None,
            power_preference: wgpu::PowerPreference::HighPerformance,
        }
    }
}

/// 最近一帧的统计，用于观察合批效果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderStats {
    pub draw_calls: u32,
    pub mesh_instances: u32,
    pub particles: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlobalsRaw {
    view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    cam_fwd: [f32; 4],
    light_dir: [f32; 4],
    light_color: [f32; 4],
    ambient: [f32; 4],
    fog_color: [f32; 4],
    fog_params: [f32; 4],
    sky_zenith: [f32; 4],
    sky_horizon: [f32; 4],
    sky_ground: [f32; 4],
    sun_color: [f32; 4],
    atmosphere: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VertexRaw {
    pos: [f32; 3],
    uv: [f32; 2],
    face: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshInstanceRaw {
    model: [[f32; 4]; 4],
    color: [f32; 4],
    rects: [[f32; 4]; 6],
    params: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ParticleRaw {
    pos_size: [f32; 4],
    color: [f32; 4],
    uv: [f32; 4],
    params: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Pipe {
    MeshOpaque,
    MeshAlpha,
    MeshAdditive,
    ParticleAlpha,
    ParticleAdditive,
}

#[derive(Clone, Copy, Debug)]
struct Batch {
    pipe: Pipe,
    mesh: u32,
    texture: u32,
    first: u32,
    count: u32,
}

struct GpuTexture {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
}

struct Targets {
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    msaa_view: Option<wgpu::TextureView>,
    depth_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    padded_bytes_per_row: u32,
}

struct Pipelines {
    sky: wgpu::RenderPipeline,
    mesh_opaque: wgpu::RenderPipeline,
    mesh_alpha: wgpu::RenderPipeline,
    mesh_additive: wgpu::RenderPipeline,
    particle_alpha: wgpu::RenderPipeline,
    particle_additive: wgpu::RenderPipeline,
}

impl Pipelines {
    fn get(&self, p: Pipe) -> &wgpu::RenderPipeline {
        match p {
            Pipe::MeshOpaque => &self.mesh_opaque,
            Pipe::MeshAlpha => &self.mesh_alpha,
            Pipe::MeshAdditive => &self.mesh_additive,
            Pipe::ParticleAlpha => &self.particle_alpha,
            Pipe::ParticleAdditive => &self.particle_additive,
        }
    }
}

/// 按容量增长、跨帧复用的 GPU 缓冲。
struct DynBuffer {
    buffer: Option<wgpu::Buffer>,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl DynBuffer {
    fn new(usage: wgpu::BufferUsages, label: &'static str) -> Self {
        Self {
            buffer: None,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            label,
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let need = bytes.len() as u64;
        if self.buffer.as_ref().is_none_or(|b| b.size() < need) {
            let size = need.next_power_of_two().max(4096);
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size,
                usage: self.usage,
                mapped_at_creation: false,
            }));
        }
        queue.write_buffer(self.buffer.as_ref().unwrap(), 0, bytes);
    }
}

#[derive(Default)]
struct Scratch {
    opaque: Vec<((u32, u32), MeshInstanceRaw)>,
    sorted: Vec<(f32, (Pipe, u32, u32), MeshInstanceRaw)>,
    particles: Vec<(f32, (Pipe, u32), ParticleRaw)>,
    mesh_raw: Vec<MeshInstanceRaw>,
    particle_raw: Vec<ParticleRaw>,
    batches: Vec<Batch>,
    /// `batches[..opaque_end]` 为不透明，`[opaque_end..alpha_end]` 为 Alpha 网格与粒子的从远到近序列，其后为加色。
    opaque_end: usize,
    alpha_end: usize,
    /// Alpha 序列逐元素（按绘制顺序）的相机空间深度，供 `DrawPhase::Interleaved` 合并。
    alpha_depths: Vec<f32>,
}

/// 无窗口离屏渲染器。持有 GPU 设备、管线、纹理与网格缓存，可连续渲染任意多帧。
/// 释放：drop 即释放全部 GPU 资源；单个纹理/网格可用 `remove_*` 提前释放。
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: wgpu::AdapterInfo,
    max_texture: u32,
    width: u32,
    height: u32,
    samples: u32,
    targets: Targets,
    globals: wgpu::Buffer,
    globals_bg: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipelines: Pipelines,
    textures: HashMap<u32, GpuTexture>,
    meshes: HashMap<u32, GpuMesh>,
    next_id: u32,
    white: TextureId,
    cube: MeshId,
    mesh_instances: DynBuffer,
    particle_instances: DynBuffer,
    scratch: Scratch,
    stats: RenderStats,
    errors: Arc<Mutex<Vec<String>>>,
    ext: ext::ExtState,
}

impl Renderer {
    /// 以默认设置（4×MSAA、高性能 GPU）创建指定尺寸的渲染器。
    pub fn with_size(width: u32, height: u32) -> Result<Self> {
        Self::new(RendererConfig {
            width,
            height,
            ..Default::default()
        })
    }

    pub fn new(config: RendererConfig) -> Result<Self> {
        if !matches!(config.msaa_samples, 1 | 4) {
            return Err(RenderError::InvalidInput(format!(
                "msaa_samples 只支持 1 或 4，当前 {}",
                config.msaa_samples
            )));
        }
        let mut desc = wgpu::InstanceDescriptor::from_env_or_default();
        if let Some(b) = config.backends {
            desc.backends = b;
        }
        let instance = wgpu::Instance::new(&desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: config.power_preference,
            force_fallback_adapter: false,
            compatible_surface: None,
        }))
        .ok_or(RenderError::NoAdapter)?;
        let info = adapter.get_info();
        let limits = adapter.limits();
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("studio-render"),
                required_features: wgpu::Features::empty(),
                required_limits: limits.clone(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| RenderError::RequestDevice(e.to_string()))?;

        let errors: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = errors.clone();
        device.on_uncaptured_error(Box::new(move |e| {
            if let Ok(mut v) = sink.lock() {
                v.push(e.to_string());
            }
        }));
        let lost = errors.clone();
        device.set_device_lost_callback(move |reason, msg| {
            if let Ok(mut v) = lost.lock() {
                v.push(format!("设备丢失 {reason:?}: {msg}"));
            }
        });

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<GlobalsRaw>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let globals_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        // 每层最近邻，带 mip 的单图在相邻层间插值。图集仍仅上传原图。
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nearest"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let pipelines = create_pipelines(
            &device,
            &globals_layout,
            &texture_layout,
            config.msaa_samples,
        );
        validate_size(config.width, config.height, limits.max_texture_dimension_2d)?;
        let targets = create_targets(&device, config.width, config.height, config.msaa_samples);
        let ext = ext::ExtState::new(
            &device,
            &globals_layout,
            &texture_layout,
            config.msaa_samples,
        );

        let mut r = Self {
            device,
            queue,
            info,
            max_texture: limits.max_texture_dimension_2d,
            width: config.width,
            height: config.height,
            samples: config.msaa_samples,
            targets,
            globals,
            globals_bg,
            texture_layout,
            sampler,
            pipelines,
            textures: HashMap::new(),
            meshes: HashMap::new(),
            next_id: 1,
            white: TextureId(0),
            cube: MeshId(0),
            mesh_instances: DynBuffer::new(wgpu::BufferUsages::VERTEX, "mesh instances"),
            particle_instances: DynBuffer::new(wgpu::BufferUsages::VERTEX, "particle instances"),
            scratch: Scratch::default(),
            stats: RenderStats::default(),
            errors,
            ext,
        };
        r.white = r.create_texture(1, 1, &[255, 255, 255, 255])?;
        r.cube = r.upload_mesh(&unit_cube_vertices(), &unit_cube_indices());
        r.check_errors()?;
        Ok(r)
    }

    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.info
    }

    /// 例如 `"Apple M4 Pro (Metal, IntegratedGpu)"`。
    pub fn adapter_summary(&self) -> String {
        format!(
            "{} ({:?}, {:?})",
            self.info.name, self.info.backend, self.info.device_type
        )
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    /// 改变输出尺寸，重建渲染目标；管线和资源缓存保留。
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        validate_size(width, height, self.max_texture)?;
        if (width, height) != (self.width, self.height) {
            self.targets = create_targets(&self.device, width, height, self.samples);
            self.width = width;
            self.height = height;
        }
        Ok(())
    }

    /// 内置单位立方体网格 `[0,1]^3`，可配合 [`MeshInstance`] 使用（所有面使用完整 uv）。
    pub fn cube_mesh(&self) -> MeshId {
        self.cube
    }

    /// 上传 RGBA8 纹理（行优先、左上原点）。采样为最近邻、无 mip。
    pub fn create_texture(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<TextureId> {
        self.create_texture_levels(width, height, rgba, 1)
    }

    /// 独立物品和方块贴图，最多缩小四级。只配对可整除的尺寸，图集仍走单层接口。
    pub fn create_mipped_texture(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<TextureId> {
        let levels = (width | height).trailing_zeros().min(4) + 1;
        self.create_texture_levels(width, height, rgba, levels)
    }

    fn create_texture_levels(&mut self, width: u32, height: u32, rgba: &[u8], levels: u32) -> Result<TextureId> {
        if width == 0 || height == 0 || width > self.max_texture || height > self.max_texture {
            return Err(RenderError::InvalidInput(format!(
                "纹理尺寸 {width}x{height} 超出范围 1..={}",
                self.max_texture
            )));
        }
        check_rgba_len(width, height, rgba)?;
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("user texture"),
            size,
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        write_texture(&self.queue, &texture, width, height, rgba);
        let view = texture.create_view(&Default::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("user texture"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let id = self.alloc_id();
        self.textures.insert(
            id,
            GpuTexture {
                width,
                height,
                texture,
                bind_group,
            },
        );
        Ok(TextureId(id))
    }

    pub fn create_texture_from_image(&mut self, image: &Image) -> Result<TextureId> {
        self.create_texture(image.width, image.height, &image.data)
    }

    pub fn load_texture_png(&mut self, path: impl AsRef<Path>) -> Result<TextureId> {
        let img = Image::load_png(path)?;
        self.create_texture_from_image(&img)
    }

    /// 原地更新同尺寸纹理内容（动画贴图），复用 GPU 资源。
    pub fn update_texture(&mut self, id: TextureId, rgba: &[u8]) -> Result<()> {
        let t = self
            .textures
            .get(&id.0)
            .ok_or(RenderError::UnknownTexture(id.0))?;
        check_rgba_len(t.width, t.height, rgba)?;
        write_texture(&self.queue, &t.texture, t.width, t.height, rgba);
        Ok(())
    }

    pub fn texture_size(&self, id: TextureId) -> Option<(u32, u32)> {
        self.textures.get(&id.0).map(|t| (t.width, t.height))
    }

    pub fn remove_texture(&mut self, id: TextureId) -> Result<()> {
        if id == self.white {
            return Err(RenderError::InvalidInput("不能释放内置白色纹理".into()));
        }
        self.textures
            .remove(&id.0)
            .map(|_| ())
            .ok_or(RenderError::UnknownTexture(id.0))
    }

    /// 上传自定义网格并缓存，之后每帧只传实例数据。
    pub fn create_mesh(&mut self, data: &MeshData) -> Result<MeshId> {
        let n = data.positions.len();
        if n == 0 || data.indices.is_empty() || !data.indices.len().is_multiple_of(3) {
            return Err(RenderError::InvalidInput(
                "网格需要顶点，且索引数为 3 的正整数倍".into(),
            ));
        }
        if !data.uvs.is_empty() && data.uvs.len() != n {
            return Err(RenderError::InvalidInput(format!(
                "uvs 数量 {} 与顶点数 {n} 不符",
                data.uvs.len()
            )));
        }
        if let Some(&bad) = data.indices.iter().find(|&&i| i as usize >= n) {
            return Err(RenderError::InvalidInput(format!(
                "索引 {bad} 越界（顶点数 {n}）"
            )));
        }
        if !data
            .positions
            .iter()
            .flatten()
            .chain(data.uvs.iter().flatten())
            .all(|v| v.is_finite())
        {
            return Err(RenderError::InvalidInput("网格含非有限数".into()));
        }
        let verts: Vec<VertexRaw> = (0..n)
            .map(|i| VertexRaw {
                pos: data.positions[i],
                uv: data.uvs.get(i).copied().unwrap_or([0.0; 2]),
                face: 0,
            })
            .collect();
        let id = self.upload_mesh(&verts, &data.indices);
        self.check_errors()?;
        Ok(id)
    }

    pub fn remove_mesh(&mut self, id: MeshId) -> Result<()> {
        if id == self.cube {
            return Err(RenderError::InvalidInput("不能释放内置立方体网格".into()));
        }
        self.meshes
            .remove(&id.0)
            .map(|_| ())
            .ok_or(RenderError::UnknownMesh(id.0))
    }

    /// 渲染一帧并读回为 RGBA8 图像。
    pub fn render(&mut self, frame: &Frame) -> Result<Image> {
        let mut img = Image::default();
        self.render_into(frame, &mut img)?;
        Ok(img)
    }

    /// 渲染一帧到已有图像，复用其内存（尺寸不符时自动调整）。
    pub fn render_into(&mut self, frame: &Frame, out: &mut Image) -> Result<()> {
        self.render_impl(frame, None, out)
    }

    fn render_impl(
        &mut self,
        frame: &Frame,
        ext: Option<&crate::ext::ExtFrame>,
        out: &mut Image,
    ) -> Result<()> {
        frame.camera.validate().map_err(RenderError::InvalidInput)?;
        self.prepare(frame)?;
        self.prepare_ext(frame, ext)?;
        self.queue.write_buffer(
            &self.globals,
            0,
            bytemuck::bytes_of(&self.globals_for(frame)),
        );

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        self.encode_pass(&mut enc);
        let size = wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        };
        enc.copy_texture_to_buffer(
            self.targets.color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.targets.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.targets.padded_bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            size,
        );
        self.queue.submit(Some(enc.finish()));
        self.readback(out)?;
        self.check_errors()
    }

    /// 便捷方法：逐帧回调构建场景，流式编码为 MP4，不在内存中保留整段原始帧。
    pub fn render_video(
        &mut self,
        path: impl AsRef<Path>,
        options: &VideoOptions,
        frame_count: u32,
        mut build: impl FnMut(u32, &mut Frame),
    ) -> Result<VideoInfo> {
        let mut encoder = VideoEncoder::create(path, self.width, self.height, options)?;
        let mut frame = Frame::default();
        let mut img = Image::default();
        for i in 0..frame_count {
            build(i, &mut frame);
            self.render_into(&frame, &mut img)?;
            encoder.write_frame(&img)?;
        }
        encoder.finish()
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn upload_mesh(&mut self, verts: &[VertexRaw], indices: &[u32]) -> MeshId {
        let vertices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh vertices"),
                contents: bytemuck::cast_slice(verts),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let index_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh indices"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            });
        let id = self.alloc_id();
        self.meshes.insert(
            id,
            GpuMesh {
                vertices,
                indices: index_buf,
                index_count: indices.len() as u32,
            },
        );
        MeshId(id)
    }

    fn check_errors(&self) -> Result<()> {
        let mut errs = self
            .errors
            .lock()
            .map_err(|_| RenderError::Gpu("错误队列锁中毒".into()))?;
        if errs.is_empty() {
            Ok(())
        } else {
            Err(RenderError::Gpu(std::mem::take(&mut *errs).join("\n")))
        }
    }

    fn texture_key(&self, t: Option<TextureId>) -> Result<u32> {
        let id = t.unwrap_or(self.white).0;
        if self.textures.contains_key(&id) {
            Ok(id)
        } else {
            Err(RenderError::UnknownTexture(id))
        }
    }

    /// 把帧数据转成实例数组并排序合批：不透明与加色按 (网格, 纹理) 聚合，半透明（网格与粒子混排）从远到近。
    fn prepare(&mut self, frame: &Frame) -> Result<()> {
        let mut s = std::mem::take(&mut self.scratch);
        s.opaque.clear();
        s.sorted.clear();
        s.particles.clear();
        s.mesh_raw.clear();
        s.particle_raw.clear();
        s.batches.clear();
        s.alpha_depths.clear();
        s.opaque_end = 0;
        s.alpha_end = 0;
        let result = self.fill(frame, &mut s);
        if result.is_ok() {
            self.mesh_instances.upload(
                &self.device,
                &self.queue,
                bytemuck::cast_slice(&s.mesh_raw),
            );
            self.particle_instances.upload(
                &self.device,
                &self.queue,
                bytemuck::cast_slice(&s.particle_raw),
            );
            self.stats = RenderStats {
                draw_calls: s.batches.len() as u32 + 1,
                mesh_instances: s.mesh_raw.len() as u32,
                particles: s.particle_raw.len() as u32,
            };
        }
        self.scratch = s;
        result
    }

    fn fill(&self, frame: &Frame, s: &mut Scratch) -> Result<()> {
        let cam = frame.camera.position;
        let (_, _, fwd) = frame.camera.basis();
        let depth = |p: [f32; 3]| math::dot(math::sub(p, cam), fwd);
        let cube = self.cube.0;

        for (i, c) in frame.cubes.iter().enumerate() {
            if !c.transform.is_finite() || !c.from.iter().chain(&c.to).all(|v| v.is_finite()) {
                return Err(RenderError::InvalidInput(format!("cubes[{i}] 含非有限数")));
            }
            let tex = self.texture_key(c.texture)?;
            let raw = cube_raw(c);
            match c.blend {
                BlendMode::Opaque => s.opaque.push(((cube, tex), raw)),
                b => s
                    .sorted
                    .push((depth(c.center_world()), (mesh_pipe(b), cube, tex), raw)),
            }
        }
        for (i, m) in frame.meshes.iter().enumerate() {
            if !m.transform.is_finite() {
                return Err(RenderError::InvalidInput(format!(
                    "meshes[{i}] 变换含非有限数"
                )));
            }
            if !self.meshes.contains_key(&m.mesh.0) {
                return Err(RenderError::UnknownMesh(m.mesh.0));
            }
            let tex = self.texture_key(m.texture)?;
            let raw = mesh_instance_raw(m);
            match m.blend {
                BlendMode::Opaque => s.opaque.push(((m.mesh.0, tex), raw)),
                b => s.sorted.push((
                    depth(m.transform.transform_point([0.0; 3])),
                    (mesh_pipe(b), m.mesh.0, tex),
                    raw,
                )),
            }
        }
        for (i, p) in frame.particles.iter().enumerate() {
            if !p.position.iter().all(|v| v.is_finite()) || !p.size.is_finite() {
                return Err(RenderError::InvalidInput(format!(
                    "particles[{i}] 含非有限数"
                )));
            }
            let tex = self.texture_key(p.texture)?;
            let pipe = match p.blend {
                ParticleBlend::Alpha | ParticleBlend::TranslucentCutout => Pipe::ParticleAlpha,
                ParticleBlend::Additive => Pipe::ParticleAdditive,
            };
            let raw = ParticleRaw {
                pos_size: [p.position[0], p.position[1], p.position[2], p.size],
                color: p.color,
                uv: p.uv.to_array(),
                params: [p.rotation_deg.to_radians(), if p.blend == ParticleBlend::TranslucentCutout { 0.1 } else { 0.002 }, 0.0, 0.0],
            };
            s.particles.push((depth(p.position), (pipe, tex), raw));
        }

        s.opaque.sort_by_key(|(k, _)| *k);
        for (key, raw) in &s.opaque {
            push_batch(
                &mut s.batches,
                Pipe::MeshOpaque,
                key.0,
                key.1,
                s.mesh_raw.len() as u32,
            );
            s.mesh_raw.push(*raw);
        }
        s.opaque_end = s.batches.len();
        // 半透明网格与半透明粒子合并为一个从远到近的序列；加色混合与顺序无关，
        // 按 (网格, 纹理) 聚合后统一放到最后。顺序：不透明 → 半透明(网格+粒子) → 加色网格 → 加色粒子。
        s.sorted.sort_by(|a, b| {
            a.1 .0.cmp(&b.1 .0).then_with(|| {
                if a.1 .0 == Pipe::MeshAlpha {
                    b.0.total_cmp(&a.0)
                } else {
                    a.1.cmp(&b.1)
                }
            })
        });
        s.particles.sort_by(|a, b| {
            a.1 .0.cmp(&b.1 .0).then_with(|| {
                if a.1 .0 == Pipe::ParticleAlpha {
                    b.0.total_cmp(&a.0)
                } else {
                    a.1.cmp(&b.1)
                }
            })
        });
        let (mut mi, mut pi) = (0, 0);
        loop {
            let m = s.sorted.get(mi).filter(|e| e.1 .0 == Pipe::MeshAlpha);
            let p = s
                .particles
                .get(pi)
                .filter(|e| e.1 .0 == Pipe::ParticleAlpha);
            match (m, p) {
                (Some(m), Some(p)) if p.0 > m.0 => {
                    push_batch(
                        &mut s.batches,
                        p.1 .0,
                        u32::MAX,
                        p.1 .1,
                        s.particle_raw.len() as u32,
                    );
                    s.particle_raw.push(p.2);
                    s.alpha_depths.push(p.0);
                    pi += 1;
                }
                (Some(m), _) => {
                    push_batch(
                        &mut s.batches,
                        m.1 .0,
                        m.1 .1,
                        m.1 .2,
                        s.mesh_raw.len() as u32,
                    );
                    s.mesh_raw.push(m.2);
                    s.alpha_depths.push(m.0);
                    mi += 1;
                }
                (None, Some(p)) => {
                    push_batch(
                        &mut s.batches,
                        p.1 .0,
                        u32::MAX,
                        p.1 .1,
                        s.particle_raw.len() as u32,
                    );
                    s.particle_raw.push(p.2);
                    s.alpha_depths.push(p.0);
                    pi += 1;
                }
                (None, None) => break,
            }
        }
        s.alpha_end = s.batches.len();
        for (_, (pipe, mesh, tex), raw) in &s.sorted[mi..] {
            push_batch(&mut s.batches, *pipe, *mesh, *tex, s.mesh_raw.len() as u32);
            s.mesh_raw.push(*raw);
        }
        for (_, (pipe, tex), raw) in &s.particles[pi..] {
            push_batch(
                &mut s.batches,
                *pipe,
                u32::MAX,
                *tex,
                s.particle_raw.len() as u32,
            );
            s.particle_raw.push(*raw);
        }
        Ok(())
    }

    fn globals_for(&self, frame: &Frame) -> GlobalsRaw {
        let cam = &frame.camera;
        let env = &frame.environment;
        let (r, u, f) = cam.basis();
        let aspect = self.width as f32 / self.height as f32;
        let fov = cam.fov_y_deg.to_radians();
        let view_proj = Mat4::perspective_rh(fov, aspect, cam.near, cam.far)
            * Mat4::view_from_basis(cam.position, r, u, f);
        let v4 = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let light_dir = {
            let d = math::normalize(env.light.direction);
            if d == [0.0; 3] {
                [0.0, 1.0, 0.0]
            } else {
                d
            }
        };
        let (fog_color, fog_params) = match env.fog {
            Some(fog) => (v4(fog.color, 1.0), [fog.start, fog.end, 0.0, 0.0]),
            None => ([0.0; 4], [0.0; 4]),
        };
        let sun_half_tan = if env.sun_size_deg > 0.0 {
            (env.sun_size_deg.min(90.0).to_radians() * 0.5).tan()
        } else {
            0.0
        };
        GlobalsRaw {
            view_proj: view_proj.cols,
            cam_pos: v4(cam.position, (fov * 0.5).tan()),
            cam_right: v4(r, aspect),
            cam_up: v4(u, 0.0),
            cam_fwd: v4(f, 0.0),
            light_dir: v4(light_dir, 0.0),
            light_color: v4(env.light.color, 0.0),
            ambient: v4(env.light.ambient, 0.0),
            fog_color,
            fog_params,
            sky_zenith: v4(env.sky_zenith, 1.0),
            sky_horizon: v4(env.sky_horizon, 1.0),
            sky_ground: v4(env.sky_ground, 1.0),
            sun_color: v4(env.sun_color, sun_half_tan),
            atmosphere: frame.atmosphere.map_or([0.; 4], |a| {
                [if a.cloud_y.is_some() { 1. } else { 2. }, a.daylight, a.cloud_y.unwrap_or_default(), a.celestial_angle]
            }),
        }
    }

    fn encode_pass(&self, enc: &mut wgpu::CommandEncoder) {
        let t = &self.targets;
        let (view, resolve) = match &t.msaa_view {
            Some(ms) => (ms, Some(&t.color_view)),
            None => (&t.color_view, None),
        };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("main"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: resolve,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: if resolve.is_some() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.globals_bg, &[]);
        pass.set_pipeline(&self.pipelines.sky);
        pass.draw(0..3, 0..1);

        // 顺序：旧不透明 → 扩展不透明 → 扩展(旧半透明之前) → 旧 Alpha 与扩展 Interleaved 的从远到近合并序列
        // → 旧加色 → 扩展(之后) → 叠层。没有 Interleaved 绘制时旧半透明部分原样一次画完（与旧路径逐字节一致）。
        let s = &self.scratch;
        let batches = &s.batches;
        self.draw_batches(&mut pass, &batches[..s.opaque_end]);
        self.encode_ext_group(&mut pass, ext::GROUP_OPAQUE);
        self.encode_ext_group(&mut pass, ext::GROUP_BEFORE);
        if self.ext.interleaved() {
            self.encode_interleaved(&mut pass, &batches[s.opaque_end..s.alpha_end]);
            self.draw_batches(&mut pass, &batches[s.alpha_end..]);
        } else {
            self.draw_batches(&mut pass, &batches[s.opaque_end..]);
        }
        self.encode_ext_group(&mut pass, ext::GROUP_AFTER);
        self.encode_overlay(&mut pass);
    }

    fn draw_batches(&self, pass: &mut wgpu::RenderPass<'_>, batches: &[Batch]) {
        let mut current: Option<Pipe> = None;
        let mut current_tex = u32::MAX;
        let mut current_mesh = u32::MAX;
        for b in batches {
            if current != Some(b.pipe) {
                pass.set_pipeline(self.pipelines.get(b.pipe));
                let particle = matches!(b.pipe, Pipe::ParticleAlpha | Pipe::ParticleAdditive);
                let was_particle =
                    matches!(current, Some(Pipe::ParticleAlpha | Pipe::ParticleAdditive));
                if current.is_none() || particle != was_particle {
                    // 顶点缓冲槽位布局在网格/粒子之间不同，切换时重新绑定。
                    current_mesh = u32::MAX;
                    if particle {
                        if let Some(buf) = &self.particle_instances.buffer {
                            pass.set_vertex_buffer(0, buf.slice(..));
                        }
                    } else if let Some(buf) = &self.mesh_instances.buffer {
                        pass.set_vertex_buffer(1, buf.slice(..));
                    }
                }
                current = Some(b.pipe);
            }
            if b.texture != current_tex {
                pass.set_bind_group(1, &self.textures[&b.texture].bind_group, &[]);
                current_tex = b.texture;
            }
            let range = b.first..b.first + b.count;
            if b.mesh == u32::MAX {
                pass.draw(0..6, range);
            } else {
                let mesh = &self.meshes[&b.mesh];
                if b.mesh != current_mesh {
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    current_mesh = b.mesh;
                }
                pass.draw_indexed(0..mesh.index_count, 0, range);
            }
        }
    }

    fn readback(&self, out: &mut Image) -> Result<()> {
        let slice = self.targets.readback.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::Maintain::Wait);
        match rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                self.check_errors()?;
                return Err(RenderError::Readback(e.to_string()));
            }
            Err(_) => {
                self.check_errors()?;
                return Err(RenderError::Readback("映射回调未触发".into()));
            }
        }
        let row = self.width as usize * 4;
        let padded = self.targets.padded_bytes_per_row as usize;
        out.width = self.width;
        out.height = self.height;
        out.data.resize(row * self.height as usize, 0);
        {
            let mapped = slice.get_mapped_range();
            for (y, dst) in out.data.chunks_exact_mut(row).enumerate() {
                dst.copy_from_slice(&mapped[y * padded..y * padded + row]);
            }
        }
        self.targets.readback.unmap();
        Ok(())
    }
}

fn push_batch(batches: &mut Vec<Batch>, pipe: Pipe, mesh: u32, texture: u32, index: u32) {
    if let Some(last) = batches.last_mut() {
        if last.pipe == pipe
            && last.mesh == mesh
            && last.texture == texture
            && last.first + last.count == index
        {
            last.count += 1;
            return;
        }
    }
    batches.push(Batch {
        pipe,
        mesh,
        texture,
        first: index,
        count: 1,
    });
}

fn mesh_pipe(b: BlendMode) -> Pipe {
    match b {
        BlendMode::Opaque => Pipe::MeshOpaque,
        BlendMode::Alpha => Pipe::MeshAlpha,
        BlendMode::Additive => Pipe::MeshAdditive,
    }
}

fn cube_raw(c: &Cube) -> MeshInstanceRaw {
    let mut size = math::sub(c.to, c.from);
    let mut flat = false;
    for v in &mut size {
        if v.abs() < 1e-5 {
            *v = 1e-5_f32.copysign(*v);
            flat = true;
        }
    }
    let model = c.transform * Mat4::translation(c.from) * Mat4::scale(size);
    // 零厚度元素的两张对面几乎重合，深度无法区分，改为按朝向只画正面；镜像变换会翻转绕序。
    let cull = match (flat, determinant3(&model) < 0.0) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    };
    let mut mask = 0u32;
    let mut rects = [[0.0; 4]; 6];
    for (i, f) in c.faces.iter().enumerate() {
        if f.visible {
            mask |= 1 << i;
        }
        let quarter = ((f.rotation_deg as f32 / 90.0).round() as i32).rem_euclid(4) as u32;
        mask |= quarter << (8 + 2 * i);
        rects[i] = f.uv.to_array();
    }
    MeshInstanceRaw {
        model: model.cols,
        color: c.color,
        rects,
        params: [
            mask,
            c.emissive.to_bits(),
            u32::from_le_bytes([cull, c.occlusion[0], c.occlusion[1], c.occlusion[2]]),
            u32::from_le_bytes([c.surface as u8, c.occlusion[3], c.occlusion[4], c.occlusion[5]]),
        ],
    }
}

fn determinant3(m: &Mat4) -> f32 {
    let c = &m.cols;
    math::dot(
        [c[0][0], c[0][1], c[0][2]],
        math::cross([c[1][0], c[1][1], c[1][2]], [c[2][0], c[2][1], c[2][2]]),
    )
}

fn mesh_instance_raw(m: &MeshInstance) -> MeshInstanceRaw {
    MeshInstanceRaw {
        model: m.transform.cols,
        color: m.color,
        rects: [[0.0, 0.0, 1.0, 1.0]; 6],
        params: [0x3f, m.emissive.to_bits(), 0, 0],
    }
}

fn validate_size(width: u32, height: u32, max: u32) -> Result<()> {
    if width == 0 || height == 0 || width > max || height > max {
        return Err(RenderError::InvalidInput(format!(
            "输出尺寸 {width}x{height} 超出范围 1..={max}"
        )));
    }
    Ok(())
}

fn check_rgba_len(width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    let need = width as usize * height as usize * 4;
    if rgba.len() != need {
        return Err(RenderError::InvalidInput(format!(
            "纹理数据 {} 字节，{width}x{height} RGBA8 需要 {need} 字节",
            rgba.len()
        )));
    }
    Ok(())
}

fn write_texture(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    rgba: &[u8],
) {
    let mut pixels = std::borrow::Cow::Borrowed(rgba);
    for level in 0..texture.mip_level_count() {
        let (w, h) = (width >> level, height >> level);
        if level > 0 {
            pixels = std::borrow::Cow::Owned(downsample(&pixels, w as usize, h as usize));
        }
        let mut dst = texture.as_image_copy();
        dst.mip_level = level;
        queue.write_texture(
            dst,
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h),
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }
}

// 透明边缘按覆盖率加权，避免把透明像素里的黑色混进符文。近似线性空间平均。
fn downsample(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0; 4 * w * h];
    for (i, pixel) in out.chunks_exact_mut(4).enumerate() {
        let base = (i / w * 2 * w + i % w) * 8;
        let mut sum = [0u32; 3];
        let mut alpha = 0u32;
        for offset in [base, base + 4, base + w * 8, base + w * 8 + 4] {
            let a = u32::from(src[offset + 3]);
            for k in 0..3 {
                sum[k] += u32::from(src[offset + k]).pow(2) * a;
            }
            alpha += a;
        }
        for k in 0..3 {
            pixel[k] = (sum[k] as f32 / alpha.max(1) as f32).sqrt().round() as u8;
        }
        pixel[3] = ((alpha + 2) / 4) as u8;
    }
    out
}

fn create_targets(device: &wgpu::Device, width: u32, height: u32, samples: u32) -> Targets {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("color"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: COLOR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let color_view = color.create_view(&Default::default());
    let msaa_view = (samples > 1).then(|| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("color msaa"),
                size,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format: COLOR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    });
    let depth_view = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size,
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bytes_per_row = (width * 4).div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: padded_bytes_per_row as u64 * height as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    Targets {
        color,
        color_view,
        msaa_view,
        depth_view,
        readback,
        padded_bytes_per_row,
    }
}

fn create_pipelines(
    device: &wgpu::Device,
    globals_layout: &wgpu::BindGroupLayout,
    texture_layout: &wgpu::BindGroupLayout,
    samples: u32,
) -> Pipelines {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("studio-render shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
    });
    let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sky"),
        bind_group_layouts: &[globals_layout],
        push_constant_ranges: &[],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("scene"),
        bind_group_layouts: &[globals_layout, texture_layout],
        push_constant_ranges: &[],
    });

    let mesh_vertex_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Uint32];
    let mesh_instance_attrs = wgpu::vertex_attr_array![
        3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
        7 => Float32x4,
        8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Float32x4,
        14 => Uint32x4
    ];
    let particle_attrs =
        wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4];
    let mesh_buffers = [
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<VertexRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &mesh_vertex_attrs,
        },
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<MeshInstanceRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &mesh_instance_attrs,
        },
    ];
    let particle_buffers = [wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<ParticleRaw>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &particle_attrs,
    }];

    let alpha = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
    };
    let additive = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: alpha.alpha,
    };

    let make = |label: &str,
                layout: &wgpu::PipelineLayout,
                vs: &str,
                fs: &str,
                buffers: &[wgpu::VertexBufferLayout],
                blend: Option<wgpu::BlendState>,
                depth_write: bool,
                compare: wgpu::CompareFunction| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: depth_write,
                depth_compare: compare,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        })
    };
    use wgpu::CompareFunction::{Always, LessEqual};
    Pipelines {
        sky: make(
            "sky",
            &sky_layout,
            "vs_sky",
            "fs_sky",
            &[],
            None,
            false,
            Always,
        ),
        mesh_opaque: make(
            "mesh opaque",
            &layout,
            "vs_mesh",
            "fs_mesh_opaque",
            &mesh_buffers,
            None,
            true,
            LessEqual,
        ),
        mesh_alpha: make(
            "mesh alpha",
            &layout,
            "vs_mesh",
            "fs_mesh_alpha",
            &mesh_buffers,
            Some(alpha),
            false,
            LessEqual,
        ),
        mesh_additive: make(
            "mesh additive",
            &layout,
            "vs_mesh",
            "fs_mesh_additive",
            &mesh_buffers,
            Some(additive),
            false,
            LessEqual,
        ),
        particle_alpha: make(
            "particle alpha",
            &layout,
            "vs_particle",
            "fs_particle_alpha",
            &particle_buffers,
            Some(alpha),
            false,
            LessEqual,
        ),
        particle_additive: make(
            "particle additive",
            &layout,
            "vs_particle",
            "fs_particle_additive",
            &particle_buffers,
            Some(additive),
            false,
            LessEqual,
        ),
    }
}

/// 单位立方体：每面 4 个顶点，uv 为“从外向里看”的显示坐标（左上 0,0）。
/// 侧面以 +Y 为上；up 面以北(-Z)为上；down 面以南(+Z)为上。
fn unit_cube_vertices() -> Vec<VertexRaw> {
    // 每面按 左上、右上、右下、左下 排列。
    const FACES: [[[f32; 3]; 4]; 6] = [
        [[1., 1., 0.], [0., 1., 0.], [0., 0., 0.], [1., 0., 0.]], // north -Z
        [[1., 1., 1.], [1., 1., 0.], [1., 0., 0.], [1., 0., 1.]], // east +X
        [[0., 1., 1.], [1., 1., 1.], [1., 0., 1.], [0., 0., 1.]], // south +Z
        [[0., 1., 0.], [0., 1., 1.], [0., 0., 1.], [0., 0., 0.]], // west -X
        [[0., 1., 0.], [1., 1., 0.], [1., 1., 1.], [0., 1., 1.]], // up +Y
        [[0., 0., 1.], [1., 0., 1.], [1., 0., 0.], [0., 0., 0.]], // down -Y
    ];
    const UV: [[f32; 2]; 4] = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
    FACES
        .iter()
        .enumerate()
        .flat_map(|(f, quad)| {
            quad.iter().zip(UV).map(move |(p, uv)| VertexRaw {
                pos: *p,
                uv,
                face: f as u32,
            })
        })
        .collect()
}

fn unit_cube_indices() -> Vec<u32> {
    (0..6u32)
        .flat_map(|f| [0, 2, 1, 0, 3, 2].map(|i| f * 4 + i))
        .collect()
}

#[cfg(test)]
mod texture_tests {
    use super::downsample;
    #[test]
    fn mip_colors_ignore_uncovered_texels() {
        let mut src = [0; 16];
        src[0..4].copy_from_slice(&[30,90,180,255]);
        src[4..8].copy_from_slice(&[255,0,0,0]);
        assert_eq!(downsample(&src,1,1), [30,90,180,64]);
        assert_eq!(downsample(&[0;16],1,1), [0;4]);
    }
}
