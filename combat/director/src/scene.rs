
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use studio_model::light::{LightEnv, entity_shade};
use studio_render::{
    BlendMode, Camera, Cube, DrawPhase, Environment, ExtDraw, ExtFrame, ExtMaterial, ExtMeshData, ExtMeshId, Face, FaceDir, Fog, Frame, Light, Mat4,
    Renderer, RendererConfig, Shading, TextureId, UvRect,
};

use crate::actors::{paper, ActorModel, Asset, Ctx};
use crate::camera::{Cam, World};
use crate::diag::Diags;
use crate::fx::{FxCtx, FxOut, FxPlan};
use crate::geom::{self, Blend, Bucket, Part, Unit};
use crate::math::{self, hash01, V3};
use crate::replay::ReplayIndex;
use crate::rig::{self, Anchors, Drive};
use crate::stage::{self, Stage};
use crate::visual::{Look, Resolved, VisualsDoc};

pub struct Prepared {
    pub ix: ReplayIndex,
    pub vis: VisualsDoc,
    pub vis_dir: PathBuf,
    pub stage: Stage,
    pub looks: Vec<Look>,
    pub look_src: Vec<String>,
    pub fx: FxPlan,
    pub resolved: Vec<Resolved>,
    pub diags: Diags,
    pub models: Vec<Option<ActorModel>>,
    pub assets: Vec<Arc<Asset>>,
    cam_looks: Vec<Look>,
    static_parts: Vec<Part>,
    bursts: Option<crate::paper_scene::Bursts>,
    delivery: crate::paper_fx::Effects,
}

impl Prepared {
    pub fn new(mut ix: ReplayIndex, vis: VisualsDoc, vis_dir: PathBuf, stage: Stage) -> Prepared {
        let mut diags = Diags::default();
        diags.extend(ix.diags.clone());
        vis.validate(&mut diags);
        for w in &stage.warnings {
            diags.warn("stage", "", w.clone());
        }
        let mut stage = stage;
        if let Some(t) = &ix.terrain {
            stage.apply_terrain(t, &mut diags);
        }
        let pack = vis.paper_preview.as_ref().and_then(|cfg| match paper::Pack::load(&vis_dir, cfg, &ix) {
            Ok(pack) => {
                diags.info("paper.preview", "paperPreview", format!("离线 Paper 姿态 {:?}，下发值与画面插值分开采样", cfg.sampling));
                Some(pack)
            }
            Err(e) => {
                diags.error("paper.pack", "paperPreview", e);
                None
            }
        });
        let mut looks = Vec::new();
        let mut look_src = Vec::new();
        let mut models = Vec::new();
        let mut cache = HashMap::new();
        for (ai, a) in ix.actors().iter().enumerate() {
            let bound = pack.as_ref().and_then(|pack| pack.resolve(a));
            let (mut l, src) = match bound {
                Some(b) => b.look(&vis, a).filter(|(l, _)| l.archetype == "model").unwrap_or_else(|| {
                    diags.error("paper.binding", &a.id, "缺少对应的交接模型绑定");
                    vis.look_for(a)
                }),
                None => vis.look_for(a),
            };
            let mut model = None;
            if l.archetype == "model" {
                match ActorModel::resolve(&l, &src, &vis_dir, &mut cache, &ix, ai, &mut diags) {
                    Ok(mut m) => {
                        if let Some(b) = bound {
                            match paper::Track::build(b, &m, &ix, ai) {
                                Ok(track) => m.paper = Some(track),
                                Err(e) => diags.error("paper.binding", &a.id, e),
                            }
                        }
                        model = Some(m);
                    }
                    Err(e) => {
                        if bound.is_some() {
                            diags.error("paper.model", &a.id, &e);
                        }
                        let fb = l.fallback.as_deref().cloned().unwrap_or_default();
                        diags.warn("actor.model.fallback", src.clone(), format!("{} 演员 {}：{e}；改画回退外观 \"{}\"", a.id, l.model.as_deref().unwrap_or("-"), fb.archetype));
                        l = Look { tag_color: l.tag_color.or(fb.tag_color), ..fb };
                    }
                }
            } else if !matches!(l.archetype.as_str(), "humanoid" | "colossus" | "sentinel" | "wisp" | "totem") {
                diags.warn("look.archetype", src.clone(), format!("未知原型 \"{}\"，按 humanoid 绘制", l.archetype));
            }
            looks.push(l);
            look_src.push(src);
            models.push(model);
        }
        for (ai, model) in models.iter().enumerate() {
            if let Some(track) = model.as_ref().and_then(|m| m.paper.as_ref()) {
                ix.set_display(ai, track.display());
            }
        }
        let mut assets: Vec<Arc<Asset>> = Vec::new();
        for m in models.iter().flatten() {
            if !assets.iter().any(|x| Arc::ptr_eq(x, &m.asset)) {
                assets.push(m.asset.clone());
            }
        }
        let cam_looks = looks.iter().zip(&models).map(|(l, m)| m.as_ref().map(|m| m.camera_proxy(l)).unwrap_or_else(|| l.clone())).collect();
        let (fx, resolved) = FxPlan::build(&ix, &vis, &stage, &mut diags);
        let mut off = 0usize;
        for f in ix.replay.frames.iter().step_by(10) {
            for s in &f.actors {
                let gy = stage.ground_y(s.pos[0] as f32, s.pos[2] as f32);
                let ai = ix.actor(&s.id).unwrap();
                if looks[ai].archetype == "humanoid" && ((s.pos[1] as f32) - gy).abs() > 0.6 {
                    off += 1;
                }
            }
        }
        if off > 0 {
            diags.warn("stage.groundMismatch", "frames", format!("{off} 个采样点的演员高度与舞台地面相差 > 0.6 格（舞台可能与回放不匹配）"));
        }
        let mut unknown = std::collections::BTreeSet::new();
        let mut unknown_anim = std::collections::BTreeSet::new();
        for f in &ix.replay.frames {
            for s in &f.actors {
                if !s.action.is_empty() && vis.clip_for_action(&s.action).is_none() {
                    unknown.insert(s.action.clone());
                }
                if let Some(a) = s.extra.get("anim").and_then(|v| v.as_str()) {
                    if !vis.anims.contains_key(a) {
                        unknown_anim.insert(a.to_string());
                    }
                }
            }
        }
        for a in unknown {
            diags.info("action.unmapped", "actions", format!("action \"{a}\" 没有映射，按 idle/walk 自动选择"));
        }
        if !unknown_anim.is_empty() {
            let list: Vec<String> = unknown_anim.into_iter().collect();
            diags.info("anim.unmapped", "anims", format!("anim 未映射，改用 action 映射：{}", list.join(", ")));
        }
        let static_parts = stage_parts(&stage);
        let paper = stage.doc.paper.unwrap_or(vis.paper_preview.is_some() && stage.doc.sky.is_none());
        let bursts = paper.then(|| crate::paper_scene::Bursts::build(&ix, &stage, sunlight(&stage)));
        let delivery = if paper && pack.is_some() {
            crate::paper_fx::Effects::load(&ix, &vis_dir.join(&vis.paper_preview.as_ref().unwrap().directory), &mut diags)
        } else { Default::default() };
        let mut p = Prepared { delivery, bursts, ix, vis, vis_dir, stage, looks, look_src, fx, resolved, diags, models, assets, cam_looks, static_parts };
        p.probe_models();
        p
    }

