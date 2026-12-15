//! 扩展绘制 API：逐顶点颜色网格、可原地更新的动态网格、按绘制选择的剔除/深度/偏置，
//! 以及每次渲染调用独立的屏幕叠层（闪白、暗角）。
//!
//! 与旧 API 完全并列：旧的 [`crate::Frame`]、[`crate::MeshData`]、[`crate::MeshInstance`] 不变，
//! 扩展绘制通过 [`crate::Renderer::render_ext`] 与旧帧在同一个 render pass、同一张深度缓冲里绘制。
//!
//! 颜色约定与旧 API 相同：分量 0..1，按 sRGB 编码值直接写出，alpha 为直通（非预乘）。
//! 构造新结构体时请优先用构造函数与 `with_*` 方法（`ExtDraw::new`、`ExtMaterial::alpha` 等），
//! 或对实现了 `Default` 的类型写 `..Default::default()`，以便以后增加字段时不破坏调用方。

use crate::math::{Mat4, Vec3};
use crate::scene::{BlendMode, MeshData, TextureId};

/// 扩展网格句柄，由 [`crate::Renderer::create_ext_mesh`] 返回。与 [`crate::MeshId`] 是不同的命名空间。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExtMeshId(pub(crate) u32);

impl ExtMeshId {
    pub fn raw(self) -> u32 {
        self.0
    }
}

/// 带逐顶点颜色的三角网格。`uvs`、`colors` 为空表示全 0 UV / 全白，否则必须与 `positions` 等长。
/// 正面为逆时针（CCW，从正面看）。允许为空网格（不绘制），便于动态网格占位。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtMeshData {
    pub positions: Vec<Vec3>,
    pub uvs: Vec<[f32; 2]>,
    /// 直通 alpha 的 sRGB 编码 RGBA，在 GPU 上逐像素线性插值（真正连续的渐变）。
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl ExtMeshData {
    pub fn new() -> Self {
        Self::default()
    }

    /// 由旧网格数据构造（顶点色全白）。
    pub fn from_mesh(mesh: &MeshData) -> Self {
        Self {
            positions: mesh.positions.clone(),
            uvs: mesh.uvs.clone(),
            colors: Vec::new(),
            indices: mesh.indices.clone(),
        }
    }

    /// 追加一个顶点并返回其索引。混用时请保证 `uvs`/`colors` 要么为空、要么与顶点等长。
    pub fn push_vertex(&mut self, position: Vec3, uv: [f32; 2], color: [f32; 4]) -> u32 {
        let i = self.positions.len() as u32;
        self.positions.push(position);
        self.uvs.push(uv);
        self.colors.push(color);
        i
    }

    pub fn push_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend_from_slice(&[a, b, c]);
    }

    /// 清空但保留容量，便于逐帧复用。
    pub fn clear(&mut self) {
        self.positions.clear();
        self.uvs.clear();
        self.colors.clear();
        self.indices.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let n = self.positions.len();
        if !self.indices.len().is_multiple_of(3) {
            return Err(format!("索引数 {} 不是 3 的倍数", self.indices.len()));
        }
        if !self.uvs.is_empty() && self.uvs.len() != n {
            return Err(format!("uvs 数量 {} 与顶点数 {n} 不符", self.uvs.len()));
        }
        if !self.colors.is_empty() && self.colors.len() != n {
            return Err(format!(
                "colors 数量 {} 与顶点数 {n} 不符",
                self.colors.len()
            ));
        }
        if let Some(&bad) = self.indices.iter().find(|&&i| i as usize >= n) {
            return Err(format!("索引 {bad} 越界（顶点数 {n}）"));
        }
        let finite = self
            .positions
            .iter()
            .flatten()
            .chain(self.uvs.iter().flatten())
            .chain(self.colors.iter().flatten())
            .all(|v| v.is_finite());
        if !finite {
            return Err("网格含非有限数".into());
        }
        Ok(())
    }
}

/// 背面剔除。正面为屏幕上逆时针（经过 `transform` 之后）；负缩放会翻转绕序，按“里朝外”处理，不自动纠正。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CullMode {
    /// 双面。
    #[default]
    None,
    /// 剔除背面（只看得到正面），对应 Minecraft 物品渲染。
    Back,
    /// 剔除正面。
    Front,
}

