use crate::{CompileError, Result};
use serde_json::Value;
use std::path::Path;

pub fn import(_source: &Path, _out: &Path, _strict: bool) -> Result<Value> {
    Err(CompileError::new("not_implemented", "import mythicmobs"))
}
