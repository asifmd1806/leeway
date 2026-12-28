//! Model Context Protocol client. Each configured MCP server is started (stdio) or reached (Streamable HTTP), and
//! each valid tool becomes a Leeway tool, usually named `SERVER__TOOL`.
//!
//! ```json
//! "mcp_servers": {
//!   "files": {"command": "my-mcp-server", "args": ["--root", "."], "env": {"TOKEN": "..."}},
//!   "docs":  {"url": "https://example.com/mcp", "headers": {"Authorization": "Bearer ..."}},
//!   "off":   {"command": "x", "enabled": false}
//! }
//! ```
//!
//! Optional per server: `cwd`, `startup_timeout_s` (default 30), `tool_timeout_s` (default 600), `tools` (only
//! these tool names), `enabled`, `mode` (`tools`, `code` or `both`; see [`code`]), and for a URL `auth` (`oauth`,
//! the default when no `Authorization` header is set, or `none`), `oauth` (`client_id`, `client_secret`, `scope`,
//! `redirect_port`) and `bearer_token_env_var`; see [`auth`]. `${NAME}` in `headers`, `env` and `oauth` values is
//! replaced with the environment variable NAME.

pub mod auth;
pub mod client;
pub mod code;
pub mod link;
pub mod search;
pub mod tool;

pub use client::{Client, ServerSpec};
pub use code::CodeMode;
pub use link::{Health, Link, State};
pub use tool::McpTool;

/// How a server's tools reach the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Each tool is a tool the model calls directly.
    Tools,
    /// Tools are called from bash with the `mcp` command, or over local HTTP; their schemas stay out of the context.
    Code,
    /// Both.
    Both,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "tools" | "" => Some(Mode::Tools),
            "code" => Some(Mode::Code),
            "both" => Some(Mode::Both),
            _ => None,
        }
    }
}

fn auth_override() -> &'static std::sync::RwLock<Option<std::path::PathBuf>> {
    static P: std::sync::OnceLock<std::sync::RwLock<Option<std::path::PathBuf>>> = std::sync::OnceLock::new();
    P.get_or_init(|| std::sync::RwLock::new(None))
}

/// Where MCP sign-ins are kept: `~/.leeway/auth/mcp.json`, unless [`set_auth_path`] changed it.
pub fn auth_path() -> std::path::PathBuf {
    auth_override().read().ok().and_then(|p| p.clone()).unwrap_or_else(auth::default_path)
}

/// Keep MCP sign-ins somewhere else (for embedders and tests).
pub fn set_auth_path(path: Option<std::path::PathBuf>) {
    if let Ok(mut p) = auth_override().write() {
        *p = path;
    }
}

use leeway_core::config::Config;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::tool::Tool;
use std::path::Path;
use std::sync::Arc;

/// The protocol version this client asks for.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// A server that could not be used, and why.
#[derive(Clone, Debug)]
pub struct Failure {
    pub server: String,
    pub error: String,
}

/// What connecting to the configured servers gave.
#[derive(Default)]
pub struct Connected {
    pub tools: Vec<Arc<McpTool>>,
    pub clients: Vec<Arc<Link>>,
    pub failures: Vec<Failure>,
}

impl Connected {
    /// Add the servers' tools to `r` by each server's `mode`, else `default_mode` (the `mcp_mode` setting): as tools,
    /// through code mode (the `mcp` command, added as an environment that also describes it to the model), or both.
    pub fn register(&self, r: &mut Registry, default_mode: &str) -> anyhow::Result<()> {
        let default = Mode::parse(default_mode)
            .ok_or_else(|| anyhow::anyhow!("mcp_mode must be \"tools\", \"code\" or \"both\", not {default_mode:?}"))?;
        let mut code = vec![];
        let mut occupied: std::collections::HashSet<_> = r.tools().iter().map(|t| t.spec().name).collect();
        let mut collisions = vec![];
        for t in &self.tools {
            let m = t.mode.unwrap_or(default);
            let mut direct = false;
            if m != Mode::Code {
                let name = t.spec().name;
                if occupied.insert(name.clone()) {
                    r.add_tool(t.clone());
                    direct = true;
                } else {
                    collisions.push(format!("{} / {} ({name})", t.server(), t.remote_name()));
                }
            }
            if m != Mode::Tools {
                code.push((t.clone(), direct));
            }
        }
        if !code.is_empty() {
            let servers = self
                .clients
                .iter()
                .map(|c| code::ServerInfo {
                    name: c.name().to_string(),
                    instructions: c.client().instructions().map(str::to_string),
                })
                .collect();
            let cm =
                CodeMode::start(code, servers).map_err(|e| anyhow::anyhow!("MCP code mode could not start: {e}"))?;
            r.add_environment(Arc::new(cm));
        }
        if !collisions.is_empty() {
            anyhow::bail!(
                "MCP direct tool name conflict(s); skipped without replacing existing tools: {}",
                collisions.join(", ")
            );
        }
        Ok(())
    }
}

/// Start or reach every enabled server in `servers` (the `mcp_servers` setting) and list their tools. A server that
/// fails is reported, not fatal.
pub fn connect(servers: &serde_json::Map<String, serde_json::Value>, cwd: &Path) -> Connected {
    let mut out = Connected::default();
    let specs: Vec<ServerSpec> = servers
        .iter()
        .filter_map(|(name, v)| match ServerSpec::parse(name, v) {
            Ok(Some(s)) => Some(s),
            Ok(None) => None,
            Err(e) => {
                out.failures.push(Failure { server: name.clone(), error: e.to_string() });
                None
            }
        })
        .collect();
    // Start servers side by side: each may take seconds.
    type Started = anyhow::Result<(Arc<Link>, Vec<Arc<McpTool>>)>;
    let results: Vec<(ServerSpec, Started)> = std::thread::scope(|s| {
        let handles: Vec<_> = specs
            .into_iter()
            .map(|spec| {
                s.spawn(move || {
                    let r = Client::start(&spec, cwd).and_then(|c| {
                        let link = Link::new(spec.clone(), cwd, c);
                        let tools = tool::tools_of(&link, &spec)?;
                        Ok((link, tools))
                    });
                    (spec, r)
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for (spec, r) in results {
        match r {
            Ok((c, tools)) => {
                out.clients.push(c);
                out.tools.extend(tools);
            }
            Err(e) => {
                let error = format!("{e:#}");
                search::index::failed(&spec.name, &error);
                out.failures.push(Failure { server: spec.name.clone(), error })
            }
        }
    }
    out
}

/// Registers the tools of the servers in the config's `mcp_servers`. Installed automatically by the leeway
/// command, desktop and web apps when servers are configured; failures are kept in [`McpPlugin::failures`].
#[derive(Default)]
pub struct McpPlugin {
    failures: std::sync::Mutex<Vec<Failure>>,
}

impl McpPlugin {
    pub fn failures(&self) -> Vec<Failure> {
        self.failures.lock().map(|f| f.clone()).unwrap_or_default()
    }
}

impl Plugin for McpPlugin {
    fn name(&self) -> &str {
        "mcp"
    }

    fn description(&self) -> &str {
        "tools from the MCP servers in mcp_servers"
    }

    fn register(&self, r: &mut Registry, config: &Config) -> anyhow::Result<()> {
        let cwd = config.workdir.clone().unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let c = connect(&config.session_mcp_servers(), &cwd);
        c.register(r, &config.mcp_mode)?;
        if let Ok(mut f) = self.failures.lock() {
            f.extend(c.failures);
        }
        Ok(())
    }
}