/// GPU 深度偏置（wgpu `DepthBiasState`），负值靠近相机。深度格式为 Depth32Float，
/// 常量单位约为“该三角形最大深度处的一个浮点 ULP”，非常小；贴地层次主要靠几何抬升，偏置只解决同面闪烁。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DepthBias {
    pub constant: i32,
    pub slope_scale: f32,
}

impl DepthBias {
    pub const NONE: DepthBias = DepthBias {
        constant: 0,
        slope_scale: 0.0,
    };

    pub fn new(constant: i32, slope_scale: f32) -> Self {
        Self {
            constant,
            slope_scale,
        }
    }
}

/// 着色方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Shading {
    /// 与旧网格相同：方向光 + 环境光的平面着色（法线由屏幕导数求得，朝向相机）。
    #[default]
    Lit,
    /// 不受光照，颜色 = 纹理 × 顶点色 × 实例色。贴花、拖尾使用。
    Unlit,
    /// 展示实体两盏方向光，天空/方块光由实例色提供。
    Entity,
    /// 仅用贴图的透明区裁剪外轮廓，颜色完全来自实例。
    Silhouette,
}

/// 非不透明绘制相对旧帧半透明物体（Alpha 网格 / 方块、Alpha 粒子）的先后。不透明材质忽略此项。
///
/// 一帧内的半透明部分依次为：`BeforeTransparent` → `Interleaved` 与旧帧 Alpha 内容的合并序列 →
/// 旧帧加色内容 → `AfterTransparent` → 屏幕叠层。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DrawPhase {
    /// 在旧帧半透明物体之前绘制：适合贴地预警、拖尾等通常位于粒子后方的特效。
    #[default]
    BeforeTransparent,
    /// 在旧帧半透明物体之后绘制：盖在粒子之上。
    AfterTransparent,
    /// 与旧帧 Alpha 内容（Alpha 网格 / 方块、Alpha 粒子）合并为一个从远到近的序列，适合世界中的半透明物体
    /// （物品、模型）。排序键为 `(order, 相机空间深度从远到近, 稳定次序)`：深度取网格包围盒中心（变换后）
    /// 沿相机前向的距离，旧帧内容按其原有深度并视为 `order = 0`，同键时旧帧内容在前、扩展绘制按提交顺序。
    /// 此阶段恒按深度排序（忽略 `sort_by_depth`）。加色材质也按深度插入，旧帧加色内容仍在整个序列之后。
    Interleaved,
}

/// 每次绘制的材质状态。透明度与混合语义：
///
/// | blend | 颜色 | 深度写入（构造函数默认） |
/// |---|---|---|
/// | `Opaque` | alpha < 0.1 的像素丢弃（cutout），其余按不透明写出 | 写 |
/// | `Alpha` | `dst = src·a + dst·(1−a)`；默认 a < 0.002 丢弃 | 不写 |
/// | `Additive` | `dst = dst + src·a`（alpha 当作强度） | 不写 |
///
/// 其中 `src = 纹理 × 顶点色 × 实例色`（RGB 与 A 分别相乘）。雾对 Alpha/Opaque 混向雾色，对 Additive 衰减强度。
/// 输出帧 alpha 恒为 1。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtMaterial {
    pub blend: BlendMode,
    /// Alpha 混合时丢弃低于此值的片元，不写颜色或深度。默认沿用 0.002。
    /// Opaque 仍使用固定的 0.1，Additive 不丢弃。
    pub alpha_cutoff: f32,
    /// 对独立贴图按像素足迹采样透明边缘。图集和普通模型默认关闭。
    pub filter_coverage: bool,
    pub cull: CullMode,
    /// false 时不做深度测试（总是通过）。
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_bias: DepthBias,
    pub shading: Shading,
    /// 0 = 完全受光照，1 = 全亮；仅 `Shading::Lit` 时有意义。
    pub emissive: f32,
    pub phase: DrawPhase,
    /// 同一 `order` 内是否按网格包围盒中心从远到近排序（只在本阶段的扩展绘制之间）。
    /// 同组内先画不排序的（按提交顺序），再画排序的。要与旧帧半透明内容一起按深度排序，用 [`DrawPhase::Interleaved`]。
    pub sort_by_depth: bool,
}

