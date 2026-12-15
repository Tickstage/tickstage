//! studio-core: deterministic Minecraft-style content simulator core.
//!
//! - [`parse_scene`] / [`load_scene_file`]: read and validate scene v1 JSON (docs/scene.md).
//! - [`Simulation`]: fixed 20 tps simulation; [`Simulation::frame_at`] samples any time.
//! - [`Frame`]: renderer-neutral snapshot for the render adapter.
//!
//! The physics and emission model is this project's own; it does not claim
//! numerical parity with any Minecraft version.

pub mod anim;
pub mod collision;
pub mod error;
pub mod frame;
pub mod math;
pub mod preview;
pub mod rng;
pub mod scene;
pub mod sim;

pub use error::{Issue, IssueCode, SceneError, SimError};
pub use frame::{
    DisplayInstance, Frame, FrameClock, FrameTime, ParticleInstance, TICKS_PER_SECOND,
};
pub use scene::{limits, load_scene_file, parse_scene, parse_scene_value, Parsed, Scene};
pub use sim::{Particle, Simulation};
