//! 舞台 `studio.director.stage` v1：回放本身不含地形，舞台独立描述并与回放的 pos.y 对齐。
//!
//! 舞台是方块列高度图 + 装饰（立柱、拱、晶簇、树、水池）。同一份数据同时用于：
//! 渲染（方块）、贴花投影（spatial-fx `Ground`）、镜头遮挡射线检测、演员落地诊断。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::diag::Diags;
use crate::math::{self, hash01, V3};
use crate::replay::terrain::{point_aabb_dist, seg_aabb, Terrain};

pub const FORMAT: &str = "studio.director.stage";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageDoc {
    pub format: String,
    pub version: u32,
    pub id: String,
    /// `[minX, minZ, maxX, maxZ]`（含 min，不含 max）。
    pub bounds: [i32; 4],
    #[serde(default)]
    pub base_y: i32,
    /// 地表以下渲染几层（只画暴露面）。
    #[serde(default = "d_depth")]
    pub floor_depth: i32,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub sky: Option<Sky>,
    /// 未指定天空美术时，用主世界晴天（默认正午）。显式 sky 始终保留。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_of_day: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clouds: Option<bool>,
    /// 回放按 Paper 的展示体、名牌、预警和投射物绘制。未指定时沿用舞台原有的表现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper: Option<bool>,
    pub features: Vec<Feature>,
}

