//! 扩展绘制的 GPU 实现：扩展网格缓存、按材质懒建的管线缓存、实例缓冲、排序合批与屏幕叠层。

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

use super::{Batch, Renderer, COLOR_FORMAT, DEPTH_FORMAT};
use crate::error::{RenderError, Result};
use crate::ext::{
    CullMode, DrawPhase, ExtFrame, ExtMaterial, ExtMeshData, ExtMeshId, ExtStats, ResourceStats,
    Shading,
};
use crate::math::{self, Vec3};
use crate::scene::{BlendMode, Frame};

/// 扩展绘制阶段（`ExtBatch::group`）：不透明、旧半透明之前、与旧 Alpha 内容按深度合并、旧半透明之后。
pub(super) const GROUP_OPAQUE: usize = 0;
pub(super) const GROUP_BEFORE: usize = 1;
const GROUP_INTERLEAVED: usize = 2;
pub(super) const GROUP_AFTER: usize = 3;

/// 材质组合上限，防止调用方逐帧换偏置值导致管线无限增长。
const MAX_PIPELINES: usize = 256;
const MIN_DYNAMIC_BYTES: u64 = 1024;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ExtVertexRaw {
    pos: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ExtInstanceRaw {
    model: [[f32; 4]; 4],
    color: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct OverlayRaw {
    flash: [f32; 4],
    vignette: [f32; 4],
    params: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct PipeKey {
    blend: BlendMode,
    cull: CullMode,
    depth_test: bool,
    depth_write: bool,
    bias_constant: i32,
    bias_slope: u32,
}

impl PipeKey {
    fn of(m: &ExtMaterial) -> Self {
        Self {
            blend: m.blend,
            cull: m.cull,
            depth_test: m.depth_test,
            depth_write: m.depth_write,
            bias_constant: m.depth_bias.constant,
            // 统一 -0.0 与 0.0，避免同一状态建两条管线。
            bias_slope: if m.depth_bias.slope_scale == 0.0 {
                0
            } else {
                m.depth_bias.slope_scale.to_bits()
            },
        }
    }
}

struct ExtGpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    vertex_count: u32,
    index_count: u32,
    center: Vec3,
}

#[derive(Clone, Copy)]
struct ExtBatch {
    group: u8,
    key: PipeKey,
    mesh: u32,
    texture: u32,
    first: u32,
    count: u32,
}

/// `DrawPhase::Interleaved` 合并序列中的一段：旧帧 Alpha 序列的元素区间，或一段连续的扩展批次。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Legacy { from: u32, to: u32 },
    Ext { start: usize, end: usize },
}

/// 排序键：(阶段, order, 是否深度排序, 负深度, 提交序号)。
struct Entry {
    group: u8,
    order: i32,
    depth_sorted: bool,
    neg_depth: f32,
    index: u32,
    key: PipeKey,
    mesh: u32,
    texture: u32,
    raw: ExtInstanceRaw,
}

#[derive(Default)]
struct Scratch {
    entries: Vec<Entry>,
    raw: Vec<ExtInstanceRaw>,
    vertices: Vec<ExtVertexRaw>,
}

pub(super) struct ExtState {
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    overlay_pipeline: wgpu::RenderPipeline,
    overlay_buffer: wgpu::Buffer,
    overlay_bg: wgpu::BindGroup,
    pipelines: HashMap<PipeKey, wgpu::RenderPipeline>,
    meshes: HashMap<u32, ExtGpuMesh>,
    instances: Option<wgpu::Buffer>,
    scratch: Scratch,
    batches: Vec<ExtBatch>,
    /// 四个阶段（见 `GROUP_*`）在 `batches` 中的结束位置。
    group_ends: [usize; 4],
    /// Interleaved 阶段与旧帧 Alpha 序列的合并计划；为空表示本帧没有 Interleaved 绘制。
    steps: Vec<Step>,
    overlay_on: bool,
    stats: ExtStats,
    allocations: u64,
}

impl ExtState {
    pub(super) fn new(
        device: &wgpu::Device,
        globals_layout: &wgpu::BindGroupLayout,
        texture_layout: &wgpu::BindGroupLayout,
        samples: u32,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("studio-render ext shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../ext.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ext"),
            bind_group_layouts: &[globals_layout, texture_layout],
            push_constant_ranges: &[],
        });
        let overlay_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlay"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let overlay_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("overlay"),
            size: std::mem::size_of::<OverlayRaw>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let overlay_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("overlay"),
            layout: &overlay_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: overlay_buffer.as_entire_binding(),
            }],
        });
        let overlay_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("overlay"),
                bind_group_layouts: &[&overlay_layout],
                push_constant_ranges: &[],
            });
        let premultiplied = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: keep_dst_alpha(),
        };
        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay"),
            layout: Some(&overlay_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_overlay"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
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
                entry_point: Some("fs_overlay"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: Some(premultiplied),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        Self {
            module,
            layout,
            overlay_pipeline,
            overlay_buffer,
            overlay_bg,
            pipelines: HashMap::new(),
            meshes: HashMap::new(),
            instances: None,
            scratch: Scratch::default(),
            batches: Vec::new(),
            group_ends: [0; 4],
            steps: Vec::new(),
            overlay_on: false,
            stats: ExtStats::default(),
            allocations: 0,
        }
    }
}

