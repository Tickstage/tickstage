//! 交付中立层的粒子事件。仿真和自有贴图与目标预览共用，GPU 句柄只归本层所有。
use super::vparticles::{self, ParticleSim, SimOptions};
use super::{report_base, Common, Ctx, Fields};
use crate::adapter::FrameLayer;
use crate::lighting::{self, Columns};
use serde_json::{json, Value};
use std::collections::HashMap;
use studio_core::{Frame as CoreFrame, Scene};
use studio_model::light::LightTable;
use studio_render::{Frame, Image, Particle, ParticleBlend, Renderer, TextureId};

struct Layer {
    config: Common,
    sim: ParticleSim,
    light: LightTable,
    columns: Columns,
    sprites: HashMap<String, Vec<Image>>,
    textures: HashMap<(u16, u32), TextureId>,
    pending: Vec<vparticles::Quad>,
    packaged: usize,
}

pub(super) fn build(ctx: &mut Ctx, c: &Common, f: &Fields) -> Option<Box<dyn FrameLayer>> {
    f.deny_unknown(ctx, &["events", "seed", "pack"]);
    let rel = f.str(ctx, "events", true)?;
    let (_, bytes) = ctx.file(c, "events", &rel)?;
    let doc: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let mut sprites = HashMap::new();
    let finite = |v: &Value| v.as_f64().is_some_and(|n| (n as f32).is_finite());
    let vec3 = |v: &Value| {
        v.as_array()
            .is_some_and(|a| a.len() == 3 && a.iter().all(finite))
    };
    let events = doc["events"].as_array().filter(|events| {
        doc["format"] == "studio-fx-vanilla-particles"
            && doc["formatVersion"] == 1
            && events.iter().all(|e| {
                e["particle"].as_str().is_some_and(|s| {
                    let kind = s.strip_prefix("minecraft:").unwrap_or(s);
                    !kind.contains(':')
                        && !sprites
                            .entry(kind.to_owned())
                            .or_insert_with(|| vparticles::original_sprites(kind))
                            .is_empty()
                }) && e["tick"].as_f64().is_some_and(|t| t >= 0.)
                    && vec3(&e["position"])
                    && e.get("count")
                        .is_none_or(|n| n.as_u64().is_some_and(|v| v <= 4096))
                    && ["color", "toColor", "spread"]
                        .iter()
                        .all(|k| e.get(k).is_none_or(vec3))
                    && ["size", "speed"]
                        .iter()
                        .all(|k| e.get(k).is_none_or(finite))
            })
            && events
                .iter()
                .map(|e| e["count"].as_u64().unwrap_or(1).clamp(1, 4096))
                .sum::<u64>()
                <= 200_000
    });
    let Some(events) = events else {
        ctx.error(
            "layer_resource_invalid",
            &f.at("events"),
            "需要受支持的 studio-fx-vanilla-particles v1 事件文件，最多 200000 粒",
        );
        return None;
    };
    let mut packaged = 0;
    if let Some(rel) = f.str(ctx, "pack", false) {
        let root = ctx.dir(c, "pack", &rel)?;
        for (kind, frames) in &mut sprites {
            match vparticles::pack_sprites(Some(&root), kind, |_| Ok(None)) {
                Ok(seq) if !seq.is_empty() => {
                    *frames = seq;
                    packaged += 1;
                }
                Ok(_) => {}
                Err(e) => {
                    ctx.error("layer_resource_invalid", &f.at("pack"), e);
                    return None;
                }
            }
        }
    }
    let seed = match f.map.get("seed") {
        None => 0,
        Some(v) => match v.as_u64() {
            Some(n) => n,
            None => {
                ctx.error("layer_bad_value", &f.at("seed"), "需要非负整数");
                return None;
            }
        },
    };
    let env = &ctx.scene.environment;
    let ground =
        (env.ground_half_extent != Some(0.)).then_some((env.ground_y - c.offset[1]) / c.scale);
    let sim = ParticleSim::with_options(events, &SimOptions { seed, ground });
    Some(Box::new(Layer {
        config: c.clone(),
        sim,
        light: lighting::sun(ctx.scene).table(),
        columns: Columns::new(ctx.scene),
        sprites,
        packaged,
        textures: HashMap::new(),
        pending: Vec::new(),
    }))
}

impl FrameLayer for Layer {
    fn particles_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        &self.config.id
    }

    fn contribute(&mut self, _: &Scene, frame: &CoreFrame, _: &mut Frame) -> Result<(), String> {
        self.pending.clear();
        if let Some(t) = self.config.local_tick(frame.tick) {
            let world = self.config.matrix();
            self.pending = self.sim.render_in_world(
                t,
                &self.light,
                |p| {
                    let l = self.columns.at(world.transform_point(p));
                    (l.block, l.sky)
                },
                |k| self.sprites.get(k).map_or(0, |frames| frames.len() as u32),
            );
        }
        Ok(())
    }

    fn upload(&mut self, r: &mut Renderer, out: &mut Frame) -> Result<(), String> {
        let world = self.config.matrix();
        for q in &self.pending {
            let mut p = Particle::new(
                world.transform_point(q.position),
                q.size * self.config.scale as f32,
                q.color,
            );
            p.blend = ParticleBlend::TranslucentCutout;
            if let Some(index) = q.sprite_index {
                let key = (q.kind, index);
                let id = match self.textures.get(&key) {
                    Some(id) => *id,
                    None => {
                        let img = &self.sprites[&self.sim.kinds[q.kind as usize]][index as usize];
                        let id = r
                            .create_texture_from_image(img)
                            .map_err(|e| e.to_string())?;
                        self.textures.insert(key, id);
                        id
                    }
                };
                p.texture = Some(id);
            }
            out.particles.push(p);
        }
        Ok(())
    }

    fn release(&mut self, r: &mut Renderer) {
        for (_, id) in self.textures.drain() {
            let _ = r.remove_texture(id);
        }
    }

    fn report(&self) -> Value {
        report_base(
            &self.config,
            &["交付事件采样，作者粒子序列优先，地面平面碰撞"],
            &[],
            json!({"tracks":self.sim.tracks.len(),"packagedKinds":self.packaged,"builtinKinds":self.sprites.len()-self.packaged}),
        )
    }
}
