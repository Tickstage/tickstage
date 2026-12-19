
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

pub fn plan_from_json(timeline: &str, inputs: Option<&str>) -> Result<Plan, Vec<Issue>> {
    let parsed = parse_timeline(timeline)?;
    let inputs = match inputs {
        Some(text) => Some(parse_inputs(text)?),
        None => None,
    };
    Plan::build(&parsed.timeline, inputs.as_ref())
}
