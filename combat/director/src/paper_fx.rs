use crate::{
    diag::Diags,
    paper_scene::{
        draw_particles,
        vparticles::{pack_sprites, ParticleSim, SimOptions},
    },
    replay::ReplayIndex,
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Weak},
};
use studio_item_fx::{AssetLibrary, TickTime, Timeline};
use studio_model::light::LightEnv;
use studio_render::{ExtFrame, Frame, Mat4, Renderer, TextureId};

#[allow(dead_code)]
#[path = "../../../crates/render/examples/fx_wiring/item.rs"]
mod wiring;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rule {
    effect: String,
    #[serde(default)]
    on: Vec<String>,
    #[serde(default)]
    at: String,
    #[serde(default)]
    y_offset: f32,
    cooldown_ticks: Option<u32>,
    timeout_ticks: Option<u32>,
}

#[derive(Deserialize)]
struct Map {
    format: String,
    version: u32,
    defaults: Option<serde_json::Value>,
    map: HashMap<String, Rule>,
}

struct Asset {
    lib: AssetLibrary,
    timeline: Timeline,
    particles: ParticleSim,
    overrides: HashMap<String, Vec<studio_render::Image>>,
}

impl Asset {
    fn open(root: &Path, id: &str) -> Result<Self, String> {
        if id.is_empty()
            || id == "."
            || id == ".."
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("交付特效 id 无效".into());
        }
        let local = |p: &Path| {
            let dir = root.join(p).canonicalize().map_err(|e| e.to_string())?;
            if !dir.starts_with(root) {
                return Err("交付目录之外的资源".to_owned());
            }
            Ok(dir)
        };
        let dir = Path::new(id);
        let mut lib = AssetLibrary::open(local(Path::new("pack"))?).map_err(|e| e.to_string())?;
        let spec = Timeline::load_spec(local(&dir.join("itemfx.timeline.json"))?)
            .map_err(|e| e.to_string())?;
        let timeline = Timeline::compile(&spec, &mut lib).map_err(|e| format!("{e:?}"))?;
        let data = std::fs::read(local(&dir.join("particles.json"))?).map_err(|e| e.to_string())?;
        let events: serde_json::Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        let packets = events["events"]
            .as_array()
            .filter(|a| {
                events["format"] == "studio-fx-vanilla-particles"
                    && events["formatVersion"] == 1
                    && a.iter()
                        .map(|e| e["count"].as_u64().unwrap_or(1).clamp(1, 4096))
                        .sum::<u64>()
                        <= 200_000
            })
            .ok_or("无效的离线粒子轨")?;
        let particles = ParticleSim::with_options(
            packets,
            &SimOptions {
                seed: 0,
                ground: Some(0.),
            },
        );
        let mut overrides = HashMap::new();
        let pack = local(Path::new("pack"))?;
        for kind in &particles.kinds {
            let images = pack_sprites(Some(&pack), kind, |_| Ok(None))?;
            if !images.is_empty() {
                overrides.insert(kind.clone(), images);
            }
        }
        Ok(Self {
            overrides,
            lib,
            timeline,
            particles,
        })
    }
}

struct Play {
    start: f64,
    stop: f64,
    world: Mat4,
    asset: usize,
}

#[derive(Default)]
pub struct Effects {
    key: Arc<()>,
    assets: Vec<Asset>,
    plays: Vec<Play>,
}

#[derive(Default)]
pub struct Cache {
    owner: Weak<()>,
    bridges: Vec<wiring::ItemFxBridge>,
    sprites: HashMap<String, Vec<TextureId>>,
}

impl Effects {
    pub fn kinds(&self) -> impl Iterator<Item=&String> {
        self.assets.iter().flat_map(|a| &a.particles.kinds)
    }

