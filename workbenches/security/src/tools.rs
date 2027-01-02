//! The tools the agent gets in a security project: its reports ([`crate::reports`]) and the vulnerability database
//! every security project shares ([`crate::vulndb`]). The engagement, assessments and findings are Markdown files the
//! agent writes with its own file tools, as the workbench's skills say.

use crate::engagement;
use crate::reports::{self, Change, Sources};
use crate::vulndb::{self, Query};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(crate::review_input::ReviewInput),
        Arc::new(crate::review_input::ReviewRecord),
        Arc::new(ReportList),
        Arc::new(ReportGet),
        Arc::new(ReportWrite),
        Arc::new(ReportRefresh),
        Arc::new(VulnSearch),
        Arc::new(VulnGet),
        Arc::new(VulnWrite { add: true }),
        Arc::new(VulnWrite { add: false }),
    ]
}

/// The session's project, or why a chat without one has none.
fn project_of(session_dir: &Path) -> Result<String, String> {
    let meta = leeway_core::session::Session { dir: session_dir.to_path_buf() }.load_meta().ok();
    let meta = meta.ok_or("this chat has no workspace")?;
    match leeway_core::config::WorkspaceOwner::checked(meta.project.as_deref(), meta.space.as_deref())
        .map_err(|e| e.to_string())?
    {
        leeway_core::config::WorkspaceOwner::Space(id) => Ok(format!("space:{id}")),
        leeway_core::config::WorkspaceOwner::Project(id) if !id.starts_with("space:") => Ok(id.into()),
        _ => Err("this chat has no project".into()),
    }
}

/// Who made a change: the chat's session id.
fn by(ctx: &ToolContext<'_>) -> String {
    ctx.session_dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "agent".into())
}

fn opt(args: &Value, k: &str) -> Option<String> {
    args.get(k).and_then(Value::as_str).map(str::to_string)
}

/// What a report's live parts are drawn from: the engagement and assessment files, and the chats' actions (when the
/// chat has a project).
fn sources(ctx: &ToolContext<'_>) -> Sources {
    let home = leeway_core::config::home();
    let Ok(project) = project_of(ctx.session_dir) else {
        return Sources::read(ctx.workdir, Some(engagement::read(ctx.workdir)).filter(|e| !e.is_empty()));
    };
    if let Some(id) = project.strip_prefix("space:") {
        return match engagement::space_dir(&home, id) {
            Some(dir) => Sources::read(ctx.workdir, Some(engagement::read(&dir)).filter(|e| !e.is_empty()))
                .with_space_chats(&home, id),
            None => Sources::read(ctx.workdir, None),
        };
    }
    let dir = engagement::project_dir(&home, &project).unwrap_or_else(|| ctx.workdir.to_path_buf());
    engagement::migrate(&home, &project, &dir);
    let e = Some(engagement::read(&dir)).filter(|e| !e.is_empty());
    Sources::read(ctx.workdir, e).with_chats(&home, &project)
}

pub struct ReportList;

