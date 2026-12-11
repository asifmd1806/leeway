//! The tool index on disk: each MCP server's tools as it last listed them, and whether Leeway could reach it, in
//! `~/.leeway/cache/tools.json`. Written whenever a server is started (a session, `leeway mcp`, `leeway tools`), is
//! started again after it was lost, or says its tool list changed; read by `leeway tools` for servers it can't reach.
//!
//! ```json
//! {"servers": {"github": {"tools": [{"name": "create_issue", "description": "...", "inputSchema": {...}}],
//!                         "listed_at": 1765420000.5, "error": null, "failed_at": null}}}
//! ```

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// One server in the index.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ServerEntry {
    /// The tools as the server listed them (`name`, `description`, `inputSchema`).
    pub tools: Vec<Value>,
    /// When the tools were last listed, in seconds since 1970.
    pub listed_at: Option<f64>,
    /// Why the server couldn't be reached the last time it was tried; None once it is reached again.
    pub error: Option<String>,
    pub failed_at: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    pub servers: BTreeMap<String, ServerEntry>,
}

fn path_override() -> &'static RwLock<Option<PathBuf>> {
    static P: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();
    P.get_or_init(|| RwLock::new(None))
}

/// Where the index is: `~/.leeway/cache/tools.json`, unless [`set_path`] changed it.
pub fn path() -> PathBuf {
    path_override()
        .read()
        .ok()
        .and_then(|p| p.clone())
        .unwrap_or_else(|| leeway_core::config::home().join("cache").join("tools.json"))
}

/// Keep the index somewhere else (embedders and tests).
pub fn set_path(p: Option<PathBuf>) {
    if let Ok(mut o) = path_override().write() {
        *o = p;
    }
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// The index as it is on disk (empty when there is none or it can't be read).
pub fn load() -> Index {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Read, change and write the index, one change at a time in this program; the file is replaced whole, so a reader
/// never sees half of it.
fn update(f: impl FnOnce(&mut Index)) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut idx = load();
    f(&mut idx);
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = p.with_extension(format!("json.{}.tmp", std::process::id()));
    if let Ok(text) = serde_json::to_string(&idx) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// Only what search reads of a tool, so the index doesn't keep annotations and other details that change often.
fn trim(def: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for k in ["name", "title", "description", "inputSchema"] {
        if let Some(v) = def.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    Value::Object(out)
}

/// Record that `server` was reached and listed `tools`.
pub fn listed(server: &str, tools: &[Value]) {
    let tools: Vec<Value> = tools.iter().map(trim).collect();
    update(|idx| {
        let e = idx.servers.entry(server.to_string()).or_default();
        e.tools = tools;
        e.listed_at = Some(now());
        e.error = None;
        e.failed_at = None;
    });
}

/// Record that `server` couldn't be reached; its last list stays.
pub fn failed(server: &str, error: &str) {
    update(|idx| {
        let e = idx.servers.entry(server.to_string()).or_default();
        e.error = Some(error.to_string());
        e.failed_at = Some(now());
    });
}

/// Forget servers that are no longer configured.
pub fn keep_only(servers: &[String]) {
    update(|idx| idx.servers.retain(|k, _| servers.contains(k)));
}
