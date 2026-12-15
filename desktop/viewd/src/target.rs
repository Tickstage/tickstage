//! Read-only delivery viewer. Private input paths arrive on stdin only. The Go
//! owner removes the entire scratch directory as soon as load() returns. From
//! then on the timeline, decoded sprites and meshes live in this process.
#![allow(dead_code, unused_imports)]
include!(concat!(env!("OUT_DIR"), "/target_renderer.rs"));

use std::{fs, time::Instant};

pub struct Target {
    rev: u64,
    lib: fx::AssetLibrary,
    timeline: fx::Timeline,
    sim: ParticleSim,
    sprites: ParticleSprites,
    light: LightTable,
    backdrop: Backdrop,
    cache: GpuCache,
    camera: gpu::Camera,
    duration: f64,
}

fn clean_file(dir: &Path, rel: &Value) -> Option<()> {
    let name = rel.as_str()?;
    if name.contains(['\\', ':']) || name.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return None;
    }
    let path = dir.join(name).canonicalize().ok()?;
    (path.starts_with(dir) && path.is_file()).then_some(())
}

// Preflight the manifest's read paths before handing it to the shared verifier.
fn check_paths(dir: &Path) -> Option<()> {
    clean_file(dir, &json!("manifest.json"))?;
    let manifest: Value =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).ok()?).ok()?;
    clean_file(dir, &manifest["resourcePack"]["path"])?;
    for effect in manifest["effects"].as_array()? {
        clean_file(dir, &effect["playback"]["path"])?;
        if !effect["preview"].is_null() {
            clean_file(dir, &effect["preview"]["path"])?;
        }
    }
    Some(())
}

fn pose(c: gpu::Camera) -> Value {
    json!({"eye": c.position, "target": c.target, "fov": c.fov_y_deg})
}

impl Target {
    pub fn load(req: &Value) -> Result<(Self, Value), &'static str> {
        let dir = Path::new(req["path"].as_str().ok_or("bundle")?)
            .canonicalize()
            .map_err(|_| "bundle")?;
        check_paths(&dir).ok_or("bundle")?;
        let scratch = Path::new(req["scratch"].as_str().ok_or("scratch")?);
        if !scratch.is_absolute() || scratch.read_dir().map_err(|_| "scratch")?.next().is_some() {
            return Err("scratch");
        }
        let ob = fidelity::open_bundle(&dir, scratch).map_err(|_| "bundle")?;
        let requested = req["effect"].as_str().unwrap_or_default();
        let eff = ob
            .effects
            .iter()
            .find(|e| requested.is_empty() || e.id == requested)
            .ok_or("effect")?;
        let zip = req["assetsZip"].as_str().map(Path::new);
        let overlay = fidelity::vanilla_overlay_with(
            &ob.pack_dir,
            &ob.verify_summary,
            &fidelity::OverlayOptions {
                client_jar: zip,
                geometry_fallback: true,
            },
        )
        .map_err(|_| "assets")?;
        let layers = fidelity::layers_from_playback(&eff.fxp, AnchorOpts { yaw: 0. });
        let mut lib = fx::AssetLibrary::open_with_fallback(&ob.pack_dir, overlay.clone())
            .map_err(|_| "bundle")?;
        let spec = serde_json::from_value(layers.timeline).map_err(|_| "bundle")?;
        let timeline = fx::Timeline::compile(&spec, &mut lib).map_err(|_| "bundle")?;
        let sim = ParticleSim::with_options(
            &layers.particles,
            &SimOptions {
                ground: Some(0.),
                seed: 0,
            },
        );
        let sprites = ParticleSprites::load_for_pack(Some(&ob.pack_dir), &overlay, &sim.kinds)
            .map_err(|_| "assets")?;
        let time = req["timeOfDay"].as_u64().filter(|v| *v < 24000).map_or(LightEnv::NIGHT_TICKS, |v| v as u32);
        let gamma = req["gamma"].as_f64().unwrap_or(0.5).clamp(0.,1.) as f32;
        let light_env = LightEnv::overworld(time, gamma);
        let backdrop = Backdrop::load(&ob.pack_dir, &overlay, light_env, true, req["stage"] == "flat").map_err(|_| "assets")?;
        let (eye, target) = auto_camera(&timeline, &lib, 70., (1280, 720));
        let mut camera = gpu::Camera::look_at(eye, target, 70.);
        camera.far = 200.;
        let rev = req["id"].as_u64().unwrap_or_default();
        let duration = f64::from(layers.duration).max(sim.end_tick()).ceil();
        let head = json!({
            "ok": true, "rev": rev, "sceneId": eff.id, "durationTicks": duration as u64,
            "effectTicks": layers.duration, "effects": ob.effects.iter().map(|e| &e.id).collect::<Vec<_>>(),
            "usesResources": overlay.records().iter().any(|r| r["source"] == fidelity::SOURCE_CLIENT_JAR),
            "sceneCamera": pose(camera),
            "partial": lib.has_errors() || timeline.diagnostics().iter().any(|d| d.severity==fx::Severity::Error)
        });
        // The viewer sends only sanitized metadata and raw frames to its owner.
        Ok((
            Self {
                rev,
                lib,
                timeline,
                sim,
                sprites,
                backdrop,
                light: light_env.table(),
                cache: GpuCache::default(),
                camera,
                duration,
            },
            head,
        ))
    }

    pub fn release(&mut self, r: &mut gpu::Renderer) {
        self.cache.clear(r);
    }

    pub fn frame(
        &mut self,
        r: &mut gpu::Renderer,
        req: &Value,
    ) -> gpu::Result<(Value, Option<Vec<u8>>)> {
        let t0 = Instant::now();
        let w = req["width"].as_u64().unwrap_or(960).clamp(16, 4096) as u32;
        let h = req["height"].as_u64().unwrap_or(540).clamp(16, 4096) as u32;
        r.resize(w, h)?;
        let tick = req["tick"]
            .as_f64()
            .unwrap_or_default()
            .clamp(0., self.duration);
        let mut camera = self.camera;
        if w < h {
            // auto_camera fits the limiting viewport dimension. Portrait
            // windows need more distance to keep the same horizontal bounds.
            for axis in 0..3 {
                camera.position[axis] = camera.target[axis]
                    + (camera.position[axis] - camera.target[axis]) * h as f32 / w as f32;
            }
        }
        let cam = &req["camera"];
        if let (Some(eye), Some(target)) = (super::vec3(&cam["eye"]), super::vec3(&cam["target"])) {
            camera = gpu::Camera::look_at(eye, target, cam["fov"].as_f64().unwrap_or(70.) as f32);
            camera.far = 200.;
        }
        let scene = Scene {
            lib: &self.lib,
            tl: &self.timeline,
            sim: &self.sim,
            sprites: &self.sprites,
            camera,
            backdrop: Some(&self.backdrop),
            light: self.light,
            cull: true,
            layer: Layer::All,
        };
        let result = render_at(r, &mut self.cache, &scene, Some(tick));
        let (img, stats) = result?;
        Ok((
            json!({
                "ok": true, "rev": self.rev, "tick": tick, "width": w, "height": h,
                "bytes": img.data.len(), "particles": stats.particles,
                "sceneCamera": pose(self.camera), "camera": pose(camera),
                "ms": t0.elapsed().as_secs_f64() * 1000.
            }),
            Some(img.data),
        ))
    }
}