impl Tool for ReportList {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "report_list".into(),
            description: leeway_prompts::render("workbenches/security/tools/report_list.md.jinja", ()),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let all = reports::list(ctx.workdir);
        Ok(if all.is_empty() {
            "No reports yet. report_write makes one.".into()
        } else {
            all.iter().map(reports::line).collect::<Vec<_>>().join("\n")
        })
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct ReportGet;

impl Tool for ReportGet {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "report_get".into(),
            description: leeway_prompts::render("workbenches/security/tools/report_get.md.jinja", ()),
            parameters: json!({
                "type": "object",
                "properties": {
                    "report": {"type": "string", "description": "The report's id, from report_list."},
                    "ids": {"type": "array", "items": {"type": "string"}},
                    "full": {"type": "boolean"}
                },
                "required": ["report"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let r = reports::get(ctx.workdir, &opt(args, "report").unwrap_or_default())
            .map_err(|e| format!("report_get: {e}"))?;
        let mut out = vec![format!("Report {} {:?} (version {}, {})", r.id, r.title, r.version, r.file())];
        let ids: Vec<String> = match args.get("ids") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        let block = |b: &Value| {
            let mut s = serde_json::to_string(b).unwrap_or_default();
            if let Some(l) = b.get("id").and_then(Value::as_str).and_then(|i| r.live.get(i)) {
                s.push_str(&format!(" [live: {}]", l.describe()));
            }
            s
        };
        if args.get("full").and_then(Value::as_bool).unwrap_or(false) {
            out.extend(r.blocks.iter().map(block));
        } else if !ids.is_empty() {
            for i in &ids {
                match r.blocks.iter().find(|b| b.get("id").and_then(Value::as_str) == Some(i.trim())) {
                    Some(b) => out.push(block(b)),
                    None => out.push(format!("{i}: no such block")),
                }
            }
        } else if r.blocks.is_empty() {
            out.push("(no blocks yet)".into());
        } else {
            out.extend(reports::outline(&r, &sources(ctx), ctx.session_dir));
        }
        Ok(out.join("\n"))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct ReportWrite;

impl Tool for ReportWrite {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "report_write".into(),
            description: leeway_prompts::render("workbenches/security/tools/report_write.md.jinja", ()),
            parameters: json!({
                "type": "object",
                "properties": {
                    "report": {"type": "string", "description": "The report to change. Leave out to make one."},
                    "title": {"type": "string"},
                    "blocks": {"type": "array", "items": {"type": "object"}},
                    "ops": {"type": "array", "items": {"type": "object", "description": "A canvas_edit op."}}
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = "report_write";
        let blocks = args.get("blocks").and_then(Value::as_array);
        let ops = args.get("ops").and_then(Value::as_array).filter(|o| !o.is_empty());
        let change = match (blocks, ops) {
            (Some(_), Some(_)) => return Err(format!("{name}: give `blocks` or `ops`, not both")),
            (Some(b), None) => Change::Blocks(b),
            (None, Some(o)) => Change::Ops(o),
            (None, None) => Change::None,
        };
        let id = opt(args, "report");
        let title = opt(args, "title");
        if id.as_deref().is_some_and(|i| !i.trim().is_empty()) && title.is_none() && matches!(change, Change::None) {
            return Err(format!("{name}: give `title`, `blocks` or `ops`"));
        }
        let (r, done, made) =
            reports::write(ctx.workdir, id.as_deref(), title.as_deref(), change, &sources(ctx), ctx, &by(ctx))
                .map_err(|e| format!("{name}: {e}"))?;
        let ids: Vec<&str> = r.blocks.iter().filter_map(|b| b.get("id").and_then(Value::as_str)).collect();
        Ok(if made {
            format!(
                "Made report {} {:?} in {}; the person sees it in the Reports panel. Blocks: {} ({} live).",
                r.id,
                r.title,
                r.file(),
                if ids.is_empty() { "none".to_string() } else { ids.join(", ") },
                r.live.len()
            )
        } else {
            format!(
                "Report {} is now version {}: {}.",
                r.id,
                r.version,
                if done.is_empty() { "nothing changed".to_string() } else { done.join("; ") }
            )
        })
    }
}

pub struct ReportRefresh;

impl Tool for ReportRefresh {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "report_refresh".into(),
            description: leeway_prompts::render("workbenches/security/tools/report_refresh.md.jinja", ()),
            parameters: json!({"type": "object", "properties": {"report": {"type": "string"}}, "required": ["report"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let (r, changed) =
            reports::refresh(ctx.workdir, &opt(args, "report").unwrap_or_default(), &sources(ctx), &by(ctx))
                .map_err(|e| format!("report_refresh: {e}"))?;
        Ok(if changed.is_empty() {
            format!(
                "Report {}'s {} live part{} already show the files as they are.",
                r.id,
                r.live.len(),
                if r.live.len() == 1 { "" } else { "s" }
            )
        } else {
            format!("Report {} is now version {}: updated {}.", r.id, r.version, changed.join(", "))
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The vulnerability database (shared by every security project)

fn vulndb_home() -> std::path::PathBuf {
    leeway_core::config::home()
}

pub struct VulnSearch;

impl Tool for VulnSearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "vuln_search".into(),
            description: leeway_prompts::render("workbenches/security/tools/vuln_search.md.jinja", ()),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "A product, service, server or package, optionally with its version; or a CVE, GHSA- or EDB- id."},
                    "version": {"type": "string", "description": "Only entries that affect this version."},
                    "severity": {"type": "array", "items": {"type": "string", "enum": vulndb::SEVERITIES}, "description": "Only these severities."},
                    "known_exploited": {"type": "boolean", "description": "Only entries on CISA's known exploited list."},
                    "exploit": {"type": "boolean", "description": "Only entries with a public exploit."},
                    "limit": {"type": "integer", "description": "At most this many (default 20, at most 100)."}
                }
            }),
        }
    }

    fn call(&self, args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        search_catalog(&vulndb_home(), args)
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// Read the local catalog only, reporting source coverage even when no entry matches.
fn search_catalog(home: &Path, args: &Value) -> Result<String, String> {
    let mut q: Query = serde_json::from_value(args.clone()).map_err(|e| format!("vuln_search: {e}"))?;
    q.limit = if q.limit == 0 { 20 } else { q.limit.min(100) };
    let f = vulndb::search(home, &q)?;
    let mut out = if f.entries.is_empty() {
        if vulndb::is_empty(home)? {
            "The vulnerability database is empty: the person can fill it from NVD, GitHub's advisories, CISA's known exploited list and ExploitDB's index with Update now on the Vulnerabilities panel.".into()
        } else {
            let what = if q.query.trim().is_empty() {
                "the filters".to_string()
            } else {
                format!(
                    "{:?}{}",
                    q.query.trim(),
                    if q.version.trim().is_empty() { String::new() } else { format!(" version {}", q.version.trim()) }
                )
            };
            format!("Nothing in the database matches {what}. That means no known entry, not that it's safe: the database only holds what its sources list.")
        }
    } else {
        let mut text = format!(
            "{} entr{}{}:\n",
            f.total,
            if f.total == 1 { "y" } else { "ies" },
            if f.total > f.entries.len() { format!(", the first {} shown", f.entries.len()) } else { String::new() }
        );
        for v in &f.entries {
            text.push_str(&v.line());
            text.push('\n');
        }
        if !f.products.is_empty() {
            text.push_str(&format!("Products matched: {}\n", f.products.join(", ")));
        }
        text
    };
    let st = vulndb::status(home)?;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&source_coverage(&st));
    Ok(out)
}

/// Each source is present, including never-read sources. A partial read or latest error does not erase
/// a previous successful read; both facts matter for an assessment.
fn source_coverage(st: &vulndb::Status) -> String {
    let mut lines = vec!["Sources last read:".to_string()];
    for name in vulndb::SOURCES {
        let s = st.source(name);
        let read = if s.updated > 0.0 { vulndb::date(s.updated) } else { "never".into() };
        let partial = if s.partial { "; partial coverage" } else { "" };
        let error = if s.error.is_empty() { String::new() } else { format!("; latest error: {}", s.error) };
        lines.push(format!("{} {read} ({}){partial}{error}", label(name), s.count));
    }
    if st.running {
        lines.push(if st.step.is_empty() {
            "Catalog refresh in progress.".into()
        } else {
            format!("Catalog refresh in progress: {}.", st.step.trim_end_matches('.'))
        });
    } else if !st.step.is_empty() {
        lines.push(format!("Last refresh error: {}", st.step));
    }
    if st.running {
        lines.push(
            "The available catalog is a snapshot; check again after the refresh before drawing conclusions.".into(),
        );
    } else if !st.step.is_empty()
        || vulndb::SOURCES.iter().any(|name| {
            let s = st.source(name);
            s.updated == 0.0 || s.partial || !s.error.is_empty()
        })
    {
        lines.push("Some sources are incomplete or unavailable. Ask the person to use Update now in the Vulnerabilities panel when a fresher catalog is needed.".into());
    }
    lines.join("\n") + "\n"
}

fn label(source: &str) -> &str {
    match source {
        "nvd" => "NVD",
        "kev" => "CISA KEV",
        "exploitdb" => "ExploitDB",
        "github" => "GitHub",
        s => s,
    }
}

pub struct VulnGet;

impl Tool for VulnGet {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "vuln_get".into(),
            description: leeway_prompts::render("workbenches/security/tools/vuln_get.md.jinja", ()),
            parameters: json!({
                "type": "object",
                "properties": {"id": {"type": "string", "description": "A CVE, a GHSA- id, an EDB- id, or a V- id."}},
                "required": ["id"]
            }),
        }
    }

    fn call(&self, args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        let id = opt(args, "id").unwrap_or_default();
        vulndb::get(&vulndb_home(), &id).map(|v| v.text()).map_err(|e| format!("vuln_get: {e}"))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// `vuln_add` and `vuln_update`.
pub struct VulnWrite {
    pub add: bool,
}

impl Tool for VulnWrite {
    fn spec(&self) -> ToolSpec {
        let range = json!({
            "type": "object",
            "properties": {
                "vendor": {"type": "string"},
                "product": {"type": "string"},
                "version": {"type": "string", "description": "One affected version, or * for every version."},
                "start": {"type": "string", "description": "The first affected version."},
                "start_excl": {"type": "boolean", "description": "The range starts after `start`."},
                "end": {"type": "string", "description": "The last affected version, or with end_excl the first fixed one."},
                "end_excl": {"type": "boolean", "description": "`end` is the first version that isn't affected."},
                "fixed": {"type": "string", "description": "The fixed version, when it isn't `end`."},
                "text": {"type": "string", "description": "The versions in words, when they aren't a range."}
            },
            "required": ["product"]
        });
        let props = json!({
            "id": {"type": "string", "description": if self.add { "The CVE, if there is one. Leave it out for an entry with no CVE (it gets a V- id)." } else { "The entry's id: a CVE, EDB- or V- id." }},
            "title": {"type": "string"},
            "summary": {"type": "string", "description": "What the vulnerability is and what it allows, in a few sentences."},
            "severity": {"type": "string", "enum": vulndb::SEVERITIES},
            "cvss": {"type": "number"},
            "affected": {"type": "array", "items": range, "description": if self.add { "The products and versions it affects." } else { "Replaces the affected ranges." }},
            "references": {"type": "array", "items": {"type": "object", "properties": {"url": {"type": "string"}, "kind": {"type": "string", "description": "Vendor advisory, Patch, Advisory, Exploit…"}}, "required": ["url"]}, "description": "Advisory and other public links, added to the entry's."},
            "exploits": {"type": "array", "items": {"type": "object", "properties": {"source": {"type": "string", "description": "exploitdb, metasploit, or another source's name."}, "id": {"type": "string", "description": "ExploitDB's number or Metasploit's module name."}, "title": {"type": "string"}}, "required": ["source", "id"]}, "description": "Pointers to public exploits, added to the entry's."},
            "notes": {"type": "string"}
        });
        ToolSpec {
            name: if self.add { "vuln_add" } else { "vuln_update" }.into(),
            description: leeway_prompts::render(
                if self.add {
                    "workbenches/security/tools/vuln_add.md.jinja"
                } else {
                    "workbenches/security/tools/vuln_update.md.jinja"
                },
                (),
            ),
            parameters: json!({"type": "object", "properties": props, "required": if self.add { json!(["affected"]) } else { json!(["id"]) }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = if self.add { "vuln_add" } else { "vuln_update" };
        let c: vulndb::Change = serde_json::from_value(args.clone()).map_err(|e| format!("{name}: {e}"))?;
        let v = vulndb::write(&vulndb_home(), c, &by(ctx), self.add).map_err(|e| format!("{name}: {e}"))?;
        Ok(format!("{} {}: {}", v.id, if self.add { "added" } else { "changed" }, v.line()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_search_reports_never_read_sources_without_initializing_catalog() {
        let home = tempfile::tempdir().expect("isolated home");
        let found = search_catalog(home.path(), &json!({"query":"fixture-package"})).expect("read catalog");
        assert!(found.contains("The vulnerability database is empty:"));
        for source in ["NVD", "CISA KEV", "ExploitDB", "GitHub"] {
            assert!(found.contains(&format!("{source} never (0)")), "{found}");
        }
        assert!(found.contains("Update now"));
        assert!(!home.path().join("security/vulndb").exists());
    }

    #[test]
    fn freshness_reports_prior_success_partial_failures_and_running_refresh() {
        let st = vulndb::Status {
            running: true,
            step: "Reading fixture advisories".into(),
            sources: vec![
                vulndb::SourceStatus { name: "nvd".into(), updated: 1735689600.0, count: 2, ..Default::default() },
                vulndb::SourceStatus {
                    name: "github".into(),
                    updated: 1735689600.0,
                    count: 3,
                    partial: true,
                    ..Default::default()
                },
                vulndb::SourceStatus {
                    name: "kev".into(),
                    updated: 1735689600.0,
                    count: 1,
                    error: "fixture timeout".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let txt = source_coverage(&st);
        assert!(txt.contains(&format!("NVD {} (2)", vulndb::date(1735689600.0))), "{txt}");
        assert!(txt.contains(&format!("GitHub {} (3); partial coverage", vulndb::date(1735689600.0))), "{txt}");
        assert!(
            txt.contains(&format!("CISA KEV {} (1); latest error: fixture timeout", vulndb::date(1735689600.0))),
            "{txt}"
        );
        assert!(txt.contains("ExploitDB never (0)"), "{txt}");
        assert!(txt.contains("Catalog refresh in progress: Reading fixture advisories."), "{txt}");
        assert!(!txt.contains("Update now"), "{txt}");

        let ended = vulndb::Status { running: false, step: "fixture database error".into(), ..st };
        let txt = source_coverage(&ended);
        assert!(txt.contains("Last refresh error: fixture database error"), "{txt}");
        assert!(txt.contains("Update now"), "{txt}");
    }

    #[test]
    fn names_are_unique_and_schemas_are_objects() {
        let specs: Vec<ToolSpec> = all().iter().map(|t| t.spec()).collect();
        let mut names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 10);
        assert!(specs.iter().all(|s| s.parameters["type"] == "object"));
        let writes: Vec<String> = all().iter().filter(|t| !t.reads_only(&json!({}))).map(|t| t.spec().name).collect();
        assert_eq!(writes, ["security_review_record", "report_write", "report_refresh", "vuln_add", "vuln_update"]);
    }
}
