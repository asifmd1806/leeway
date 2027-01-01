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
        f.debug_struct("Confine")
            .field("resolved", &self.resolved)
            .field("backend", &self.backend)
            .finish_non_exhaustive()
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

/// What narrows the network a project's commands get, such as a workbench that keeps them to some sites. Asked before
/// each command, so a change reaches running sessions.
pub trait NetLimit: Send + Sync {
    /// The most `project`'s commands may reach, as allow-list entries (with `!` entries for what must stay out; see
    /// [`sb::Network::allow`]). An error turns the network off: when the limit can't be read, nothing is let out.
    fn sites(&self, project: &str) -> Result<Vec<String>, String>;
}

/// The project's own network: from the projects file as it is now when the project is there (a change on the
/// project page reaches running sessions), else the one the session started with. None: the one in Settings.
pub fn project_network(config: &Config) -> Option<sb::Network> {
    use crate::config::WorkspaceOwner;
    let deny = || sb::Network { mode: sb::NetMode::Off, allow: vec![] };
    match config.workspace_owner() {
        Ok(WorkspaceOwner::Standalone) => None,
        Ok(WorkspaceOwner::Space(id)) => match crate::space::Spaces::load(&crate::space::default_path()) {
            Ok(store) => store.get(id).map_or_else(|| Some(deny()), |space| space.network.clone()),
            Err(_) => Some(deny()),
        },
        Ok(WorkspaceOwner::Project(id)) => match crate::project::Projects::load(&crate::project::default_path()) {
            Ok(store) => match store.get(id) {
                Some(p) => p.network.clone(),
                None => config.project_network.clone(),
            },
            Err(_) => config.project_network.clone(),
        },
        Err(_) => Some(deny()),
    }
}

/// The policy a session runs under, narrowed by the selected workspace's network policy.
pub fn effective(config: &Config, limits: &[Arc<dyn NetLimit>]) -> sb::Policy {
    let mut p = policy(config).effective();
    if let Some(n) = project_network(config) {
        p.network = n;
    }
    if let Ok(crate::config::WorkspaceOwner::Project(id) | crate::config::WorkspaceOwner::Space(id)) =
        config.workspace_owner()
    {
        narrow(&mut p.network, id, limits);
    }
    p
}

/// Narrow `net` by `limits`: off stays off; otherwise only the limits' sites, with the allowed sites already listed
/// (the project's own extras) kept beside them. `!` entries keep out what they cover whatever else is listed.
pub fn narrow(net: &mut sb::Network, project: &str, limits: &[Arc<dyn NetLimit>]) {
    if limits.is_empty() || net.mode == sb::NetMode::Off {
        return;
    }
    let mut allow = if net.mode == sb::NetMode::Allowlist { std::mem::take(&mut net.allow) } else { vec![] };
    for l in limits {
        match l.sites(project) {
            Ok(sites) => allow.extend(sites),
            Err(_) => {
                *net = sb::Network { mode: sb::NetMode::Off, allow: vec![] };
                return;
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    allow.retain(|s| seen.insert(s.trim().to_ascii_lowercase()));
    *net = sb::Network { mode: sb::NetMode::Allowlist, allow };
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

    struct Fixed(Result<Vec<String>, String>);
    impl NetLimit for Fixed {
        fn sites(&self, _project: &str) -> Result<Vec<String>, String> {
            self.0.clone()
        }
    }

    #[test]
    fn limits_narrow_the_network() {
        use sb::{NetMode, Network};
        let l: Vec<Arc<dyn NetLimit>> =
            vec![Arc::new(Fixed(Ok(vec!["app.example.com".into(), "!pay.example.com".into()])))];
        let mut n = Network { mode: NetMode::All, allow: vec!["github.com".into()] };
        narrow(&mut n, "p", &l);
        assert_eq!(n.mode, NetMode::Allowlist);
        assert_eq!(n.allow, vec!["app.example.com", "!pay.example.com"]);
        let mut n = Network { mode: NetMode::Allowlist, allow: vec!["pypi.org".into(), "pay.example.com".into()] };
        narrow(&mut n, "p", &l);
        assert_eq!(n.allow, vec!["pypi.org", "pay.example.com", "app.example.com", "!pay.example.com"]);
        assert_eq!(sb::net::allowed(&n.allow, "pay.example.com"), None);
        let mut n = Network { mode: NetMode::Off, allow: vec![] };
        narrow(&mut n, "p", &l);
        assert_eq!(n.mode, NetMode::Off);
        let broken: Vec<Arc<dyn NetLimit>> = vec![Arc::new(Fixed(Err("can't read".into())))];
        let mut n = Network { mode: NetMode::All, allow: vec![] };
        narrow(&mut n, "p", &broken);
        assert_eq!(n.mode, NetMode::Off);
        let mut n = Network { mode: NetMode::All, allow: vec![] };
        narrow(&mut n, "p", &[]);
        assert_eq!(n.mode, NetMode::All);
    }

    #[test]
    fn code_mode_port_reaches_the_sandbox() {
        let d = tempfile::tempdir().unwrap();
        let env = ToolEnv { vars: vec![("LEEWAY_MCP_URL".into(), "http://127.0.0.1:41234".into())], path: vec![] };
        let v = vars(&Config::default(), d.path(), &d.path().join("s"), &env);
        assert_eq!(v.loopback_ports, vec![41234]);
        assert_eq!(v.session_tmp, d.path().join("s/tmp"));
    }
}
