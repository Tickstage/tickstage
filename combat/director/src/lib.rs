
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
mod terrain_assets;
pub mod visual;

pub use studio_render as render;

use std::path::Path;

pub fn prepare(replay: &Path, visuals: &Path, stage: &Path) -> Result<scene::Prepared, String> {
    let ix = replay::load_file(replay)?;
    let vis_src = std::fs::read_to_string(visuals).map_err(|e| format!("读取 {}：{e}", visuals.display()))?;
    let vis = visual::load_str(&vis_src)?;
    let st = stage::load_file(stage)?;
    let dir = visuals.parent().map(Path::to_path_buf).unwrap_or_default();
    let prepared = scene::Prepared::new(ix, vis, dir, st);
    if let Some(error) = prepared.diags.0.iter().find(|d| d.level == diag::Level::Error && d.code.starts_with("paper.")) {
        return Err(format!("{} @ {}：{}", error.code, error.path, error.message));
    }
    Ok(prepared)
}
