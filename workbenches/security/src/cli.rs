//! Read and maintain the shared Security vulnerability catalog using the authoritative workbench API.
//! This command reads metadata feeds only; it never downloads exploit payloads or contacts a target.

use clap::{Parser, Subcommand};
use crate::vulndb as db;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Subcommand, Debug)]
pub enum SecurityCmd {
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
    /// Add public reference metadata to the shared catalog from a JSON Change object.
    Add {
        /// JSON file, or - for stdin. No payloads or exploit code.
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Edit an existing catalog record using a JSON Change object (must include id).
    Edit {
        /// JSON file, or - for stdin. Unspecified fields and existing references are retained.
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        json: bool,
    },
}

/// Hidden process argument used by the bundled agent command, just like the browser helper.
pub const ARG: &str = "__leeway_security";

#[derive(Parser)]
#[command(name = "leeway-security", about = "Shared vulnerability reference catalog")]
struct Helper {
    #[command(subcommand)]
    action: SecurityCmd,
}

/// Called by both the standalone CLI and desktop executable before starting app/model services.
pub fn run_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return;
    }
    let helper = Helper::parse_from(std::iter::once(std::ffi::OsString::from("leeway-security")).chain(args));
    let code = match run(&helper.action, &leeway_core::config::home(), false) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("leeway security: {e:#}");
            2
        }
    };
    std::process::exit(code);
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
            Self::Status { json }
            | Self::Update { json }
            | Self::Search { json, .. }
            | Self::Get { json, .. }
            | Self::Add { json, .. }
            | Self::Edit { json, .. } => *json,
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
    if t > 0.0 { db::date(t) } else { "never".into() }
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
            label(name), source.count, freshness(source.updated)
        ));
    }
    out.join("\n")
}

/// A transport/update error is not the only failure: the updater can commit some sources and return a Status with
/// source errors or incomplete pagination. A caller must not mistake that for a fully refreshed catalog.
fn update_complete(st: &db::Status) -> bool {
    !st.running && db::SOURCES.iter().all(|name| {
        let s = st.source(name);
        s.updated > 0.0 && !s.partial && s.error.is_empty()
    })
}

const MAX_CHANGE_BYTES: u64 = 1 << 20;

fn read_change(path: &Path, stdin: &mut dyn Read) -> Result<db::Change, String> {
    let mut bytes = Vec::new();
    if path == Path::new("-") {
        stdin.take(MAX_CHANGE_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("read stdin: {e}"))?;
    } else {
        std::fs::File::open(path).map_err(|e| format!("read {}: {e}", path.display()))?
            .take(MAX_CHANGE_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("read {}: {e}", path.display()))?;
    }
    if bytes.len() as u64 > MAX_CHANGE_BYTES {
        return Err("the catalog change JSON exceeds 1 MiB".into());
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid catalog change JSON: {e}"))
}

/// Preserve the old catalog-tool attribution: Bash exports the session directory, while a standalone CLI record
/// is attributed to the person. There is intentionally no arbitrary --by flag.
fn writer() -> String {
    std::env::var_os("LEEWAY_SESSION").and_then(|p| {
        PathBuf::from(p).file_name().map(|n| n.to_string_lossy().to_string())
    }).filter(|n| !n.is_empty()).unwrap_or_else(|| db::YOU.into())
}

struct Output {
    code: i32,
    text: String,
    data: Value,
}

fn execute(
    action: &SecurityCmd,
    home: &Path,
    fetch: &dyn db::Fetch,
    year: i32,
    stdin: &mut dyn Read,
    by: &str,
) -> Result<Output, String> {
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
            let heading = if complete { "Catalog refresh complete." } else { "Catalog refresh incomplete; check each source." };
            Ok(Output { code: if complete { 0 } else { 1 }, text: format!("{heading}\n{}", status_text(&st)), data: json!(st) })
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
            Ok(Output { code: 0, text, data: json!({
                "entries": found.entries,
                "total": found.total,
                "products": found.products,
                "catalog_empty": empty,
                "status": st,
            }) })
        }
        SecurityCmd::Get { id, .. } => {
            let v = db::get(home, id)?;
            Ok(Output { code: 0, text: v.text(), data: json!(v) })
        }
        SecurityCmd::Add { input, .. } | SecurityCmd::Edit { input, .. } => {
            let add = matches!(action, SecurityCmd::Add { .. });
            let change = read_change(input, stdin)?;
            let v = db::write(home, change, by, add)?;
            Ok(Output {
                code: 0,
                text: format!("{} {}: {}", v.id, if add { "added" } else { "changed" }, v.line()),
                data: json!(v),
            })
        }
    }
}

