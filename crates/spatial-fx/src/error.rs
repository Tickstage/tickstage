use serde::Serialize;
use std::fmt;

/// 稳定的机器可读错误码（见 docs/spatial-fx.md §8）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FxErrorCode {
    InvalidJson,
    UnsupportedVersion,
    UnsupportedFormat,
    NotFinite,
    OutOfRange,
    InvalidOrder,
    DuplicateId,
    UnknownReference,
    LimitExceeded,
    Degenerate,
}

impl FxErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            FxErrorCode::InvalidJson => "invalid_json",
            FxErrorCode::UnsupportedVersion => "unsupported_version",
            FxErrorCode::UnsupportedFormat => "unsupported_format",
            FxErrorCode::NotFinite => "not_finite",
            FxErrorCode::OutOfRange => "out_of_range",
            FxErrorCode::InvalidOrder => "invalid_order",
            FxErrorCode::DuplicateId => "duplicate_id",
            FxErrorCode::UnknownReference => "unknown_reference",
            FxErrorCode::LimitExceeded => "limit_exceeded",
            FxErrorCode::Degenerate => "degenerate",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FxError {
    pub code: FxErrorCode,
    /// 形如 `decals[2].shape.radius` 的路径；文档根为空串。
    pub path: String,
    pub message: String,
}

impl FxError {
    pub fn new(code: FxErrorCode, path: impl Into<String>, message: impl Into<String>) -> Self {
        FxError {
            code,
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for FxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            write!(f, "[{}] {}", self.code.as_str(), self.message)
        } else {
            write!(
                f,
                "[{}] {}: {}",
                self.code.as_str(),
                self.path,
                self.message
            )
        }
    }
}

impl std::error::Error for FxError {}

pub type FxResult<T> = Result<T, FxError>;

/// 校验辅助：带路径的数值检查。
pub(crate) struct Check<'a> {
    pub path: &'a str,
}

impl Check<'_> {
    fn p(&self, field: &str) -> String {
        if self.path.is_empty() {
            field.to_string()
        } else if field.is_empty() {
            self.path.to_string()
        } else {
            format!("{}.{}", self.path, field)
        }
    }

    pub fn finite(&self, field: &str, v: f64) -> FxResult<()> {
        if v.is_finite() {
            Ok(())
        } else {
            Err(FxError::new(
                FxErrorCode::NotFinite,
                self.p(field),
                format!("value {v} is not finite"),
            ))
        }
    }

    pub fn range(&self, field: &str, v: f64, min: f64, max: f64) -> FxResult<()> {
        self.finite(field, v)?;
        if v < min || v > max {
            return Err(FxError::new(
                FxErrorCode::OutOfRange,
                self.p(field),
                format!("value {v} outside [{min}, {max}]"),
            ));
        }
        Ok(())
    }

    pub fn vec(&self, field: &str, v: [f64; 3], limit: f64) -> FxResult<()> {
        for (i, c) in v.iter().enumerate() {
            self.range(&format!("{field}[{i}]"), *c, -limit, limit)?;
        }
        Ok(())
    }

    pub fn color(&self, field: &str, v: &[f64]) -> FxResult<()> {
        for (i, c) in v.iter().enumerate() {
            self.range(&format!("{field}[{i}]"), *c, 0.0, 1.0)?;
        }
        Ok(())
    }

    pub fn order(&self, field: &str, lo: f64, hi: f64, what: &str) -> FxResult<()> {
        if lo < hi {
            Ok(())
        } else {
            Err(FxError::new(
                FxErrorCode::InvalidOrder,
                self.p(field),
                format!("{what}: {lo} must be < {hi}"),
            ))
        }
    }

    pub fn child(&self, field: &str) -> String {
        self.p(field)
    }
}
