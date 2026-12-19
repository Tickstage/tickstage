
use crate::error::SimError;
use crate::scene::{CameraPose, Environment};
use serde::Serialize;

pub const TICKS_PER_SECOND: u32 = 20;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInstance {
    pub id: String,
    pub color: [f32; 3],
    pub size: [f32; 3],
    pub translation: [f32; 3],
    pub rotation: [f32; 3],
    pub quaternion: [f32; 4],
    pub scale: [f32; 3],
    pub model: [f32; 16],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ParticleInstance {
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub alpha: f32,
    pub size: f32,
    pub emitter: u16,
    pub age: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub tick: f64,
    pub seconds: f64,
    pub state_tick: u32,
    pub camera: CameraPose,
    pub environment: Environment,
    pub displays: Vec<DisplayInstance>,
    pub particles: Vec<ParticleInstance>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameClock {
    pub fps: u32,
    pub duration_ticks: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTime {
    pub tick: u32,
    pub rem: u32,
    pub den: u32,
}

impl FrameTime {
    pub fn alpha(self) -> f64 {
        f64::from(self.rem) / f64::from(self.den)
    }
    pub fn ticks(self) -> f64 {
        f64::from(self.tick) + self.alpha()
    }
}

impl FrameClock {
    pub fn new(fps: u32, duration_ticks: u32) -> Result<Self, SimError> {
        if !(1..=1000).contains(&fps) {
            return Err(SimError::InvalidFps(fps));
        }
        Ok(FrameClock {
            fps,
            duration_ticks,
        })
    }

    pub fn frame_count(&self) -> u32 {
        (u64::from(self.duration_ticks) * u64::from(self.fps) / u64::from(TICKS_PER_SECOND)) as u32
            + 1
    }

    pub fn time(&self, index: u32) -> FrameTime {
        let num = u64::from(index) * u64::from(TICKS_PER_SECOND);
        let fps = u64::from(self.fps);
        FrameTime {
            tick: (num / fps) as u32,
            rem: (num % fps) as u32,
            den: self.fps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_times_are_exact() {
        let c = FrameClock::new(30, 100).unwrap();
        assert_eq!(c.frame_count(), 151);
        assert_eq!(
            c.time(3),
            FrameTime {
                tick: 2,
                rem: 0,
                den: 30
            }
        );
        assert_eq!(c.time(150).ticks(), 100.0);
        let c60 = FrameClock::new(60, 100).unwrap();
        assert_eq!(c60.time(6).ticks(), c.time(3).ticks());
        assert!(FrameClock::new(0, 10).is_err());
    }
}
