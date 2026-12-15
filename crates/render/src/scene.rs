//! 每帧场景描述。纯数据，可以每帧重建，也可以复用后只改字段。
//!
//! 约定：右手系，Y 向上，1 单位 = 1 方块（= bbmodel 的 16 像素）；颜色分量 0..1，
//! 直接按 sRGB 编码值写入输出（不做线性/伽马转换），`[1,0,0,1]` 在输出中就是 (255,0,0)。

use crate::math::{self, Mat4, Vec3};

/// 渲染器内纹理句柄。由 [`crate::Renderer::create_texture`] 返回。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub(crate) u32);

/// 渲染器内网格句柄。由 [`crate::Renderer::create_mesh`] 返回。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(pub(crate) u32);

impl TextureId {
    pub fn raw(self) -> u32 {
        self.0
    }
}
impl MeshId {
    pub fn raw(self) -> u32 {
        self.0
    }
}

/// 透视相机。`fov_y_deg` 为垂直视场角（度），宽高比取渲染尺寸。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    pub target: Vec3,
    /// 参考上方向，默认 +Y。与视线平行时自动换用其他方向。
    pub up: Vec3,
    pub fov_y_deg: f32,
    pub near: f32,
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: [0.0, 2.0, 8.0],
            target: [0.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            fov_y_deg: 60.0,
            near: 0.05,
            far: 256.0,
        }
    }
}

impl Camera {
    pub fn look_at(position: Vec3, target: Vec3, fov_y_deg: f32) -> Self {
        Self {
            position,
            target,
            fov_y_deg,
            ..Default::default()
        }
    }

    /// 绕 `target` 旋转的相机。`yaw_deg=0` 时位于目标 +Z 方向，`pitch_deg>0` 从上往下看。
    pub fn orbit(
        target: Vec3,
        distance: f32,
        yaw_deg: f32,
        pitch_deg: f32,
        fov_y_deg: f32,
    ) -> Self {
        let (sy, cy) = yaw_deg.to_radians().sin_cos();
        let (sp, cp) = pitch_deg.to_radians().sin_cos();
        let offset = [distance * cp * sy, distance * sp, distance * cp * cy];
        Self::look_at(math::add(target, offset), target, fov_y_deg)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let finite = self
            .position
            .iter()
            .chain(&self.target)
            .chain(&self.up)
            .all(|v| v.is_finite());
        if !finite {
            return Err("相机含非有限数".into());
        }
        if !(self.fov_y_deg > 0.0 && self.fov_y_deg < 180.0) {
            return Err(format!(
                "fov_y_deg 必须在 (0, 180) 内，当前 {}",
                self.fov_y_deg
            ));
        }
        if !(self.near > 0.0 && self.far > self.near && self.far.is_finite()) {
            return Err(format!(
                "需要 0 < near < far，当前 near={} far={}",
                self.near, self.far
            ));
        }
        if math::length(math::sub(self.target, self.position)) < 1e-6 {
            return Err("相机 position 与 target 重合".into());
        }
        Ok(())
    }

    /// 返回 (right, up, forward) 正交基。
    pub(crate) fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let f = math::normalize(math::sub(self.target, self.position));
        let mut up = math::normalize(self.up);
        if math::length(math::cross(f, up)) < 1e-4 {
            up = if f[1].abs() > 0.9 {
                [0.0, 0.0, -f[1].signum()]
            } else {
                [0.0, 1.0, 0.0]
            };
        }
        let r = math::normalize(math::cross(f, up));
        let u = math::cross(r, f);
        (r, u, f)
    }
}

/// 方向光 + 环境光。`direction` 指向光源（例如 `[0,1,0]` 表示正上方的太阳）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub direction: Vec3,
    pub color: [f32; 3],
    pub ambient: [f32; 3],
}

impl Default for Light {
    /// 斜上方太阳，顶面最亮、东/南侧面次之、背光面为环境光，近似 MC 的方块面明暗。
    fn default() -> Self {
        Self {
            direction: [0.35, 1.0, 0.55],
            color: [0.55, 0.55, 0.55],
            ambient: [0.5, 0.5, 0.5],
        }
    }
}

/// 线性距离雾：`start` 前无雾，`end` 后完全为 `color`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    pub color: [f32; 3],
    pub start: f32,
    pub end: f32,
}

/// 天空、雾和光照。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Environment {
    pub sky_zenith: [f32; 3],
    pub sky_horizon: [f32; 3],
    /// 地平线以下的天空颜色。
    pub sky_ground: [f32; 3],
    pub light: Light,
    pub fog: Option<Fog>,
    /// 天空中方形太阳的角大小（度），0 表示不画。位置取 `light.direction`。
    pub sun_size_deg: f32,
    pub sun_color: [f32; 3],
}

