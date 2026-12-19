
use crate::math::{Mat4, Vec3};
use crate::scene::{BlendMode, MeshData, TextureId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExtMeshId(pub(crate) u32);

impl ExtMeshId {
    pub fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtMeshData {
    pub positions: Vec<Vec3>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl ExtMeshData {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_mesh(mesh: &MeshData) -> Self {
        Self {
            positions: mesh.positions.clone(),
            uvs: mesh.uvs.clone(),
            colors: Vec::new(),
            indices: mesh.indices.clone(),
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CullMode {
    #[default]
    None,
    Back,
    Front,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Shading {
    #[default]
    Lit,
    Unlit,
    Entity,
    Silhouette,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DrawPhase {
    #[default]
    BeforeTransparent,
    AfterTransparent,
    Interleaved,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtMaterial {
    pub blend: BlendMode,
    pub alpha_cutoff: f32,
    pub filter_coverage: bool,
    pub cull: CullMode,
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_bias: DepthBias,
    pub shading: Shading,
    pub emissive: f32,
    pub phase: DrawPhase,
    pub sort_by_depth: bool,
}

impl Default for ExtMaterial {
    fn default() -> Self {
        Self::opaque()
    }
}

impl ExtMaterial {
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

    pub fn alpha() -> Self {
        Self {
            blend: BlendMode::Alpha,
            depth_write: false,
            shading: Shading::Unlit,
            ..Self::opaque()
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtDraw {
    pub mesh: ExtMeshId,
    pub transform: Mat4,
    pub color: [f32; 4],
    pub texture: Option<TextureId>,
    pub material: ExtMaterial,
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

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScreenOverlay {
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

    pub fn is_identity(&self) -> bool {
        self.flash[3] <= 0.0 && self.vignette.intensity <= 0.0
    }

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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtFrame {
    pub draws: Vec<ExtDraw>,
    pub overlay: ScreenOverlay,
}

impl ExtFrame {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.draws.clear();
        self.overlay = ScreenOverlay::NONE;
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty() && self.overlay.is_identity()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExtStats {
    pub draws: u32,
    pub draw_calls: u32,
    pub triangles: u64,
    pub overlay: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResourceStats {
    pub textures: u32,
    pub meshes: u32,
    pub ext_meshes: u32,
    pub ext_mesh_bytes: u64,
    pub ext_pipelines: u32,
    pub ext_buffer_allocations: u64,
}
