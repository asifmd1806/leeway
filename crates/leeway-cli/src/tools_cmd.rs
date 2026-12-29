//! `leeway tools`: every tool Leeway can reach (built in, plugins, workbenches and MCP servers), and
//! `leeway tools search WORDS` to find the ones that fit a job (see leeway_mcp::search).

use clap::Subcommand;
use leeway_core::plugin::Registry;
use leeway_core::Config;
use leeway_mcp::search::{self, Entry, ModelState, Settings, Unreachable};
use serde_json::{Map, Value};
use std::path::Path;
use std::time::Duration;

#[derive(Subcommand, Debug)]
pub enum ToolsCmd {
    /// Find the tools that fit WORDS, by meaning and words. Only tools whose match score reaches the threshold are
    /// shown; with none, "No tool found".
    Search {
        /// What the tool should do.
        #[arg(required = true)]
        words: Vec<String>,
        /// The lowest match score shown, 0 to 1 (default: tool_search_threshold, 0.4).
        #[arg(long)]
        threshold: Option<f32>,
        /// The most tools shown.
        #[arg(long, default_value_t = 5)]
        limit: usize,
        /// Show every tool with its scores, ignoring the threshold (to choose one).
        #[arg(long)]
        all: bool,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Download the meaning model now (otherwise the first search downloads it).
    Model,
}

/// Every tool, and the servers that couldn't be reached (their saved tools are included, marked `saved`).
fn gather(
    r: &Registry,
    servers: &Map<String, Value>,
    cwd: &Path,
    config: &Config,
) -> anyhow::Result<(Vec<Entry>, Vec<Unreachable>, Vec<std::sync::Arc<leeway_mcp::Link>>)> {
    let mut entries: Vec<Entry> =
        r.tools().iter().map(|t| Entry::of_tool(t.as_ref(), r.tool_origin(&t.spec().name))).collect();
    let mut unreachable = vec![];
    if servers.is_empty() {
        return Ok((entries, unreachable, vec![]));
    }
    let c = leeway_mcp::connect(servers, cwd);
    c.validate_names(r)?;
    let mut identities: Vec<(String, String)> = c.tools.iter().map(|t| (t.server().into(), t.remote_name().into())).collect();
    search::index::keep_only(&servers.keys().cloned().collect::<Vec<_>>());
    let default = leeway_mcp::Mode::parse(&config.mcp_mode).unwrap_or(leeway_mcp::Mode::Tools);
    for t in &c.tools {
        let call = if t.mode.unwrap_or(default) == leeway_mcp::Mode::Code { "mcp" } else { "tool" };
        entries.extend(Entry::of_definition(t.server(), t.definition(), call));
    }
    let saved = search::index::load();
    for f in &c.failures {
        let old = saved.servers.get(&f.server).map(|s| s.tools.clone()).unwrap_or_default();
        for def in &old {
            let name = def.get("name").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("MCP server {:?} cached a tool without a name", f.server))?;
            identities.push((f.server.clone(), name.to_string()));
            entries.extend(Entry::of_definition(&f.server, def, "saved"));
        }
        unreachable.push(Unreachable { server: f.server.clone(), error: f.error.clone(), saved: !old.is_empty() });
    }
    leeway_mcp::tool::validate_identities(identities.iter().map(|(s, t)| (s.as_str(), t.as_str())))?;
    for (server, tool) in identities {
        let name = leeway_mcp::tool::tool_name(&server, &tool)?;
        if r.tools().iter().any(|t| t.spec().name == name) {
            anyhow::bail!("duplicate tool name {name:?}: registered tool conflicts with MCP server {server:?} tool {tool:?}");
        }
    }
    Ok((entries, unreachable, c.clients))
}

/// The MCP servers a session here would start: `mcp_servers`, plugin folders', workbenches' and marketplace
/// plugins' (a name already taken wins).
fn all_servers(config: &Config, cwd: &Path, plugin_servers: Map<String, Value>) -> Map<String, Value> {
    let mut all = plugin_servers;
    for w in leeway_app::backend::session_workbenches(config) {
        for (k, v) in w.mcp_servers() {
            all.entry(k).or_insert(v);
        }
    }
    for p in leeway_app::backend::market_plugins(config) {
        for (k, v) in p.mcp_servers(cwd) {
            all.entry(k).or_insert(v);
        }
    }
    all
}

