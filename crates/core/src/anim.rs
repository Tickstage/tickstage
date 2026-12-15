//! Keyframe evaluation at continuous time (ticks).

use crate::math::{lerp, Mat3, Transform, Vec3};
use crate::scene::{CameraPose, Display, DisplayPose, Emitter, Key, MotionValue, Scene};

pub trait Interpolate: Clone {
    fn interpolate(&self, to: &Self, t: f64) -> Self;
}

impl Interpolate for CameraPose {
    fn interpolate(&self, to: &Self, t: f64) -> Self {
        CameraPose {
            eye: self.eye.lerp(to.eye, t),
            target: self.target.lerp(to.target, t),
            fov: lerp(self.fov, to.fov, t),
        }
    }
}

impl Interpolate for DisplayPose {
    fn interpolate(&self, to: &Self, t: f64) -> Self {
        DisplayPose {
            translation: self.translation.lerp(to.translation, t),
            rotation: self.rotation.lerp(to.rotation, t),
            scale: self.scale.lerp(to.scale, t),
        }
    }
}

impl Interpolate for MotionValue {
    fn interpolate(&self, to: &Self, t: f64) -> Self {
        MotionValue {
            offset: self.offset.lerp(to.offset, t),
        }
    }
}

/// Clamped piecewise interpolation; `keys` must be non-empty and strictly increasing.
pub fn sample<T: Interpolate>(keys: &[Key<T>], tick: f64) -> T {
    let next = keys.partition_point(|k| k.tick <= tick);
    if next == 0 {
        return keys[0].value.clone();
    }
    if next == keys.len() {
        return keys[next - 1].value.clone();
    }
    let (a, b) = (&keys[next - 1], &keys[next]);
    let u = (tick - a.tick) / (b.tick - a.tick);
    a.value.interpolate(&b.value, a.ease.apply(u))
}

pub fn camera_at(scene: &Scene, tick: f64) -> CameraPose {
    if scene.camera.keyframes.is_empty() {
        scene.camera.pose.clone()
    } else {
        sample(&scene.camera.keyframes, tick)
    }
}

pub fn display_pose_at(display: &Display, tick: f64) -> DisplayPose {
    sample(&display.keyframes, tick)
}

pub fn pose_transform(pose: &DisplayPose) -> Transform {
    Transform {
        translation: pose.translation,
        rotation: Mat3::from_euler_deg(pose.rotation),
        scale: pose.scale,
    }
}

/// World-space emitter origin and orthonormal frame at `tick`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmitterFrame {
    pub origin: Vec3,
    /// Normalized emitter axis.
    pub axis: Vec3,
    /// Ring/spiral plane basis, see [`Vec3::basis`].
    pub e1: Vec3,
    pub e2: Vec3,
}

/// Attached emitters build the basis from the local axis and then rotate it,
/// so the ring phase follows the display smoothly instead of re-deriving it in
/// world space.
pub fn emitter_frame_at(scene: &Scene, emitter: &Emitter, tick: f64) -> EmitterFrame {
    let offset = if emitter.motion.is_empty() {
        Vec3::ZERO
    } else {
        sample(&emitter.motion, tick).offset
    };
    let local = emitter.position + offset;
    let (e1, e2) = Vec3::basis(emitter.axis);
    match emitter.attach {
        Some(idx) => {
            let tf = pose_transform(&display_pose_at(&scene.displays[idx], tick));
            let r = |v: Vec3| tf.rotation.mul_vec(v).normalize();
            EmitterFrame {
                origin: tf.apply_point(local),
                axis: r(emitter.axis),
                e1: r(e1),
                e2: r(e2),
            }
        }
        None => EmitterFrame {
            origin: local,
            axis: emitter.axis,
            e1,
            e2,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Ease;

    fn key(tick: f64, x: f64, ease: Ease) -> Key<MotionValue> {
        Key {
            tick,
            ease,
            value: MotionValue {
                offset: Vec3::new(x, 0.0, 0.0),
            },
        }
    }

    #[test]
    fn clamps_and_interpolates() {
        let keys = vec![
            key(10.0, 0.0, Ease::Linear),
            key(20.0, 10.0, Ease::Smooth),
            key(30.0, 0.0, Ease::Step),
        ];
        assert_eq!(sample(&keys, 0.0).offset.x, 0.0);
        assert_eq!(sample(&keys, 15.0).offset.x, 5.0);
        assert_eq!(sample(&keys, 25.0).offset.x, 5.0); // smoothstep midpoint
        assert!(sample(&keys, 22.0).offset.x > 8.0); // smooth eases out
        assert_eq!(sample(&keys, 99.0).offset.x, 0.0);
        let step = vec![key(0.0, 1.0, Ease::Step), key(10.0, 2.0, Ease::Linear)];
        assert_eq!(sample(&step, 9.99).offset.x, 1.0);
        assert_eq!(sample(&step, 10.0).offset.x, 2.0);
    }
}
