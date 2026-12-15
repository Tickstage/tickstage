//! 读取诊断。除 JSON 本身无法解析外，所有问题都降级处理并记录在这里，不 panic。

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// 仅提示（例如按约定推断了默认值）。
    Info,
    /// 数据被近似或部分忽略，结果可能与 Blockbench 不同。
    Warning,
    /// 数据被丢弃（不会出现在输出里）。
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub severity: Severity,
    /// 稳定的机器可读代码，见 docs/model.md §诊断代码。
    pub code: &'static str,
    /// JSON 路径，例如 `animations[2].animators.<uuid>.keyframes[3]`。
    pub path: String,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self.severity {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        };
        write!(f, "{s}[{}] {}: {}", self.code, self.path, self.message)
    }
}

#[derive(Debug, Default, Clone)]
pub struct Diagnostics {
    pub items: Vec<Diagnostic>,
}

impl Diagnostics {
    pub fn push(&mut self, severity: Severity, code: &'static str, path: impl Into<String>, message: impl Into<String>) {
        self.items.push(Diagnostic { severity, code, path: path.into(), message: message.into() });
    }
    pub fn info(&mut self, code: &'static str, path: impl Into<String>, message: impl Into<String>) {
        self.push(Severity::Info, code, path, message)
    }
    pub fn warn(&mut self, code: &'static str, path: impl Into<String>, message: impl Into<String>) {
        self.push(Severity::Warning, code, path, message)
    }
    pub fn error(&mut self, code: &'static str, path: impl Into<String>, message: impl Into<String>) {
        self.push(Severity::Error, code, path, message)
    }
}

/// 致命读取错误：输入不是 JSON 对象，无法产生任何模型。
#[derive(Debug, Clone, PartialEq)]
pub struct LoadError {
    pub message: String,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bbmodel 读取失败：{}", self.message)
    }
}

impl std::error::Error for LoadError {}
