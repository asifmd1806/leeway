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
    /// A name collision or invalid identity rejects the entire MCP inventory, not only one route.
    pub catalog_error: Option<tool::CatalogError>,
}

impl Connected {
    /// Validate every mode against the existing registry, even code-only tools.
    pub fn validate_names(&self, r: &Registry) -> anyhow::Result<()> {
        if let Some(error) = &self.catalog_error {
            return Err(error.clone().into());
        }
        if !self.tools.is_empty() && r.environments().iter().any(|e| e.name() == "mcp-code") {
            anyhow::bail!("MCP code mode is already registered; rebuild the registry instead of adding another catalog");
        }
        let tools: Vec<Arc<dyn Tool>> = self.tools.iter().map(|t| t.clone() as Arc<dyn Tool>).collect();
        r.check_tool_names(&tools)
    }

    /// Add all of the servers' tools transactionally, after checking the complete inventory.
    pub fn register(&self, r: &mut Registry, default_mode: &str) -> anyhow::Result<()> {
        let default = Mode::parse(default_mode)
            .ok_or_else(|| anyhow::anyhow!("mcp_mode must be \"tools\", \"code\" or \"both\", not {default_mode:?}"))?;
        self.validate_names(r)?;
        let mut direct: Vec<Arc<dyn Tool>> = vec![];
        let mut code = vec![];
        for t in &self.tools {
            let m = t.mode.unwrap_or(default);
            if m != Mode::Code {
                direct.push(t.clone());
            }
            if m != Mode::Tools {
                code.push((t.clone(), m == Mode::Both));
            }
        }
        // Start the code environment before mutating the registry so any startup error leaves it intact.
        let environment = if code.is_empty() {
            None
        } else {
            let servers = self.clients.iter().map(|c| code::ServerInfo {
                name: c.name().to_string(),
                instructions: c.client().instructions().map(str::to_string),
            }).collect();
            Some(CodeMode::start(code, servers).map_err(|e| anyhow::anyhow!("MCP code mode could not start: {e}"))?)
        };
        r.try_add_tools(direct)?;
        if let Some(env) = environment {
            r.add_environment(Arc::new(env));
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
                if let Some(error) = e.downcast_ref::<tool::CatalogError>() {
                    if out.catalog_error.is_none() {
                        out.catalog_error = Some(error.clone());
                    }
                }
                let error = format!("{e:#}");
                search::index::failed(&spec.name, &error);
                out.failures.push(Failure { server: spec.name.clone(), error })
            }
        }
    }
    if out.catalog_error.is_none() {
        if let Err(error) = tool::validate_identities(out.tools.iter().map(|t| (t.server(), t.remote_name()))) {
            out.failures.push(Failure { server: "MCP catalog".into(), error: error.to_string() });
            out.catalog_error = Some(error);
        }
    }
    if out.catalog_error.is_some() {
        out.tools.clear();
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