impl Default for ExtMaterial {
    fn default() -> Self {
        Self::opaque()
    }
}

impl ExtMaterial {
    /// 不透明 cutout，写深度，受光照，双面。
    pub fn opaque() -> Self {
        Self {
            blend: BlendMode::Opaque,
            alpha_cutoff: 0.002,
            filter_coverage: false,
            cull: CullMode::None,
            depth_test: true,
            depth_write: true,
            depth_bias: DepthBias::NONE,
            shading: Shading::Lit,
            emissive: 0.0,
            phase: DrawPhase::BeforeTransparent,
            sort_by_depth: false,
        }
    }

    /// alpha 混合，不写深度，不受光照，双面。
    pub fn alpha() -> Self {
        Self {
            blend: BlendMode::Alpha,
            depth_write: false,
            shading: Shading::Unlit,
            ..Self::opaque()
        }
    }

    /// 加色混合，不写深度，不受光照，双面。
    pub fn additive() -> Self {
        Self {
            blend: BlendMode::Additive,
            ..Self::alpha()
        }
    }

    pub fn with_coverage_filter(mut self) -> Self {
        self.filter_coverage = true;
        self
    }

    pub fn with_alpha_cutoff(mut self, cutoff: f32) -> Self {
        self.alpha_cutoff = cutoff;
        self
    }
    pub fn with_cull(mut self, cull: CullMode) -> Self {
        self.cull = cull;
        self
    }
    pub fn with_depth_bias(mut self, constant: i32, slope_scale: f32) -> Self {
        self.depth_bias = DepthBias::new(constant, slope_scale);
        self
    }
    pub fn with_depth(mut self, test: bool, write: bool) -> Self {
        self.depth_test = test;
        self.depth_write = write;
        self
    }
    pub fn with_shading(mut self, shading: Shading) -> Self {
        self.shading = shading;
        self
    }
    pub fn with_emissive(mut self, emissive: f32) -> Self {
        self.emissive = emissive;
        self
    }
    pub fn with_phase(mut self, phase: DrawPhase) -> Self {
        self.phase = phase;
        self
    }
    pub fn sorted_by_depth(mut self, on: bool) -> Self {
        self.sort_by_depth = on;
        self
    }
}

/// 一次扩展绘制：网格 + 变换 + 实例色 + 纹理 + 材质。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtDraw {
    pub mesh: ExtMeshId,
    pub transform: Mat4,
    /// 乘到纹理和顶点色上的 RGBA。
    pub color: [f32; 4],
    /// `None` 为纯白纹理。
    pub texture: Option<TextureId>,
    pub material: ExtMaterial,
    /// 绘制顺序：同一阶段内小的先画，相同时按提交顺序（稳定排序）。
    pub order: i32,
}

impl ExtDraw {
    pub fn new(mesh: ExtMeshId, transform: Mat4, material: ExtMaterial) -> Self {
        Self {
            mesh,
            transform,
            color: [1.0; 4],
            texture: None,
            material,
            order: 0,
        }
    }
    pub fn with_color(mut self, color: [f32; 4]) -> Self {
        self.color = color;
        self
    }
    pub fn with_texture(mut self, texture: TextureId) -> Self {
        self.texture = Some(texture);
        self
    }
    pub fn with_order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }
}

/// 屏幕暗角。`d = |n| / √2`（n 为 [-1,1]² 归一化屏幕坐标），
/// `a = intensity × smoothstep((d − radius) / softness)`；`softness = 0` 时为硬边。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vignette {
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
    pub softness: f32,
}

impl Default for Vignette {
    fn default() -> Self {
        Self {
            color: [0.0; 3],
            intensity: 0.0,
            radius: 0.55,
            softness: 0.4,
        }
    }
}

