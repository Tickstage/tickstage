//! Fixed-step 20 tps particle simulation with frame sampling at any time.
//! Model and ordering are specified in docs/scene.md §4–§6.

use crate::anim::{camera_at, display_pose_at, emitter_frame_at, pose_transform};
use crate::collision::World;
use crate::error::SimError;
use crate::frame::{DisplayInstance, Frame, FrameClock, ParticleInstance, TICKS_PER_SECOND};
use crate::math::{cos, lerp, sin, Vec3, TAU};
use crate::rng::{fnv1a, hash_keys, Rng};
use crate::scene::{Emitter, EmitterKind, Scene};

const MAX_VELOCITY: f64 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub pos: Vec3,
    /// Position at the previous state; equals `pos` on the spawn tick.
    pub prev: Vec3,
    pub vel: Vec3,
    pub birth: u32,
    pub emitter: u16,
}

pub struct Simulation {
    scene: Scene,
    world: World,
    emitter_keys: Vec<u64>,
    tick: u32,
    particles: Vec<Particle>,
}

/// Number of particles emitted on tick `t` (count may be fractional).
pub fn spawn_count(e: &Emitter, t: u32) -> u32 {
    if t < e.start || t >= e.end {
        return 0;
    }
    let k = f64::from(t - e.start);
    ((k + 1.0) * e.count).floor() as u32 - (k * e.count).floor() as u32
}

fn random_dir(rng: &mut Rng) -> Vec3 {
    let z = 2.0 * rng.next_f64() - 1.0;
    let phi = TAU * rng.next_f64();
    let r = (1.0 - z * z).max(0.0).sqrt();
    Vec3::new(r * cos(phi), r * sin(phi), z)
}

impl Simulation {
    /// Creates the simulation at state `S(0)`.
    pub fn new(scene: Scene) -> Self {
        let world = World::new(&scene);
        let emitter_keys = scene
            .emitters
            .iter()
            .enumerate()
            .map(|(i, e)| match &e.id {
                Some(id) => fnv1a(id.as_bytes()),
                None => i as u64 | (1 << 63),
            })
            .collect();
        let mut sim = Simulation {
            scene,
            world,
            emitter_keys,
            tick: 0,
            particles: Vec::new(),
        };
        sim.spawn(0);
        sim
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }
    pub fn tick(&self) -> u32 {
        self.tick
    }
    pub fn particles(&self) -> &[Particle] {
        &self.particles
    }

    /// Particles visible at the current integer state.
    pub fn visible_count(&self) -> usize {
        self.particles
            .iter()
            .filter(|p| self.visible_at(p, self.tick))
            .count()
    }

    fn visible_at(&self, p: &Particle, t: u32) -> bool {
        p.birth <= t && t - p.birth < self.scene.emitters[p.emitter as usize].lifetime
    }

    /// Advances one tick. Returns false once `durationTicks` is reached.
    pub fn step(&mut self) -> bool {
        if self.tick >= self.scene.duration_ticks {
            return false;
        }
        let t = self.tick + 1;
        let emitters = &self.scene.emitters;
        self.particles
            .retain(|p| t - p.birth <= emitters[p.emitter as usize].lifetime);
        for p in &mut self.particles {
            let e = &emitters[p.emitter as usize];
            p.prev = p.pos;
            p.vel.y -= e.gravity;
            if e.collide {
                let hit = self.world.move_point(&mut p.pos, p.vel);
                for axis in 0..3 {
                    if hit.axes[axis] {
                        p.vel.set(axis, -p.vel.get(axis) * e.bounce);
                    }
                }
                if hit.landed {
                    p.vel.x *= 1.0 - e.friction;
                    p.vel.z *= 1.0 - e.friction;
                }
            } else {
                p.pos = p.pos + p.vel;
            }
            p.vel = p.vel * (1.0 - e.drag);
            p.vel = Vec3::new(
                p.vel.x.clamp(-MAX_VELOCITY, MAX_VELOCITY),
                p.vel.y.clamp(-MAX_VELOCITY, MAX_VELOCITY),
                p.vel.z.clamp(-MAX_VELOCITY, MAX_VELOCITY),
            );
        }
        self.tick = t;
        self.spawn(t);
        true
    }

    /// Moves to state `S(tick)`; seeking backwards re-simulates from 0.
    pub fn seek(&mut self, tick: u32) -> Result<(), SimError> {
        if tick > self.scene.duration_ticks {
            return Err(SimError::TimeOutOfRange {
                requested: f64::from(tick),
                max: f64::from(self.scene.duration_ticks),
            });
        }
        if tick < self.tick {
            self.tick = 0;
            self.particles.clear();
            self.spawn(0);
        }
        while self.tick < tick {
            self.step();
        }
        Ok(())
    }

