//! studio-item-fx：非粒子视觉路径。
//!
//! 离线解析 Minecraft Java 1.21.11 资源包（`items/*.json` → `models/*.json` → `textures/*.png`），
//! 按 ItemDisplay 时间线在每个 tick 切换真正的 `item_model`（形状、位置、材质、UV 都可变），
//! 输出可直接交给 wgpu 的逐帧三角网格 / 纹理帧 / 变换数据。规范见 `docs/item-fx.md`。
//!
//! ```no_run
//! use studio_item_fx::{AssetLibrary, Timeline, TickTime};
//! let mut lib = AssetLibrary::open("examples/item-fx/crystal_ripple_pack").unwrap();
//! let spec = Timeline::load_spec("examples/item-fx/crystal_ripple.timeline.json").unwrap();
//! let tl = Timeline::compile(&spec, &mut lib).unwrap();
//! let frame = tl.sample(&lib, TickTime::from_frame(7, 60, 1));
//! for e in &frame.entities {
//!     for layer in &e.layers {
//!         for d in &layer.draws {
//!             let mesh = layer.batch(d); // positions/uvs/indices，模型空间
//!             let _ = (layer.model_to_world, mesh, d.texture, d.texture_frame, d.material);
//!         }
//!     }
//! }
//! ```

pub mod bake;
pub mod demo;
pub mod diag;
pub mod frame;
pub mod library;
pub mod math;
pub mod model;
pub mod pack;
pub mod raster;
pub mod texture;
pub mod timeline;
pub mod transform;

pub use bake::{BakedModel, Material, MeshBatch};
pub use diag::{DiagCode, Diagnostic, ResourceLocation, Severity};
pub use frame::{DrawCall, EntityFrame, FrameData, LayerFrame, TickTime, WorldTriangle, TICKS_PER_SECOND};
pub use library::{AssetLibrary, ItemLayer, ResolvedItem};
pub use math::{Mat4, Quat};
pub use model::{DisplayContext, ItemTransform};
pub use texture::{AlphaKind, TextureAsset, TextureFrame, TextureId};
pub use timeline::{Brightness, Timeline, TimelineSpec};
pub use transform::Transformation;