impl Default for Environment {
    fn default() -> Self {
        let horizon = [0.72, 0.82, 1.0];
        Self {
            sky_zenith: [0.36, 0.55, 0.95],
            sky_horizon: horizon,
            sky_ground: [0.45, 0.52, 0.65],
            light: Light::default(),
            fog: Some(Fog {
                color: horizon,
                start: 48.0,
                end: 128.0,
            }),
            sun_size_deg: 0.0,
            sun_color: [1.0, 0.95, 0.75],
        }
    }
}

/// 混合方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub enum BlendMode {
    /// 不透明，alpha < 0.1 的纹素被裁掉（MC cutout），写深度。
    #[default]
    Opaque,
    /// 半透明 alpha 混合，从后往前排序，不写深度。
    Alpha,
    /// 加色混合（发光），不写深度。
    Additive,
}

/// 归一化纹理坐标矩形，原点在纹理左上角。`u1 < u0` 或 `v1 < v0` 表示翻转。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvRect {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
}

impl Default for UvRect {
    fn default() -> Self {
        Self::FULL
    }
}

impl UvRect {
    pub const FULL: UvRect = UvRect {
        u0: 0.0,
        v0: 0.0,
        u1: 1.0,
        v1: 1.0,
    };

    pub fn new(u0: f32, v0: f32, u1: f32, v1: f32) -> Self {
        Self { u0, v0, u1, v1 }
    }

    /// 由像素坐标（左上 x,y 与宽高）构造，适合图集/bbmodel 的 uv。
    pub fn from_pixels(x: f32, y: f32, w: f32, h: f32, tex_w: u32, tex_h: u32) -> Self {
        Self::from_pixel_corners(x, y, x + w, y + h, tex_w, tex_h)
    }

    /// 由两个像素角点构造（bbmodel `uv: [x0, y0, x1, y1]` 直接可用）。
    pub fn from_pixel_corners(x0: f32, y0: f32, x1: f32, y1: f32, tex_w: u32, tex_h: u32) -> Self {
        let (w, h) = (tex_w.max(1) as f32, tex_h.max(1) as f32);
        Self {
            u0: x0 / w,
            v0: y0 / h,
            u1: x1 / w,
            v1: y1 / h,
        }
    }

    pub(crate) fn to_array(self) -> [f32; 4] {
        [self.u0, self.v0, self.u1, self.v1]
    }
}

/// 立方体面方向，顺序与 bbmodel `faces` 一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaceDir {
    /// -Z
    North = 0,
    /// +X
    East = 1,
    /// +Z
    South = 2,
    /// -X
    West = 3,
    /// +Y
    Up = 4,
    /// -Y
    Down = 5,
}

impl FaceDir {
    pub const ALL: [FaceDir; 6] = [
        Self::North,
        Self::East,
        Self::South,
        Self::West,
        Self::Up,
        Self::Down,
    ];
}

/// 单个立方体面的贴图。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub uv: UvRect,
    /// 纹理在面上顺时针旋转角度，取 0/90/180/270，其他值四舍五入到最近的 90°。
    pub rotation_deg: i32,
    pub visible: bool,
}

impl Default for Face {
    fn default() -> Self {
        Self {
            uv: UvRect::FULL,
            rotation_deg: 0,
            visible: true,
        }
    }
}

impl Face {
    pub fn new(uv: UvRect) -> Self {
        Self {
            uv,
            ..Default::default()
        }
    }
    pub const HIDDEN: Face = Face {
        uv: UvRect::FULL,
        rotation_deg: 0,
        visible: false,
    };
}

/// 轴对齐长方体（在 `transform` 之前的局部空间里由 `from`/`to` 定义），可整体旋转/缩放/平移。
/// 对应 bbmodel 的 cube 元素；尺寸可为 0（平面）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cube {
    pub surface: crate::Surface,
    /// 每面按两个切向轴的低高端排列，四个角各占两位。
    pub occlusion: [u8; 6],
    pub from: Vec3,
    pub to: Vec3,
    /// 局部到世界的变换。
    pub transform: Mat4,
    /// 乘到纹理颜色上的 RGBA。
    pub color: [f32; 4],
    /// `None` 时使用纯白纹理。
    pub texture: Option<TextureId>,
    /// 按 [`FaceDir`] 顺序：north, east, south, west, up, down。
    pub faces: [Face; 6],
    pub blend: BlendMode,
    /// 0 = 完全受光照，1 = 全亮（不受明暗影响，仍受雾影响）。
    pub emissive: f32,
}

impl Cube {
    pub fn new(from: Vec3, to: Vec3) -> Self {
        Self {
            surface: crate::Surface::Model,
            occlusion: [0; 6],
            from,
            to,
            transform: Mat4::IDENTITY,
            color: [1.0; 4],
            texture: None,
            faces: [Face::default(); 6],
            blend: BlendMode::Opaque,
            emissive: 0.0,
        }
    }

    pub fn with_surface(mut self, surface: crate::Surface) -> Self {
        self.surface = surface;
        self
    }

