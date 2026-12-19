
use std::fmt;

use serde_json::Value;
use studio_core::{Frame as CoreFrame, FrameClock, Issue, IssueCode, Scene, SimError, Simulation};
use studio_render::{
    Camera, Cube, Environment, ExtFrame, ExtMaterial, Fog, Frame as RenderFrame, Image, Light,
    Mat4, MeshInstance, Particle, ParticleBlend, RenderError, Renderer, ScreenOverlay,
};

use crate::diag::Notice;

pub const EXT_FRAME_UNRENDERED: &str = "ext_frame_unrendered";

pub const GROUND_SINK: f32 = 0.01;
const MIN_FAR: f32 = 256.0;
const MAX_FAR: f32 = 4096.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdaptOptions {
    pub particles: bool,
    pub particle_blend: ParticleBlend,
}

impl Default for AdaptOptions {
    fn default() -> Self {
        Self {
            particles: true,
            particle_blend: ParticleBlend::Alpha,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameInfo {
    pub tick: f64,
    pub state_tick: u32,
    pub particles: usize,
    pub displays: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AdaptError {
    Sim(SimError),
    Layer {
        layer: String,
        message: String,
    },
    Render(String),
}

impl fmt::Display for AdaptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sim(e) => write!(f, "{e}"),
            Self::Layer { layer, message } => write!(f, "layer {layer}: {message}"),
            Self::Render(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AdaptError {}

impl AdaptError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Sim(_) => "simulation_error",
            Self::Layer { message, .. } if message.starts_with(EXT_FRAME_UNRENDERED) => {
                EXT_FRAME_UNRENDERED
            }
            Self::Layer { .. } => "layer_error",
            Self::Render(_) => "render_error",
        }
    }
}

impl From<SimError> for AdaptError {
    fn from(e: SimError) -> Self {
        Self::Sim(e)
    }
}

pub trait FrameLayer {
    fn name(&self) -> &str;
    fn claims(&self) -> Vec<String> {
        Vec::new()
    }
    fn prepare(&mut self, _renderer: &mut Renderer) -> Result<(), String> {
        Ok(())
    }
    fn particles_only(&self) -> bool {
        false
    }
    fn contribute(
        &mut self,
        scene: &Scene,
        frame: &CoreFrame,
        out: &mut RenderFrame,
    ) -> Result<(), String>;
    fn upload(&mut self, _renderer: &mut Renderer, _out: &mut RenderFrame) -> Result<(), String> {
        Ok(())
    }
    fn upload_ext(
        &mut self,
        renderer: &mut Renderer,
        out: &mut RenderFrame,
        _ext: &mut ExtFrame,
    ) -> Result<(), String> {
        self.upload(renderer, out)
    }
    fn ext_materials(&self) -> Vec<ExtMaterial> {
        Vec::new()
    }
    fn screen_overlays(&self) -> usize {
        0
    }
    fn release(&mut self, _renderer: &mut Renderer) {}
    fn notices(&self) -> Vec<Notice> {
        Vec::new()
    }
    fn report(&self) -> Value {
        Value::Null
    }
}

pub struct SceneFrames {
    sim: Simulation,
    opts: AdaptOptions,
    environment: Environment,
    atmosphere: studio_render::Atmosphere,
    extent: Option<f32>,
    surface: studio_render::Surface,
    blocks: Vec<Cube>,
    ground: [f32; 4],
    ground_y: f32,
    far: f32,
    layers: Vec<Box<dyn FrameLayer>>,
    overlays: Vec<MeshInstance>,
    ext: ExtFrame,
    overlay_notices: Vec<Notice>,
}

fn rgb(c: [f64; 3]) -> [f32; 3] {
    c.map(|v| v.clamp(0.0, 1.0) as f32)
}

fn atmosphere_for(scene: &Scene) -> studio_render::Atmosphere {
    let sun = crate::lighting::sun(scene);
    let day = if scene.environment.time_of_day.is_some() {
        sun.daylight()
    } else {
        (scene.environment.sky[1] as f32 * 1.8).clamp(0., 1.)
    };
    let mut sky =
        studio_render::Atmosphere::new(day, scene.environment.ground_y as f32, sun.time_of_day);
    if scene.environment.clouds == Some(false) {
        sky.cloud_y = None;
    }
    sky
}


pub fn environment_for(scene: &Scene, far: f32) -> Environment {
    let sky = rgb(scene.environment.sky);
    if scene.environment.time_of_day.is_some() {
        let mut env =
            atmosphere_for(scene).environment(crate::lighting::sun(scene).lightmap(0, 15));
        env.sky_zenith = sky;
        return env;
    }
    let horizon = sky.map(|c| c + (1.0 - c) * 0.15);
    Environment {
        sky_zenith: sky,
        sky_horizon: horizon,
        sky_ground: horizon,
        light: Light::default(),
        fog: Some(Fog {
            color: horizon,
            start: far * 0.55,
            end: far * 0.95,
        }),
        sun_size_deg: 0.0,
        sun_color: [1.0; 3],
    }
}

fn far_plane(scene: &Scene) -> f32 {
    let mut eyes = vec![scene.camera.pose.eye];
    eyes.extend(scene.camera.keyframes.iter().map(|k| k.value.eye));
    let mut points = Vec::new();
    for b in &scene.blocks {
        let h = b.size * 0.5;
        points.push(b.position + h);
        points.push(b.position - h);
    }
    for d in &scene.displays {
        points.extend(d.keyframes.iter().map(|k| k.value.translation));
    }
    points.extend(scene.emitters.iter().map(|e| e.position));
    let reach = eyes
        .iter()
        .flat_map(|e| points.iter().map(move |p| (*p - *e).length()))
        .fold(0.0f64, f64::max) as f32;
    (reach * 1.5 + 32.0).clamp(MIN_FAR, MAX_FAR)
}

impl SceneFrames {
    pub fn new(scene: Scene, opts: AdaptOptions) -> Self {
        let far = far_plane(&scene);
        let environment = environment_for(&scene, far);
        let columns = crate::lighting::Columns::new(&scene);
        let table = crate::lighting::sun(&scene).table();
        let open = table.get(0, 15);
        let blocks = scene
            .blocks
            .iter()
            .map(|b| {
                let mut c = rgb(b.color);
                let mut cube = Cube::centered(b.position.to_f32(), b.size.to_f32())
                    .with_surface(studio_render::Surface::Stone);
                let mut pos = b.position.to_f32();
                pos[1] = cube.to[1] + 0.01;
                let levels = columns.at(pos);
                let lm = table.get(levels.block.max(b.light_emission.unwrap_or(0)), levels.sky);
                for k in 0..3 {
                    c[k] *= lm[k] / open[k];
                }
                cube.bake_occlusion(|p| columns.solid(p));
                cube.with_color([c[0], c[1], c[2], 1.])
            })
            .collect();
        let g = rgb(scene.environment.ground);
        Self {
            ground: [g[0], g[1], g[2], 1.0],
            ground_y: scene.environment.ground_y as f32,
            extent: scene.environment.ground_half_extent.map(|x| x as f32),
            surface: match scene.environment.ground_material.as_deref() {
                Some("stone_bricks") => studio_render::Surface::StoneBricks,
                Some("solid") => studio_render::Surface::Model,
                Some("stone") => studio_render::Surface::Stone,
                _ => studio_render::Surface::Bricks,
            },
            atmosphere: atmosphere_for(&scene),
            sim: Simulation::new(scene),
            opts,
            environment,
            blocks,
            far,
            layers: Vec::new(),
            overlays: Vec::new(),
            ext: ExtFrame::new(),
            overlay_notices: Vec::new(),
        }
    }

    pub fn add_layer(&mut self, layer: Box<dyn FrameLayer>) {
        self.layers.push(layer);
    }

    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    pub fn layer_notices(&self) -> Vec<Notice> {
        let mut out: Vec<Notice> = self.layers.iter().flat_map(|l| l.notices()).collect();
        out.extend(self.overlay_notices.iter().cloned());
        out
    }

    pub fn layer_reports(&self) -> Vec<Value> {
        self.layers.iter().map(|l| l.report()).collect()
    }

    pub fn backdrop_cubes(&self) -> usize {
        usize::from(self.extent != Some(0.)) + self.blocks.len()
    }

    pub fn upload(
        &mut self,
        renderer: &mut Renderer,
        out: &mut RenderFrame,
    ) -> Result<(), AdaptError> {
        let producers = self.upload_layers(renderer, out)?;
        if producers.is_empty() {
            return Ok(());
        }
        Err(AdaptError::Layer {
            layer: producers.join(", "),
            message: format!(
                "{EXT_FRAME_UNRENDERED}: 本帧有 {} 个扩展绘制{}，旧的 SceneFrames::upload + Renderer::render(out) 只画旧帧、会丢掉它们。\
                 迁移：改用 SceneFrames::draw(renderer, out, img)，或 SceneFrames::upload_ext(renderer, out) 后调用 \
                 renderer.render_ext_into(out, frames.ext(), img)",
                self.ext.draws.len(),
                if self.ext.overlay.is_identity() {
                    ""
                } else {
                    "与屏幕叠层"
                },
            ),
        })
    }

    pub fn upload_ext(
        &mut self,
        renderer: &mut Renderer,
        out: &mut RenderFrame,
    ) -> Result<&ExtFrame, AdaptError> {
        self.upload_layers(renderer, out)?;
        Ok(&self.ext)
    }

    fn upload_layers(
        &mut self,
        renderer: &mut Renderer,
        out: &mut RenderFrame,
    ) -> Result<Vec<String>, AdaptError> {
        self.overlays.clear();
        self.ext.clear();
        let mut layer_ov = ExtFrame::new();
        let mut contributors: Vec<String> = Vec::new();
        let mut producers: Vec<String> = Vec::new();
        for l in &mut self.layers {
            if !self.opts.particles && l.particles_only() {
                continue;
            }
            layer_ov.draws.clear();
            layer_ov.overlay = ScreenOverlay::NONE;
            std::mem::swap(&mut layer_ov.draws, &mut self.ext.draws);
            let before = layer_ov.draws.len();
            let r = l.upload_ext(renderer, out, &mut layer_ov);
            let drew = layer_ov.draws.len() > before;
            std::mem::swap(&mut layer_ov.draws, &mut self.ext.draws);
            if let Err(message) = r {
                self.ext.clear();
                return Err(AdaptError::Layer {
                    layer: l.name().to_string(),
                    message,
                });
            }
            if drew || !layer_ov.overlay.is_identity() {
                producers.push(l.name().to_string());
            }
            if !layer_ov.overlay.is_identity() {
                contributors.push(l.name().to_string());
                if let Some(n) =
                    compose_overlay(&mut self.ext.overlay, &layer_ov.overlay, &contributors)
                {
                    if !self.overlay_notices.iter().any(|m| m.code == n.code) {
                        self.overlay_notices.push(n);
                    }
                }
            }
            let k = l.screen_overlays().min(out.meshes.len());
            self.overlays
                .extend_from_slice(&out.meshes[out.meshes.len() - k..]);
        }
        Ok(producers)
    }

    pub fn ext(&self) -> &ExtFrame {
        &self.ext
    }

    pub fn draw(
        &mut self,
        renderer: &mut Renderer,
        out: &mut RenderFrame,
        img: &mut Image,
    ) -> Result<(), AdaptError> {
        self.upload_layers(renderer, out)?;
        renderer
            .render_ext_into(out, &self.ext, img)
            .map_err(|e: RenderError| AdaptError::Render(e.to_string()))
    }

    pub fn screen_overlays(&self) -> &[MeshInstance] {
        &self.overlays
    }

    pub fn screen_overlay(&self) -> ScreenOverlay {
        self.ext.overlay
    }

    pub fn release(&mut self, renderer: &mut Renderer) {
        self.ext.clear();
        self.overlays.clear();
        for l in &mut self.layers {
            l.release(renderer);
        }
    }

    pub fn claims(&self) -> Vec<String> {
        self.layers.iter().flat_map(|l| l.claims()).collect()
    }

    pub fn prepare(&mut self, renderer: &mut Renderer) -> Result<(), AdaptError> {
        let mut materials = Vec::new();
        for l in &mut self.layers {
            l.prepare(renderer).map_err(|message| AdaptError::Layer {
                layer: l.name().to_string(),
                message,
            })?;
            materials.extend(l.ext_materials());
        }
        if !materials.is_empty() {
            renderer
                .prewarm_ext_materials(&materials)
                .map_err(|e: RenderError| AdaptError::Render(e.to_string()))?;
        }
        Ok(())
    }

    pub fn scene(&self) -> &Scene {
        self.sim.scene()
    }

    pub fn options(&self) -> AdaptOptions {
        self.opts
    }

    pub fn far(&self) -> f32 {
        self.far
    }

    pub fn simulation(&mut self) -> &mut Simulation {
        &mut self.sim
    }

    pub fn frame_at(&mut self, tick: f64, out: &mut RenderFrame) -> Result<FrameInfo, AdaptError> {
        let core = self.sim.frame_at(tick)?;
        self.adapt(&core, out)
    }

    pub fn frame_for(
        &mut self,
        clock: &FrameClock,
        index: u32,
        out: &mut RenderFrame,
    ) -> Result<FrameInfo, AdaptError> {
        let core = self.sim.frame_for(clock, index)?;
        self.adapt(&core, out)
    }

    pub fn adapt(
        &mut self,
        core: &CoreFrame,
        out: &mut RenderFrame,
    ) -> Result<FrameInfo, AdaptError> {
        out.clear_geometry();
        self.ext.clear();
        self.overlays.clear();
        let mut camera = Camera::look_at(
            core.camera.eye.to_f32(),
            core.camera.target.to_f32(),
            core.camera.fov as f32,
        );
        camera.near = 0.05;
        camera.far = self.far;
        out.camera = camera;
        out.environment = self.environment;

        out.atmosphere = (self.environment.sky_zenith != [0.; 3]).then_some(self.atmosphere);
        if let Some(r) = self.extent {
            if r > 0. {
                let mut floor = studio_render::masonry(r, self.ground_y, [1.; 3]);
                floor.color = self.ground;
                floor.surface = self.surface;
                out.cubes.push(floor);
            }
        } else {
            let top = self.ground_y - GROUND_SINK;
            let (cx, cz) = (camera.position[0].floor(), camera.position[2].floor());
            let r = self.far.ceil() + 1.;
            out.cubes.push(
                Cube::new([cx - r, top - r.min(64.), cz - r], [cx + r, top, cz + r])
                    .with_surface(self.surface)
                    .with_color(self.ground),
            );
        }
        out.cubes.extend_from_slice(&self.blocks);

        for d in &core.displays {
            let m = d.model;
            let cols = [
                [m[0], m[1], m[2], m[3]],
                [m[4], m[5], m[6], m[7]],
                [m[8], m[9], m[10], m[11]],
                [m[12], m[13], m[14], m[15]],
            ];
            let c = d.color.map(|v| v.clamp(0.0, 1.0));
            out.cubes.push(
                Cube::new([-0.5; 3], [0.5; 3])
                    .with_transform(Mat4::from_cols(cols))
                    .with_color([c[0], c[1], c[2], 1.0]),
            );
        }

        if self.opts.particles {
            out.particles.reserve(core.particles.len());
            for p in &core.particles {
                if p.alpha <= 0.0 || p.size <= 0.0 {
                    continue;
                }
                let c = p.color.map(|v| v.clamp(0.0, 1.0));
                out.particles.push(Particle {
                    blend: self.opts.particle_blend,
                    ..Particle::new(
                        p.position,
                        p.size,
                        [c[0], c[1], c[2], p.alpha.clamp(0.0, 1.0)],
                    )
                });
            }
        }

        let scene = self.sim.scene();
        for l in &mut self.layers {
            if !self.opts.particles && l.particles_only() {
                continue;
            }
            l.contribute(scene, core, out)
                .map_err(|message| AdaptError::Layer {
                    layer: l.name().to_string(),
                    message,
                })?;
        }

        Ok(FrameInfo {
            tick: core.tick,
            state_tick: core.state_tick,
            particles: core.particles.len(),
            displays: core.displays.len(),
        })
    }
}

fn compose_overlay(
    acc: &mut ScreenOverlay,
    next: &ScreenOverlay,
    contributors: &[String],
) -> Option<Notice> {
    if acc.is_identity() {
        *acc = *next;
        return None;
    }
    let (fa, fb) = (acc.flash[3].clamp(0.0, 1.0), next.flash[3].clamp(0.0, 1.0));
    let a = 1.0 - (1.0 - fa) * (1.0 - fb);
    if a > 0.0 {
        for k in 0..3 {
            acc.flash[k] = (acc.flash[k] * fa * (1.0 - fb) + next.flash[k] * fb) / a;
        }
    }
    acc.flash[3] = a;
    let mut lossy = Vec::new();
    if next.vignette.intensity > 0.0 {
        if acc.vignette.intensity > 0.0 {
            lossy.push("多个暗角同时生效，只保留强度最大的一个");
            if next.vignette.intensity > acc.vignette.intensity {
                acc.vignette = next.vignette;
            }
        } else {
            acc.vignette = next.vignette;
        }
        if fa > 0.0 {
            lossy.push("后一层的暗角被合成到前一层的闪白之下");
        }
    }
    (!lossy.is_empty()).then(|| {
        Notice::new(
            "screen_overlay_merged",
            "x-layers",
            format!(
                "同一帧有多层屏幕叠层（{}）：{}。studio-render 每次渲染只有一个 ScreenOverlay",
                contributors.join(", "),
                lossy.join("；")
            ),
        )
    })
}

fn claimed(path: &str, claims: &[String]) -> bool {
    claims.iter().any(|c| {
        path == c
            || path
                .strip_prefix(c.as_str())
                .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('['))
    })
}

fn scan_extensions(v: &Value, path: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                if path.is_empty() && k == "meta" {
                    continue;
                }
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                if k.starts_with("x-") {
                    out.push(p);
                } else {
                    scan_extensions(child, &p, out);
                }
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                scan_extensions(child, &format!("{path}[{i}]"), out);
            }
        }
        _ => {}
    }
}

