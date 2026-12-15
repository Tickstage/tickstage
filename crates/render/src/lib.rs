//! studio-render：无窗口、真实 GPU 离屏渲染 Minecraft 风格 3D 特效预览。
//!
//! ```no_run
//! use studio_render::*;
//! let mut r = Renderer::with_size(1280, 720)?;
//! let mut frame = Frame::new(Camera::orbit([0.5, 0.5, 0.5], 5.0, 30.0, 20.0, 60.0));
//! frame.cubes.push(Cube::block([0, 0, 0]).with_color([0.4, 0.8, 0.3, 1.0]));
//! frame.particles.push(Particle::new([0.5, 1.6, 0.5], 0.2, [1.0, 0.6, 0.1, 0.8]));
//! r.render(&frame)?.save_png("out.png")?;
//! # Ok::<(), RenderError>(())
//! ```
//!
//! 约定：右手系、Y 向上、1 单位 = 1 方块；垂直 FOV 用度；颜色分量 0..1（按 sRGB 编码值直接输出）。
//!
//! 扩展绘制（逐顶点颜色/动态网格、剔除、深度偏置、每观察者闪白暗角）见 [`ExtFrame`] 与
//! [`Renderer::render_ext`]，与旧 [`Frame`] 在同一 pass、同一深度缓冲中绘制；详见 `studio/docs/render-fx.md`。

mod error;
mod ext;
mod image;
mod math;
mod renderer;
mod scene;
mod video;
mod world;
pub use world::{dust_sprites, masonry, Atmosphere, Surface};

pub use error::{RenderError, Result};
pub use ext::{
    CullMode, DepthBias, DrawPhase, ExtDraw, ExtFrame, ExtMaterial, ExtMeshData, ExtMeshId,
    ExtStats, ResourceStats, ScreenOverlay, Shading, Vignette,
};
pub use image::Image;
pub use math::{Mat4, Vec3};
pub use renderer::{RenderStats, Renderer, RendererConfig};
pub use scene::{
    BlendMode, Camera, Cube, Environment, Face, FaceDir, Fog, Frame, Light, MeshData, MeshId,
    MeshInstance, Particle, ParticleBlend, TextureId, UvRect,
};
pub use video::{VideoCodec, VideoEncoder, VideoInfo, VideoOptions};

/// 底层 wgpu，便于高级调用方选择后端或读取适配器信息。
pub use wgpu;