impl ExtState {
    pub(super) fn interleaved(&self) -> bool {
        !self.steps.is_empty()
    }
}

/// 把旧 Alpha 序列的元素区间 `[from, to)` 切成按批次的片段（批次内实例连续，切开只改 first/count）。
/// `cursor` = (批次下标, 该批次首元素的序号)，调用方按元素递增顺序复用，整帧线性。
fn legacy_pieces(
    alpha: &[Batch],
    mut from: u32,
    to: u32,
    cursor: &mut (usize, u32),
    mut emit: impl FnMut(Batch),
) {
    while from < to {
        while cursor.1 + alpha[cursor.0].count <= from {
            cursor.1 += alpha[cursor.0].count;
            cursor.0 += 1;
        }
        let b = alpha[cursor.0];
        let skip = from - cursor.1;
        let n = (b.count - skip).min(to - from);
        emit(Batch {
            first: b.first + skip,
            count: n,
            ..b
        });
        from += n;
    }
}

fn keep_dst_alpha() -> wgpu::BlendComponent {
    wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    samples: u32,
    key: PipeKey,
) -> wgpu::RenderPipeline {
    let (fs, blend) = match key.blend {
        BlendMode::Opaque => ("fs_ext_opaque", None),
        BlendMode::Alpha => (
            "fs_ext_alpha",
            Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: keep_dst_alpha(),
            }),
        ),
        BlendMode::Additive => (
            "fs_ext_additive",
            Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: keep_dst_alpha(),
            }),
        ),
    };
    let vertex_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4];
    let instance_attrs = wgpu::vertex_attr_array![
        3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
        7 => Float32x4, 8 => Float32x4
    ];
    let buffers = [
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<ExtVertexRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &vertex_attrs,
        },
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<ExtInstanceRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &instance_attrs,
        },
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ext mesh"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_ext"),
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: match key.cull {
                CullMode::None => None,
                CullMode::Back => Some(wgpu::Face::Back),
                CullMode::Front => Some(wgpu::Face::Front),
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: key.depth_write,
            depth_compare: if key.depth_test {
                wgpu::CompareFunction::LessEqual
            } else {
                wgpu::CompareFunction::Always
            },
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: key.bias_constant,
                slope_scale: f32::from_bits(key.bias_slope),
                clamp: 0.0,
            },
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module,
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
}

fn validate_material(m: &ExtMaterial) -> std::result::Result<(), String> {
    if !(0.0..=1.0).contains(&m.alpha_cutoff) {
        return Err("alpha 丢弃阈值需在 0..=1 内".into());
    }
    if !m.emissive.is_finite() || !m.depth_bias.slope_scale.is_finite() {
        return Err("材质含非有限数".into());
    }
    if m.depth_bias.constant.unsigned_abs() > 1 << 24 || m.depth_bias.slope_scale.abs() > 1e6 {
        return Err(format!("深度偏置超出范围: {:?}", m.depth_bias));
    }
    Ok(())
}

