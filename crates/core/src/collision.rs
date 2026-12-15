//! Static collision world: an infinite ground half-space plus block AABBs in a
//! uniform grid. Particles are points moved one axis at a time with swept
//! clipping, so nothing tunnels regardless of speed.

use crate::math::Vec3;
use crate::scene::Scene;
use std::collections::HashMap;

const CELL: f64 = 4.0;
/// Blocks spanning more cells than this live in `large` and are always tested.
const MAX_CELLS_PER_BLOCK: i64 = 64;

#[derive(Clone, Copy, Debug)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

pub struct World {
    ground_y: f64,
    boxes: Vec<Aabb>,
    grid: HashMap<(i64, i64, i64), Vec<u32>>,
    large: Vec<u32>,
}

/// Result of moving a point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hit {
    pub axes: [bool; 3],
    pub landed: bool,
}

fn cell(v: f64) -> i64 {
    (v / CELL).floor() as i64
}

impl World {
    pub fn new(scene: &Scene) -> World {
        let mut w = World {
            ground_y: scene.environment.ground_y,
            boxes: Vec::new(),
            grid: HashMap::new(),
            large: Vec::new(),
        };
        for b in scene.blocks.iter().filter(|b| b.collide) {
            let half = b.size * 0.5;
            let bb = Aabb {
                min: b.position - half,
                max: b.position + half,
            };
            let idx = w.boxes.len() as u32;
            w.boxes.push(bb);
            let lo = [cell(bb.min.x), cell(bb.min.y), cell(bb.min.z)];
            let hi = [cell(bb.max.x), cell(bb.max.y), cell(bb.max.z)];
            let n = (hi[0] - lo[0] + 1) * (hi[1] - lo[1] + 1) * (hi[2] - lo[2] + 1);
            if n > MAX_CELLS_PER_BLOCK {
                w.large.push(idx);
                continue;
            }
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        w.grid.entry((x, y, z)).or_default().push(idx);
                    }
                }
            }
        }
        w
    }

    /// Upper bound on boxes tested per axis query: always-scanned large boxes
    /// plus the most crowded grid cell.
    pub fn query_density(&self) -> usize {
        self.large.len() + self.grid.values().map(Vec::len).max().unwrap_or(0)
    }

    pub fn ground_y(&self) -> f64 {
        self.ground_y
    }

    /// Clip a displacement `d` along `axis` starting at `p` against one box.
    fn clip(bb: &Aabb, p: Vec3, axis: usize, d: f64) -> f64 {
        let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
        let inside_other = p.get(a1) > bb.min.get(a1)
            && p.get(a1) < bb.max.get(a1)
            && p.get(a2) > bb.min.get(a2)
            && p.get(a2) < bb.max.get(a2);
        if !inside_other {
            return d;
        }
        let pa = p.get(axis);
        if d > 0.0 {
            let face = bb.min.get(axis);
            if pa <= face && pa + d > face {
                return face - pa;
            }
        } else if d < 0.0 {
            let face = bb.max.get(axis);
            if pa >= face && pa + d < face {
                return face - pa;
            }
        }
        d
    }

    fn clip_axis(&self, p: Vec3, axis: usize, mut d: f64) -> f64 {
        if d == 0.0 {
            return d;
        }
        if axis == 1 && d < 0.0 && p.y >= self.ground_y && p.y + d < self.ground_y {
            d = self.ground_y - p.y;
        }
        for &i in &self.large {
            d = Self::clip(&self.boxes[i as usize], p, axis, d);
        }
        if self.grid.is_empty() {
            return d;
        }
        let mut lo = [cell(p.x), cell(p.y), cell(p.z)];
        let mut hi = lo;
        let end = cell(p.get(axis) + d);
        lo[axis] = lo[axis].min(end);
        hi[axis] = hi[axis].max(end);
        for c in lo[axis]..=hi[axis] {
            let mut key = [lo[0], lo[1], lo[2]];
            key[axis] = c;
            if let Some(list) = self.grid.get(&(key[0], key[1], key[2])) {
                for &i in list {
                    d = Self::clip(&self.boxes[i as usize], p, axis, d);
                }
            }
        }
        d
    }

    /// Moves `pos` by `vel` (Y, then X, then Z) and reports blocked axes.
    pub fn move_point(&self, pos: &mut Vec3, vel: Vec3) -> Hit {
        let mut hit = Hit::default();
        for axis in [1usize, 0, 2] {
            let want = vel.get(axis);
            let got = self.clip_axis(*pos, axis, want);
            if got != want {
                hit.axes[axis] = true;
                if axis == 1 && want < 0.0 {
                    hit.landed = true;
                }
            }
            pos.set(axis, pos.get(axis) + got);
        }
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::parse_scene_value;
    use serde_json::json;

    fn world(blocks: serde_json::Value) -> World {
        let v = json!({
            "version": 1, "id": "c", "seed": 0, "durationTicks": 10,
            "camera": {"eye": [0, 5, 10], "target": [0, 0, 0], "fov": 60},
            "environment": {"sky": [0, 0, 0], "ground": [0, 0, 0], "groundY": 0},
            "blocks": blocks, "emitters": []
        });
        World::new(&parse_scene_value(&v).unwrap().scene)
    }

    #[test]
    fn lands_on_ground_and_block_top() {
        let w = world(json!([{"position": [0, 1, 0], "size": [2, 2, 2], "color": [1, 1, 1]}]));
        let mut p = Vec3::new(5.0, 1.0, 0.0);
        let h = w.move_point(&mut p, Vec3::new(0.0, -3.0, 0.0));
        assert!(h.landed);
        assert_eq!(p.y, 0.0);
        let mut p = Vec3::new(0.5, 5.0, 0.5);
        w.move_point(&mut p, Vec3::new(0.0, -10.0, 0.0));
        assert_eq!(p.y, 2.0);
    }

    #[test]
    fn fast_particle_does_not_tunnel_through_thin_wall() {
        let w = world(json!([{"position": [0, 5, 0], "size": [0.1, 10, 10], "color": [1, 1, 1]}]));
        let mut p = Vec3::new(-6.0, 5.0, 0.0);
        let h = w.move_point(&mut p, Vec3::new(15.0, 0.0, 0.0));
        assert!(h.axes[0]);
        assert!((p.x - -0.05).abs() < 1e-12);
    }

    #[test]
    fn large_block_is_found_without_grid() {
        let w =
            world(json!([{"position": [0, 10, 0], "size": [200, 20, 200], "color": [1, 1, 1]}]));
        let mut p = Vec3::new(50.0, 25.0, 50.0);
        w.move_point(&mut p, Vec3::new(0.0, -8.0, 0.0));
        assert_eq!(p.y, 20.0);
    }
}