fn d_depth() -> i32 {
    3
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sky {
    pub zenith: [f32; 3],
    pub horizon: [f32; 3],
    pub ground: [f32; 3],
    #[serde(default)]
    pub fog: Option<[f32; 5]>,
    #[serde(default)]
    pub sun_dir: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Feature {
    /// 区域内全部列设为某高度与材质。`round` 时取内切椭圆。
    #[serde(rename_all = "camelCase")]
    Fill { min: [i32; 2], max: [i32; 2], height: i32, material: String, #[serde(default)] round: bool },
    /// 圆形竞技场地面，`ringMaterial` 每隔 `ringEvery` 格画一圈。
    #[serde(rename_all = "camelCase")]
    Floor { center: [f32; 2], radius: f32, height: i32, material: String, #[serde(default)] ring_material: Option<String>, #[serde(default = "d_ring")] ring_every: f32 },
    /// 外圈崖壁：距中心 `radius` 外高度随噪声爬升到 `height`；`openings` 为低矮缺口的方向（度，studio yaw）。
    #[serde(rename_all = "camelCase")]
    Rim { center: [f32; 2], radius: f32, height: i32, material: String, #[serde(default)] top_material: Option<String>, #[serde(default)] openings: Vec<[f32; 2]> },
    /// 立柱（方块列，会挡视线）。
    #[serde(rename_all = "camelCase")]
    Pillar { at: [i32; 2], height: i32, #[serde(default = "d_one")] size: i32, material: String, #[serde(default)] broken: bool },
    /// 悬空拱梁：从 a 到 b 的一排方块，高度 `y`。
    #[serde(rename_all = "camelCase")]
    Arch { from: [i32; 2], to: [i32; 2], y: i32, material: String },
    /// 台阶：从 `at` 沿 `dir` 方向逐格升高。
    #[serde(rename_all = "camelCase")]
    Stairs { at: [i32; 2], dir: [i32; 2], steps: i32, width: i32, base: i32, material: String },
    /// 水池（半透明水面，略低于地面）。
    #[serde(rename_all = "camelCase")]
    Pool { min: [i32; 2], max: [i32; 2], level: i32 },
    /// 装饰晶簇（网格，非方块；用于遮挡检测的包围球）。
    #[serde(rename_all = "camelCase")]
    Crystal { at: [f32; 3], height: f32, #[serde(default = "d_tilt")] tilt: f32, color: [f32; 3], #[serde(default = "d_count")] count: u32 },
    /// 方块树。
    #[serde(rename_all = "camelCase")]
    Tree { at: [i32; 2], height: i32 },
    /// 随机散布小装饰（草、碎石），纯视觉。
    #[serde(rename_all = "camelCase")]
    Scatter { min: [i32; 2], max: [i32; 2], density: f32, material: String },
    /// 未知类型保留，不报错（进诊断）。
    #[serde(other)]
    Unknown,
}

fn d_ring() -> f32 {
    4.0
}
fn d_one() -> i32 {
    1
}
fn d_tilt() -> f32 {
    12.0
}
fn d_count() -> u32 {
    5
}

/// 材质表：程序化 16×16 贴图在图集中的格子 + 基色。只能在尾部追加（下标即图集格子，旧画面依赖它）。
pub const MATERIALS: &[&str] = &[
    "tile", "stone", "mossy", "grass", "dirt", "slate", "sand", "water", "crystal", "wood", "leaves", "gold", "dark_tile", "rune", "basalt", "stone_bricks", "deepslate_bricks",
];

/// 回放地形材质（通常是 `minecraft:*` 方块 id）→ 图集材质。认不出返回 None（调用方给诊断后用 stone）。
pub fn terrain_material(name: &str) -> Option<usize> {
    let n = name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase();
    if let Some(i) = MATERIALS.iter().position(|m| *m == n) {
        return Some(i);
    }
    let rules: &[(&[&str], &str)] = &[
        (&["basalt", "blackstone", "deepslate", "obsidian"], "basalt"),
        (&["brick", "chiseled", "polished_andesite", "polished_diorite", "polished_granite"], "stone_bricks"),
        (&["moss"], "mossy"),
        (&["cobble", "stone", "andesite", "diorite", "granite", "tuff", "gravel"], "stone"),
        (&["planks", "log", "wood", "fence", "stem"], "wood"),
        (&["leaves"], "leaves"),
        (&["sand"], "sand"),
        (&["dirt", "mud", "podzol"], "dirt"),
        (&["grass"], "grass"),
        (&["slate", "shale"], "slate"),
        (&["gold"], "gold"),
        (&["glass", "amethyst", "crystal", "quartz", "prismarine"], "crystal"),
        (&["water"], "water"),
    ];
    rules.iter().find(|(keys, _)| keys.iter().any(|k| n.contains(k))).map(|(_, m)| material_index(m))
}

pub fn material_index(name: &str) -> usize {
    MATERIALS.iter().position(|m| *m == name).unwrap_or(1)
}

#[derive(Debug, Clone, Copy)]
pub struct Column {
    /// 顶面方块的 y（顶面高度 = top + 1）。
    pub top: i32,
    pub material: usize,
    /// 顶面材质（例如草顶）。
    pub top_material: usize,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub pos: [i32; 3],
    pub material: usize,
}

#[derive(Debug, Clone)]
pub struct CrystalDeco {
    pub at: V3,
    pub height: f32,
    pub tilt: f32,
    pub color: [f32; 3],
    pub count: u32,
}

/// 回放地形里的一个真实盒体（世界坐标，不对齐方块网格）。
#[derive(Debug, Clone)]
pub struct StageBox {
    pub id: String,
    pub min: V3,
    pub max: V3,
    pub material: usize,
    /// 是否参与玩法（碰撞 / 视线）；false 的只画、只挡镜头。
    pub active: bool,
}

pub struct Stage {
    pub doc: StageDoc,
    pub columns: HashMap<(i32, i32), Column>,
    /// 高度图之外的悬空/附加方块（拱、树叶、残柱顶）。
    pub extra: Vec<Block>,
    pub extra_set: HashMap<(i32, i32, i32), usize>,
    pub pools: Vec<([i32; 2], [i32; 2], i32)>,
    pub crystals: Vec<CrystalDeco>,
    pub scatter: Vec<(V3, usize, f32)>,
    pub warnings: Vec<String>,
    /// 回放地形盒体（[`Stage::apply_terrain`] 合并进来；无地形时为空，旧舞台行为不变）。
    pub boxes: Vec<StageBox>,
    /// 合并进来的地形内容摘要；参与 [`Stage::render_key`]。
    pub terrain_key: Option<u64>,
}

pub fn load_str(src: &str) -> Result<Stage, String> {
    let doc: StageDoc = serde_json::from_str(src).map_err(|e| format!("stage JSON 无效：{e}"))?;
    Ok(Stage::build(doc))
}

pub fn load_file(path: &std::path::Path) -> Result<Stage, String> {
    let s = std::fs::read_to_string(path).map_err(|e| format!("读取 {}：{e}", path.display()))?;
    load_str(&s)
}

impl Stage {
    pub fn build(doc: StageDoc) -> Stage {
        let mut warnings = Vec::new();
        if doc.format != FORMAT {
            warnings.push(format!("stage format 应为 {FORMAT}"));
        }
        let [x0, z0, x1, z1] = doc.bounds;
        let mut columns = HashMap::new();
        for x in x0..x1 {
            for z in z0..z1 {
                columns.insert((x, z), Column { top: doc.base_y - 1, material: material_index("dirt"), top_material: material_index("grass") });
            }
        }
        let mut st = Stage {
            doc: doc.clone(),
            columns,
            extra: Vec::new(),
            extra_set: HashMap::new(),
            pools: Vec::new(),
            crystals: Vec::new(),
            scatter: Vec::new(),
            warnings,
            boxes: Vec::new(),
            terrain_key: None,
        };
        let seed = doc.seed;
        for (fi, f) in doc.features.iter().enumerate() {
            match f {
                Feature::Fill { min, max, height, material, round } => {
                    let m = material_index(material);
                    let (cx, cz) = ((min[0] + max[0]) as f32 * 0.5, (min[1] + max[1]) as f32 * 0.5);
                    let (rx, rz) = ((max[0] - min[0]) as f32 * 0.5, (max[1] - min[1]) as f32 * 0.5);
                    for x in min[0]..max[0] {
                        for z in min[1]..max[1] {
                            if *round {
                                let dx = (x as f32 + 0.5 - cx) / rx;
                                let dz = (z as f32 + 0.5 - cz) / rz;
                                if dx * dx + dz * dz > 1.0 {
                                    continue;
                                }
                            }
                            st.set(x, z, height - 1, m, m);
                        }
                    }
                }
                Feature::Floor { center, radius, height, material, ring_material, ring_every } => {
                    let m = material_index(material);
                    let rm = ring_material.as_deref().map(material_index).unwrap_or(m);
                    for (&(x, z), _) in st.columns.clone().iter() {
                        let d = ((x as f32 + 0.5 - center[0]).powi(2) + (z as f32 + 0.5 - center[1]).powi(2)).sqrt();
                        if d <= *radius {
                            let ring = (d / ring_every).fract();
                            let top = if ring < 1.0 / ring_every.max(1.0) && d > 1.5 { rm } else { m };
                            st.set(x, z, height - 1, m, top);
                        }
                    }
                }
                Feature::Rim { center, radius, height, material, top_material, openings } => {
                    let m = material_index(material);
                    let tm = top_material.as_deref().map(material_index).unwrap_or(m);
                    for (&(x, z), c) in st.columns.clone().iter() {
                        let dx = x as f32 + 0.5 - center[0];
                        let dz = z as f32 + 0.5 - center[1];
                        let d = (dx * dx + dz * dz).sqrt();
                        if d <= *radius {
                            continue;
                        }
                        let ang = math::yaw_of([dx, 0.0, dz]);
                        let mut open = 1.0f32;
                        for o in openings {
                            let w = (math::wrap_deg(ang - o[0]).abs() / o[1].max(1.0)).min(1.0);
                            open = open.min(w);
                        }
                        let n = hash01(seed ^ ((x as i64 as u64) << 20) ^ (z as i64 as u64) ^ 0xA11)
                            * 0.6
                            + math::vnoise(seed ^ 77, ang / 18.0) * 0.4;
                        let rise = ((d - radius) / 3.0).min(1.0);
                        let h = (*height as f32 * rise * (0.55 + 0.45 * n) * (0.25 + 0.75 * open)).round() as i32;
                        let top = (c.top + h).max(c.top);
                        st.set(x, z, top, m, tm);
                    }
                }
                Feature::Pillar { at, height, size, material, broken } => {
                    let m = material_index(material);
                    for dx in 0..*size {
                        for dz in 0..*size {
                            let (x, z) = (at[0] + dx, at[1] + dz);
                            let base = st.top(x, z);
                            let cut = if *broken { (hash01(seed ^ (fi as u64 * 31 + (dx * 3 + dz) as u64)) * 2.5) as i32 } else { 0 };
                            st.set(x, z, base + height - cut, m, m);
                        }
                    }
                }
                Feature::Arch { from, to, y, material } => {
                    let m = material_index(material);
                    let n = (to[0] - from[0]).abs().max((to[1] - from[1]).abs()).max(1);
                    for i in 0..=n {
                        let x = from[0] + (to[0] - from[0]) * i / n;
                        let z = from[1] + (to[1] - from[1]) * i / n;
                        st.add_block([x, *y, z], m);
                    }
                }
                Feature::Stairs { at, dir, steps, width, base, material } => {
                    let m = material_index(material);
                    let side = [-dir[1], dir[0]];
                    for s in 0..*steps {
                        for w in 0..*width {
                            let x = at[0] + dir[0] * s + side[0] * w;
                            let z = at[1] + dir[1] * s + side[1] * w;
                            st.set(x, z, base + s, m, m);
                        }
                    }
                }
                Feature::Pool { min, max, level } => {
                    for x in min[0]..max[0] {
                        for z in min[1]..max[1] {
                            st.set(x, z, level - 2, material_index("sand"), material_index("sand"));
                        }
                    }
                    st.pools.push((*min, *max, *level));
                }
                Feature::Crystal { at, height, tilt, color, count } => {
                    st.crystals.push(CrystalDeco { at: *at, height: *height, tilt: *tilt, color: *color, count: *count });
                }
                Feature::Tree { at, height } => {
                    let base = st.top(at[0], at[1]);
                    st.set(at[0], at[1], base + height, material_index("wood"), material_index("wood"));
                    let top = base + height;
                    let lv = material_index("leaves");
                    for dx in -2i32..=2 {
                        for dz in -2i32..=2 {
                            for dy in -1i32..=1 {
                                let r = dx.abs() + dz.abs() + dy.abs().max(0) * 2;
                                if r <= 3 && !(dx == 0 && dz == 0 && dy <= 0) {
                                    st.add_block([at[0] + dx, top + dy, at[1] + dz], lv);
                                }
                            }
                        }
                    }
                    st.add_block([at[0], top + 2, at[1]], lv);
                }
                Feature::Scatter { min, max, density, material } => {
                    let m = material_index(material);
                    for x in min[0]..max[0] {
                        for z in min[1]..max[1] {
                            let h = hash01(seed ^ 0x5CA7 ^ ((x as i64 as u64) << 24) ^ (z as i64 as u64));
                            if h < *density {
                                let y = st.top(x, z) + 1;
                                let jx = hash01((h * 1e6) as u64) * 0.6 + 0.2;
                                let jz = hash01((h * 3e6) as u64) * 0.6 + 0.2;
                                st.scatter.push(([x as f32 + jx, y as f32, z as f32 + jz], m, 0.2 + h / density * 0.3));
                            }
                        }
                    }
                }
                Feature::Unknown => st.warnings.push(format!("features[{fi}] 未知 kind，已忽略")),
            }
        }
        st
    }

    fn set(&mut self, x: i32, z: i32, top: i32, m: usize, tm: usize) {
        self.columns.insert((x, z), Column { top, material: m, top_material: tm });
    }

    fn add_block(&mut self, p: [i32; 3], m: usize) {
        if let Some(&i) = self.extra_set.get(&(p[0], p[1], p[2])) {
            self.extra[i].material = m;
            return;
        }
        self.extra_set.insert((p[0], p[1], p[2]), self.extra.len());
        self.extra.push(Block { pos: p, material: m });
    }

    /// 列顶方块 y；没有列时返回 base_y - 1。
    pub fn top(&self, x: i32, z: i32) -> i32 {
        self.columns.get(&(x, z)).map(|c| c.top).unwrap_or(self.doc.base_y - 1)
    }

    /// 站立高度（顶面）。
    pub fn ground_y(&self, x: f32, z: f32) -> f32 {
        (self.top(x.floor() as i32, z.floor() as i32) + 1) as f32
    }

    /// GPU 静态几何的缓存键：舞台 id + 地形摘要。多个回放共用一个舞台但地形不同时不会串场。
    pub fn render_key(&self) -> String {
        let mut key = self.doc.id.clone();
        if let Some(t) = self.doc.time_of_day { key.push_str(&format!("#sun:{t}")); }
        if let Some(k) = self.terrain_key { key.push_str(&format!("#terrain:{k:016x}")); }
        key
    }

    /// 把回放的地形盒体按真实坐标并进舞台。只增加盒体，不改高度图（贴花、落地高度、旧画面都不受影响）；
    /// 与舞台对不上的地方（地面高度、悬空、缝隙、出界、未知材质）逐条进诊断。
    pub fn apply_terrain(&mut self, t: &Terrain, d: &mut Diags) {
        let floor = t.floor as f32;
        let [x0, z0, x1, z1] = self.doc.bounds;
        let mut unknown = std::collections::BTreeSet::new();
        for o in &t.obstacles {
            let at = format!("terrain/{}", o.id);
            let (min, max) = (o.min_f(), o.max_f());
            let material = match o.material.as_deref() {
                Some(m) => terrain_material(m).unwrap_or_else(|| {
                    unknown.insert(m.to_string());
                    material_index("stone")
                }),
                None => material_index(if o.active { "stone" } else { "stone_bricks" }),
            };
            // 盒体底面与舞台地面：挡移动的盒体悬空或埋进地里，画面和模拟会对不上。
            let cx = (min[0] + max[0]) * 0.5;
            let cz = (min[2] + max[2]) * 0.5;
            let gy = self.ground_y(cx, cz);
            if o.active && (min[1] - gy).abs() > 0.01 {
                d.warn("terrain.groundMismatch", at.clone(), format!("障碍 \"{}\" 底面 y={} 与舞台地面 {gy} 不一致（舞台与回放 floor 可能错位）", o.id, min[1]));
            }
            if min[0] < x0 as f32 || min[2] < z0 as f32 || max[0] > x1 as f32 || max[2] > z1 as f32 {
                d.warn("terrain.outOfStage", at.clone(), format!("障碍 \"{}\" 超出舞台范围 {:?}，超出部分下方没有地面", o.id, self.doc.bounds));
            }
            self.boxes.push(StageBox { id: o.id.clone(), min, max, material, active: o.active });
        }
        if !unknown.is_empty() {
            let list: Vec<String> = unknown.into_iter().collect();
            d.info("terrain.material", "terrain", format!("未识别的材质按 stone 绘制：{}", list.join(", ")));
        }
        let c = self.center();
        let ground = self.ground_y(c[0], c[2]);
        if (ground - floor).abs() > 0.01 {
            d.warn("terrain.floorMismatch", "terrain.floor", format!("回放 terrain.floor={floor} 与舞台中心地面 {ground} 不一致；盒体仍按回放坐标绘制"));
        }
        // 盒体之间：悬空（不着地也不贴着别的盒体）与细缝（两盒几乎相接却差一点）都是错位。
        const EPS: f32 = 1e-3;
        for (i, a) in self.boxes.iter().enumerate() {
            let on_ground = (a.min[1] - self.ground_y((a.min[0] + a.max[0]) * 0.5, (a.min[2] + a.max[2]) * 0.5)).abs() <= 0.01;
            let mut touching = false;
            for (j, b) in self.boxes.iter().enumerate() {
                if i == j {
                    continue;
                }
                let gap: Vec<f32> = (0..3).map(|k| (b.min[k] - a.max[k]).max(a.min[k] - b.max[k])).collect();
                let max_gap = gap.iter().cloned().fold(f32::MIN, f32::max);
                if max_gap <= EPS {
                    touching = true;
                } else if max_gap < 0.25 && gap.iter().filter(|g| **g <= EPS).count() == 2 && i < j {
                    d.warn("terrain.gap", format!("terrain/{}", a.id), format!("障碍 \"{}\" 与 \"{}\" 之间有 {max_gap:.3} 格的细缝（几乎相接却没对齐）", a.id, b.id));
                }
            }
            if !on_ground && !touching {
                d.warn("terrain.floating", format!("terrain/{}", a.id), format!("障碍 \"{}\"（active={}）既不着地也不贴着其他盒体，会悬空显示", a.id, a.active));
            }
        }
        self.terrain_key = Some(t.fingerprint());
    }

    /// 点是否在实体里（方块或地形盒体）。
    pub fn blocked_point(&self, p: V3) -> bool {
        self.solid(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32) || self.boxes.iter().any(|b| point_aabb_dist(p, b.min, b.max) <= 0.0)
    }

    /// 点到最近地形盒体的距离（没有盒体为 +∞）。
    pub fn box_clearance(&self, p: V3) -> f32 {
        self.boxes.iter().map(|b| point_aabb_dist(p, b.min, b.max)).fold(f32::INFINITY, f32::min)
    }

    /// 镜头前景探测：射线 a→b 首次碰到"高出地面"的东西（地面以上的方块、地形盒体、晶簇）的参数。地面本身不算。
    pub fn raised_hit(&self, a: V3, b: V3) -> Option<f32> {
        let d = math::sub(b, a);
        let l = math::len(d);
        if l < 1e-3 {
            return None;
        }
        let mut best: Option<f32> = None;
        let steps = (l / 0.25).ceil() as i32;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let p = math::add(a, math::mul(d, t));
            let y = p[1].floor() as i32;
            if y >= self.doc.base_y && self.solid(p[0].floor() as i32, y, p[2].floor() as i32) {
                best = Some(t);
                break;
            }
        }
        for bx in &self.boxes {
            if let Some(t) = seg_aabb(a, b, bx.min, bx.max) {
                best = Some(best.map_or(t, |x| x.min(t)));
            }
        }
        for c in &self.crystals {
            let center = [c.at[0], c.at[1] + c.height * 0.45, c.at[2]];
            if let Some(t) = ray_sphere(a, b, center, c.height * 0.35) {
                best = Some(best.map_or(t, |x| x.min(t)));
            }
        }
        best
    }

    pub fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        if let Some(c) = self.columns.get(&(x, z)) {
            if y <= c.top && y > c.top - 64 {
                return true;
            }
        }
        self.extra_set.contains_key(&(x, y, z))
    }

    pub fn center(&self) -> V3 {
        let [x0, z0, x1, z1] = self.doc.bounds;
        [(x0 + x1) as f32 * 0.5, self.doc.base_y as f32, (z0 + z1) as f32 * 0.5]
    }

    /// 射线 a→b 是否被方块或晶簇挡住；返回被挡位置的参数 t∈(0,1)。
    /// 以 0.25 格步进的 DDA 近似，足够镜头使用。
    pub fn occluded(&self, a: V3, b: V3, end_margin: f32) -> Option<f32> {
        let d = math::sub(b, a);
        let l = math::len(d);
        if l < 1e-3 {
            return None;
        }
        let steps = (l / 0.25).ceil() as i32;
        for i in 1..steps {
            let t = i as f32 / steps as f32;
            if t * l > l - end_margin {
                break;
            }
            let p = math::add(a, math::mul(d, t));
            if self.solid(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32) {
                return Some(t);
            }
        }
        for c in &self.crystals {
            let center = [c.at[0], c.at[1] + c.height * 0.45, c.at[2]];
            if let Some(t) = ray_sphere(a, b, center, c.height * 0.35) {
                if t * l < l - end_margin {
                    return Some(t);
                }
            }
        }
        // 地形盒体：解析的线段-盒体求交，0.05 厚的墙也不会漏。
        for bx in &self.boxes {
            if let Some(t) = seg_aabb(a, b, bx.min, bx.max) {
                if t * l < l - end_margin {
                    return Some(t);
                }
            }
        }
        None
    }
}

/// 线段 a→b 与球的首个交点参数。
pub fn ray_sphere(a: V3, b: V3, c: V3, r: f32) -> Option<f32> {
    let d = math::sub(b, a);
    let f = math::sub(a, c);
    let aa = math::dot(d, d);
    let bb = 2.0 * math::dot(f, d);
    let cc = math::dot(f, f) - r * r;
    let disc = bb * bb - 4.0 * aa * cc;
    if disc < 0.0 || aa < 1e-9 {
        return None;
    }
    let s = disc.sqrt();
    let t1 = (-bb - s) / (2.0 * aa);
    let t2 = (-bb + s) / (2.0 * aa);
    if (0.0..=1.0).contains(&t1) {
        Some(t1)
    } else if t1 < 0.0 && t2 > 0.0 {
        Some(0.0)
    } else {
        None
    }
}

impl studio_spatial_fx::Ground for Stage {
    fn height_at(&self, x: f64, z: f64) -> Option<f64> {
        Some(self.ground_y(x as f32, z as f32) as f64)
    }
    fn column_size(&self) -> Option<f64> {
        Some(1.0)
    }
}

/// 程序化 16×16 方块贴图图集（8×2 格，128×32）。全部在代码里生成，不含任何外部资源。
pub fn build_atlas() -> (u32, u32, Vec<u8>) {
    let (w, h) = (16 * 8u32, 16 * MATERIALS.len().div_ceil(8) as u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    for (mi, name) in MATERIALS.iter().enumerate() {
        let ox = (mi as u32 % 8) * 16;
        let oy = (mi as u32 / 8) * 16;
        for y in 0..16u32 {
            for x in 0..16u32 {
                let n = hash01((mi as u64) << 16 ^ (x as u64) << 8 ^ y as u64);
                let n2 = hash01((mi as u64 + 99) << 16 ^ ((x / 2) as u64) << 8 ^ (y / 2) as u64);
                let c: [f32; 3] = match *name {
                    "tile" => {
                        let edge = x == 0 || y == 0 || (x == 8 && y < 8) || (y == 8) || (x == 15 && y >= 8);
                        let b = 0.62 + n * 0.08 - if edge { 0.16 } else { 0.0 };
                        [b * 0.98, b * 0.97, b * 1.02]
                    }
                    "dark_tile" => {
                        let edge = x == 0 || y == 0 || x == 15 || y == 15;
                        let b = 0.30 + n * 0.06 + if edge { 0.08 } else { 0.0 };
                        [b * 0.9, b * 0.92, b * 1.1]
                    }
                    "rune" => {
                        let ring = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt();
                        let glow = (ring - 5.5).abs() < 0.8 || (x == 7 || x == 8) && (3..13).contains(&y);
                        if glow { [0.55, 0.85, 1.0] } else { let b = 0.32 + n * 0.05; [b * 0.9, b * 0.92, b * 1.1] }
                    }
                    "stone" => {
                        let b = 0.48 + n * 0.12 + n2 * 0.06;
                        [b, b, b * 1.02]
                    }
                    "mossy" => {
                        let moss = n2 > 0.55;
                        let b = 0.45 + n * 0.1;
                        if moss { [0.30 + n * 0.08, 0.48 + n * 0.1, 0.22] } else { [b, b, b] }
                    }
                    "grass" => [0.30 + n * 0.08, 0.55 + n * 0.12, 0.24 + n2 * 0.05],
                    "dirt" => [0.42 + n * 0.08, 0.30 + n * 0.06, 0.20 + n * 0.04],
                    "slate" => {
                        let b = 0.26 + n * 0.08 + if y % 4 == 0 { -0.05 } else { 0.0 };
                        [b * 0.95, b, b * 1.12]
                    }
                    "sand" => [0.80 + n * 0.08, 0.74 + n * 0.08, 0.55 + n * 0.06],
                    "water" => [0.20, 0.45 + n * 0.08, 0.75 + n * 0.08],
                    "crystal" => [0.55 + n * 0.2, 0.80 + n * 0.1, 0.95],
                    "wood" => {
                        let b = 0.40 + if x % 4 == 0 { -0.08 } else { n * 0.06 };
                        [b, b * 0.72, b * 0.45]
                    }
                    "leaves" => [0.18 + n * 0.08, 0.42 + n * 0.14, 0.20 + n * 0.05],
                    "gold" => [0.85 + n * 0.1, 0.68 + n * 0.1, 0.25],
                    "basalt" => {
                        // 竖向纹理的深灰玄武岩。
                        let streak = hash01((mi as u64) << 16 ^ (x as u64) << 4) * 0.06;
                        let b = 0.24 + n * 0.05 + streak + if x % 5 == 0 { -0.04 } else { 0.0 };
                        [b * 0.98, b, b * 1.06]
                    }
                    "deepslate_bricks" => {
                        let joint = y % 8 == 7 || (x + (y / 8) * 8) % 16 == 15;
                        let b = if joint { 0.14 } else { 0.24 + n * 0.07 + n2 * 0.05 };
                        [b; 3]
                    }
                    "stone_bricks" => {
                        let row = y / 4;
                        let off = if row % 2 == 0 { 0 } else { 4 };
                        let mortar = y % 4 == 3 || (x + off) % 8 == 7;
                        let b = if mortar { 0.36 } else { 0.55 + n * 0.08 + n2 * 0.04 };
                        [b, b * 0.99, b * 0.97]
                    }
                    _ => [1.0, 0.0, 1.0],
                };
                let i = (((oy + y) * w + ox + x) * 4) as usize;
                px[i] = (c[0].clamp(0.0, 1.0) * 255.0) as u8;
                px[i + 1] = (c[1].clamp(0.0, 1.0) * 255.0) as u8;
                px[i + 2] = (c[2].clamp(0.0, 1.0) * 255.0) as u8;
                px[i + 3] = 255;
            }
        }
    }
    (w, h, px)
}

pub fn atlas_uv(material: usize) -> [f32; 4] {
    let (cx, cy) = ((material % 8) as f32, (material / 8) as f32);
    let h = 16. * MATERIALS.len().div_ceil(8) as f32;
    let e = 0.02;
    [(cx * 16.0 + e) / 128.0, (cy * 16.0 + e) / h, ((cx + 1.0) * 16.0 - e) / 128.0, ((cy + 1.0) * 16.0 - e) / h]
}

pub fn to_value(doc: &StageDoc) -> Value {
    serde_json::to_value(doc).unwrap_or(Value::Null)
}