impl Renderer {
    /// 上传扩展网格（逐顶点颜色）。缓冲按数据大小精确分配；之后可用 [`Self::update_ext_mesh`] 原地更新。
    pub fn create_ext_mesh(&mut self, data: &ExtMeshData) -> Result<ExtMeshId> {
        data.validate().map_err(RenderError::InvalidInput)?;
        let id = self.alloc_id();
        let mut verts = std::mem::take(&mut self.ext.scratch.vertices);
        fill_vertices(data, &mut verts);
        let vbytes: &[u8] = bytemuck::cast_slice(&verts);
        let ibytes: &[u8] = bytemuck::cast_slice(&data.indices);
        let vertices = self.ext_buffer(vbytes.len() as u64, wgpu::BufferUsages::VERTEX, false);
        let indices = self.ext_buffer(ibytes.len() as u64, wgpu::BufferUsages::INDEX, false);
        self.queue.write_buffer(&vertices, 0, vbytes);
        self.queue.write_buffer(&indices, 0, ibytes);
        self.ext.meshes.insert(
            id,
            ExtGpuMesh {
                vertices,
                indices,
                vertex_count: data.positions.len() as u32,
                index_count: data.indices.len() as u32,
                center: bounds_center(&data.positions),
            },
        );
        self.ext.scratch.vertices = verts;
        self.check_errors()?;
        Ok(ExtMeshId(id))
    }

    /// 原地替换扩展网格内容（动态网格：拖尾、贴花逐帧重建）。容量够用时只写入，
    /// 不够时按 2 的幂扩容；空数据合法（该网格不绘制，缓冲保留以便复用）。
    pub fn update_ext_mesh(&mut self, id: ExtMeshId, data: &ExtMeshData) -> Result<()> {
        if !self.ext.meshes.contains_key(&id.0) {
            return Err(RenderError::UnknownMesh(id.0));
        }
        data.validate().map_err(RenderError::InvalidInput)?;
        let mut verts = std::mem::take(&mut self.ext.scratch.vertices);
        fill_vertices(data, &mut verts);
        let vbytes: &[u8] = bytemuck::cast_slice(&verts);
        let ibytes: &[u8] = bytemuck::cast_slice(&data.indices);
        let (vcap, icap) = {
            let m = &self.ext.meshes[&id.0];
            (m.vertices.size(), m.indices.size())
        };
        let new_v = (vbytes.len() as u64 > vcap)
            .then(|| self.ext_buffer(vbytes.len() as u64, wgpu::BufferUsages::VERTEX, true));
        let new_i = (ibytes.len() as u64 > icap)
            .then(|| self.ext_buffer(ibytes.len() as u64, wgpu::BufferUsages::INDEX, true));
        let m = self.ext.meshes.get_mut(&id.0).expect("已检查存在");
        if let Some(b) = new_v {
            m.vertices = b;
        }
        if let Some(b) = new_i {
            m.indices = b;
        }
        if !vbytes.is_empty() {
            self.queue.write_buffer(&m.vertices, 0, vbytes);
        }
        if !ibytes.is_empty() {
            self.queue.write_buffer(&m.indices, 0, ibytes);
        }
        m.vertex_count = data.positions.len() as u32;
        m.index_count = data.indices.len() as u32;
        m.center = bounds_center(&data.positions);
        self.ext.scratch.vertices = verts;
        Ok(())
    }

    /// 释放扩展网格的 GPU 缓冲。之后引用该 id 的绘制报 [`RenderError::UnknownMesh`]。
    pub fn remove_ext_mesh(&mut self, id: ExtMeshId) -> Result<()> {
        self.ext
            .meshes
            .remove(&id.0)
            .map(|_| ())
            .ok_or(RenderError::UnknownMesh(id.0))
    }