    fn probe_models(&mut self) {
        let mut out = Vec::new();
        for a in 0..self.models.len() {
            let Some(m) = &self.models[a] else { continue };
            let cx = Ctx { ix: &self.ix, vis: &self.vis };
            let mut miss: BTreeMap<String, usize> = BTreeMap::new();
            for f in self.ix.replay.frames.iter().step_by(2) {
                if let Some(d) = self.drive(a, f.tick) {
                    for k in m.probe(&cx, a, f.tick, &d) {
                        *miss.entry(k).or_default() += 1;
                    }
                }
            }
            if !miss.is_empty() {
                let list: Vec<String> = miss.iter().map(|(k, n)| format!("{k}×{n}")).collect();
                out.push((self.look_src[a].clone(), format!("{}：模型没有这些片段，已按回退链（rig.fallback → idle）播放：{}", self.ix.actors()[a].id, list.join(", "))));
            }
        }
        for (at, msg) in out {
            self.diags.info("actor.anim.fallback", at, msg);
        }
    }

    pub fn is_paper(&self) -> bool { self.bursts.is_some() }

    pub fn world(&self) -> World<'_> {
        World { ix: &self.ix, looks: &self.cam_looks, stage: &self.stage, vis: &self.vis }
    }

    pub fn actor_assets_json(&self) -> serde_json::Value {
        let rows: Vec<serde_json::Value> = self
            .assets
            .iter()
            .map(|a| {
                let mut v = a.report();
                let users: Vec<&str> = self.models.iter().enumerate().filter(|(_, m)| m.as_ref().is_some_and(|m| Arc::ptr_eq(&m.asset, a))).map(|(i, _)| self.ix.actors()[i].id.as_str()).collect();
                v["actors"] = serde_json::json!(users);
                v
            })
            .collect();
        serde_json::Value::Array(rows)
    }

    pub fn is_fixture(&self) -> bool {
        self.ix.replay.extra.get("meta").and_then(|m| m.get("source")).and_then(|s| s.as_str()) == Some("director-fixture")
    }

    pub fn drive(&self, a: usize, t: f64) -> Option<Drive> {
        if let Some(paper) = self.models[a].as_ref().and_then(|m| m.paper.as_ref()) {
            return paper.drive(&self.ix.actors()[a].id, t);
        }
        let s = self.ix.sample(a, t)?;
        if !s.present {
            return None;
        }
        let id = &self.ix.actors()[a].id;
        let (hit, heal, vanish, pose) = self.fx.actor_mods(id, t);
        let (phase, since) = self.ix.phase_of(id, t);
        let prev = if since.is_finite() { self.ix.phase_of(id, since - 0.01).0 } else { phase };
        let (clip, clip_age) = if let Some((c, age)) = pose {
            (c, age)
        } else if !s.alive {
            ("dead".to_string(), 0.0)
        } else if let Some((c, age)) = self.ability_clip(id, t) {
            (c, age)
        } else if let Some(c) = s.extra.get("anim").and_then(|v| v.as_str()).and_then(|a| self.vis.anims.get(a)) {
            (c.clone(), (t - s.action_since) as f32)
        } else if let Some(c) = self.vis.clip_for_action(&s.action) {
            (c.to_string(), (t - s.action_since) as f32)
        } else {
            ("idle".to_string(), (t - s.action_since) as f32)
        };
        let first = self.ix.first_tick(a).unwrap_or(0.0);
        let spawn_age = (first > 0.0).then(|| (t - first) as f32);
        let speed = (s.vel[0].powi(2) + s.vel[2].powi(2)).sqrt();
        Some(Drive {
            id_seed: math::hash_str(id),
            t: t as f32,
            pos: s.pos,
            yaw: s.yaw,
            speed,
            travel: s.travel,
            clip,
            clip_age,
            hit_age: hit,
            heal_age: heal,
            death_age: s.died_at.map(|d| (t - d) as f32),
            vanish_age: vanish.or(s.gone_age),
            spawn_age,
            phase,
            phase_age: if since.is_finite() { (t - since) as f32 } else { 999.0 },
            prev_phase: prev,
            aim: None,
        })
    }

    fn ability_clip(&self, actor: &str, t: f64) -> Option<(String, f32)> {
        let inst = self.ix.instances.iter().rev().find(|i| {
            i.actor == actor && i.start <= t && t <= i.end.unwrap_or(i.start + 20.0) + if i.interrupted { 0.0 } else { 8.0 } && self.vis.ability_pose(&i.ability).is_some()
        })?;
        let pose = self.vis.ability_pose(&inst.ability)?;
        let begin = inst.cast.unwrap_or(inst.start);
        Some((pose.to_string(), (t - begin).max(0.0) as f32))
    }
}

fn stage_parts(stage: &Stage) -> Vec<Part> {
    let mut parts = Vec::new();
    for (ci, c) in stage.crystals.iter().enumerate() {
        let gy = stage.ground_y(c.at[0], c.at[2]).max(c.at[1]);
        for k in 0..c.count {
            let h1 = hash01(ci as u64 * 97 + k as u64);
            let h2 = hash01(ci as u64 * 131 + k as u64 + 7);
            let ang = k as f32 / c.count as f32 * 360.0 + h1 * 40.0;
            let main = k == 0;
            let hgt = if main { c.height } else { c.height * (0.35 + 0.45 * h2) };
            let r = if main { 0.0 } else { 0.35 + 0.5 * h1 };
            let tilt = if main { 0.0 } else { c.tilt + 18.0 * h2 };
            let base = [c.at[0] + ang.to_radians().sin() * r, gy - 0.1, c.at[2] + ang.to_radians().cos() * r];
            let m = Mat4::translation(base) * Mat4::rotation_y(ang) * Mat4::rotation_x(tilt) * Mat4::scale([hgt * 0.16, hgt, hgt * 0.16]);
            let shade = 0.8 + 0.3 * h2;
            parts.push(Part::new(Unit::Crystal, m, [c.color[0] * shade, c.color[1] * shade, c.color[2] * shade]).glow(0.35));
        }
    }
    parts
}

