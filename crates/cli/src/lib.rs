//! studio-cli：`./tickstage`（兼容旧名 `./studio`）出片入口的库部分。
//!
//! - [`adapter`]：**统一的 scene → frame 入口**（[`adapter::SceneFrames`]）与扩展层接口
//!   [`adapter::FrameLayer`]，下一批模型 / 物品特效接线只需挂层。
//! - [`layers`]：通用场景分层 `x-layers`（model / item-fx / spatial-fx / choreography 轨道），见 docs/scene-layers.md。
//! - [`input`]：场景 JSON / TS 脚本 / SDK 作品 id → 经 core 校验的 [`input::Prepared`]。
//! - [`work`]：PNG、MP4、条带、作品目录与 report.json。
//! - [`portable`]：便携重放包（作品目录内 `portable/` 与 `./studio portable`），带依赖的场景脱离本机路径重放。
//! - [`timespec`]、[`imaging`]、[`diag`]：时间表达式、图像小工具、诊断与退出码。

// Failure 携带完整诊断，只在出错路径构造，体积不影响热路径。
#![allow(clippy::result_large_err)]

pub mod adapter;
pub mod diag;
pub mod imaging;
pub mod input;
pub mod layers;
mod lighting;
pub mod portable;
pub mod timespec;
pub mod work;
