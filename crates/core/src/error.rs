use serde::Serialize;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueCode {
    InvalidJson,
    InputTooLarge,
    Io,
    UnsupportedVersion,
    MissingField,
    WrongType,
    NotInteger,
    OutOfRange,
    InvalidValue,
    InvalidOrder,
    Degenerate,
    DuplicateId,
    UnknownReference,
    LimitExceeded,
    UnknownField,
}

impl IssueCode {
    pub fn as_str(self) -> &'static str {
        match self {
            IssueCode::InvalidJson => "invalid_json",
            IssueCode::InputTooLarge => "input_too_large",
            IssueCode::Io => "io",
            IssueCode::UnsupportedVersion => "unsupported_version",
            IssueCode::MissingField => "missing_field",
            IssueCode::WrongType => "wrong_type",
            IssueCode::NotInteger => "not_integer",
            IssueCode::OutOfRange => "out_of_range",
            IssueCode::InvalidValue => "invalid_value",
            IssueCode::InvalidOrder => "invalid_order",
            IssueCode::Degenerate => "degenerate",
            IssueCode::DuplicateId => "duplicate_id",
            IssueCode::UnknownReference => "unknown_reference",
            IssueCode::LimitExceeded => "limit_exceeded",
            IssueCode::UnknownField => "unknown_field",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    pub code: IssueCode,
    pub path: String,
    pub pointer: String,
    pub message: String,
}

pub fn path_to_pointer(path: &str) -> String {
    let mut out = String::new();
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        let mut parts = seg.split('[');
        if let Some(key) = parts.next() {
            out.push('/');
            out.push_str(&key.replace('~', "~0").replace('/', "~1"));
        }
        for idx in parts {
            out.push('/');
            out.push_str(idx.trim_end_matches(']'));
        }
    }
    out
}

impl Issue {
    pub fn new(code: IssueCode, path: impl Into<String>, message: impl Into<String>) -> Self {
        let path = path.into();
        Issue {
            code,
            pointer: path_to_pointer(&path),
            path,
            message: message.into(),
        }
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = if self.path.is_empty() {
            "<root>"
        } else {
            &self.path
        };
        write!(f, "[{}] {}: {}", self.code.as_str(), path, self.message)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SceneError {
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
}

impl SceneError {
    pub fn single(issue: Issue) -> Self {
        SceneError {
            errors: vec![issue],
            warnings: Vec::new(),
        }
    }
    pub fn has_code(&self, code: IssueCode) -> bool {
        self.errors.iter().any(|e| e.code == code)
    }
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "scene invalid ({} error(s))", self.errors.len())?;
        for e in &self.errors {
            write!(f, "\n  {e}")?;
        }
        Ok(())
    }
}

impl std::error::Error for SceneError {}

#[derive(Clone, Debug, PartialEq)]
pub enum SimError {
    TimeOutOfRange { requested: f64, max: f64 },
    InvalidFps(u32),
}

impl fmt::Display for SimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SimError::TimeOutOfRange { requested, max } => {
                write!(f, "time {requested} ticks is outside [0, {max}]")
            }
            SimError::InvalidFps(fps) => write!(f, "fps {fps} must be in 1..=1000"),
        }
    }
}

impl std::error::Error for SimError {}

#[cfg(test)]
mod tests {
    use super::path_to_pointer;

    #[test]
    fn pointer_conversion() {
        assert_eq!(path_to_pointer(""), "");
        assert_eq!(path_to_pointer("seed"), "/seed");
        assert_eq!(
            path_to_pointer("emitters[2].motion[0].tick"),
            "/emitters/2/motion/0/tick"
        );
        assert_eq!(path_to_pointer("environment.sky[0]"), "/environment/sky/0");
    }
}
