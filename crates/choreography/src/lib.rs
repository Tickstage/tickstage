//! studio-choreography: deterministic, seekable choreography timelines.
//!
//! - [`parse_timeline`]: read and validate timeline JSON v1 (docs/choreography.md).
//! - [`Plan::build`]: resolve a timeline plus run [`Inputs`] once, in tick order
//!   (triggers, branches, cancellation, part swaps, cue track).
//! - [`Plan::sample`]: pure, random-access sampling → [`Frame`] (neutral poses + draw list).
//! - [`Plan::events_between`] / [`Plan::export`]: per-tick event track for downstream export.
//!
//! Conventions match studio-core: 20 ticks/s, Y up, 1.0 = one block, Euler degrees
//! with `R = Rz·Ry·Rx`, column-major matrices, quaternions `[x, y, z, w]`.

pub mod doc;
pub mod issue;
pub mod library;
pub mod math;
pub mod plan;
pub mod pose;
pub mod sample;
pub mod svg;

pub use doc::{Inputs, InputEvent, Timeline, View, FORMAT, TICKS_PER_SECOND, VERSION};
pub use issue::{Issue, Severity};
pub use library::{builtin, parse_inputs, parse_timeline, parse_timeline_value, Library, Parsed, BLOCKMAN};
pub use plan::{ObjectRec, Plan, TraceEvent};
pub use sample::{DrawItem, Export, Frame, ObjectPose, Perspective, SampleError, Viewer};

/// Parse, validate and resolve in one call.
pub fn plan_from_json(timeline: &str, inputs: Option<&str>) -> Result<Plan, Vec<Issue>> {
    let parsed = parse_timeline(timeline)?;
    let inputs = match inputs {
        Some(text) => Some(parse_inputs(text)?),
        None => None,
    };
    Plan::build(&parsed.timeline, inputs.as_ref())
}
