//! 回放里的场地描述 `terrain`（`model: "xz-boxes"`，见 docs/combat-terrain.md §7）：宽容解析 + 纯几何查询。
//!
//! 两类查询刻意分开：
//! - **玩法视线**（[`Terrain::visible_from`]）：与战斗核心一致，只看 `active` 且挡视线的盒体，在 XZ 平面判断，盒体内收 1e-6，
//!   中心与两侧 ±0.75r 三条线有一条通即可见。用于核对回放里的 `area.covered` 等字段。
//! - **镜头遮挡**（[`seg_aabb`]）：凡是画出来的盒体（含 `active: false` 的门楣）都按真实 3D 盒体挡镜头。

use std::collections::HashSet;

use serde_json::Value;

use crate::diag::Diags;
use crate::math::V3;

pub const MODEL: &str = "xz-boxes";
const SHRINK: f64 = 1e-6;

#[derive(Debug, Clone, PartialEq)]
pub struct Obstacle {
    pub id: String,
    pub name: String,
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub blocks_move: bool,
    pub blocks_sight: bool,
    /// 回放声明的 `active`（缺省按几何推断）：是否参与模拟的碰撞与视线。`false` 的盒体只用于显示。
    pub active: bool,
    pub material: Option<String>,
    pub tags: Vec<String>,
}

impl Obstacle {
    pub fn min_f(&self) -> V3 {
        self.min.map(|v| v as f32)
    }
    pub fn max_f(&self) -> V3 {
        self.max.map(|v| v as f32)
    }
    /// 是否与行走层 `[floor, floor + layer)` 相交。
    pub fn on_layer(&self, floor: f64, layer: f64) -> bool {
        self.min[1] < floor + layer && self.max[1] > floor
    }
    pub fn contains_xz(&self, x: f64, z: f64, margin: f64) -> bool {
        x > self.min[0] + margin && x < self.max[0] - margin && z > self.min[2] + margin && z < self.max[2] - margin
    }
    /// 点到盒体 XZ 矩形的距离（在内部为 0）。
    pub fn dist_xz(&self, x: f64, z: f64) -> f64 {
        let dx = (self.min[0] - x).max(0.0).max(x - self.max[0]);
        let dz = (self.min[2] - z).max(0.0).max(z - self.max[2]);
        (dx * dx + dz * dz).sqrt()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Terrain {
    pub model: String,
    pub floor: f64,
    pub layer_height: f64,
    pub obstacles: Vec<Obstacle>,
}

fn arr3(v: Option<&Value>) -> Option<[f64; 3]> {
    let a = v?.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let mut o = [0.0; 3];
    for i in 0..3 {
        o[i] = a[i].as_f64().filter(|x| x.is_finite())?;
    }
    Some(o)
}

impl Terrain {
    /// 解析回放顶层 `terrain`。结构不对的障碍丢弃并给出诊断，不中断载入；整块不可用时返回 None。
    pub fn parse(v: &Value, d: &mut Diags) -> Option<Terrain> {
        let Some(obj) = v.as_object() else {
            d.warn("terrain.invalid", "terrain", "terrain 不是对象，按无地形处理");
            return None;
        };
        let model = obj.get("model").and_then(Value::as_str).unwrap_or(MODEL).to_string();
        if model != MODEL {
            d.warn("terrain.model", "terrain.model", format!("未知场地模型 \"{model}\"，仍按 {MODEL} 解析盒体"));
        }
        let floor = obj.get("floor").and_then(Value::as_f64).filter(|f| f.is_finite());
        let layer_height = obj.get("layerHeight").and_then(Value::as_f64).filter(|f| f.is_finite() && *f > 0.0).unwrap_or(2.0);
        let mut obstacles = Vec::new();
        let mut ids = HashSet::new();
        let list = obj.get("obstacles").and_then(Value::as_array).cloned().unwrap_or_default();
        if obj.get("obstacles").is_some_and(|o| !o.is_array()) {
            d.warn("terrain.invalid", "terrain.obstacles", "obstacles 不是数组，忽略");
        }
        for (i, o) in list.iter().enumerate() {
            let at = format!("terrain.obstacles[{i}]");
            let id = o.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("#{i}"));
            let (Some(min), Some(max)) = (arr3(o.get("min")), arr3(o.get("max"))) else {
                d.warn("terrain.obstacle", at, format!("障碍 \"{id}\" 的 min/max 缺失或不是 3 个有限数，已丢弃"));
                continue;
            };
            if (0..3).any(|k| min[k] >= max[k]) {
                d.warn("terrain.obstacle", at, format!("障碍 \"{id}\" 某轴 min >= max（{min:?} / {max:?}），已丢弃"));
                continue;
            }
            if !ids.insert(id.clone()) {
                d.warn("terrain.duplicateId", at, format!("障碍 id \"{id}\" 重复，保留第一个"));
                continue;
            }
            let blocks: Vec<&str> = match o.get("blocks").and_then(Value::as_array) {
                Some(b) => b.iter().filter_map(Value::as_str).collect(),
                None => vec!["move", "sight"],
            };
            let obstacle = Obstacle {
                id,
                name: o.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                min,
                max,
                blocks_move: blocks.contains(&"move"),
                blocks_sight: blocks.contains(&"sight"),
                active: true,
                material: o.get("material").and_then(Value::as_str).map(str::to_string),
                tags: o.get("tags").and_then(Value::as_array).map(|t| t.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default(),
            };
            let geometric = (obstacle.blocks_move || obstacle.blocks_sight) && floor.is_none_or(|f| obstacle.on_layer(f, layer_height));
            let active = match o.get("active").and_then(Value::as_bool) {
                Some(a) => {
                    if a != geometric {
                        d.warn(
                            "terrain.activeMismatch",
                            format!("{at}.active"),
                            format!("障碍 \"{}\" 声明 active={a}，但按 floor/layerHeight/blocks 推断应为 {geometric}；导演按声明值处理玩法视线", obstacle.id),
                        );
                    }
                    a
                }
                None => geometric,
            };
            obstacles.push(Obstacle { active, ..obstacle });
        }
        let floor = floor.unwrap_or_else(|| {
            d.warn("terrain.floor", "terrain.floor", "缺少 floor，按障碍最低点推断");
            obstacles.iter().map(|o| o.min[1]).fold(f64::INFINITY, f64::min).min(1e9)
        });
        let floor = if floor.is_finite() && floor < 1e9 { floor } else { 0.0 };
        for o in obstacles.iter().filter(|o| !o.active) {
            d.info("terrain.displayOnly", format!("terrain/{}", o.id), format!("障碍 \"{}\" 不在行走层上（active=false），只画、只挡镜头，不参与玩法视线", o.id));
        }
        Some(Terrain { model, floor, layer_height, obstacles })
    }

    pub fn obstacle(&self, id: &str) -> Option<&Obstacle> {
        self.obstacles.iter().find(|o| o.id == id)
    }

    /// 内容摘要（GPU 缓存键、报告用）：顺序、坐标、材质、active 都参与。
    pub fn fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |bytes: &[u8]| {
            for b in bytes {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100_0000_01b3);
            }
        };
        eat(self.model.as_bytes());
        eat(&self.floor.to_le_bytes());
        for o in &self.obstacles {
            eat(o.id.as_bytes());
            for v in o.min.iter().chain(&o.max) {
                eat(&v.to_le_bytes());
            }
            eat(&[o.active as u8, o.blocks_move as u8, o.blocks_sight as u8]);
            eat(o.material.as_deref().unwrap_or("").as_bytes());
            eat(b"\x1f");
        }
        h
    }

