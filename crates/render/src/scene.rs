
use crate::math::{self, Mat4, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub(crate) u32);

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    pub target: Vec3,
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub direction: Vec3,
    pub color: [f32; 3],
    pub ambient: [f32; 3],
}

impl Default for Light {
    fn default() -> Self {
        Self {
            direction: [0.35, 1.0, 0.55],
            color: [0.55, 0.55, 0.55],
            ambient: [0.5, 0.5, 0.5],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    pub color: [f32; 3],
    pub start: f32,
    pub end: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Environment {
    pub sky_zenith: [f32; 3],
    pub sky_horizon: [f32; 3],
    pub sky_ground: [f32; 3],
    pub light: Light,
    pub fog: Option<Fog>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub enum BlendMode {
    #[default]
    Opaque,
    Alpha,
    Additive,
}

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

    pub fn from_pixels(x: f32, y: f32, w: f32, h: f32, tex_w: u32, tex_h: u32) -> Self {
        Self::from_pixel_corners(x, y, x + w, y + h, tex_w, tex_h)
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaceDir {
    North = 0,
    East = 1,
    South = 2,
    West = 3,
    Up = 4,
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub uv: UvRect,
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cube {
    pub surface: crate::Surface,
    pub occlusion: [u8; 6],
    pub from: Vec3,
    pub to: Vec3,
    pub transform: Mat4,
    pub color: [f32; 4],
    pub texture: Option<TextureId>,
    pub faces: [Face; 6],
    pub blend: BlendMode,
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

    pub fn block(pos: [i32; 3]) -> Self {
        let p = [pos[0] as f32, pos[1] as f32, pos[2] as f32];
        Self::new(p, math::add(p, [1.0; 3]))
    }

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
    pub fn then(mut self, m: Mat4) -> Self {
        self.transform = m * self.transform;
        self
    }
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    pub positions: Vec<Vec3>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub enum ParticleBlend {
    TranslucentCutout,
    #[default]
    Alpha,
    Additive,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    pub position: Vec3,
    pub size: f32,
    pub color: [f32; 4],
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

    pub fn clear_geometry(&mut self) {
        self.cubes.clear();
        self.meshes.clear();
        self.particles.clear();
    }
}