    fn spawn(&mut self, t: u32) {
        let scene = &self.scene;
        for (ei, e) in scene.emitters.iter().enumerate() {
            let n = spawn_count(e, t);
            if n == 0 {
                continue;
            }
            let ef = emitter_frame_at(scene, e, f64::from(t));
            let (origin, axis, e1, e2) = (ef.origin, ef.axis, ef.e1, ef.e2);
            let prev_origin = if e.kind == EmitterKind::Trail && t > e.start {
                emitter_frame_at(scene, e, f64::from(t - 1)).origin
            } else {
                origin
            };
            let spin_phase =
                |sub: f64| TAU * e.spin * (f64::from(t) + sub) / f64::from(TICKS_PER_SECOND);
            for j in 0..n {
                let mut rng = Rng::new(hash_keys(&[
                    scene.seed,
                    self.emitter_keys[ei],
                    u64::from(t),
                    u64::from(j),
                ]));
                let rise = axis * e.rise;
                let (pos, vel) = match e.kind {
                    EmitterKind::Ring => {
                        let th = spin_phase(0.0) + TAU * f64::from(j) / f64::from(n);
                        let radial = e1 * cos(th) + e2 * sin(th);
                        (origin + radial * e.radius, radial * e.speed + rise)
                    }
                    EmitterKind::Spiral => {
                        let arm = j % e.arms;
                        let per_arm = n.div_ceil(e.arms);
                        let sub = f64::from(j / e.arms) / f64::from(per_arm);
                        let th = spin_phase(sub) + TAU * f64::from(arm) / f64::from(e.arms);
                        let radial = e1 * cos(th) + e2 * sin(th);
                        (origin + radial * e.radius, radial * e.speed + rise)
                    }
                    EmitterKind::Burst => {
                        let offset = random_dir(&mut rng) * (e.radius * rng.next_f64());
                        let dir = random_dir(&mut rng);
                        let speed = e.speed * (0.5 + 0.5 * rng.next_f64());
                        (origin + offset, dir * speed + rise)
                    }
                    EmitterKind::Trail => {
                        let along = prev_origin.lerp(origin, f64::from(j + 1) / f64::from(n));
                        let offset = random_dir(&mut rng) * (e.radius * rng.next_f64());
                        let dir = random_dir(&mut rng);
                        (along + offset, dir * (e.speed * rng.next_f64()) + rise)
                    }
                };
                self.particles.push(Particle {
                    pos,
                    prev: pos,
                    vel,
                    birth: t,
                    emitter: ei as u16,
                });
            }
        }
    }

    /// FNV-1a over the bit patterns of the current state.
    pub fn state_hash(&self) -> u64 {
        let mut bytes = Vec::with_capacity(16 + self.particles.len() * 56);
        bytes.extend_from_slice(&self.tick.to_le_bytes());
        bytes.extend_from_slice(&(self.particles.len() as u64).to_le_bytes());
        for p in &self.particles {
            bytes.extend_from_slice(&p.birth.to_le_bytes());
            bytes.extend_from_slice(&p.emitter.to_le_bytes());
            for v in [p.pos, p.prev, p.vel] {
                for c in v.to_array() {
                    bytes.extend_from_slice(&c.to_bits().to_le_bytes());
                }
            }
        }
        fnv1a(&bytes)
    }

    /// Samples the scene at `tick` (fractional ticks allowed, `0..=durationTicks`).
    pub fn frame_at(&mut self, tick: f64) -> Result<Frame, SimError> {
        let max = f64::from(self.scene.duration_ticks);
        if !(0.0..=max).contains(&tick) {
            return Err(SimError::TimeOutOfRange {
                requested: tick,
                max,
            });
        }
        let base = tick.floor() as u32;
        self.frame_parts(base, tick - f64::from(base))
    }

    pub fn frame_at_seconds(&mut self, seconds: f64) -> Result<Frame, SimError> {
        self.frame_at(seconds * f64::from(TICKS_PER_SECOND))
    }

    /// Frame `index` of a fixed-fps sequence (exact integer time arithmetic).
    pub fn frame_for(&mut self, clock: &FrameClock, index: u32) -> Result<Frame, SimError> {
        let ft = clock.time(index);
        self.frame_parts(ft.tick, ft.alpha())
    }

    fn frame_parts(&mut self, base: u32, alpha: f64) -> Result<Frame, SimError> {
        let duration = self.scene.duration_ticks;
        if base > duration || (base == duration && alpha > 0.0) {
            return Err(SimError::TimeOutOfRange {
                requested: f64::from(base) + alpha,
                max: f64::from(duration),
            });
        }
        let state = if base < self.scene.duration_ticks {
            base + 1
        } else {
            base
        };
        self.seek(state)?;
        let tau = f64::from(base) + alpha;
        let interpolate = state == base + 1;

        let particles = self
            .particles
            .iter()
            .filter(|p| self.visible_at(p, base))
            .map(|p| {
                let e = &self.scene.emitters[p.emitter as usize];
                let pos = if interpolate {
                    p.prev.lerp(p.pos, alpha)
                } else {
                    p.pos
                };
                let age = tau - f64::from(p.birth);
                let f = (age / f64::from(e.lifetime)).clamp(0.0, 1.0);
                let color = [
                    lerp(e.color[0], e.color_end[0], f) as f32,
                    lerp(e.color[1], e.color_end[1], f) as f32,
                    lerp(e.color[2], e.color_end[2], f) as f32,
                ];
                ParticleInstance {
                    position: pos.to_f32(),
                    color,
                    alpha: lerp(1.0, e.alpha_end, f) as f32,
                    size: lerp(e.size, e.size_end, f) as f32,
                    emitter: p.emitter,
                    age: age as f32,
                }
            })
            .collect();

        let displays = self
            .scene
            .displays
            .iter()
            .map(|d| {
                let pose = display_pose_at(d, tau);
                let tf = pose_transform(&pose);
                let q = tf.rotation.to_quat();
                DisplayInstance {
                    id: d.id.clone(),
                    color: d.color.map(|c| c as f32),
                    size: d.size.to_f32(),
                    translation: pose.translation.to_f32(),
                    rotation: pose.rotation.to_f32(),
                    quaternion: q.map(|c| c as f32),
                    scale: pose.scale.to_f32(),
                    model: tf.to_cols(d.size),
                }
            })
            .collect();

        Ok(Frame {
            tick: tau,
            seconds: tau / f64::from(TICKS_PER_SECOND),
            state_tick: state,
            camera: camera_at(&self.scene, tau),
            environment: self.scene.environment.clone(),
            displays,
            particles,
        })
    }
}
