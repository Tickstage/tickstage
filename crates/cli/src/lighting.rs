//! 草稿的静态采光索引。按水平柱分区，避免每粒子扫描整个作品。
use std::collections::HashMap;
use studio_core::Scene;
use studio_item_fx::Brightness;
use studio_model::light::LightEnv;

pub fn sun(scene: &Scene) -> LightEnv {
    let env = &scene.environment;
    let time = env.time_of_day.unwrap_or(LightEnv::NOON_TICKS);
    LightEnv::overworld(time, env.gamma.unwrap_or(0.5) as f32)
}

#[derive(Clone, Copy)]
struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
    light: u8,
}

#[derive(Default)]
pub struct Columns {
    bins: HashMap<[i32; 2], Vec<Bounds>>,
    large: Vec<Bounds>,
}

fn key(x: f32, z: f32) -> [i32; 2] {
    [(x / 8.).floor() as i32, (z / 8.).floor() as i32]
}

impl Columns {
    pub fn new(scene: &Scene) -> Self {
        let mut index = Self::default();
        for b in &scene.blocks {
            let min = (b.position - b.size * 0.5).to_f32();
            let max = (b.position + b.size * 0.5).to_f32();
            let light = b.light_emission.unwrap_or(0);
            let bounds = Bounds { min, max, light };
            let reach = light as f32 + 1.;
            let [x0, z0] = key(min[0] - reach, min[2] - reach);
            let [x1, z1] = key(max[0] + reach, max[2] + reach);
            if (x1.abs_diff(x0) as u64 + 1).saturating_mul(z1.abs_diff(z0) as u64 + 1) > 64 {
                index.large.push(bounds);
                continue;
            }
            for x in x0..=x1 {
                for z in z0..=z1 {
                    index.bins.entry([x, z]).or_default().push(bounds);
                }
            }
        }
        index
    }
    fn nearby(&self, p: [f32; 3]) -> impl Iterator<Item = &Bounds> {
        self.bins
            .get(&key(p[0], p[2]))
            .into_iter()
            .flatten()
            .chain(&self.large)
    }
    pub fn solid(&self, p: [f32; 3]) -> bool {
        self.nearby(p)
            .any(|b| (0..3).all(|k| b.min[k] <= p[k] && p[k] < b.max[k]))
    }
    pub fn at(&self, p: [f32; 3]) -> Brightness {
        let mut sample = Brightness { block: 0, sky: 15 };
        for b in self.nearby(p) {
            let edge = |k: usize| (b.min[k] - p[k]).max(p[k] - b.max[k]);
            if b.min[1] > p[1] && edge(0) < 0. && edge(2) < 0. {
                // 露天侧边每深入一格降低一级，遮顶与环境光独立。
                let depth = (-edge(0).max(edge(2))).ceil() as u8;
                sample.sky = sample.sky.min(15u8.saturating_sub(depth));
            }
            if b.light > sample.block {
                let distance = (0..3).map(|k| edge(k).max(0.)).sum::<f32>();
                sample.block = sample
                    .block
                    .max(b.light.saturating_sub(distance.ceil() as u8));
            }
        }
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn sky_cover_and_block_light_are_independent() {
        let mut doc = json!({
            "version":1, "id":"shade", "durationTicks":10, "seed":1,
            "camera":{"eye":[0,2,4],"target":[0,1,0],"fov":70},
            "environment":{"sky":[0.1,0.2,0.3],"ground":[0.5,0.5,0.5],"timeOfDay":18000,"clouds":false},
            "emitters":[], "blocks":[
                {"position":[-8,4,0],"size":[8,1,8],"color":[1,1,1]},
                {"position":[-8,1,0],"size":[1,1,1],"color":[1,1,1],"lightEmission":13}
            ]
        });
        let s = studio_core::parse_scene_value(&doc).unwrap().scene;
        let ix = Columns::new(&s);
        assert_eq!(ix.at([-8., 2., 0.]).sky, 11);
        assert_eq!(ix.at([-8., 2., 0.]).block, 12);
        assert_eq!(ix.at([-7., 2., 0.]).block, 12);
        assert_eq!(ix.at([-8., 5., 0.]).sky, 15);
        assert_eq!(ix.at([20., 2., 0.]).block, 0);
        assert!(ix.solid([-8., 1., 0.]));
        assert!(!ix.solid([-8., 2., 0.]));
        doc["blocks"][1]["lightEmission"] = json!(16);
        assert!(studio_core::parse_scene_value(&doc).is_err());
    }
}
