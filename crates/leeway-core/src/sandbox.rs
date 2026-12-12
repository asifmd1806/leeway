//! The sandbox around the commands tools run (see the `leeway-sandbox` crate for the policy and how it is enforced).
//!
//! Tools that start programs say so ([`crate::Tool::runs_commands`]) and start them through [`command`], the one
//! way a model-run program is spawned. Before such a tool runs, the agent works out the session's sandbox
//! ([`Confine`]) from the policy in force ([`policy`]) and hands it to the tool in its [`ToolContext`]; with the
//! sandbox off, or for one command the person let leave it, the tool gets none and runs the program as before.

use crate::config::Config;
use crate::tool::{ToolContext, ToolEnv};
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

pub use leeway_sandbox as sb;

/// One command's sandbox: the session's resolved policy, what enforces it here, and what runs beside the command
/// for its network (the proxy when only some sites are allowed), which stops when the last copy is dropped.
#[derive(Clone)]
pub struct Confine {
    pub resolved: sb::Resolved,
    pub backend: sb::Backend,
    pub net: Option<Arc<sb::net::Net>>,
}

impl std::fmt::Debug for Confine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Confine").field("resolved", &self.resolved).field("backend", &self.backend).finish_non_exhaustive()
    }
}

impl Confine {
    /// The sandbox for one command, with its network started (see [`sb::Resolved::start_net`]).
    pub fn start(mut resolved: sb::Resolved, backend: sb::Backend) -> Result<Confine, String> {
        let net = resolved
            .start_net(&backend)
            .map_err(|e| format!("the sandbox's network for the allowed sites can't start here: {e}"))?;
        Ok(Confine { resolved, backend, net: net.map(Arc::new) })
    }

    /// The hosts the command's proxy refused so far.
    pub fn refused(&self) -> Vec<(String, sb::net::Refused)> {
        self.net.as_ref().and_then(|n| n.proxy.as_ref()).map(|p| p.refused()).unwrap_or_default()
    }

    /// The `[sandbox]` lines to add after a command's output (see [`sb::report`]).
    pub fn notes(&self, command: &str, output: &str, failed: bool, cwd: &Path) -> Vec<String> {
        sb::report::notes(&self.resolved, command, output, failed, cwd, &self.refused())
    }
}

/// The policy in force: the `sandbox` object of `config.json` in Leeway's folder, read afresh each time so a change
/// in Settings reaches running sessions; else the session's own setting.
pub fn policy(config: &Config) -> sb::Policy {
    let home = Config::read_layer(&crate::config::home().join("config.json")).ok();
    match home.as_ref().and_then(|h| h.get("sandbox")) {
        Some(v) => serde_json::from_value(v.clone()).unwrap_or_else(|_| {
            // A policy that can't be read is not a reason to run unsandboxed: keep the default preset, on.
            sb::Policy { enabled: true, ..Default::default() }
        }),
        None => config.sandbox.clone(),
    }
}

/// The session's folders for the policy's placeholders. `env` holds the tools' extra environment, where MCP code
/// mode names its endpoint.
pub fn vars(config: &Config, workdir: &Path, session_dir: &Path, env: &ToolEnv) -> sb::Vars {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(leeway_host::home_dir);
    let loopback_ports = env
        .vars
        .iter()
        .filter(|(k, _)| k == "LEEWAY_MCP_URL")
        .filter_map(|(_, v)| v.rsplit(':').next().and_then(|p| p.trim_end_matches('/').parse().ok()))
        .collect();
    sb::Vars {
        home,
        leeway: crate::config::home(),
        workdir: workdir.to_path_buf(),
        source_dirs: config.source_dirs.clone(),
        session_tmp: session_dir.join("tmp"),
        memory: config.memory_folder(),
        loopback_ports,
    }
}

/// Start `program` with `args` for a tool: inside the sandbox when the context has one. Set the working folder,
/// environment and stdio on the result as for the program itself.
pub fn command<I, S>(ctx: &ToolContext<'_>, program: impl AsRef<OsStr>, args: I) -> Command
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    match &ctx.sandbox {
        Some(c) => c.resolved.command(&c.backend, program, args),
        None => {
            let mut cmd = Command::new(program);
            cmd.args(args);
            cmd
        }
    }
}

/// The environment filter commands get: config.json's `shell_environment_policy`, or, inside the sandbox when none is
/// set, everything but variables whose names hold KEY, SECRET, TOKEN or PASSWORD.
pub fn env_policy(ctx: &ToolContext<'_>) -> Option<Value> {
    match (&ctx.config.shell_environment_policy, &ctx.sandbox) {
        (Some(p), _) => Some(p.clone()),
        (None, Some(_)) => Some(json!({"ignore_default_excludes": false, "exclude": ["*PASSWORD*"]})),
        (None, None) => None,
    }
}

/// The variables a sandboxed command needs: its own temporary folder, and the proxy when only some sites are
/// allowed.
pub fn env_vars(ctx: &ToolContext<'_>) -> Vec<(String, String)> {
    match &ctx.sandbox {
        Some(c) => {
            let mut v = vec![("TMPDIR".into(), c.resolved.session_tmp.display().to_string())];
            v.extend(c.resolved.net_env());
            v
        }
        None => vec![],
    }
}

/// `text` with the sandbox's notes for `command` after it.
pub fn with_notes(ctx: &ToolContext<'_>, command: &str, text: String, failed: bool) -> String {
    let Some(c) = &ctx.sandbox else { return text };
    let notes = c.notes(command, &text, failed, ctx.workdir);
    if notes.is_empty() {
        text
    } else if text.is_empty() {
        notes.join("\n")
    } else {
        format!("{}\n{}", text.trim_end_matches('\n'), notes.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_mode_port_reaches_the_sandbox() {
        let d = tempfile::tempdir().unwrap();
        let env = ToolEnv { vars: vec![("LEEWAY_MCP_URL".into(), "http://127.0.0.1:41234".into())], path: vec![] };
        let v = vars(&Config::default(), d.path(), &d.path().join("s"), &env);
        assert_eq!(v.loopback_ports, vec![41234]);
        assert_eq!(v.session_tmp, d.path().join("s/tmp"));
    }
}
