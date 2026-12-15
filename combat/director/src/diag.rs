//! 统一诊断：载入、绑定、导演、渲染各阶段都往这里写，最终进报告。

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Diag {
    pub level: Level,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(transparent)]
pub struct Diags(pub Vec<Diag>);

impl Diags {
    pub fn push(&mut self, level: Level, code: &str, path: impl Into<String>, message: impl Into<String>) {
        self.0.push(Diag { level, code: code.into(), path: path.into(), message: message.into() });
    }
    pub fn info(&mut self, code: &str, path: impl Into<String>, msg: impl Into<String>) {
        self.push(Level::Info, code, path, msg)
    }
    pub fn warn(&mut self, code: &str, path: impl Into<String>, msg: impl Into<String>) {
        self.push(Level::Warn, code, path, msg)
    }
    pub fn error(&mut self, code: &str, path: impl Into<String>, msg: impl Into<String>) {
        self.push(Level::Error, code, path, msg)
    }
    pub fn has_errors(&self) -> bool {
        self.0.iter().any(|d| d.level == Level::Error)
    }
    pub fn count(&self, level: Level) -> usize {
        self.0.iter().filter(|d| d.level == level).count()
    }
    pub fn extend(&mut self, other: Diags) {
        self.0.extend(other.0)
    }
}