fn pct(x: f32) -> String {
    format!("{:>3}%", (x * 100.0).round() as i64)
}

fn first_line(s: &str) -> String {
    let l = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if l.chars().count() > 110 {
        format!("{}…", l.chars().take(109).collect::<String>())
    } else {
        l.to_string()
    }
}

fn wait_for_model(setting: &str, quiet: bool) -> ModelState {
    let state = search::model(setting);
    if !matches!(state, ModelState::Downloading) {
        return state;
    }
    if !quiet {
        eprintln!("Downloading the meaning model {setting} (about 30 MB, once)…");
    }
    search::model_waiting(setting, Duration::from_secs(180))
}

pub fn run(
    action: Option<&ToolsCmd>,
    r: &Registry,
    config: &Config,
    cwd: &Path,
    plugin_servers: Map<String, Value>,
) -> anyhow::Result<i32> {
    match action {
        Some(ToolsCmd::Model) => match search::embed::download(&config.tool_search_model) {
            Ok(dir) => {
                let e = search::embed::Embedder::load(&dir)?;
                println!("{} is ready in {} ({} numbers a vector).", e.name, dir.display(), e.dim());
                Ok(0)
            }
            Err(e) => {
                eprintln!("leeway: {e:#}");
                Ok(1)
            }
        },
        Some(ToolsCmd::Search { words, threshold, limit, all, json }) => {
            let servers = all_servers(config, cwd, plugin_servers);
            let (entries, unreachable, _links) = gather(r, &servers, cwd, config)?;
            let mut s = Settings::from_config(config);
            if let Some(t) = threshold {
                s.threshold = t.clamp(0.0, 1.0);
            }
            s.limit = (*limit).max(1);
            let model = wait_for_model(&s.model, *json);
            let query = words.join(" ");
            let mut res = if *all {
                search::rank_all(&entries, &query, &model)
            } else {
                search::search(&entries, &query, &s, &model)
            };
            res.unreachable = unreachable;
            if *json {
                println!("{}", serde_json::to_string_pretty(&res)?);
                return Ok(if res.hits.is_empty() { 1 } else { 0 });
            }
            if res.hits.is_empty() {
                println!("No tool found.");
            } else {
                for h in &res.hits {
                    let e = &h.entry;
                    let detail = match h.meaning {
                        Some(m) if *all => format!("  (meaning {}, words {})", pct(m).trim(), pct(h.words).trim()),
                        _ => String::new(),
                    };
                    println!("{}  {}  {}{detail}", pct(h.score), e.name, e.source);
                    println!("      {}", first_line(&e.description));
                    if e.call != "tool" {
                        println!("      {}", e.how());
                    }
                }
            }
            for u in &res.unreachable {
                let saved = if u.saved { "; searched its last saved tool list" } else { "; no saved tool list" };
                println!("Couldn't reach {}{saved}: {}", u.server, first_line(&u.error));
            }
            if let Some(n) = &res.note {
                println!("Note: {n}.");
            }
            Ok(if res.hits.is_empty() { 1 } else { 0 })
        }
        None => {
            let servers = all_servers(config, cwd, plugin_servers);
            let (entries, unreachable, _links) = gather(r, &servers, cwd, config)?;
            let mut by_source: Vec<(String, Vec<&Entry>)> = vec![];
            for e in &entries {
                match by_source.iter_mut().find(|(s, _)| *s == e.source) {
                    Some((_, list)) => list.push(e),
                    None => by_source.push((e.source.clone(), vec![e])),
                }
            }
            for (source, list) in &by_source {
                let saved = list.iter().any(|e| e.call == "saved");
                println!(
                    "{source}{} ({} tool{})",
                    if saved { ", last saved list" } else { "" },
                    list.len(),
                    if list.len() == 1 { "" } else { "s" }
                );
                for e in list {
                    println!("  {}  {}", e.name, first_line(&e.description));
                }
            }
            for u in &unreachable {
                println!("Couldn't reach {}: {}", u.server, first_line(&u.error));
            }
            println!("Find one with: leeway tools search WORDS");
            Ok(0)
        }
    }
}
