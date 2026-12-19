
use std::path::Path;

use studio_item_fx::frame::{EntityFrame, FrameData, TickTime, WorldTriangle};
use studio_item_fx::model::DisplayContext;
use studio_item_fx::raster::{self, PreviewCamera};
use studio_item_fx::timeline::{item_layers, Brightness};
use studio_item_fx::{AssetLibrary, Severity, Transformation};
use studio_model::{Mat4, Playback};

use crate::compile::RigPlan;

pub fn to_fx(m: &Mat4) -> studio_item_fx::Mat4 {
    studio_item_fx::Mat4::from_cols(m.cols)
}

pub fn open(dir: &Path) -> Result<AssetLibrary, String> {
    AssetLibrary::open(dir).map_err(|d| format!("{d:?}"))
}

pub fn validate(lib: &mut AssetLibrary, plan: &RigPlan) -> (Vec<String>, Vec<String>) {
    let mut missing = Vec::new();
    for p in &plan.parts {
        let item = lib.item(&p.item);
        if item.missing || item.layers.iter().any(|l| l.model.missing) {
            missing.push(p.item.clone());
        }
    }
    let diags = lib
        .diagnostics()
        .iter()
        .filter(|d| d.severity != Severity::Info)
        .map(|d| format!("{:?}[{:?}] {}: {}", d.severity, d.code, d.subject, d.message))
        .collect();
    (missing, diags)
}

pub fn frame(lib: &mut AssetLibrary, plan: &RigPlan, pb: &Playback, tick: f64, at: [f32; 3]) -> FrameData {
    let mats = plan.matrices(pb, tick);
    let mut entities = Vec::new();
    for (p, m) in plan.parts.iter().zip(&mats) {
        let item = lib.item(&p.item);
        let world = studio_item_fx::Mat4::translation(at) * to_fx(m);
        let layers = item_layers(&item, DisplayContext::None, world, Brightness { block: 15, sky: 15 }, 1.0, TickTime::from_ticks(0.0), lib);
        entities.push(EntityFrame {
            id: p.name.clone(),
            item_model: p.item.clone(),
            item_display: DisplayContext::None,
            position: at,
            yaw: 0.0,
            pitch: 0.0,
            transformation: Transformation::IDENTITY,
            entity_matrix: world,
            block_light: 15,
            sky_light: 15,
            age: tick,
            layers,
        });
    }
    FrameData { time: TickTime::from_ticks(tick), seconds: tick / 20.0, entities }
}

pub fn triangles(lib: &mut AssetLibrary, plan: &RigPlan, pb: &Playback, tick: f64) -> Vec<WorldTriangle> {
    frame(lib, plan, pb, tick, [0.0; 3]).world_triangles()
}

pub fn render(lib: &AssetLibrary, frame: &FrameData, center: [f32; 3], extent: f32, w: u32, h: u32) -> Vec<u8> {
    let d = extent * 2.4 + 1.5;
    let cam = PreviewCamera {
        eye: [center[0] + d * 0.62, center[1] + d * 0.38, center[2] + d * 0.78],
        target: center,
        fov_y_deg: 40.0,
        width: w,
        height: h,
    };
    raster::render(frame, lib, &cam)
}

pub fn contact_sheet(images: &[Vec<u8>], w: u32, h: u32, cols: u32) -> (u32, u32, Vec<u8>) {
    raster::contact_sheet(images, w, h, cols, 6)
}