pub fn coverage(
    raw: &Value,
    core_warnings: &[Issue],
    claims: &[String],
    scene: &Scene,
    opts: &AdaptOptions,
) -> Vec<Notice> {
    let mut out = Vec::new();
    for w in core_warnings {
        if w.code == IssueCode::UnknownField {
            if !claimed(&w.path, claims) {
                out.push(Notice::new(
                    "unrendered_field",
                    &w.path,
                    format!(
                        "studio-core 不识别该字段，本次渲染不包含它（{}）",
                        w.message
                    ),
                ));
            }
        } else {
            out.push(Notice::new(w.code.as_str(), &w.path, w.message.clone()));
        }
    }
    let mut ext = Vec::new();
    scan_extensions(raw, "", &mut ext);
    for p in ext {
        if !claimed(&p, claims) {
            out.push(Notice::new(
                "unrendered_extension",
                &p,
                "x- 扩展字段没有渲染层接入，本次渲染不包含它".to_string(),
            ));
        }
    }
    if !opts.particles && !scene.emitters.is_empty() {
        out.push(Notice::new(
            "particles_disabled",
            "emitters",
            format!(
                "--no-particles：{} 个发射器的粒子未绘制",
                scene.emitters.len()
            ),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_prefix_matching() {
        let c = vec!["models".to_string(), "x-fx".to_string()];
        assert!(claimed("models", &c));
        assert!(claimed("models[3].bones", &c));
        assert!(claimed("x-fx.a", &c));
        assert!(!claimed("modelsX", &c));
        assert!(!claimed("blocks[0].x-fx", &c));
    }

    fn apply(ov: &ScreenOverlay, rgb: [f32; 3]) -> [f32; 3] {
        ov.apply(rgb, 0.0, 0.0)
    }

    #[test]
    fn flashes_compose_exactly() {
        let a = ScreenOverlay {
            flash: [1.0, 0.8, 0.2, 0.5],
            ..ScreenOverlay::NONE
        };
        let b = ScreenOverlay {
            flash: [0.1, 0.3, 1.0, 0.25],
            ..ScreenOverlay::NONE
        };
        let names = vec!["a".to_string(), "b".to_string()];
        let mut acc = ScreenOverlay::NONE;
        assert!(compose_overlay(&mut acc, &a, &names[..1]).is_none());
        assert_eq!(acc, a, "单层原样采用");
        assert!(
            compose_overlay(&mut acc, &b, &names).is_none(),
            "闪白可精确合成"
        );
        for rgb in [[0.0, 0.0, 0.0], [0.3, 0.6, 0.9], [1.0, 1.0, 1.0]] {
            let seq = apply(&b, apply(&a, rgb));
            let one = apply(&acc, rgb);
            for k in 0..3 {
                assert!((seq[k] - one[k]).abs() < 1e-5, "{seq:?} vs {one:?}");
            }
        }
    }

    #[test]
    fn conflicting_vignettes_are_diagnosed() {
        let v = |i: f32, r: f32| ScreenOverlay {
            vignette: studio_render::Vignette {
                color: [0.0; 3],
                intensity: i,
                radius: r,
                softness: 0.3,
            },
            ..ScreenOverlay::NONE
        };
        let names = vec!["sigils".to_string(), "bands".to_string()];
        let mut acc = v(0.4, 0.5);
        let n = compose_overlay(&mut acc, &v(0.7, 0.3), &names).expect("诊断");
        assert_eq!(n.code, "screen_overlay_merged");
        assert!(n.message.contains("sigils, bands"), "{}", n.message);
        assert_eq!(acc.vignette.intensity, 0.7, "保留强度最大的暗角");
        let mut acc = v(0.4, 0.5);
        let f = ScreenOverlay {
            flash: [1.0; 4],
            ..ScreenOverlay::NONE
        };
        assert!(compose_overlay(&mut acc, &f, &names).is_none());
        let mut acc = f;
        assert!(compose_overlay(&mut acc, &v(0.4, 0.5), &names).is_some());
    }

    #[test]
    fn extension_scan_skips_meta() {
        let v: Value = serde_json::json!({
            "meta": {"x-a": 1},
            "x-top": 1,
            "blocks": [{"x-b": 2, "position": [0, 0, 0]}]
        });
        let mut out = Vec::new();
        scan_extensions(&v, "", &mut out);
        out.sort();
        assert_eq!(out, vec!["blocks[0].x-b".to_string(), "x-top".to_string()]);
    }
}
