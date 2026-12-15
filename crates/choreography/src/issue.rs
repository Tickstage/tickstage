//! Validation and resolution diagnostics.

use serde::Serialize;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// `{severity, code, path, pointer, message}`; `path` looks like `scripts[0].steps[2].target`,
/// `pointer` is the same location as a JSON Pointer. Resolution-time issues use `path = "@tick N"`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    pub severity: Severity,
    pub code: &'static str,
    pub path: String,
    pub pointer: String,
    pub message: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [{}] {}: {}", if self.severity == Severity::Error { "error" } else { "warning" }, self.code, self.path, self.message)
    }
}

/// A location builder producing both the dotted path and the JSON Pointer.
#[derive(Clone, Debug, Default)]
pub struct Loc {
    segs: Vec<Seg>,
}

#[derive(Clone, Debug)]
enum Seg {
    Key(String),
    Index(usize),
}

impl Loc {
    pub fn root() -> Loc {
        Loc::default()
    }
    pub fn key(&self, k: &str) -> Loc {
        let mut l = self.clone();
        l.segs.push(Seg::Key(k.to_string()));
        l
    }
    pub fn index(&self, i: usize) -> Loc {
        let mut l = self.clone();
        l.segs.push(Seg::Index(i));
        l
    }
    pub fn path(&self) -> String {
        let mut s = String::new();
        for seg in &self.segs {
            match seg {
                Seg::Key(k) => {
                    if !s.is_empty() {
                        s.push('.');
                    }
                    s.push_str(k);
                }
                Seg::Index(i) => s.push_str(&format!("[{i}]")),
            }
        }
        s
    }
    pub fn pointer(&self) -> String {
        let mut s = String::new();
        for seg in &self.segs {
            s.push('/');
            match seg {
                Seg::Key(k) => s.push_str(&k.replace('~', "~0").replace('/', "~1")),
                Seg::Index(i) => s.push_str(&i.to_string()),
            }
        }
        s
    }
}

#[derive(Default, Debug)]
pub struct Issues {
    pub list: Vec<Issue>,
}

impl Issues {
    pub fn error(&mut self, code: &'static str, loc: &Loc, message: impl Into<String>) {
        self.push(Severity::Error, code, loc, message.into());
    }
    pub fn warn(&mut self, code: &'static str, loc: &Loc, message: impl Into<String>) {
        self.push(Severity::Warning, code, loc, message.into());
    }
    fn push(&mut self, severity: Severity, code: &'static str, loc: &Loc, message: String) {
        self.list.push(Issue { severity, code, path: loc.path(), pointer: loc.pointer(), message });
    }
    pub fn has_errors(&self) -> bool {
        self.list.iter().any(|i| i.severity == Severity::Error)
    }
}
