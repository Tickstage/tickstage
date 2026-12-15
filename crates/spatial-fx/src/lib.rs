//! # studio-spatial-fx
//!
//! 不依赖粒子的空间技能视觉：地表投影预警贴花、连续 Ribbon 拖尾、观察者专属镜头效果。
//!
//! 全部输出都是 `(配置, 输入, 时间 t)` 的纯函数：
//! - 贴花与拖尾输出中立的三角网格（[`mesh::FxMesh`]），渲染端直接上传；
//! - 镜头输出相机偏移（[`camera::CameraSample`]）与屏幕叠层（[`camera::OverlaySample`]）。
//!
//! 约定：Y 向上、单位为格；颜色 0..1（sRGB + 直通 alpha）；时间单位 tick（20/s），可为小数。
//! 本 crate 不包含任何粒子类型：所有形状都是连续三角面。
//!
//! 详见 `studio/docs/spatial-fx.md`。
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod camera;
pub mod decal;
pub mod error;
pub mod ground;
pub mod math;
pub mod mesh;
pub mod preview;
pub mod ribbon;
pub mod timeline;

pub use camera::{
    apply_camera, CameraEffectConfig, CameraEffectKind, CameraLimits, CameraPose, CameraSample,
    OverlaySample,
};
pub use decal::{
    build_decal_meshes, decal_events, decal_state, DecalConfig, DecalPhase, DecalShape, DecalState,
};
pub use error::{FxError, FxErrorCode, FxResult};
pub use ground::{ColumnGround, FlatGround, FnGround, Ground, GroundConfig, PlaneGround};
pub use math::Vec3;
pub use mesh::{BlendMode, FxMesh, MeshLayer, RenderHints, Vertex};
pub use ribbon::{
    build_ribbon_mesh, AnchorPair, AnchorSource, KeyTrack, OrbitSource, RibbonConfig,
};
pub use timeline::{
    FxBudget, FxDiagnostic, FxEvent, FxEventKind, FxFrame, FxScene, FxTimeline, ObserverConfig,
    ViewContext, FORMAT, FORMAT_VERSION,
};

pub(crate) use timeline::validate_id;

/// 逻辑帧率。
pub const TICKS_PER_SECOND: f64 = 20.0;
