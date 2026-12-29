//! Read and maintain the shared Security vulnerability catalog using the authoritative workbench API.
//! This command reads metadata feeds only; it never downloads exploit payloads or contacts a target.

use crate::vulndb as db;
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Subcommand, Debug)]
enum SecurityCmd {
    /// Catalog freshness, source counts, partial reads, and errors (no network refresh).
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Explicitly refresh the catalog from its public metadata sources and wait for completion.
    #[command(alias = "refresh")]
    Update {
        #[arg(long)]
        json: bool,
    },
    /// Search local catalog metadata by product/version, identifier, and filters.
    Search {
        /// Product, package, or CVE/GHSA/EDB identifier. Omit to use filters only.
        query: Option<String>,
        #[arg(long)]
        version: Option<String>,
        /// One severity; repeat to include more than one.
        #[arg(long, value_parser = parse_severity)]
        severity: Vec<String>,
        /// Only entries listed by CISA KEV.
        #[arg(long)]
        known_exploited: bool,
        /// Only entries with a public exploit index pointer (not its contents).
        #[arg(long)]
        exploit: bool,
        /// At most 100 entries, never an unbounded dump.
        #[arg(long, default_value_t = 20, value_parser = parse_limit)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Read one local catalog record by CVE, GHSA, EDB, or local V- identifier.
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

/// Internal skill helper command parser. This binary never starts any Leeway app or model services.
#[derive(Parser)]
#[command(name = "security-catalog", about = "Shared vulnerability reference catalog", version)]
struct Cli {
    #[command(subcommand)]
    action: SecurityCmd,
}

pub fn main() -> i32 {
    let cli = Cli::parse();
    match run(&cli.action, &leeway_core::config::home()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("security-catalog: {e:#}");
            1
        }
    }
}

fn parse_limit(value: &str) -> Result<usize, String> {
    let value = value.parse::<usize>().map_err(|_| "limit must be an integer from 1 to 100".to_string())?;
    if !(1..=100).contains(&value) {
        return Err("limit must be between 1 and 100".into());
    }
    Ok(value)
}

fn parse_severity(value: &str) -> Result<String, String> {
    let value = value.to_ascii_lowercase();
    if !db::SEVERITIES.contains(&value.as_str()) {
        return Err(format!("severity must be one of {}", db::SEVERITIES.join(", ")));
    }
    Ok(value)
}

impl SecurityCmd {
    fn json(&self) -> bool {
        match self {
            Self::Status { json } | Self::Update { json } | Self::Search { json, .. } | Self::Get { json, .. } => *json,
        }
    }
}

fn label(name: &str) -> &str {
    match name {
        "nvd" => "NVD",
        "kev" => "CISA KEV",
        "exploitdb" => "ExploitDB index",
        "github" => "GitHub advisories",
        s => s,
    }
}

fn freshness(t: f64) -> String {
    if t > 0.0 {
        db::date(t)
    } else {
        "never".into()
    }
}

fn status_text(st: &db::Status) -> String {
    let mut out = vec![if st.running {
        format!("Catalog refresh running{}", if st.step.is_empty() { String::new() } else { format!(": {}", st.step) })
    } else {
        format!("Last refresh attempt: {}", freshness(st.tried))
    }];
    if !st.running && !st.step.is_empty() {
        out.push(format!("Last refresh error: {}", st.step));
    }
    for name in db::SOURCES {
        let source = st.source(name);
        let partial = if source.partial { " (partial; next refresh continues)" } else { "" };
        let error = if source.error.is_empty() { String::new() } else { format!("; error: {}", source.error) };
        out.push(format!(
            "{}: {} entries; last read {}{partial}{error}",
            label(name),
            source.count,
            freshness(source.updated)
        ));
    }
    out.join("\n")
}

/// A transport/update error is not the only failure: the updater can commit some sources and return a Status with
/// source errors or incomplete pagination. A caller must not mistake that for a fully refreshed catalog.
fn update_complete(st: &db::Status) -> bool {
    !st.running
        && db::SOURCES.iter().all(|name| {
            let s = st.source(name);
            s.updated > 0.0 && !s.partial && s.error.is_empty()
        })
}

struct Output {
    code: i32,
    text: String,
    data: Value,
}

fn execute(action: &SecurityCmd, home: &Path, fetch: &dyn db::Fetch, year: i32) -> Result<Output, String> {
    match action {
        SecurityCmd::Status { .. } => {
            let st = db::status(home)?;
            Ok(Output { code: 0, text: status_text(&st), data: json!(st) })
        }
        SecurityCmd::Update { .. } => {
            // Synchronous, so exit status means the refresh finished. The workbench owns the durable lease,
            // source-specific refresh policy and transactional publication; a second process is refused there.
            let st = db::update(home, fetch, year)?;
            let complete = update_complete(&st);
            let heading =
                if complete { "Catalog refresh complete." } else { "Catalog refresh incomplete; check each source." };
            Ok(Output {
                code: if complete { 0 } else { 1 },
                text: format!("{heading}\n{}", status_text(&st)),
                data: json!(st),
            })
        }
        SecurityCmd::Search { query, version, severity, known_exploited, exploit, limit, .. } => {
            let q = db::Query {
                query: query.clone().unwrap_or_default(),
                version: version.clone().unwrap_or_default(),
                severity: severity.clone(),
                known_exploited: *known_exploited,
                exploit: *exploit,
                limit: (*limit).clamp(1, 100),
            };
            let found = db::search(home, &q)?;
            let st = db::status(home)?;
            let empty = found.entries.is_empty() && db::is_empty(home)?;
            let mut text = if empty {
                "The local catalog is empty; use an explicitly authorized security update to populate it.".to_string()
            } else if found.entries.is_empty() {
                "No catalog entry matches. That is not evidence that a product is safe.".to_string()
            } else {
                format!("{} matching entries ({} shown):", found.total, found.entries.len())
            };
            for entry in &found.entries {
                text.push('\n');
                text.push_str(&entry.line());
            }
            if !found.products.is_empty() {
                text.push_str(&format!("\nProducts matched: {}", found.products.join(", ")));
            }
            text.push_str(&format!("\n{}", status_text(&st)));
            Ok(Output {
                code: 0,
                text,
                data: json!({
                    "entries": found.entries,
                    "total": found.total,
                    "products": found.products,
                    "catalog_empty": empty,
                    "status": st,
                }),
            })
        }
        SecurityCmd::Get { id, .. } => {
            let v = db::get(home, id)?;
            Ok(Output { code: 0, text: v.text(), data: json!(v) })
        }
    }
}

fn run(action: &SecurityCmd, home: &Path) -> anyhow::Result<i32> {
    let json_output = action.json();
    match execute(action, home, &db::Web, db::this_year()) {
        Ok(out) => {
            if json_output {
                println!("{}", serde_json::to_string_pretty(&out.data)?);
            } else {
                println!("{}", out.text);
            }
            Ok(out.code)
        }
        Err(error) => {
            if json_output {
                println!("{}", serde_json::to_string_pretty(&json!({"error": error}))?);
            } else {
                eprintln!("security-catalog: {error}");
            }
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_success_requires_every_source_to_finish() {
        let mut st = db::Status {
            sources: db::SOURCES
                .iter()
                .map(|name| db::SourceStatus { name: (*name).into(), updated: 1.0, ..Default::default() })
                .collect(),
            ..Default::default()
        };
        assert!(update_complete(&st));
        st.sources[0].partial = true;
        assert!(!update_complete(&st));
        st.sources[0].partial = false;
        st.sources[1].error = "synthetic source error".into();
        assert!(!update_complete(&st));
        st.sources[1].error.clear();
        st.sources[2].updated = 0.0;
        assert!(!update_complete(&st));
    }
}
