
use serde::Serialize;
use serde_json::{json, Value};

pub mod exit {
    pub const OK: u8 = 0;
    pub const INVALID: u8 = 1;
    pub const USAGE: u8 = 2;
    pub const RUNTIME: u8 = 3;
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Notice {
    pub code: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub message: String,
}

impl Notice {
    pub fn new(code: &str, path: &str, message: String) -> Self {
        Self {
            code: code.to_string(),
            path: path.to_string(),
            message,
        }
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Partial {
    pub id: Option<String>,
    pub title: Option<String>,
    pub seed: Option<u64>,
    pub duration_ticks: Option<u32>,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub stage: &'static str,
    pub exit: u8,
    pub errors: Vec<Value>,
    pub warnings: Vec<Value>,
    pub partial: Option<Partial>,
}

impl Failure {
    pub fn new(stage: &'static str, exit: u8, code: &str, message: impl Into<String>) -> Self {
        Self {
            stage,
            exit,
            errors: vec![json!({ "code": code, "message": message.into() })],
            warnings: Vec::new(),
            partial: None,
        }
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new("usage", exit::USAGE, "usage", message).hint("运行 ./tickstage help 查看用法")
    }

    pub fn io(stage: &'static str, what: &str, e: impl std::fmt::Display) -> Self {
        Self::new(stage, exit::RUNTIME, "io_error", format!("{what}: {e}"))
    }

    pub fn with_errors(stage: &'static str, exit: u8, errors: Vec<Value>) -> Self {
        Self {
            stage,
            exit,
            errors,
            warnings: Vec::new(),
            partial: None,
        }
    }

    pub fn hint(mut self, hint: &str) -> Self {
        if let Some(Value::Object(m)) = self.errors.first_mut() {
            m.insert("hint".into(), Value::String(hint.to_string()));
        }
        self
    }

    pub fn partial(mut self, p: Partial) -> Self {
        self.partial = Some(p);
        self
    }

    pub fn first_code(&self) -> String {
        self.errors
            .first()
            .and_then(|e| e.get("code"))
            .and_then(Value::as_str)
            .unwrap_or("error")
            .to_string()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ok": false,
            "stage": self.stage,
            "exitCode": self.exit,
            "errors": self.errors,
            "warnings": self.warnings,
        })
    }
}