    /// 线段 a→b（XZ）被哪个 active 且挡视线的盒体挡住（盒体内收 1e-6，与核心一致）。
    pub fn sight_blocker(&self, a: [f64; 2], b: [f64; 2]) -> Option<&Obstacle> {
        self.obstacles.iter().filter(|o| o.active && o.blocks_sight).find(|o| seg_rect_xz(a, b, [o.min[0] + SHRINK, o.min[2] + SHRINK], [o.max[0] - SHRINK, o.max[2] - SHRINK]))
    }

    /// 核心的三线视线规则：从 `eye` 到半径 `r` 的身体中心及其两侧 ±0.75r，任一条通即可见。
    pub fn visible_from(&self, eye: [f64; 2], body: [f64; 2], r: f64) -> bool {
        if self.sight_blocker(eye, body).is_none() {
            return true;
        }
        let (dx, dz) = (body[0] - eye[0], body[1] - eye[1]);
        let l = (dx * dx + dz * dz).sqrt();
        if l < 1e-9 || r <= 0.0 {
            return false;
        }
        let (px, pz) = (-dz / l * 0.75 * r, dx / l * 0.75 * r);
        [1.0, -1.0].iter().any(|s| self.sight_blocker(eye, [body[0] + px * s, body[1] + pz * s]).is_none())
    }
}

