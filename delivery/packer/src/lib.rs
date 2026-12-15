//! studio-delivery：把 studio 特效编译为 Minecraft Java 1.21.11 资源包 + Paper 播放文件。
//! 规范见 `studio/docs/delivery.md`。

pub mod bake;
pub mod bundle;
pub mod capability;
pub mod hash;
pub mod itemfx_export;
pub mod jsonv;
pub mod mclight;
#[cfg(feature = "preview")]
pub mod fidelity;
pub mod pack;
pub mod particles;
pub mod playback;
pub mod png;
pub mod preview;
pub mod scene_import;
#[cfg(feature = "preview")]
pub mod vparticles;
pub mod source;
pub mod zip;