    /// 扩展网格当前的 (顶点数, 三角形数)。
    pub fn ext_mesh_size(&self, id: ExtMeshId) -> Option<(u32, u32)> {
        self.ext
            .meshes
            .get(&id.0)
            .map(|m| (m.vertex_count, m.index_count / 3))
    }

    pub fn ext_stats(&self) -> ExtStats {
        self.ext.stats
    }

    pub fn resource_stats(&self) -> ResourceStats {
        ResourceStats {
            textures: self.textures.len() as u32,
            meshes: self.meshes.len() as u32,
            ext_meshes: self.ext.meshes.len() as u32,
            ext_mesh_bytes: self
                .ext
                .meshes
                .values()
                .map(|m| m.vertices.size() + m.indices.size())
                .sum(),
            ext_pipelines: self.ext.pipelines.len() as u32,
            ext_buffer_allocations: self.ext.allocations,
        }
    }

    /// 渲染旧帧并在同一 pass、同一深度缓冲中叠加扩展绘制与屏幕叠层。
    /// `ext` 为空且叠层为恒等时，输出与 [`Self::render`] 逐字节一致。
    pub fn render_ext(&mut self, frame: &Frame, ext: &ExtFrame) -> Result<crate::Image> {
        let mut img = crate::Image::default();
        self.render_ext_into(frame, ext, &mut img)?;
        Ok(img)
    }

    pub fn render_ext_into(
        &mut self,
        frame: &Frame,
        ext: &ExtFrame,
        out: &mut crate::Image,
    ) -> Result<()> {
        self.render_impl(frame, Some(ext), out)
    }

    /// [`Self::render_video`] 的扩展版本：回调同时填写旧帧与扩展帧（两者每帧开始前已清空几何、叠层归零）。
    pub fn render_video_ext(
        &mut self,
        path: impl AsRef<std::path::Path>,
        options: &crate::VideoOptions,
        frame_count: u32,
        mut build: impl FnMut(u32, &mut Frame, &mut ExtFrame),
    ) -> Result<crate::VideoInfo> {
        let mut encoder = crate::VideoEncoder::create(path, self.width, self.height, options)?;
        let mut frame = Frame::default();
        let mut ext = ExtFrame::default();
        let mut img = crate::Image::default();
        for i in 0..frame_count {
            frame.clear_geometry();
            ext.clear();
            build(i, &mut frame, &mut ext);
            self.render_ext_into(&frame, &ext, &mut img)?;
            encoder.write_frame(&img)?;
        }
        encoder.finish()
    }

