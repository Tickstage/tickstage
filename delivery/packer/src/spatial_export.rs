//! Deterministic dust approximation of the evaluated mesh, including the
//! parent's ground, observer filtering, motion, cancellation and layer clock.
use crate::{
    capability::Occurrence,
    itemfx_export::LayerExport,
    jsonv::Issues,
    source::{LayerSrc, ParticleSrc, Pattern, SampledLayer, Source, MAX_LOCAL},
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};
use studio_spatial_fx::{CameraEffectKind, FxScene, FxTimeline, Ground, MeshLayer, Vec3, ViewContext};

struct Projection<'a>(&'a SampledLayer, Option<f64>);
impl Ground for Projection<'_> {
    fn height_at(&self, x: f64, z: f64) -> Option<f64> {
        let [dx, dy, dz] = self.0.timing.4;
        let (x, z) = (x + dx, z + dz);
        let top = self
            .0
            .columns
            .iter()
            .filter(|c| x >= c[0] && z >= c[1] && x < c[2] && z < c[3])
            .fold(self.0.ground_y, |h, c| h.max(c[4]));
        Some(top - dy)
    }
    fn column_size(&self) -> Option<f64> {
        self.1
    }
}

// An emitter per sample lane, not per vertex or per tick. Split long runs to
// refresh the approximated colour and opacity and bound motion key counts.
#[derive(Default)]
pub(crate) struct Lane {
    motion: Vec<(u32, [f64; 3])>,
    rgba: [f64; 4],
}
impl Lane {
    pub(crate) fn push(&mut self, tick: u32, point: [f64; 3], color: [f64; 4]) {
        self.motion.push((tick, point));
        for (sum, c) in self.rgba.iter_mut().zip(color) {
            *sum += c;
        }
    }
    pub(crate) fn finish(self, src: &mut Source, p: &str) {
        let [r, g, b, a] = self.rgba.map(|v| (v / self.motion.len() as f64).clamp(0.0, 1.0));
        src.particles.push(ParticleSrc {
            pattern: Pattern::Point,
            start: self.motion[0].0,
            end: self.motion.last().unwrap().0 + 1,
            every: 1,
            entity: None,
            offset: [0.0; 3],
            motion: self.motion,
            radius: 0.0,
            points: 1,
            axis: [0.0, 1.0, 0.0],
            spin: 0.0,
            phase: 0.0,
            particle: "minecraft:dust".into(),
            color: Some([r, g, b]),
            to_color: None,
            size: Some(0.2 + 0.65 * a),
            count: 1,
            spread: [0.0; 3],
            speed: 0.0,
            force: false,
            pointer: p.into(),
        });
    }
}

