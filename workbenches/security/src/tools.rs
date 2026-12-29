//! The tools the agent gets in a security project for its reports ([`crate::reports`]). The vulnerability catalog
//! uses the `leeway security` CLI and bundled skill; engagement, assessments and findings use ordinary file tools.

use crate::engagement;
use crate::reports::{self, Change, Sources};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ReportList),
        Arc::new(ReportGet),
        Arc::new(ReportWrite),
        Arc::new(ReportRefresh),
    ]
}

/// The session's project, or why a chat without one has none.
fn project_of(session_dir: &Path) -> Result<String, String> {
    let meta = leeway_core::session::Session { dir: session_dir.to_path_buf() }.load_meta().ok();
    meta.and_then(|m| m.project).filter(|p| !p.is_empty()).ok_or_else(|| "this chat has no project".to_string())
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
            description: leeway_prompts::render("workbenches/security/tools/report_list.md", ()),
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
            description: leeway_prompts::render("workbenches/security/tools/report_get.md", ()),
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
            description: leeway_prompts::render("workbenches/security/tools/report_write.md", ()),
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
            description: leeway_prompts::render("workbenches/security/tools/report_refresh.md", ()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_schemas_are_objects() {
        let specs: Vec<ToolSpec> = all().iter().map(|t| t.spec()).collect();
        let mut names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names, ["report_get", "report_list", "report_refresh", "report_write"]);
        assert!(specs.iter().all(|s| s.parameters["type"] == "object"));
        let writes: Vec<String> = all().iter().filter(|t| !t.reads_only(&json!({}))).map(|t| t.spec().name).collect();
        assert_eq!(writes, ["report_write", "report_refresh"]);
    }
}