/// 全屏叠层，只作用于这一次渲染调用（即当前观察者），不会残留到下一帧。
/// 合成顺序：先暗角 `rgb = mix(rgb, vignette.color, a)`，再闪白 `rgb = mix(rgb, flash.rgb, flash.a)`。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScreenOverlay {
    /// 直通 alpha 的闪白颜色；`flash[3] = 0` 表示无闪白。
    pub flash: [f32; 4],
    pub vignette: Vignette,
}

impl ScreenOverlay {
    pub const NONE: ScreenOverlay = ScreenOverlay {
        flash: [0.0; 4],
        vignette: Vignette {
            color: [0.0; 3],
            intensity: 0.0,
            radius: 0.55,
            softness: 0.4,
        },
    };

    /// 无闪白、无暗角。此时不发出任何叠层绘制，输出与不带叠层逐字节一致。
    pub fn is_identity(&self) -> bool {
        self.flash[3] <= 0.0 && self.vignette.intensity <= 0.0
    }

    /// 暗角在归一化屏幕坐标 (nx, ny) 处的不透明度，CPU 参考实现。
    pub fn vignette_alpha(&self, nx: f32, ny: f32) -> f32 {
        let v = &self.vignette;
        let intensity = v.intensity.clamp(0.0, 1.0);
        if intensity <= 0.0 {
            return 0.0;
        }
        let d = (nx * nx + ny * ny).sqrt() / std::f32::consts::SQRT_2;
        let t = if v.softness > 0.0 {
            ((d - v.radius) / v.softness).clamp(0.0, 1.0)
        } else if d >= v.radius {
            1.0
        } else {
            0.0
        };
        intensity * t * t * (3.0 - 2.0 * t)
    }

    /// CPU 参考：把叠层应用到一个 0..1 的 RGB 上。
    pub fn apply(&self, rgb: [f32; 3], nx: f32, ny: f32) -> [f32; 3] {
        let va = self.vignette_alpha(nx, ny);
        let fa = self.flash[3].clamp(0.0, 1.0);
        let mut out = rgb;
        for (k, c) in out.iter_mut().enumerate() {
            *c = *c * (1.0 - va) + self.vignette.color[k] * va;
            *c = *c * (1.0 - fa) + self.flash[k] * fa;
        }
        out
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let v = &self.vignette;
        let finite = self
            .flash
            .iter()
            .chain(&v.color)
            .chain(&[v.intensity, v.radius, v.softness])
            .all(|x| x.is_finite());
        if !finite {
            return Err("叠层含非有限数".into());
        }
        if v.softness < 0.0 {
            return Err(format!("vignette.softness 不能为负，当前 {}", v.softness));
        }
        Ok(())
    }
}

/// 与旧 [`crate::Frame`] 同时绘制的扩展内容。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtFrame {
    pub draws: Vec<ExtDraw>,
    pub overlay: ScreenOverlay,
}

impl ExtFrame {
    pub fn new() -> Self {
        Self::default()
    }

    /// 清空绘制并重置叠层，保留容量。
    pub fn clear(&mut self) {
        self.draws.clear();
        self.overlay = ScreenOverlay::NONE;
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty() && self.overlay.is_identity()
    }
}

/// 最近一次渲染的扩展绘制统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExtStats {
    /// 提交的扩展绘制数。
    pub draws: u32,
    /// 合批后实际发出的扩展 draw call 数（不含叠层）。
    pub draw_calls: u32,
    pub triangles: u64,
    /// 是否绘制了叠层。
    pub overlay: bool,
}

/// 渲染器当前持有的 GPU 资源，用于检查清理与缓冲复用。计数包含内置白纹理与内置立方体。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResourceStats {
    pub textures: u32,
    pub meshes: u32,
    pub ext_meshes: u32,
    /// 扩展网格顶点 + 索引缓冲的总容量（字节）。
    pub ext_mesh_bytes: u64,
    /// 已缓存的扩展管线数（每种 blend/剔除/深度/偏置组合一条）。
    pub ext_pipelines: u32,
    /// 扩展路径累计创建的 GPU 缓冲数（网格扩容与实例缓冲扩容），预热后应不再增长。
    pub ext_buffer_allocations: u64,
}
