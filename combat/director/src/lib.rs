//! studio-director：中立战斗回放（`studio.replay` v1）→ 自动导演、可自由换机位的多角色 3D 战斗视频。
//!
//! 分层（每层只读上一层）：
//! - [`replay`]：解析/规范化/插值/技能实例配对（无渲染依赖，不做战斗决策）；
//! - [`visual`]：可替换的可视绑定（演员外观、动作映射、技能 → 视觉基元）；
//! - [`stage`]：独立舞台（方块高度图 + 装饰），同时服务渲染、贴花投影、镜头遮挡；
//! - [`rig`] / [`fx`]：通用骨架与事件驱动的视觉基元；
//! - [`actors`]：`archetype: "model"` 演员——载入 bbmodel（+材质 sidecar），按绑定映射动作/阶段/事件，locator 挂点；
//! - [`camera`] / [`shot`]：自动导演分镜、手动机位、时间映射（慢放、时间片）；
//! - [`scene`] / [`session`]：组装 studio-render 帧、HUD、出片与可追溯报告。
//!
//! [`fixture`] 是**导演夹具**（手写测试轨迹，非 AI 战斗），渲染路径不依赖它。

pub mod actors;
pub mod camera;
pub mod diag;
pub mod fixture;
pub mod fx;
pub mod geom;
pub mod hud;
mod hud_font;
mod paper_scene;
mod paper_plate;
mod paper_fx;
pub mod math;
pub mod replay;
pub mod rig;
pub mod scene;
pub mod session;
pub mod shot;
pub mod stage;
pub mod visual;

pub use studio_render as render;

use std::path::Path;

/// 从文件载入三件套（回放、绑定、舞台）并预处理。
pub fn prepare(replay: &Path, visuals: &Path, stage: &Path) -> Result<scene::Prepared, String> {
    let ix = replay::load_file(replay)?;
    let vis_src = std::fs::read_to_string(visuals).map_err(|e| format!("读取 {}：{e}", visuals.display()))?;
    let vis = visual::load_str(&vis_src)?;
    let st = stage::load_file(stage)?;
    let dir = visuals.parent().map(Path::to_path_buf).unwrap_or_default();
    let prepared = scene::Prepared::new(ix, vis, dir, st);
    // 请求了同步模式时，损坏的包不能悄悄改画影视回退姿态。
    if let Some(error) = prepared.diags.0.iter().find(|d| d.level == diag::Level::Error && d.code.starts_with("paper.")) {
        return Err(format!("{} @ {}：{}", error.code, error.path, error.message));
    }
    Ok(prepared)
}
