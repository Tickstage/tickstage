//! studio-model：Blockbench `.bbmodel` 读取、关键帧姿态采样与渲染中立的几何输出。
//!
//! - [`Model::from_bbmodel_str`]：读取模型，问题记录在 [`Model::diagnostics`]，不 panic。
//! - [`Playback`] + [`Model::sample`]：按 tick（20/s，可为小数）纯函数采样姿态，可随机访问。
//! - [`Pose::geometry`]：世界空间三角形批次（位置/法线/UV/颜色 + 材质键）与挂点位置。
//! - 材质动画：`color` / `opacity`（以 1 为原值的乘数）与 `uv_offset`（贴图 UV 空间）通道，
//!   兼容读取 `ember_*` 旧名；可用 [`Model::apply_material_tracks_str`] 从独立 sidecar 覆盖（见 [`sidecar`]）。
//! - [`prism_ward`]：五片晶体护盾样例的事件导演（展开、跟随、受击、消散、清场）。
//!
//! 约定：Y 向上，1 格 = 16 像素，输出颜色 0..1（sRGB 编码值）。详见 `docs/model.md`。

pub mod anim;
pub mod diag;
pub mod geometry;
pub mod light;
pub mod math;
pub mod model;
pub mod molang;
pub mod pose;
pub mod prism_ward;
pub mod sidecar;
pub mod texture;

pub use anim::{Animation, ChannelKind, EffectEvent, Interp, LoopMode};
pub use diag::{Diagnostic, LoadError, Severity};
pub use geometry::{DrawBatch, FrameGeometry, MaterialKey, Vertex};
pub use math::{Mat4, Vec3};
pub use model::{Bone, Element, Locator, LocatorKind, Model, Shape};
pub use pose::{Layer, LocatorPose, Playback, Pose, PIXELS_PER_BLOCK, TICKS_PER_SECOND};
pub use texture::{Blend, FrameSample, RenderMode, Texture};