    pub fn load(ix: &ReplayIndex, dir: &Path, diags: &mut Diags) -> Self {
        let mut out = Self::default();
        let root = dir.join("effects");
        let file = root.join("fx-map.json");
        if !file.exists() {
            return out;
        }
        let data = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Map>(&b).ok());
        let Some(map) = data.filter(|m| m.format == "studio.combat.fxmap" && m.version == 1) else {
            diags.warn(
                "paper.fxmap",
                "fx-map.json",
                "交付映射文件无效，仅绘制内置事件",
            );
            return out;
        };
        let Ok(root) = root.canonicalize() else {
            return out;
        };
        let default_cd = map
            .defaults
            .as_ref()
            .and_then(|v| v["cooldownTicks"].as_u64())
            .unwrap_or(10) as f64;
        let mut ids = HashMap::new();
        let mut last = HashMap::new();
        let mut active: Vec<f64> = Vec::new();
        let mut tick = -1.;
        let mut count = 0;
        for event in ix.events() {
            let Some(key) = event.fx.as_deref() else {
                continue;
            };
            let Some(rule) = map.map.get(key) else {
                continue;
            };
            if !rule.on.is_empty() && !rule.on.contains(&event.kind) {
                continue;
            }
            if tick != event.tick {
                tick = event.tick;
                count = 0;
                active.retain(|end| *end > tick);
            }
            if count >= 2
                || active.len() >= 8
                || last.get(key).is_some_and(|t: &f64| {
                    tick - *t < rule.cooldown_ticks.map_or(default_cd, f64::from)
                })
            {
                continue;
            }
            let actor = |name: &Option<String>| {
                name.as_deref()
                    .and_then(|who| ix.actor(who))
                    .and_then(|i| ix.sample(i, tick))
            };
            let caster = actor(&event.actor);
            let Some(mut pos) = (match rule.at.as_str() {
                "actor" => None,
                "target" => actor(&event.target).map(|s| s.pos),
                "pos" | "" => event.pos.map(crate::math::f3),
                _ => continue,
            })
            .or_else(|| caster.as_ref().map(|s| s.pos)) else {
                continue;
            };
            pos[1] += rule.y_offset;
            let Some(asset) = *ids.entry(&rule.effect).or_insert_with(|| {
                match Asset::open(&root, &rule.effect) {
                    Ok(a) => {
                        out.assets.push(a);
                        Some(out.assets.len() - 1)
                    }
                    Err(e) => {
                        diags.warn(
                            "paper.delivery",
                            &rule.effect,
                            format!("缺少可用的交付层，沿用内置事件：{e}"),
                        );
                        None
                    }
                }
            }) else {
                continue;
            };
            let a = &out.assets[asset];
            let duration = a.timeline.duration_ticks() as f64;
            let life = rule
                .timeout_ticks
                .map_or(duration, |n| duration.min(f64::from(n.clamp(1, 72000))));
            let world =
                Mat4::translation(pos) * Mat4::rotation_y(caster.as_ref().map_or(0., |s| s.yaw));
            out.plays.push(Play {
                start: tick,
                stop: tick + life,
                world,
                asset,
            });
            count += 1;
            active.push(tick + life);
            last.insert(key, tick);
        }
        diags.info(
            "paper.delivery",
            "fx-map.json",
            format!(
                "已绑定 {} 个交付特效，触发 {} 次",
                out.assets.len(),
                out.plays.len()
            ),
        );
        out
    }

    pub fn draw(
        &self,
        t: f64,
        sun: LightEnv,
        particles: bool,
        r: &mut Renderer,
        cache: &mut Cache,
        defaults: &HashMap<String, Vec<TextureId>>,
        frame: &mut Frame,
        ext: &mut ExtFrame,
        notes: &mut Vec<String>,
    ) {
        if !Weak::ptr_eq(&cache.owner, &Arc::downgrade(&self.key)) {
            for mut b in cache.bridges.drain(..) {
                let _ = b.clear(r);
            }
            for (kind, ids) in cache.sprites.drain() {
                if defaults.get(&kind) == Some(&ids) {continue;}
                for id in ids {
                    let _ = r.remove_texture(id);
                }
            }
            for asset in &self.assets {
                for (kind, frames) in &asset.overrides {
                    cache.sprites.entry(kind.clone()).or_insert_with(|| {
                        frames
                            .iter()
                            .filter_map(|image| r.create_texture_from_image(image).ok())
                            .collect()
                    });
                }
            }
            for (kind, ids) in defaults {
                cache.sprites.entry(kind.clone()).or_insert_with(||ids.clone());
            }
            cache.owner = Arc::downgrade(&self.key);
            cache
                .bridges
                .resize_with(self.assets.len(), wiring::ItemFxBridge::new);
        }
        if self.plays.is_empty() {
            return;
        }
        let light = sun.table();
        for play in self.plays.iter().take_while(|p| p.start <= t) {
            let asset = &self.assets[play.asset];
            let age = t - play.start;
            if t < play.stop {
                let bridge = &mut cache.bridges[play.asset];
                bridge.world = play.world;
                let items = asset.timeline.sample(&asset.lib, TickTime::from_ticks(age));
                if let Err(e) = bridge.append_with_light(
                    r,
                    &asset.lib,
                    &items,
                    ext,
                    Some(&|b, s| light.get(b, s)),
                ) {
                    let message = e.to_string();
                    if !notes.contains(&message) {
                        notes.push(message);
                    }
                }
            }
            if particles && t < play.stop + 80. {
                draw_particles(
                    &asset.particles,
                    &light,
                    play.world,
                    age,
                    r,
                    &mut cache.sprites,
                    frame,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn matching_uses_the_declared_event_key_and_rejects_bad_sources() {
        let root = std::env::temp_dir().join(format!(
            "director-effects-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("effects")).unwrap();
        let ix=crate::replay::load_str(&json!({
            "format":"studio.replay","version":1,"id":"mapping","durationTicks":2,
            "actors":[{"id":"a"}],"frames":[{"tick":0,"actors":[{"id":"a","pos":[0,0,0],"hp":1,"maxHp":1,"action":"idle","alive":true,"yaw":0}]}],
            "events":[{"tick":0,"type":"cue","fx":"key","pos":[0,0,0]}]
        }).to_string()).unwrap();
        let mut d = Diags::default();
        assert!(Effects::load(&ix, &root, &mut d).plays.is_empty());
        std::fs::write(
            root.join("effects/fx-map.json"),
            json!({
                "format":"studio.combat.fxmap","version":1,
                "map":{"key":{"effect":"../untrusted","on":["cue"]}}
            })
            .to_string(),
        )
        .unwrap();
        let effects = Effects::load(&ix, &root, &mut d);
        assert!(effects.plays.is_empty());
        assert!(d
            .0
            .iter()
            .any(|s| s.code == "paper.delivery" && s.message.contains("id 无效")));
    }
}