    fn ext_buffer(&mut self, need: u64, usage: wgpu::BufferUsages, grow: bool) -> wgpu::Buffer {
        let size = if grow {
            need.next_power_of_two().max(MIN_DYNAMIC_BYTES)
        } else {
            need.max(16).div_ceil(4) * 4
        };
        self.ext.allocations += 1;
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ext mesh"),
            size,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// 校验、排序、合批扩展绘制并上传实例数据；`None` 时清空扩展状态（旧路径）。
    pub(super) fn prepare_ext(&mut self, frame: &Frame, ext: Option<&ExtFrame>) -> Result<()> {
        self.ext.batches.clear();
        self.ext.group_ends = [0; 4];
        self.ext.steps.clear();
        self.ext.overlay_on = false;
        self.ext.stats = ExtStats::default();
        let Some(ext) = ext else {
            return Ok(());
        };
        ext.overlay.validate().map_err(RenderError::InvalidInput)?;
        let mut s = std::mem::take(&mut self.ext.scratch);
        let result = self.collect_ext(frame, ext, &mut s);
        if result.is_ok() {
            self.batch_ext(&mut s, ext);
        }
        self.ext.scratch = s;
        result
    }

    fn collect_ext(&mut self, frame: &Frame, ext: &ExtFrame, s: &mut Scratch) -> Result<()> {
        s.entries.clear();
        s.raw.clear();
        let cam = frame.camera.position;
        let (_, _, fwd) = frame.camera.basis();
        for (i, d) in ext.draws.iter().enumerate() {
            let bad = |what: &str| RenderError::InvalidInput(format!("ext.draws[{i}] {what}"));
            if !d.transform.is_finite() || !d.color.iter().all(|v| v.is_finite()) {
                return Err(bad("含非有限数"));
            }
            validate_material(&d.material).map_err(|e| bad(&e))?;
            let mesh = self
                .ext
                .meshes
                .get(&d.mesh.0)
                .ok_or(RenderError::UnknownMesh(d.mesh.0))?;
            let texture = self.texture_key(d.texture)?;
            if mesh.index_count == 0 {
                continue;
            }
            let m = &d.material;
            let group = match (m.blend, m.phase) {
                (BlendMode::Opaque, _) => GROUP_OPAQUE,
                (_, DrawPhase::BeforeTransparent) => GROUP_BEFORE,
                (_, DrawPhase::Interleaved) => GROUP_INTERLEAVED,
                (_, DrawPhase::AfterTransparent) => GROUP_AFTER,
            } as u8;
            let depth_sorted = group == GROUP_INTERLEAVED as u8
                || (m.sort_by_depth && group != GROUP_OPAQUE as u8);
            let neg_depth = if depth_sorted {
                let c = d.transform.transform_point(mesh.center);
                -math::dot(math::sub(c, cam), fwd)
            } else {
                0.0
            };
            let shading = match m.shading { Shading::Lit => 0., Shading::Unlit => 1., Shading::Entity => 2., Shading::Silhouette => 3. };
            s.entries.push(Entry {
                group,
                order: d.order,
                depth_sorted,
                neg_depth,
                index: i as u32,
                key: PipeKey::of(m),
                mesh: d.mesh.0,
                texture,
                raw: ExtInstanceRaw {
                    model: d.transform.cols,
                    color: d.color,
                    params: [m.emissive, shading, m.alpha_cutoff, m.filter_coverage as u32 as f32],
                },
            });
        }
        for e in &s.entries {
            self.ensure_pipeline(e.key)?;
        }
        Ok(())
    }

    fn ensure_pipeline(&mut self, key: PipeKey) -> Result<()> {
        if self.ext.pipelines.contains_key(&key) {
            return Ok(());
        }
        if self.ext.pipelines.len() >= MAX_PIPELINES {
            return Err(RenderError::InvalidInput(format!(
                "扩展材质组合超过 {MAX_PIPELINES} 种（不同的 blend/剔除/深度/偏置）"
            )));
        }
        let p = create_pipeline(
            &self.device,
            &self.ext.module,
            &self.ext.layout,
            self.samples,
            key,
        );
        self.ext.pipelines.insert(key, p);
        Ok(())
    }

    /// 预先编译这些材质对应的管线，避免首次使用时的卡顿（首帧可达数十毫秒）。
    /// 只有 blend/剔除/深度测试/深度写入/偏置参与管线键，着色、排序等字段不影响。
    pub fn prewarm_ext_materials(&mut self, materials: &[ExtMaterial]) -> Result<()> {
        for m in materials {
            validate_material(m).map_err(RenderError::InvalidInput)?;
            self.ensure_pipeline(PipeKey::of(m))?;
        }
        self.check_errors()
    }

    fn batch_ext(&mut self, s: &mut Scratch, ext: &ExtFrame) {
        s.entries.sort_by(|a, b| {
            (a.group, a.order, a.depth_sorted)
                .cmp(&(b.group, b.order, b.depth_sorted))
                .then(a.neg_depth.total_cmp(&b.neg_depth))
                .then(a.index.cmp(&b.index))
        });
        let mut triangles = 0u64;
        // Interleaved 阶段与旧 Alpha 序列（视为 order 0）按 (order, 负深度) 归并；同键旧帧在前。
        let legacy = &self.scratch.alpha_depths;
        let legacy_before = |li: usize, e: &Entry| {
            (0i32, -legacy[li])
                .partial_cmp(&(e.order, e.neg_depth))
                .is_none_or(|o| o.is_le())
        };
        let mut li = 0usize;
        let mut steps = std::mem::take(&mut self.ext.steps);
        steps.clear();
        let interleaved = s
            .entries
            .iter()
            .any(|e| e.group == GROUP_INTERLEAVED as u8);
        let mut barrier = false;
        for e in &s.entries {
            if interleaved && e.group > GROUP_INTERLEAVED as u8 && li < legacy.len() {
                steps.push(Step::Legacy {
                    from: li as u32,
                    to: legacy.len() as u32,
                });
                li = legacy.len();
            }
            if e.group == GROUP_INTERLEAVED as u8 {
                let start = li;
                while li < legacy.len() && legacy_before(li, e) {
                    li += 1;
                }
                if li > start {
                    steps.push(Step::Legacy {
                        from: start as u32,
                        to: li as u32,
                    });
                    barrier = true;
                }
            }
            let first = s.raw.len() as u32;
            s.raw.push(e.raw);
            triangles += (self.ext.meshes[&e.mesh].index_count / 3) as u64;
            let merged = match self.ext.batches.last_mut() {
                Some(last)
                    if !barrier
                        && last.group == e.group
                        && last.key == e.key
                        && last.mesh == e.mesh
                        && last.texture == e.texture
                        && last.first + last.count == first =>
                {
                    last.count += 1;
                    true
                }
                _ => false,
            };
            barrier = false;
            if !merged {
                self.ext.batches.push(ExtBatch {
                    group: e.group,
                    key: e.key,
                    mesh: e.mesh,
                    texture: e.texture,
                    first,
                    count: 1,
                });
                if e.group == GROUP_INTERLEAVED as u8 {
                    let bi = self.ext.batches.len() - 1;
                    match steps.last_mut() {
                        Some(Step::Ext { end, .. }) if *end == bi => *end = bi + 1,
                        _ => steps.push(Step::Ext {
                            start: bi,
                            end: bi + 1,
                        }),
                    }
                }
            }
        }
        if interleaved && li < legacy.len() {
            steps.push(Step::Legacy {
                from: li as u32,
                to: legacy.len() as u32,
            });
        }
        // 旧 Alpha 批次被扩展绘制切开时多出的 draw call 计入旧帧统计。
        let alpha = &self.scratch.batches[self.scratch.opaque_end..self.scratch.alpha_end];
        let mut pieces = 0u32;
        let mut cursor = (0usize, 0u32);
        for st in &steps {
            if let Step::Legacy { from, to } = *st {
                legacy_pieces(alpha, from, to, &mut cursor, |_| pieces += 1);
            }
        }
        if interleaved {
            self.stats.draw_calls += pieces.saturating_sub(alpha.len() as u32);
        }
        self.ext.steps = steps;
        // 批次已按阶段排好，记录每个阶段的结束位置。
        let mut ends = [0usize; 4];
        for (bi, b) in self.ext.batches.iter().enumerate() {
            for end in ends.iter_mut().skip(b.group as usize) {
                *end = bi + 1;
            }
        }
        self.ext.group_ends = ends;

        let bytes: &[u8] = bytemuck::cast_slice(&s.raw);
        if !bytes.is_empty() {
            let need = bytes.len() as u64;
            if self.ext.instances.as_ref().is_none_or(|b| b.size() < need) {
                let size = need.next_power_of_two().max(4096);
                self.ext.allocations += 1;
                self.ext.instances = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("ext instances"),
                    size,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            }
            self.queue
                .write_buffer(self.ext.instances.as_ref().expect("刚分配"), 0, bytes);
        }

        let ov = &ext.overlay;
        self.ext.overlay_on = !ov.is_identity();
        if self.ext.overlay_on {
            let v = &ov.vignette;
            let raw = OverlayRaw {
                flash: ov.flash,
                vignette: [v.color[0], v.color[1], v.color[2], v.intensity],
                params: [v.radius, v.softness, 0.0, 0.0],
            };
            self.queue
                .write_buffer(&self.ext.overlay_buffer, 0, bytemuck::bytes_of(&raw));
        }
        self.ext.stats = ExtStats {
            draws: ext.draws.len() as u32,
            draw_calls: self.ext.batches.len() as u32,
            triangles,
            overlay: self.ext.overlay_on,
        };
    }

    /// 绘制某一阶段（`GROUP_*`）的扩展批次。
    pub(super) fn encode_ext_group(&self, pass: &mut wgpu::RenderPass<'_>, group: usize) {
        let start = if group == 0 {
            0
        } else {
            self.ext.group_ends[group - 1]
        };
        self.encode_ext_batches(pass, start, self.ext.group_ends[group]);
    }

    /// 按合并计划交替绘制旧 Alpha 序列（`alpha` 为其批次）与 Interleaved 扩展批次。
    pub(super) fn encode_interleaved(&self, pass: &mut wgpu::RenderPass<'_>, alpha: &[Batch]) {
        let mut cursor = (0usize, 0u32);
        let mut pieces = Vec::new();
        for st in &self.ext.steps {
            match *st {
                Step::Legacy { from, to } => {
                    pieces.clear();
                    legacy_pieces(alpha, from, to, &mut cursor, |b| pieces.push(b));
                    self.draw_batches(pass, &pieces);
                }
                Step::Ext { start, end } => self.encode_ext_batches(pass, start, end),
            }
        }
    }

    /// 绘制 `batches[start..end]`（每次调用都重新绑定管线与缓冲，可与旧帧批次交替）。
    fn encode_ext_batches(&self, pass: &mut wgpu::RenderPass<'_>, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let Some(instances) = &self.ext.instances else {
            return;
        };
        pass.set_vertex_buffer(1, instances.slice(..));
        let mut key = None;
        let mut tex = u32::MAX;
        let mut mesh_id = u32::MAX;
        for b in &self.ext.batches[start..end] {
            if key != Some(b.key) {
                pass.set_pipeline(&self.ext.pipelines[&b.key]);
                key = Some(b.key);
            }
            if b.texture != tex {
                pass.set_bind_group(1, &self.textures[&b.texture].bind_group, &[]);
                tex = b.texture;
            }
            let mesh = &self.ext.meshes[&b.mesh];
            if b.mesh != mesh_id {
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                mesh_id = b.mesh;
            }
            pass.draw_indexed(0..mesh.index_count, 0, b.first..b.first + b.count);
        }
    }

