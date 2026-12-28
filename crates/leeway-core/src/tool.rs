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
    /// Variables and PATH entries that programs a tool starts should get (from the registry's environments, such
    /// as MCP code mode's `mcp` command). Tools that run programs apply it with [`ToolEnv::apply`].
    pub env: ToolEnv,
    /// The session's spending, for tools that call models themselves (subagents): its book and limits, and where
    /// to leave what they spent so the session counts it.
    pub budget: Budget,
    /// The sandbox programs the tool starts run in (see [`crate::sandbox`]); None runs them as the person, with no
    /// limits (the sandbox is off, or the person let this one call leave it).
    pub sandbox: Option<crate::sandbox::Confine>,
}

/// What a tool that makes model calls of its own needs to stay inside the session's spend limits, and to have its
/// spending counted as the session's.
#[derive(Clone, Debug, Default)]
pub struct Budget {
    /// The person's spend book (where the limits are), when the agent has one.
    pub book: Option<crate::spend::SpendBook>,
    /// What the session had spent when the tool started, in USD.
    pub session_spent: f64,
    /// Meters of the agents a tool ran; the session adds them to its own after the tool returns.
    pub spent: Arc<std::sync::Mutex<Vec<crate::meter::Meter>>>,
}

/// Extra environment for programs that tools start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolEnv {
    /// Variables to set (a later entry with the same name wins).
    pub vars: Vec<(String, String)>,
    /// Directories put in front of `PATH`, in order.
    pub path: Vec<PathBuf>,
}

impl ToolEnv {
    pub fn is_empty(&self) -> bool {
        self.vars.is_empty() && self.path.is_empty()
    }

    /// Add another environment's variables and PATH entries after this one's.
    pub fn extend(&mut self, other: ToolEnv) {
        self.vars.extend(other.vars);
        self.path.extend(other.path);
    }

    /// Set the variables in `env` and put the PATH entries in front of its `PATH`.
    pub fn apply(&self, env: &mut std::collections::BTreeMap<String, String>) {
        for (k, v) in &self.vars {
            env.insert(k.clone(), v.clone());
        }
        if self.path.is_empty() {
            return;
        }
        let key = env.keys().find(|k| k.eq_ignore_ascii_case("PATH")).cloned().unwrap_or_else(|| "PATH".into());
        let old = env.get(&key).cloned().unwrap_or_default();
        let mut dirs: Vec<PathBuf> = self.path.clone();
        dirs.extend(std::env::split_paths(&old));
        if let Ok(joined) = std::env::join_paths(dirs) {
            env.insert(key, joined.to_string_lossy().into_owned());
        }
    }

    /// Apply to a `Command` that inherits the process environment.
    pub fn apply_to(&self, cmd: &mut std::process::Command) {
        if self.is_empty() {
            return;
        }
        let mut env: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
        if let Some(p) = std::env::var_os("PATH") {
            env.insert("PATH".into(), p.to_string_lossy().into_owned());
        }
        self.apply(&mut env);
        cmd.envs(env);
    }
}

/// Original MCP identity, independent of the provider-callable identifier and compatibility hook name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpIdentity {
    pub server: String,
    pub tool: String,
}

/// A tool the model can call.
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    /// Stable hook-facing spelling, separate from the provider API's callable name.
    /// By default they are the same; MCP wrappers retain their established hook identifiers.
    fn hook_name(&self) -> String {
        self.spec().name
    }
    /// Original identity for MCP-specific hooks (None for native and plugin command tools).
    fn mcp_identity(&self) -> Option<McpIdentity> {
        None
    }
    /// Run the tool. `Ok` and `Err` text both go back to the model; `Err` marks a failure for hooks and logs.
    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String>;
    /// The MCP server the tool comes from, for a tool that wraps one; None for the harness's and plugins' own tools.
    /// Only displays read it (the activity panel counts MCP tools apart from the others).
    fn mcp_server(&self) -> Option<String> {
        None
    }
    /// Whether the tool starts programs the model chose (bash, plugin command tools). The agent runs those in the
    /// sandbox and hands it to the tool as [`ToolContext::sandbox`]; the tool starts them with
    /// [`crate::sandbox::command`].
    fn runs_commands(&self) -> bool {
        false
    }
    /// Whether this call only reads (a page, a list) and changes nothing anywhere. Every mode runs such calls without
    /// asking.
    fn reads_only(&self, _args: &Value) -> bool {
        false
    }
    /// Whether this call can't lose anything of the person's: it only reads, or only changes the session's own
    /// bookkeeping in Leeway (its plan, threads, canvases, artifacts), whose own tool calls are gated in turn. Every
    /// mode runs such calls without asking.
    fn harmless(&self, args: &Value) -> bool {
        self.reads_only(args)
    }
    /// Why this call is destructive whatever the Auto mode's check would say (writing over a file that is there), or
    /// None. Only the Bypass mode runs it without asking.
    fn asks_first(&self, _args: &Value, _workdir: &std::path::Path) -> Option<String> {
        None
    }
    /// The commit this call makes, for a tool that commits to a git repository (the Dev workbench's git tools): the
    /// agent runs the `PreCommit` hooks before the call, which can stop it, and the `PostCommit` hooks after it when
    /// `HEAD` moved (see [`crate::git::commit_hooks`]). None for every other call.
    fn commits(&self, _args: &Value) -> Option<crate::git::commit_hooks::CommitCall> {
        None
    }
    /// Whether the model is offered the tool now. Asked before each request, so a tool the person turned off leaves
    /// running chats at their next request; a call to it is refused.
    fn offered(&self) -> bool {
        true
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_env_sets_vars_and_prepends_path() {
        let e = ToolEnv { vars: vec![("A".into(), "1".into())], path: vec![PathBuf::from("/x/bin")] };
        let mut env = std::collections::BTreeMap::new();
        env.insert("PATH".to_string(), "/usr/bin".to_string());
        e.apply(&mut env);
        assert_eq!(env["A"], "1");
        let sep = if cfg!(windows) { ";" } else { ":" };
        assert_eq!(env["PATH"], format!("/x/bin{sep}/usr/bin"));
    }
}