pub struct ModelAsset {
    model: studio_model::Model,
    textures: Vec<Option<TextureId>>,
    anim_ix: HashMap<String, usize>,
}

pub struct Gpu {
    pub r: Renderer,
    atlas: TextureId,
    textured: bool,
    units: HashMap<Unit, ExtMeshId>,
    pool: Vec<ExtMeshId>,
    used: usize,
    models: HashMap<String, Option<ModelAsset>>,
    actor_tex: HashMap<String, Vec<Option<TextureId>>>,
    pub actor_stats: ActorGpuStats,
    choreo: HashMap<String, Option<studio_choreography::Plan>>,
    terrain: Vec<Cube>,
    terrain_for: String,
    dust: Vec<TextureId>,
    plates: crate::paper_plate::Cache,
    glass: Option<TextureId>,
    delivery: crate::paper_fx::Cache,
    sprites: HashMap<String, Vec<TextureId>>,
    pub notes: Vec<String>,
}

impl Gpu {
    pub fn new(width: u32, height: u32) -> Result<Gpu, String> {
        let mut r = Renderer::new(RendererConfig { width, height, ..Default::default() }).map_err(|e| format!("GPU 初始化失败：{e}"))?;
        let (aw, ah, px) = stage::build_atlas();
        let atlas = r.create_texture(aw, ah, &px).map_err(|e| e.to_string())?;
        let mut units = HashMap::new();
        for &u in geom::UNITS {
            let id = r.create_ext_mesh(&geom::unit_mesh(u)).map_err(|e| e.to_string())?;
            units.insert(u, id);
        }
        Ok(Gpu { r, atlas, textured: false, units, pool: Vec::new(), used: 0, models: HashMap::new(), actor_tex: HashMap::new(), actor_stats: ActorGpuStats::default(), choreo: HashMap::new(), terrain: Vec::new(), terrain_for: String::new(), dust: Vec::new(), plates: Default::default(), glass: None, delivery: Default::default(), sprites: HashMap::new(), notes: Vec::new() })
    }

