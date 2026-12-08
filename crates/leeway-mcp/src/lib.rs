//! Model Context Protocol client. Each configured MCP server is started (stdio) or reached (Streamable HTTP), and
//! every tool it lists becomes a Leeway tool named `SERVER__TOOL`.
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
//! these tool names), `enabled`.

pub mod client;
pub mod tool;

pub use client::{Client, ServerSpec};
pub use tool::McpTool;

use leeway_core::config::Config;
use leeway_core::plugin::{Plugin, Registry};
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
    pub clients: Vec<Arc<Client>>,
    pub failures: Vec<Failure>,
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
                out.failures.push(Failure {
                    server: name.clone(),
                    error: e.to_string(),
                });
                None
            }
        })
        .collect();
    // Start servers side by side: each may take seconds.
    type Started = anyhow::Result<(Arc<Client>, Vec<Arc<McpTool>>)>;
    let results: Vec<(ServerSpec, Started)> = std::thread::scope(|s| {
        let handles: Vec<_> = specs
            .into_iter()
            .map(|spec| {
                s.spawn(move || {
                    let r = Client::start(&spec, cwd).and_then(|c| {
                        let c = Arc::new(c);
                        let tools = tool::tools_of(&c, &spec)?;
                        Ok((c, tools))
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
            Err(e) => out.failures.push(Failure {
                server: spec.name.clone(),
                error: format!("{e:#}"),
            }),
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
        let cwd = config
            .workdir
            .clone()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let c = connect(&config.mcp_servers, &cwd);
        for t in c.tools {
            r.add_tool(t);
        }
        if let Ok(mut f) = self.failures.lock() {
            f.extend(c.failures);
        }
        Ok(())
    }
}