    pub(super) fn encode_overlay(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.ext.overlay_on {
            pass.set_pipeline(&self.ext.overlay_pipeline);
            pass.set_bind_group(0, &self.ext.overlay_bg, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn fill_vertices(data: &ExtMeshData, out: &mut Vec<ExtVertexRaw>) {
    out.clear();
    out.extend((0..data.positions.len()).map(|i| ExtVertexRaw {
        pos: data.positions[i],
        uv: data.uvs.get(i).copied().unwrap_or([0.0; 2]),
        color: data.colors.get(i).copied().unwrap_or([1.0; 4]),
    }));
}

fn bounds_center(positions: &[Vec3]) -> Vec3 {
    let Some(first) = positions.first() else {
        return [0.0; 3];
    };
    let (mut lo, mut hi) = (*first, *first);
    for p in positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    math::scale3(math::add(lo, hi), 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_layouts_match_wgsl() {
        assert_eq!(std::mem::size_of::<ExtVertexRaw>(), 36);
        assert_eq!(std::mem::size_of::<ExtInstanceRaw>(), 96);
        assert_eq!(std::mem::size_of::<OverlayRaw>(), 48);
    }

    #[test]
    fn pipe_key_merges_signed_zero_slope() {
        let a = ExtMaterial::alpha().with_depth_bias(-1, 0.0);
        let b = ExtMaterial::alpha().with_depth_bias(-1, -0.0);
        assert_eq!(PipeKey::of(&a), PipeKey::of(&b));
    }
}