/// 线段与 XZ 矩形（开区间内部）是否相交。
pub fn seg_rect_xz(a: [f64; 2], b: [f64; 2], min: [f64; 2], max: [f64; 2]) -> bool {
    if min[0] >= max[0] || min[1] >= max[1] {
        return false;
    }
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for k in 0..2 {
        if d[k].abs() < 1e-12 {
            if a[k] <= min[k] || a[k] >= max[k] {
                return false;
            }
            continue;
        }
        let (mut ta, mut tb) = ((min[k] - a[k]) / d[k], (max[k] - a[k]) / d[k]);
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
        if t0 >= t1 {
            return false;
        }
    }
    true
}

/// 线段 a→b 与 3D 盒体的首个交点参数 t∈[0,1]（起点在盒内返回 0）。slab 法，薄墙不会漏判。
pub fn seg_aabb(a: V3, b: V3, min: V3, max: V3) -> Option<f32> {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if a[k] < min[k] || a[k] > max[k] {
                return None;
            }
            continue;
        }
        let inv = 1.0 / d[k];
        let (mut ta, mut tb) = ((min[k] - a[k]) * inv, (max[k] - a[k]) * inv);
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// 点到 3D 盒体的距离（盒内为 0）。
pub fn point_aabb_dist(p: V3, min: V3, max: V3) -> f32 {
    let mut s = 0.0;
    for k in 0..3 {
        let e = (min[k] - p[k]).max(0.0).max(p[k] - max[k]);
        s += e * e;
    }
    s.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thin_wall_and_grazing_lines() {
        // 0.05 厚的墙：穿过必挡；贴着墙面掠过不挡（内收 1e-6）。
        let min = [-0.025, 0.0];
        let max = [0.025, 4.0];
        assert!(seg_rect_xz([-3.0, 1.0], [3.0, 1.2], min, max));
        assert!(!seg_rect_xz([0.025, -1.0], [0.025, 5.0], [min[0] + SHRINK, min[1] + SHRINK], [max[0] - SHRINK, max[1] - SHRINK]));
        assert!(!seg_rect_xz([-3.0, 4.0], [3.0, 4.0], [min[0] + SHRINK, min[1] + SHRINK], [max[0] - SHRINK, max[1] - SHRINK]));
        assert!(seg_aabb([-3.0, 1.0, 1.0], [3.0, 1.0, 1.2], [-0.025, 0.0, 0.0], [0.025, 2.0, 4.0]).is_some());
        assert_eq!(seg_aabb([0.0, 1.0, 1.0], [3.0, 1.0, 1.0], [-0.025, 0.0, 0.0], [0.025, 2.0, 4.0]), Some(0.0));
        assert!(seg_aabb([-3.0, 2.5, 1.0], [3.0, 2.5, 1.0], [-0.025, 0.0, 0.0], [0.025, 2.0, 4.0]).is_none());
    }

    #[test]
    fn three_line_rule_sees_half_exposed_body() {
        let v = serde_json::json!({"model": "xz-boxes", "floor": 0, "layerHeight": 2, "obstacles": [
            {"id": "p", "min": [-1, 0, -1], "max": [1, 3, 1], "blocks": ["move", "sight"], "active": true},
            {"id": "lintel", "min": [-1, 3, 4], "max": [1, 4, 5], "active": false}]});
        let mut d = Diags::default();
        let t = Terrain::parse(&v, &mut d).unwrap();
        assert!(!d.0.iter().any(|x| x.code == "terrain.activeMismatch"), "{:?}", d.0);
        // 身体中心正好在柱子后面，半径大到一侧露出：可见。
        assert!(t.visible_from([0.5, -5.0], [0.5, 5.0], 2.0));
        // 小身体完全躲住：不可见。
        assert!(!t.visible_from([0.5, -5.0], [0.5, 5.0], 0.4));
        // 不在行走层上的门楣不挡玩法视线。
        assert!(t.sight_blocker([-3.0, 4.5], [3.0, 4.5]).is_none());
    }

    #[test]
    fn bad_obstacles_are_reported_not_fatal() {
        let v = serde_json::json!({"floor": 64, "obstacles": [
            {"id": "a", "min": [0, 64, 0], "max": [0, 66, 1]},
            {"id": "b", "min": [0, 64, 0], "max": [1, 66, 1]},
            {"id": "b", "min": [2, 64, 0], "max": [3, 66, 1]},
            {"id": "c", "min": [0, 70, 0], "max": [1, 71, 1], "active": true}]});
        let mut d = Diags::default();
        let t = Terrain::parse(&v, &mut d).unwrap();
        assert_eq!(t.obstacles.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        let codes: Vec<&str> = d.0.iter().map(|x| x.code.as_str()).collect();
        assert!(codes.contains(&"terrain.obstacle") && codes.contains(&"terrain.duplicateId") && codes.contains(&"terrain.activeMismatch"), "{codes:?}");
    }
}