pub fn run(action: &SecurityCmd, home: &Path, global_json: bool) -> anyhow::Result<i32> {
    let json_output = global_json || action.json();
    let mut stdin = std::io::stdin().lock();
    match execute(action, home, &db::Web, db::this_year(), &mut stdin, &writer()) {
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
                eprintln!("leeway security: {error}");
            }
            Ok(1)
        }
    }
}

/// Same bundled-process helper pattern as the browser command: no extra executable or network service.
/// Use a separate command name so we never shadow the user's standalone leeway CLI.
pub struct Shim;

impl Shim {
    pub fn dir() -> anyhow::Result<PathBuf> {
        let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file())
            .or_else(|| std::env::current_exe().ok()).ok_or_else(|| anyhow::anyhow!("cannot locate the Leeway executable"))?;
        Self::write_for(&leeway_core::config::home(), &exe)
    }

    /// Install the command for this executable. Kept separate for a test of the actual generated shim.
    pub fn write_for(home: &Path, exe: &Path) -> anyhow::Result<PathBuf> {
        let dir = home.join("security").join("bin");
        std::fs::create_dir_all(&dir)?;
        let (name, text) = script(exe);
        let file = dir.join(name);
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&file, &text)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(dir)
    }
}

fn script(exe: &Path) -> (&'static str, String) {
    if cfg!(windows) {
        ("leeway-security.cmd", format!("@echo off\r\n\"{}\" {ARG} %*\r\n", exe.display()))
    } else {
        let quoted = format!("'{}'", exe.display().to_string().replace('\'', r"'\''"));
        ("leeway-security", format!("#!/bin/sh\nexec {quoted} {ARG} \"$@\"\n"))
    }
}

/// Put the catalog helper on the agent's normal Bash PATH. If it cannot be created, do not fail the workbench or
/// silently pretend it is available: report the failure and leave normal tool/sandbox controls unchanged.
pub struct Command;

impl leeway_core::eval::Environment for Command {
    fn name(&self) -> &str {
        "security-catalog-cli"
    }

    fn prepare(&self, _workdir: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn describe(&self) -> Option<String> {
        Some(match Shim::dir() {
            Ok(_) => "Use the vulnerabilities skill with the bundled leeway-security command in Bash (leeway-security --help).".into(),
            Err(e) => format!("The bundled leeway-security helper could not be made: {e:#}. If leeway security is installed, it has the same actions; otherwise report the blocker. Do not bypass sandbox or approval controls."),
        })
    }

    fn tool_env(&self) -> leeway_core::tool::ToolEnv {
        leeway_core::tool::ToolEnv { vars: vec![], path: Shim::dir().ok().into_iter().collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_helper_quotes_the_executable_and_preserves_arguments() {
        let (name, text) = script(Path::new("/Applications/Leeway's app/leeway"));
        if cfg!(windows) {
            assert_eq!(name, "leeway-security.cmd");
            assert!(text.contains(&format!("\"{}\" {ARG} %*", "/Applications/Leeway's app/leeway")));
        } else {
            assert_eq!(name, "leeway-security");
            assert!(text.contains(&format!("exec '/Applications/Leeway'\\''s app/leeway' {ARG} \"$@\"")));
        }
    }

    #[test]
    fn refresh_success_requires_every_source_to_finish() {
        let mut st = db::Status {
            sources: db::SOURCES.iter().map(|name| db::SourceStatus {
                name: (*name).into(), updated: 1.0, ..Default::default()
            }).collect(),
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