    pub fn load_terrain(&mut self, paths: &[PathBuf], prepared: &Prepared) -> Result<(), String> {
        let layers = crate::terrain_assets::open(paths)?;
        let image = crate::terrain_assets::atlas(&layers)?;
        if let Some(bursts) = &prepared.bursts {
            let kinds = bursts.sim.kinds.iter().chain(prepared.delivery.kinds()).map(String::as_str)
                .chain(["dust"]).collect::<std::collections::BTreeSet<_>>();
            for kind in kinds {
                let frames = crate::terrain_assets::sprites(&layers,kind)?;
                if frames.is_empty() {
                    self.notes.push(format!("使用内置粒子 {kind}"));
                    continue;
                }
                let ids = frames.iter().map(|f|self.r.create_texture_from_image(f).map_err(|e|e.to_string())).collect::<Result<Vec<_>,_>>()?;
                if kind == "dust" { self.dust = ids.clone(); }
                self.sprites.insert(kind.to_string(),ids);
            }
            eprintln!("载入 {} 种资源包粒子",self.sprites.len());
        }
        self.atlas = self.r.create_texture(image.width, image.height, &image.data).map_err(|e| e.to_string())?;
        self.textured = true;
        self.terrain_for.clear();
        Ok(())
    }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<(), String> {
        if self.r.size() != (w, h) {
            self.r.resize(w, h).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn dyn_mesh(&mut self, data: &ExtMeshData) -> Option<ExtMeshId> {
        if data.is_empty() {
            return None;
        }
        if self.used == self.pool.len() {
            let id = self.r.create_ext_mesh(data).ok()?;
            self.pool.push(id);
            self.used += 1;
            return Some(id);
        }
        let id = self.pool[self.used];
        self.used += 1;
        self.r.update_ext_mesh(id, data).ok()?;
        Some(id)
    }

    fn terrain(&mut self, stage: &Stage) -> &[Cube] {
        let key = format!("{}:{}", stage.render_key(), stage.doc.sky.is_some());
        if self.terrain_for != key {
            self.terrain = terrain_cubes(stage, self.atlas, self.textured);
            self.terrain_for = key;
        }
        &self.terrain
    }

    fn model(&mut self, base: &Path, path: &str) -> Option<&ModelAsset> {
        if !self.models.contains_key(path) {
            let full = base.join(path);
            let asset = match studio_model::Model::load_file(&full) {
                Ok(model) => {
                    let mut textures = Vec::new();
                    for t in &model.textures {
                        textures.push(t.rgba.as_ref().and_then(|px| self.r.create_texture(t.width, t.height, px).ok()));
                    }
                    let anim_ix = model.animations.iter().enumerate().map(|(i, a)| (a.name.clone(), i)).collect();
                    Some(ModelAsset { model, textures, anim_ix })
                }
                Err(e) => {
                    self.notes.push(format!("模型 {} 载入失败：{}", full.display(), e.message));
                    None
                }
            };
            self.models.insert(path.to_string(), asset);
        }
        self.models.get(path).and_then(|m| m.as_ref())
    }

    fn actor_textures(&mut self, asset: &Asset) {
        if self.actor_tex.contains_key(&asset.key) {
            return;
        }
        let mut v = Vec::new();
        for t in &asset.model.textures {
            let id = t.rgba.as_ref().and_then(|px| self.r.create_mipped_texture(t.width, t.height, px).ok());
            self.actor_stats.textures_created += id.is_some() as usize;
            v.push(id);
        }
        self.actor_stats.assets_uploaded += 1;
        self.actor_tex.insert(asset.key.clone(), v);
    }

    fn choreo_plan(&mut self, base: &Path, path: &str) -> Option<&studio_choreography::Plan> {
        if !self.choreo.contains_key(path) {
            let full = base.join(path);
            let plan = std::fs::read_to_string(&full).map_err(|e| e.to_string()).and_then(|s| {
                studio_choreography::plan_from_json(&s, None).map_err(|issues| format!("{} 个问题", issues.len()))
            });
            let plan = match plan {
                Ok(p) => Some(p),
                Err(e) => {
                    self.notes.push(format!("编排 {} 载入失败：{e}", full.display()));
                    None
                }
            };
            self.choreo.insert(path.to_string(), plan);
        }
        self.choreo.get(path).and_then(|p| p.as_ref())
    }
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorGpuStats {
    pub assets_uploaded: usize,
    pub textures_created: usize,
    pub last_instances: usize,
    pub last_draws: usize,
    pub last_triangles: usize,
    pub frames: usize,
}

fn terrain_cubes(stage: &Stage, atlas: TextureId, textured: bool) -> Vec<Cube> {
    let mut cubes = Vec::new();
    let grass = stage::material_index("grass");
    let dirt = stage::material_index("dirt");
    let brick = stage::material_index("deepslate_bricks");
    let light_brick = stage::material_index("stone_bricks");
    let sun = sunlight(stage);
    let daylight = sun.daylight();
    let light = sun.table();
    let open = light.get(0,15);
    let clusters: Vec<_> = stage.crystals.iter().filter(|c|c.count>0).map(|c|{
        let x=c.at[0].floor() as i32;
        let z=c.at[2].floor() as i32;
        [x,stage.top(x,z)+1,z]
    }).collect();
    let shade = |cube: &mut Cube| {
        if (textured || stage.doc.sky.is_none()) && cube.surface == studio_render::Surface::Model {
            cube.surface = studio_render::Surface::Atlas;
        }
        if textured {
            let [x,y,z]=cube.from.map(|v|v.floor() as i32);
            let sky=stage.skylight([x,y,z]);
            let block = clusters.iter().map(|[a,b,c]| {
                let distance = x.abs_diff(*a).saturating_add(y.abs_diff(*b)).saturating_add(z.abs_diff(*c));
                5u32.saturating_sub(distance)
            }).max().unwrap_or(0);
            let lit=light.get(block as u8,sky);
            for i in 0..3 { cube.color[i]*=lit[i]/open[i].max(0.001); }
        }
        cube.bake_occlusion(|p| stage.solid(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32));
    };
    let uv = |m: usize| {
        let r = stage::atlas_uv(m);
        UvRect::new(r[0], r[1], r[2], r[3])
    };
    let mut keys: Vec<_> = stage.columns.keys().copied().collect();
    keys.sort();
    for (x, z) in keys {
        let c = stage.columns[&(x, z)];
        let bottom = stage.visible_bottom(x, z);
        for y in bottom..=c.top {
            let top_block = y == c.top;
            let mut cube = Cube::block([x, y, z]).with_texture(atlas);
            let nb = |dx: i32, dy: i32, dz: i32| stage.solid(x + dx, y + dy, z + dz);
            let dirs = [(FaceDir::North, (0, 0, -1)), (FaceDir::East, (1, 0, 0)), (FaceDir::South, (0, 0, 1)), (FaceDir::West, (-1, 0, 0)), (FaceDir::Up, (0, 1, 0)), (FaceDir::Down, (0, -1, 0))];
            let mut any = false;
            for (d, (dx, dy, dz)) in dirs {
                let hidden = nb(dx, dy, dz) || (d == FaceDir::Down);
                let m = if top_block { c.top_material } else { c.material };
                let m = if textured {
                    use crate::terrain_assets::*;
                    match (stage::MATERIALS[m], d) {
                        ("grass", FaceDir::Up) => m,
                        ("grass", _) => GRASS_SIDE,
                        ("wood", FaceDir::Up) => LOG_TOP,
                        ("basalt", FaceDir::Up) => BASALT_TOP,
                        ("slate", FaceDir::Up) => SLATE_TOP,
                        _ => m,
                    }
                } else if top_block && m == grass && d != FaceDir::Up { dirt } else { m };
                let mut face = if hidden { Face::HIDDEN } else { Face::new(uv(m)) };
                if textured && d == FaceDir::Up && m == grass {
                    face.rotation_deg = (hash01((x as u64).wrapping_mul(31) ^ z as u64) * 4.) as i32 % 4 * 90;
                }
                any |= !hidden;
                cube = cube.with_face(d, face);
            }
            let v = 0.9 + 0.12 * hash01(((x as i64 as u64) << 20) ^ (z as i64 as u64) ^ (y as i64 as u64) << 40);
            if !textured { cube = cube.with_color([v, v, v, 1.0]); }
            if any {
                if !textured && c.material == brick && c.top_material == brick {
                    cube.texture = None;
                    cube.surface = studio_render::Surface::Bricks;
                    let b = 0.26 + 0.018 * daylight;
                    cube.color = [b,b,b,1.];
                } else if !textured && c.material == light_brick && c.top_material == light_brick && stage.doc.sky.is_none() {
                    cube.texture = None;
                    cube.surface = studio_render::Surface::StoneBricks;
                    cube.color = [0.48,0.48,0.48,1.];
                }
                shade(&mut cube);
                cubes.push(cube);
            }
        }
    }
    for b in &stage.extra {
        let mut cube = Cube::block(b.pos).with_texture(atlas).with_uv_all(uv(b.material));
        if !textured && b.material == stage::material_index("leaves") {
            let v = 0.85 + 0.2 * hash01((b.pos[0] as u64).wrapping_mul(31).wrapping_add(b.pos[2] as u64));
            cube = cube.with_color([v, v, v, 1.0]);
        }
        shade(&mut cube);
        cubes.push(cube);
    }
    box_cubes(stage, atlas, &mut cubes);
    let water = stage::material_index("water");
    for (min, max, level) in &stage.pools {
        let y = *level as f32 - 0.18;
        cubes.push(
            Cube::new([min[0] as f32, y - 0.02, min[1] as f32], [max[0] as f32, y, max[1] as f32])
                .with_texture(atlas)
                .with_uv_all(uv(water))
                .with_color([0.8, 0.95, 1.0, 0.72])
                .with_blend(BlendMode::Alpha),
        );
    }
    if textured {
        for [x,y,z] in clusters {
            let base = [x as f32+0.5,y as f32,z as f32+0.5];
            for rot in [45.,-45.] {
                cubes.push(Cube::new([-0.5,0.,0.],[0.5,1.,0.])
                    .with_transform(Mat4::translation(base)*Mat4::rotation_y(rot))
                    .with_texture(atlas).with_uv_all(uv(crate::terrain_assets::CLUSTER)));
            }
        }
    }
    for (p, m, s) in &stage.scatter {
        if stage.columns.get(&(p[0].floor() as i32, p[2].floor() as i32)).map(|c| c.top_material) != Some(grass) {
            continue;
        }
        let plant = textured && *m == grass;
        let tint = if plant { [1.;4] } else { [0.55 + s * 0.3, 0.85, 0.45, 1.0] };
        let base = [p[0], p[1], p[2]];
        for rot in [45.0f32, -45.0] {
            cubes.push(
                Cube::new([-0.22, 0.0, 0.0], [0.22, *s * 1.3, 0.0])
                    .with_transform(Mat4::translation(base) * Mat4::rotation_y(rot))
                    .with_texture(atlas)
                    .with_uv_all(uv(if plant { crate::terrain_assets::SHORT_GRASS } else { *m }))
                    .with_color(tint),
            );
        }
    }
    cubes
}

fn box_cubes(stage: &Stage, atlas: TextureId, cubes: &mut Vec<Cube>) {
    let cuts = |a: f32, b: f32| -> Vec<f32> {
        let mut v = vec![a];
        let mut x = a.floor() + 1.0;
        while x < b - 1e-4 {
            if x > a + 1e-4 {
                v.push(x);
            }
            x += 1.0;
        }
        v.push(b);
        v
    };
    for bx in &stage.boxes {
        let r = stage::atlas_uv(bx.material);
        let (xs, ys, zs) = (cuts(bx.min[0], bx.max[0]), cuts(bx.min[1], bx.max[1]), cuts(bx.min[2], bx.max[2]));
        for (ix, xw) in xs.windows(2).enumerate() {
            for (iy, yw) in ys.windows(2).enumerate() {
                for (iz, zw) in zs.windows(2).enumerate() {
                    let lo = [xw[0], yw[0], zw[0]];
                    let hi = [xw[1], yw[1], zw[1]];
                    let sub = |a: usize, b: usize| {
                        let fa = lo[a] - lo[a].floor();
                        let fb = fa + (hi[a] - lo[a]);
                        let ga = lo[b] - lo[b].floor();
                        let gb = ga + (hi[b] - lo[b]);
                        let (w, h) = (r[2] - r[0], r[3] - r[1]);
                        UvRect::new(r[0] + w * fa, r[1] + h * (1.0 - gb.min(1.0)), r[0] + w * fb.min(1.0), r[1] + h * (1.0 - ga))
                    };
                    let floor_contact = iy == 0 && stage.solid(((lo[0] + hi[0]) * 0.5).floor() as i32, lo[1].floor() as i32 - 1, ((lo[2] + hi[2]) * 0.5).floor() as i32) && (lo[1] - lo[1].round()).abs() < 1e-4;
                    let faces = [
                        (FaceDir::North, iz > 0, sub(0, 1)),
                        (FaceDir::South, iz + 2 < zs.len(), sub(0, 1)),
                        (FaceDir::West, ix > 0, sub(2, 1)),
                        (FaceDir::East, ix + 2 < xs.len(), sub(2, 1)),
                        (FaceDir::Down, iy > 0 || floor_contact, sub(0, 2)),
                        (FaceDir::Up, iy + 2 < ys.len(), sub(0, 2)),
                    ];
                    let mut cube = Cube::new(lo, hi).with_texture(atlas);
                    let mut any = false;
                    for (d, hidden, uv) in faces {
                        any |= !hidden;
                        cube = cube.with_face(d, if hidden { Face::HIDDEN } else { Face::new(uv) });
                    }
                    if !any {
                        continue;
                    }
                    let v = 0.9 + 0.1 * hash01(((lo[0].floor() as i64 as u64) << 20) ^ (lo[2].floor() as i64 as u64) ^ ((lo[1].floor() as i64 as u64) << 40) ^ 0xB0C5);
                    cubes.push(cube.with_color([v, v, v, 1.0]));
                }
            }
        }
    }
}

fn sunlight(stage: &Stage) -> LightEnv {
    LightEnv::overworld(stage.doc.time_of_day.unwrap_or(LightEnv::NOON_TICKS), 0.5)
}

fn atmosphere(stage: &Stage) -> studio_render::Atmosphere {
    let sky = sunlight(stage);
    let mut atmosphere = studio_render::Atmosphere::new(sky.daylight(), stage.doc.base_y as f32, sky.time_of_day);
    if stage.doc.clouds == Some(false) { atmosphere.cloud_y = None; }
    atmosphere
}

pub fn environment(stage: &Stage) -> Environment {
    if stage.doc.sky.is_none() {
        return atmosphere(stage).environment(sunlight(stage).lightmap(0,15));
    }
    let mut env = Environment::default();
    if let Some(s) = &stage.doc.sky {
        env.sky_zenith = s.zenith;
        env.sky_horizon = s.horizon;
        env.sky_ground = s.ground;
        if let Some(f) = s.fog {
            env.fog = Some(Fog { color: [f[0], f[1], f[2]], start: f[3], end: f[4] });
        }
        if let Some(d) = s.sun_dir {
            env.light = Light { direction: d, color: [0.62, 0.58, 0.55], ambient: [0.46, 0.46, 0.54] };
        }
        env.sun_size_deg = 0.0;
    }
    env
}

#[derive(Debug, Clone)]
pub struct FrameOpts {
    pub particles: bool,
    pub fp_actor: Option<usize>,
    pub hp_bars: bool,
}

pub struct FrameInfo {
    pub anchors: HashMap<String, Anchors>,
    pub presence: HashMap<String, f32>,
    pub active_fx: Vec<usize>,
    pub captions: Vec<(String, f32)>,
    pub cam: Cam,
    pub part_count: usize,
}

impl Prepared {
    pub fn assemble(&self, gpu: &mut Gpu, t: f64, cam: Cam, opts: &FrameOpts, frame: &mut Frame, ext: &mut ExtFrame, fxo: &mut FxOut) -> FrameInfo {
        gpu.used = 0;
        frame.clear_geometry();
        ext.clear();
        fxo.clear();
        let mut camera = Camera::look_at(cam.eye, cam.target, cam.fov);
        camera.near = 0.08;
        camera.far = 260.0;
        frame.camera = camera;
        frame.environment = environment(&self.stage);
        frame.atmosphere = self.stage.doc.sky.is_none().then(|| atmosphere(&self.stage));
        frame.cubes.extend_from_slice(gpu.terrain(&self.stage));

        let paper = self.is_paper();
        let mut parts: Vec<Part> = if gpu.textured { Vec::new() } else { self.static_parts.clone() };
        let mut anchors = HashMap::new();
        let mut presence = HashMap::new();
        let mut poses: Vec<(usize, studio_model::Pose)> = Vec::new();
        let mut outlines = Vec::new();
        let cx = Ctx { ix: &self.ix, vis: &self.vis };
        for a in 0..self.ix.actors().len() {
            let Some(mut d) = self.drive(a, t) else { continue };
            let glow = paper.then(||self.ix.sample(a,t)).flatten()
                .filter(|s|s.present && s.alive && opts.fp_actor!=Some(a))
                .and_then(|s|crate::paper_scene::glow(&self.ix,&self.ix.actors()[a],&s,t));
            if let Some(m) = &self.models[a] {
                let mf = if let Some(track) = m.paper.as_ref().filter(|_|paper) {
                    track.present(m,t,&mut d,opts.fp_actor==Some(a))
                } else { m.frame(&cx, a, t, &d, opts.fp_actor == Some(a), &|tt| self.drive(a, tt)) };
                let id = self.ix.actors()[a].id.clone();
                anchors.insert(id.clone(), mf.anchors);
                presence.insert(id, mf.presence);
                let gap = d.pos[1] - self.stage.ground_y(d.pos[0], d.pos[2]);
                parts.extend(mf.parts.into_iter().map(|mut part| {
                    if gap > 0.0 && part.unit == crate::geom::Unit::Disc {
                        part.m.cols[3][1] -= gap;
                        part.color[3] /= 1.0 + gap * 0.45;
                    }
                    part
                }));
                if let Some(rgb) = glow {
                    outlines.push((a,rgb,crate::paper_scene::outline_transforms(cam,d.pos,gpu.r.size().1,false)));
                    outlines.push((a,[0.055,0.04,0.065],crate::paper_scene::outline_transforms(cam,d.pos,gpu.r.size().1,true)));
                }
                poses.push((a, mf.pose));
                continue;
            }
            let built = rig::build(&self.looks[a], &d);
            let id = self.ix.actors()[a].id.clone();
            anchors.insert(id.clone(), built.anchors);
            presence.insert(id, built.presence);
            let fp = opts.fp_actor == Some(a);
            if paper {
                if let Some(mut s) = self.ix.sample(a, t).filter(|s| !fp && s.present && s.gone_age.is_none()) {
                    crate::paper_scene::move_display(&self.ix,a,t,&mut s);
                    if let Some(an)=anchors.get_mut(&self.ix.actors()[a].id) {
                        an.overhead=crate::paper_scene::plate_position(&self.ix.actors()[a],&s);
                    }
                    let start = frame.cubes.len();
                    crate::paper_scene::blocks(frame, &self.ix.actors()[a], &s, t);
                    if let Some(body)=frame.cubes.get_mut(start) {
                        if crate::paper_scene::glass_body(&self.ix.actors()[a]) {
                            if gpu.glass.is_none(){
                                gpu.glass=gpu.r.create_texture_from_image(&crate::paper_scene::stained_glass()).ok();
                            }
                            body.surface=studio_render::Surface::Atlas;
                            body.blend=BlendMode::Alpha;
                            body.texture=gpu.glass;
                            body.color=if gpu.glass.is_some(){[1.;4]}else{[0.5,0.3,0.67,0.24]};
                            if let Some(rgb)=glow {
                                let edges=crate::paper_scene::glass_border(body,cam.eye,rgb);
                                frame.cubes.extend(edges);
                            }
                        } else if let Some(rgb)=glow {
                            let stop = frame.cubes.len();
                            for transform in crate::paper_scene::outline_transforms(cam,s.pos,gpu.r.size().1,false) {
                                for i in start..stop {
                                    let original = &frame.cubes[i];
                                    let copy = Cube::new(original.from,original.to).with_transform(transform*original.transform)
                                        .with_color([rgb[0],rgb[1],rgb[2],1.]).with_emissive(1.);
                                    frame.cubes.push(copy);
                                }
                            }
                        }
                    }
                }
            } else {
                parts.extend(built.parts.into_iter().filter(|p| !(fp && p.owner_hidden_fp)));
            }
        }

        let fwd = math::norm(math::sub(cam.target, cam.eye));
        let right = math::norm(math::cross(fwd, [0.0, 1.0, 0.0]));
        let up = math::cross(right, fwd);
        let ctx = FxCtx {
            t,
            index: &self.ix,
            anchors: &anchors,
            stage: &self.stage,
            eye: cam.eye,
            cam_right: right,
            cam_up: up,
            particles: opts.particles,
            visuals: &self.vis,
        };
        if let Some(bursts) = &self.bursts {
            self.delivery.draw(t, sunlight(&self.stage), opts.particles, &mut gpu.r, &mut gpu.delivery, &gpu.sprites, frame, ext, &mut gpu.notes);
            if opts.particles {
                bursts.draw(t, &mut gpu.r, &mut gpu.sprites, frame);
                if gpu.dust.is_empty() {
                    for sprite in studio_render::dust_sprites(false) {
                        if let Ok(id) = gpu.r.create_texture_from_image(&sprite) { gpu.dust.push(id); }
                    }
                }
                if !gpu.dust.is_empty() {
                    crate::paper_scene::particles(&self.ix, t, &gpu.dust, frame);
                }
            }
        } else {
            self.fx.render(&ctx, fxo);
        }
        parts.extend(fxo.parts.iter().copied());

        for md in fxo.models.clone() {
            self.draw_model(gpu, &md, ext);
        }
        for cd in fxo.choreo.clone() {
            self.draw_choreo(gpu, &cd, frame);
        }
        self.draw_actor_models(gpu, &poses, ext, &outlines);

        let mut overlay = Bucket::default();
        if paper && opts.hp_bars {
            let mut occupied = Vec::new();
            let (w,h) = gpu.r.size();
            let aspect = w as f32/h as f32;
            let mut order: Vec<_> = self.ix.actors().iter().enumerate().collect();
            let principal = self.world().principal();
            order.sort_by_key(|(i,_)| Some(*i) != principal);
            for (a, def) in order {
                if opts.fp_actor == Some(a) { continue; }
                let (Some(an), Some(s)) = (anchors.get(&def.id), self.ix.sample(a, t)) else {continue;};
                if s.present && s.alive && s.gone_age.is_none() {
                    let Some([x,y,z])=project(&cam,aspect,an.overhead) else {continue};
                    if z<2. || x.abs()>1. || y.abs()>1. {continue;}
                    match gpu.plates.plate(&mut gpu.r,&self.ix,a,&s,t,an.overhead,right,up) {
                        Ok((mesh,texture,width,height)) => {
                            let scale=1./(z*(cam.fov.to_radians()*0.5).tan());
                            let dx=0.5*width*scale/aspect+0.012;
                            let rect=[x-dx,y-0.01,x+dx,y+height*scale+0.01];
                            if occupied.iter().any(|r:&[f32;4]|rect[0]<r[2]&&rect[2]>r[0]&&rect[1]<r[3]&&rect[3]>r[1]) {continue;}
                            occupied.push(rect);
                            let Some(id)=gpu.dyn_mesh(&mesh) else {continue};
                            let material=ExtMaterial::alpha().with_depth(true,false)
                                .sorted_by_depth(true).with_phase(DrawPhase::AfterTransparent);
                            ext.draws.push(ExtDraw::new(id,Mat4::IDENTITY,material).with_texture(texture).with_order(100));
                        },
                        Err(e)=>gpu.notes.push(e.to_string()),
                    }
                }
            }
        } else if opts.hp_bars {
            for a in 0..self.ix.actors().len() {
                if opts.fp_actor == Some(a) {
                    continue;
                }
                let def = &self.ix.actors()[a];
                let (Some(an), Some(s)) = (anchors.get(&def.id), self.ix.sample(a, t)) else { continue };
                if !s.alive || s.max_hp <= 0.0 || presence.get(&def.id).copied().unwrap_or(0.0) < 0.5 {
                    continue;
                }
                let dist = math::dist(an.overhead, cam.eye);
                if dist < 3.5 {
                    continue;
                }
                let wscale = (dist / 14.0).clamp(0.55, 2.2);
                let big = an.radius > 2.0;
                let w = if big { 2.6 } else { 1.0 } * wscale;
                let h = 0.12 * wscale;
                let left = math::sub(an.overhead, math::mul(right, w * 0.5));
                let tc = self.tag_color(a);
                overlay.bar(math::sub(left, math::mul(right, 0.03 * wscale)), right, up, w + 0.06 * wscale, h + 0.06 * wscale, [0.0, 0.0, 0.0, 0.6]);
                overlay.bar(left, right, up, w, h, [0.15, 0.15, 0.18, 0.8]);
                let frac = (s.hp / s.max_hp).clamp(0.0, 1.0);
                overlay.bar(left, right, up, w * frac, h, [tc[0], tc[1], tc[2], 0.95]);
                let m = math::add(an.overhead, math::mul(up, 0.22 * wscale));
                let k = 0.13 * wscale;
                overlay.tri(math::sub(m, math::mul(right, k)), math::add(m, math::mul(right, k)), math::sub(m, math::mul(up, k * 1.2)), [tc[0], tc[1], tc[2], 0.95], [tc[0], tc[1], tc[2], 0.95], [tc[0], tc[1], tc[2], 0.95]);
            }
        }

        let part_count = parts.len();
        for p in &parts {
            if p.color[3] <= 0.003 {
                continue;
            }
            match p.unit {
                Unit::Cube => {
                    let mut c = Cube::new([-0.5; 3], [0.5; 3]).with_transform(p.m).with_color(p.color).with_emissive(p.emissive);
                    match p.blend {
                        Blend::Opaque => {}
                        Blend::Alpha => c = c.with_blend(BlendMode::Alpha),
                        Blend::Additive => c = c.with_blend(BlendMode::Additive),
                    }
                    frame.cubes.push(c);
                }
                u => {
                    let mesh = gpu.units[&u];
                    let mat = match p.blend {
                        Blend::Opaque => ExtMaterial::opaque().with_emissive(quant(p.emissive)),
                        Blend::Alpha => ExtMaterial::alpha().sorted_by_depth(true).with_phase(DrawPhase::AfterTransparent),
                        Blend::Additive => ExtMaterial::additive().with_phase(DrawPhase::AfterTransparent),
                    };
                    ext.draws.push(ExtDraw::new(mesh, p.m, mat).with_color(p.color));
                }
            }
        }
        let alpha_mesh = std::mem::take(&mut fxo.alpha.mesh);
        if let Some(id) = gpu.dyn_mesh(&alpha_mesh) {
            ext.draws.push(ExtDraw::new(id, Mat4::IDENTITY, ExtMaterial::alpha().with_depth_bias(-2, -1.0)).with_order(-1));
        }
        fxo.alpha.mesh = alpha_mesh;
        let add_mesh = std::mem::take(&mut fxo.add.mesh);
        if let Some(id) = gpu.dyn_mesh(&add_mesh) {
            ext.draws.push(ExtDraw::new(id, Mat4::IDENTITY, ExtMaterial::additive().with_depth_bias(-2, -1.0).with_phase(DrawPhase::AfterTransparent)));
        }
        fxo.add.mesh = add_mesh;
        if let Some(id) = gpu.dyn_mesh(&overlay.mesh) {
            ext.draws.push(ExtDraw::new(id, Mat4::IDENTITY, ExtMaterial::alpha().with_depth(false, false).with_phase(DrawPhase::AfterTransparent)).with_order(100));
        }
        if opts.particles {
            frame.particles.extend(fxo.particles.iter().copied());
        }
        FrameInfo { anchors, presence, active_fx: fxo.active.clone(), captions: fxo.captions.clone(), cam, part_count }
    }

    pub fn tag_color(&self, a: usize) -> [f32; 3] {
        let l = &self.looks[a];
        l.tag_color.or(l.palette.accent).unwrap_or(if self.ix.actors()[a].team == "enemy" { [0.95, 0.35, 0.35] } else { [0.4, 0.9, 0.5] })
    }

    fn draw_model(&self, gpu: &mut Gpu, md: &crate::fx::ModelDraw, ext: &mut ExtFrame) {
        let base = self.vis_dir.clone();
        let Some(asset) = gpu.model(&base, &md.path) else { return };
        let mut pb = studio_model::Playback::default();
        if let Some(i) = md.animation.as_ref().and_then(|n| asset.anim_ix.get(n)) {
            pb.layers.push(studio_model::Layer::new(*i, 0.0));
        }
        let root = studio_model::Mat4 { cols: md.root.cols };
        let pose = asset.model.sample(&pb, md.local_tick, root);
        let geo = pose.geometry(&asset.model);
        let mut draws = Vec::new();
        for b in &geo.batches {
            let mut m = ExtMeshData::new();
            for v in &b.vertices {
                m.push_vertex(v.position, v.uv, [1.0, 1.0, 1.0, 1.0]);
            }
            m.indices.extend_from_slice(&b.indices);
            let tex = b.material.texture.and_then(|i| asset.textures.get(i).copied().flatten());
            let mut mat = match b.material.blend {
                studio_model::Blend::Additive => ExtMaterial::additive().with_phase(DrawPhase::AfterTransparent),
                studio_model::Blend::Translucent => ExtMaterial::alpha().sorted_by_depth(true).with_phase(DrawPhase::AfterTransparent),
                _ => ExtMaterial::opaque(),
            };
            if b.material.fullbright {
                mat = mat.with_shading(Shading::Unlit);
            }
            draws.push((m, tex, mat, b.color));
        }
        for (m, tex, mat, color) in draws {
            if let Some(id) = gpu.dyn_mesh(&m) {
                let mut d = ExtDraw::new(id, Mat4::IDENTITY, mat).with_color([color[0], color[1], color[2], color[3] * md.alpha]);
                if let Some(t) = tex {
                    d = d.with_texture(t);
                }
                ext.draws.push(d);
            }
        }
    }

    fn draw_actor_models(&self, gpu: &mut Gpu, poses: &[(usize, studio_model::Pose)], ext: &mut ExtFrame, outlines:&[(usize,V3,[Mat4;4])]) {
        type Key = (String, Option<usize>, u8, bool, usize, bool);
        let light = sunlight(&self.stage);
        let mut merged: BTreeMap<Key, ExtMeshData> = BTreeMap::new();
        let mut tris = 0usize;
        for (a, pose) in poses {
            let Some(m) = &self.models[*a] else { continue };
            gpu.actor_textures(&m.asset);
            let paper = m.paper.is_some();
            let sky = if paper {
                let p = pose.root.transform_point([0.; 3]);
                let cover = |x,z| self.stage.ground_y(p[0]+x,p[2]+z) > p[1]+0.1;
                if cover(0.,0.) {
                    14 - [(1.,0.),(-1.,0.),(0.,1.),(0.,-1.)].into_iter().filter(|&(x,z)| cover(x,z)).count() as u8
                } else { self.stage.skylight(p.map(|v|v.floor() as i32)) }
            } else { 15 };
            let geo = pose.geometry(&m.asset.model);
            for b in &geo.batches {
                let blend = match b.material.blend {
                    studio_model::Blend::Translucent => 1u8,
                    studio_model::Blend::Additive => 2,
                    _ => 0,
                };
                let inst = if blend == 1 || outlines.iter().any(|(i,_,_)| i==a) { *a } else { usize::MAX };
                let mesh = merged.entry((m.asset.key.clone(), b.material.texture, blend, b.material.fullbright, inst, paper)).or_default();
                let base = mesh.vertex_count() as u32;
                let lm = if b.material.fullbright { light.lightmap(15,15) } else { light.lightmap(0,sky) };
                for v in &b.vertices {
                    let mut color = b.color;
                    if paper {
                        let k = entity_shade(v.normal);
                        for c in 0..3 { color[c] *= lm[c] * k; }
                    }
                    mesh.push_vertex(v.position, v.uv, color);
                }
                mesh.indices.extend(b.indices.iter().map(|i| i + base));
                tris += b.indices.len() / 3;
            }
        }
        let mut draws = 0;
        for ((key, tex, blend, fullbright, inst, paper), mesh) in merged {
            let Some(id) = gpu.dyn_mesh(&mesh) else { continue };
            let mut mat = match blend {
                2 => ExtMaterial::additive().with_phase(DrawPhase::AfterTransparent),
                1 => ExtMaterial::alpha().sorted_by_depth(true).with_phase(DrawPhase::AfterTransparent),
                _ => ExtMaterial::opaque(),
            };
            if paper && blend == 1 {
                mat = mat.with_depth(true,true).with_alpha_cutoff(0.1).with_coverage_filter();
            }
            if paper || fullbright {
                mat = mat.with_shading(Shading::Unlit);
            }
            let mut d = ExtDraw::new(id, Mat4::IDENTITY, mat);
            if let Some(t) = tex.and_then(|i| gpu.actor_tex.get(&key).and_then(|v| v.get(i).copied().flatten())) {
                d = d.with_texture(t);
            }
            let texture=d.texture;
            ext.draws.push(d);
            draws += 1;
            for (_,rgb,transforms) in outlines.iter().filter(|(i,_,_)|*i==inst) {
                for &transform in transforms {
                    let mut border=ExtDraw::new(id,transform,ExtMaterial::opaque().with_shading(Shading::Silhouette))
                        .with_color([rgb[0],rgb[1],rgb[2],1.]);
                    border.texture=texture;
                    ext.draws.push(border);
                    draws+=1;
                }
            }
        }
        let st = &mut gpu.actor_stats;
        st.last_instances = poses.len();
        st.last_draws = draws;
        st.last_triangles = tris;
        st.frames += 1;
    }

    fn draw_choreo(&self, gpu: &mut Gpu, cd: &crate::fx::ChoreoDraw, frame: &mut Frame) {
        let base = self.vis_dir.clone();
        let Some(plan) = gpu.choreo_plan(&base, &cd.path) else { return };
        let Ok(f) = plan.sample(cd.local_tick, &studio_choreography::Viewer::spectator()) else { return };
        let root = Mat4::translation(cd.origin) * Mat4::rotation_y(cd.yaw);
        for d in f.draws.iter().filter(|d| !cd.exclude.contains(&d.object)) {
            let mut cols = [[0.0f32; 4]; 4];
            for c in 0..4 {
                for r in 0..4 {
                    cols[c][r] = d.matrix[c * 4 + r];
                }
            }
            let m = root * Mat4::from_cols(cols);
            let color = [d.color[0] as f32, d.color[1] as f32, d.color[2] as f32, d.alpha as f32];
            let mut c = Cube::new([-0.5; 3], [0.5; 3]).with_transform(m).with_color(color).with_emissive(if d.emissive { 1.0 } else { 0.0 });
            if d.alpha < 0.99 {
                c = c.with_blend(BlendMode::Alpha);
            }
            frame.cubes.push(c);
        }
    }
}

fn quant(e: f32) -> f32 {
    (e.clamp(0.0, 1.0) * 10.0).round() / 10.0
}

pub fn project(cam: &Cam, aspect: f32, p: V3) -> Option<[f32; 3]> {
    let f = math::norm(math::sub(cam.target, cam.eye));
    let r = math::norm(math::cross(f, [0.0, 1.0, 0.0]));
    let u = math::cross(r, f);
    let o = math::sub(p, cam.eye);
    let z = math::dot(o, f);
    if z <= 0.05 {
        return None;
    }
    let tv = (cam.fov.to_radians() * 0.5).tan();
    let x = math::dot(o, r) / (z * tv * aspect);
    let y = math::dot(o, u) / (z * tv);
    Some([x, y, z])
}

pub fn opts_default() -> FrameOpts {
    FrameOpts { particles: true, fp_actor: None, hp_bars: true }
}

#[allow(dead_code)]
fn _unused(_: V3) {}