    /// 占据 `[x,x+1]×[y,y+1]×[z,z+1]` 的整格方块。
    pub fn block(pos: [i32; 3]) -> Self {
        let p = [pos[0] as f32, pos[1] as f32, pos[2] as f32];
        Self::new(p, math::add(p, [1.0; 3]))
    }

    /// 以 `center` 为中心、边长为 `size` 的方块。
    pub fn centered(center: Vec3, size: Vec3) -> Self {
        let h = math::scale3(size, 0.5);
        Self::new(math::sub(center, h), math::add(center, h))
    }

    pub fn with_color(mut self, color: [f32; 4]) -> Self {
        self.color = color;
        self
    }
    pub fn with_texture(mut self, texture: TextureId) -> Self {
        self.texture = Some(texture);
        self
    }
    /// 所有面使用同一个 uv 矩形。
    pub fn with_uv_all(mut self, uv: UvRect) -> Self {
        for f in &mut self.faces {
            f.uv = uv;
        }
        self
    }
    pub fn with_face(mut self, dir: FaceDir, face: Face) -> Self {
        self.faces[dir as usize] = face;
        self
    }
    /// 顶面、底面、四个侧面分别指定 uv（类似 MC 草方块）。
    pub fn with_uv_top_bottom_side(mut self, top: UvRect, bottom: UvRect, side: UvRect) -> Self {
        for (i, f) in self.faces.iter_mut().enumerate() {
            f.uv = match i {
                4 => top,
                5 => bottom,
                _ => side,
            };
        }
        self
    }
    pub fn with_transform(mut self, transform: Mat4) -> Self {
        self.transform = transform;
        self
    }
    /// 在现有变换之后（世界空间）追加变换。
    pub fn then(mut self, m: Mat4) -> Self {
        self.transform = m * self.transform;
        self
    }
    /// 绕世界空间 `pivot` 按 `Mat4::rotation_euler_zyx` 欧拉角（度）旋转。
    pub fn rotated(self, pivot: Vec3, euler_deg: Vec3) -> Self {
        self.then(Mat4::around_pivot(
            pivot,
            Mat4::rotation_euler_zyx(euler_deg),
        ))
    }
    pub fn with_blend(mut self, blend: BlendMode) -> Self {
        self.blend = blend;
        self
    }
    pub fn with_emissive(mut self, emissive: f32) -> Self {
        self.emissive = emissive;
        self
    }

    pub(crate) fn center_world(&self) -> Vec3 {
        let c = math::scale3(math::add(self.from, self.to), 0.5);
        self.transform.transform_point(c)
    }
}

/// 自定义网格数据。`uvs` 为归一化纹理坐标（左上原点），与 `positions` 一一对应。
/// 法线由片元导数计算（平面着色），因此无需提供，任何缩放/零厚度都正确。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    pub positions: Vec<Vec3>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// 网格实例。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshInstance {
    pub mesh: MeshId,
    pub transform: Mat4,
    pub color: [f32; 4],
    pub texture: Option<TextureId>,
    pub blend: BlendMode,
    pub emissive: f32,
}

impl MeshInstance {
    pub fn new(mesh: MeshId, transform: Mat4) -> Self {
        Self {
            mesh,
            transform,
            color: [1.0; 4],
            texture: None,
            blend: BlendMode::Opaque,
            emissive: 0.0,
        }
    }
}

/// 粒子混合方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub enum ParticleBlend {
    /// 对贴图与顶点色相乘后的 alpha 使用 0.1 阈值。
    TranslucentCutout,
    #[default]
    Alpha,
    Additive,
}

/// 始终朝向相机的方形粒子（billboard）。粒子不受方向光影响，但受雾影响。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    pub position: Vec3,
    /// 世界空间边长（方块单位）。
    pub size: f32,
    pub color: [f32; 4],
    /// 屏幕内滚转角（度）。
    pub rotation_deg: f32,
    pub texture: Option<TextureId>,
    pub uv: UvRect,
    pub blend: ParticleBlend,
}

impl Default for Particle {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            size: 0.1,
            color: [1.0; 4],
            rotation_deg: 0.0,
            texture: None,
            uv: UvRect::FULL,
            blend: ParticleBlend::Alpha,
        }
    }
}

impl Particle {
    pub fn new(position: Vec3, size: f32, color: [f32; 4]) -> Self {
        Self {
            position,
            size,
            color,
            ..Default::default()
        }
    }
}

/// 一帧的完整描述。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    pub atmosphere: Option<crate::Atmosphere>,
    pub camera: Camera,
    pub environment: Environment,
    pub cubes: Vec<Cube>,
    pub meshes: Vec<MeshInstance>,
    pub particles: Vec<Particle>,
}

impl Frame {
    pub fn new(camera: Camera) -> Self {
        Self {
            camera,
            ..Default::default()
        }
    }

    /// 清空几何体但保留容量，便于逐帧复用。
    pub fn clear_geometry(&mut self) {
        self.cubes.clear();
        self.meshes.clear();
        self.particles.clear();
    }
}
