use crate::{Cube, Environment, Fog, Light};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    pub daylight: f32,
    pub cloud_y: Option<f32>,
    pub celestial_angle: f32,
}

impl Atmosphere {
    pub fn new(daylight: f32, ground_y: f32, time: u32) -> Self {
        Self {
            daylight: daylight.clamp(0., 1.),
            cloud_y: Some(ground_y + 112.),
            celestial_angle: (time % 24000) as f32 * std::f32::consts::TAU / 24000.,
        }
    }

    pub fn environment(self, open_sky: [f32; 3]) -> Environment {
        let blend = |night: [f32; 3], noon: [f32; 3]| {
            [0, 1, 2].map(|i| (night[i] + (noon[i] - night[i]) * self.daylight) / 255.)
        };
        let zenith = blend([0., 0., 4.], [119., 167., 253.]);
        let horizon = blend([7., 9., 14.], [175., 204., 255.]);
        let (s, c) = self.celestial_angle.sin_cos();
        Environment {
            sky_zenith: zenith,
            sky_horizon: horizon,
            sky_ground: horizon,
            light: Light {
                direction: [c, s, 0.],
                color: [0.; 3],
                ambient: open_sky,
            },
            sun_size_deg: 0.,
            sun_color: [1.; 3],
            fog: Some(Fog {
                color: horizon,
                start: 64.,
                end: 96.,
            }),
        }
    }
}

#[repr(u32)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    #[default]
    Model,
    Stone,
    Bricks,
    Tiled,
    Atlas,
    StoneBricks,
}

pub fn masonry(half_extent: f32, top: f32, color: [f32; 3]) -> Cube {
    Cube::new(
        [-half_extent, top - 1., -half_extent],
        [half_extent, top, half_extent],
    )
    .with_color([color[0], color[1], color[2], 1.])
    .with_surface(Surface::Bricks)
}

impl Cube {
    pub fn bake_occlusion(&mut self, solid: impl Fn([f32; 3]) -> bool) {
        for (face, (axis, u, v, sign)) in [
            (2, 0, 1, -1.),
            (0, 2, 1, 1.),
            (2, 0, 1, 1.),
            (0, 2, 1, -1.),
            (1, 0, 2, 1.),
            (1, 0, 2, -1.),
        ]
        .into_iter()
        .enumerate()
        {
            self.occlusion[face] = 0;
            if !self.faces[face].visible {
                continue;
            }
            let edge = |axis: usize, high: bool| if high { self.to[axis] } else { self.from[axis] };
            for i in 0..4 {
                let mut p = [0.; 3];
                p[axis] = edge(axis, sign > 0.) + sign * 0.02;
                let a = if i & 1 == 0 { -0.02 } else { 0.02 };
                let b = if i & 2 == 0 { -0.02 } else { 0.02 };
                p[u] = edge(u, a > 0.) + a;
                p[v] = edge(v, b > 0.) + b;
                let diagonal = solid(p);
                p[u] -= 2. * a;
                let left = solid(p);
                p[u] += 2. * a;
                p[v] -= 2. * b;
                let right = solid(p);
                let k = if left && right {
                    3
                } else {
                    left as u8 + right as u8 + diagonal as u8
                };
                self.occlusion[face] |= k << (2 * i);
            }
        }
    }
}

pub fn dust_sprites(reverse: bool) -> Vec<crate::Image> {
    let mut cells: Vec<u32> = (0..64).collect();
    cells.sort_by_cached_key(|&p| {
        let x = (p % 8) as i32 * 2 - 7;
        let y = (p / 8) as i32 * 2 - 7;
        let mut hash = (p + 1).wrapping_mul(0x85eb_ca6b);
        hash = (hash ^ (hash >> 16)).wrapping_mul(0xc2b2_ae35);
        let noise = ((hash >> 24) as i32 - 128) / 4;
        x * x + y * y + noise
    });
    let mut frames: Vec<_> = [30, 22, 16, 11, 6, 3, 1, 1]
        .into_iter()
        .map(|n| {
            let mut image = crate::Image::new(8, 8);
            for &cell in &cells[..n] {
                let index = cell as usize * 4;
                image.data[index..index + 4].copy_from_slice(&[255; 4]);
            }
            image
        })
        .collect();
    if reverse {
        frames.reverse();
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sky_is_periodic_and_fog_meets_the_horizon() {
        let noon = Atmosphere::new(1., 64., 6000);
        assert_eq!(Atmosphere::new(1., 64., 30000), noon);
        assert!(noon.cloud_y.unwrap() > 64.);
        let day = noon.environment([1.; 3]);
        let night = Atmosphere::new(0., 64., 18000).environment([0.2; 3]);
        assert_eq!(day.fog.unwrap().color, day.sky_horizon);
        assert!(night.sky_zenith[2] < night.sky_horizon[2]);
        assert!(day.sky_horizon[2] > night.sky_horizon[2]);
    }

    #[test]
    fn only_the_blocked_corner_is_darkest_and_can_be_rebaked() {
        let mut cube = Cube::block([0, 0, 0]);
        cube.bake_occlusion(|[x, y, z]| y > 1. && (x < 0. || z < 0.));
        assert_eq!(cube.occlusion[4] & 3, 3);
        assert_eq!(cube.occlusion[4] >> 6, 0);
        cube.bake_occlusion(|_| false);
        assert_eq!(cube.occlusion, [0; 6]);
    }

    #[test]
    fn grains_erode_without_reappearing() {
        let forward = dust_sprites(false);
        let reverse = dust_sprites(true);
        for (a, b) in forward.iter().zip(reverse.iter().rev()) {
            assert_eq!(a.data, b.data);
        }
        for pair in forward.windows(2) {
            assert!(pair[0].data.iter().zip(&pair[1].data).all(|(a, b)| a >= b));
        }
    }
}