pub(crate) fn export(
    src: &mut Source,
    l: &LayerSrc,
    s: &SampledLayer,
    occs: &mut Vec<Occurrence>,
    iss: &mut Issues,
) -> Result<LayerExport, String> {
    let text = fs::read_to_string(src.dir.join(&s.file)).map_err(|e| e.to_string())?;
    let scene = FxScene::from_json(&text).map_err(|e| e.to_string())?;
    let timeline = FxTimeline::from_scene(&scene).map_err(|e| e.to_string())?;
    let observer = s
        .viewer
        .as_deref()
        .or_else(|| scene.observers.first().map(|o| o.id.as_str()))
        .unwrap_or("viewer");
    if !scene.observers.is_empty() && !scene.observers.iter().any(|o| o.id == observer) {
        return Err(format!("unknown observer {observer}"));
    }
    let offset = s.timing.4;
    let eye = Vec3::from_array([0, 1, 2].map(|i| s.eye[i] - offset[i]));
    let view = ViewContext {
        observer_id: observer,
        eye: Some(eye),
    };
    let grid = offset[0].fract() == 0.0
        && offset[2].fract() == 0.0
        && s.columns.iter().all(|c| c[..4].iter().all(|v| v.fract().abs() < 1e-9));
    let ground = Projection(s, grid.then_some(1.0));
    let p = format!("{}/scene", l.pointer);
    for (i, c) in scene.camera_effects.iter().enumerate() {
        let feature = match c.effect {
            CameraEffectKind::Flash { .. } | CameraEffectKind::Vignette { .. } => "post_effects",
            _ => "camera.control",
        };
        occs.push(Occurrence::new(feature, format!("{p}/cameraEffects/{i}")));
    }
    let mut tracks = BTreeMap::new();
    for (i, d) in scene.decals.iter().enumerate() {
        tracks.insert(
            d.id.as_str(),
            (format!("{p}/decals/{i}"), "spatial_fx.decal", &d.visible_to),
        );
    }
    for (i, r) in scene.ribbons.iter().enumerate() {
        tracks.insert(
            r.id.as_str(),
            (format!("{p}/ribbons/{i}"), "spatial_fx.ribbon", &r.visible_to),
        );
    }
    let mut lanes = BTreeMap::new();
    let mut emitted = BTreeMap::<String, usize>::new();
    let mut diagnostics = BTreeSet::new();
    let mut total = 0;
    for tick in 0..src.duration {
        let Some(t) = s.local_tick(tick as f64) else { continue };
        let frame = timeline.evaluate(t, &view, &ground);
        for d in frame.diagnostics {
            if diagnostics.insert((d.source_id.clone(), d.code)) {
                iss.warn(
                    "spatial_fx.diagnostic",
                    p.clone(),
                    format!("{}: {}", d.source_id, d.message),
                );
            }
        }
        let mut per_source = BTreeMap::new();
        for mesh in frame.meshes {
            let n = mesh.indices.len() / 3;
            let samples = n.min(if mesh.layer == MeshLayer::Ribbon { 16 } else { 8 });
            for lane in 0..samples {
                let i = (2 * lane + 1) * n / (2 * samples);
                let mut at = [0.0; 3];
                let mut color = [0.0; 4];
                for &index in &mesh.indices[i * 3..i * 3 + 3] {
                    let v = &mesh.vertices[index as usize];
                    for (c, x) in at.iter_mut().zip(v.position) {
                        *c += x as f64 / 3.0;
                    }
                    for (c, x) in color.iter_mut().zip(v.color) {
                        *c += x as f64 / 3.0;
                    }
                }
                if color[3] <= 0.0 {
                    continue;
                }
                let point = [0, 1, 2].map(|j| mesh.origin[j] + at[j] + offset[j]);
                if point.iter().any(|v| !v.is_finite() || v.abs() > MAX_LOCAL) {
                    return Err(format!("{} exceeds the playback offset range", mesh.source_id));
                }
                let next = per_source
                    .entry((mesh.source_id.clone(), mesh.layer as u8))
                    .or_insert(0usize);
                let id = (mesh.source_id.clone(), mesh.layer as u8, *next);
                *next += 1;
                let run = lanes.entry(id).or_insert_with(Lane::default);
                if run.motion.len() >= 32 || run.motion.last().is_some_and(|(t, _)| *t + 1 != tick) {
                    std::mem::take(run).finish(src, &p);
                }
                run.push(tick, point, color);
                *emitted.entry(mesh.source_id.clone()).or_default() += 1;
                total += 1;
                if total > crate::playback::MAX_OPS {
                    return Err("spatial particle budget exceeded".into());
                }
            }
        }
    }
    for lane in lanes.into_values() {
        lane.finish(src, &p);
    }
    for (id, (path, feature, visible)) in tracks {
        if visible.is_some() {
            occs.push(Occurrence::new("spatial_fx.visibility", &path));
        }
        if !emitted.contains_key(id) {
            occs.push(Occurrence::new("spatial_fx.unsampled", path));
        } else {
            occs.push(Occurrence::new(feature, path));
        }
    }
    Ok(LayerExport {
        layer: l.index,
        files: Default::default(),
        infos: vec![],
        entities: vec![],
        stats: json!({"observer":observer,"dustOps":total,"samplesByTrack":emitted,"diagnostics":diagnostics}),
    })
}
