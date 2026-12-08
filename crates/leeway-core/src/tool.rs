//! The tool extension point. The harness ships one tool, `bash`; plugins can add more.

use crate::config::Config;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// How a tool is described to the model.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments object.
    pub parameters: Value,
}

/// What a tool can see while it runs.
pub struct ToolContext<'a> {
    pub workdir: &'a Path,
    pub session_dir: &'a Path,
    /// A file the tool may write its full output to (shown to the person, and named when output is truncated).
    pub output_path: PathBuf,
    pub config: &'a Config,
    /// Set when the person interrupts: long-running tools should stop and return.
    pub cancel: Arc<AtomicBool>,
}

/// A tool the model can call.
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    /// Run the tool. `Ok` and `Err` text both go back to the model; `Err` marks a failure for hooks and logs.
    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String>;
}

/// Why a tool call cannot run as given (arguments not an object, a required field missing), or None.
pub fn invalid_arguments(spec: &ToolSpec, args: &Value) -> Option<String> {
    let Some(obj) = args.as_object() else {
        return Some(format!("{}: arguments must be a JSON object; the call was not run", spec.name));
    };
    let required = spec.parameters.get("required").and_then(Value::as_array).cloned().unwrap_or_default();
    let missing: Vec<String> = required
        .iter()
        .filter_map(Value::as_str)
        .filter(|k| !obj.get(*k).is_some_and(|v| !v.is_null()))
        .map(str::to_string)
        .collect();
    if missing.is_empty() {
        None
    } else {
        Some(format!("{}: missing required argument(s) {}; the call was not run", spec.name, missing.join(", ")))
    }
}
