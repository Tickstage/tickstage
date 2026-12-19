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

pub const TICKS_PER_SECOND: f64 = 20.0;
