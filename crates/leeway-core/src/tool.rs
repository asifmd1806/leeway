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
    let name = &spec.name;
    let Some(obj) = args.as_object() else {
        return Some(format!("{name}: arguments must be a JSON object; nothing was run"));
    };
    // bash needs only `command`, as a string; its other fields are optional. Other tools: the schema's `required`.
    let bash = name == "bash";
    let required: Vec<String> = if bash {
        vec!["command".into()]
    } else {
        let list = spec.parameters.get("required").and_then(Value::as_array).cloned().unwrap_or_default();
        list.iter().filter_map(Value::as_str).map(str::to_string).collect()
    };
    let missing: Vec<String> = required
        .into_iter()
        .filter(|k| match obj.get(k) {
            Some(Value::String(_)) => false,
            Some(Value::Null) | None => true,
            Some(_) => bash,
        })
        .collect();
    if !missing.is_empty() {
        let received: String = args.to_string().chars().take(500).collect();
        return Some(format!(
            "{name}: missing or invalid argument(s) {}; nothing was run. Received: {received}",
            missing.join(", ")
        ));
    }
    if bash {
        let ok = match obj.get("timeout_s") {
            None | Some(Value::Null) | Some(Value::Number(_)) => true,
            Some(Value::String(s)) => {
                let t = s.trim();
                !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
            }
            Some(_) => false,
        };
        if !ok {
            return Some("bash: timeout_s must be a number of seconds; nothing was run".into());
        }
    }
    None
}
