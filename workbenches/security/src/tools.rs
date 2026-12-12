//! The tools the agent gets in a security project. They read the engagement; none of them changes it.

use crate::engagement::{self, Engagement};
use crate::scope::{Scope, Verdict};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![Arc::new(EngagementGet), Arc::new(TargetList), Arc::new(ScopeCheck), Arc::new(ScopeChangeDraft)]
}

/// The session's project, or why a chat without one has no engagement.
fn project_of(session_dir: &Path) -> Result<String, String> {
    let meta = leeway_core::session::Session { dir: session_dir.to_path_buf() }.load_meta().ok();
    meta.and_then(|m| m.project).filter(|p| !p.is_empty()).ok_or_else(|| "an engagement belongs to a project, and this chat has none".to_string())
}

fn engagement_of(name: &str, ctx: &ToolContext<'_>) -> Result<Engagement, String> {
    let project = project_of(ctx.session_dir).map_err(|e| format!("{name}: {e}"))?;
    engagement::load(&leeway_core::config::home(), &project).map_err(|e| format!("{name}: {e}"))
}

pub struct EngagementGet;

impl Tool for EngagementGet {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "engagement_get".into(),
            description: "Read this project's engagement: client, dates, type, testing window, targets (each in or out of scope), \
                          the scope in the person's words, the rules of engagement and the contacts. Read it before working on \
                          any target. Only the person can change it, on the Engagement panel."
                .into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        Ok(engagement_of("engagement_get", ctx)?.text())
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct TargetList;

impl Tool for TargetList {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "target_list".into(),
            description: "List this engagement's targets: value · kind · in scope or OUT OF SCOPE · notes.".into(),
            parameters: json!({
                "type": "object",
                "properties": {"scope": {"type": "string", "enum": ["all", "in", "out"], "description": "Only in-scope or only out-of-scope targets. Default all."}}
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let mut e = engagement_of("target_list", ctx)?;
        match args.get("scope").and_then(Value::as_str).unwrap_or("all") {
            "in" => e.targets.retain(|t| t.in_scope),
            "out" => e.targets.retain(|t| !t.in_scope),
            _ => {}
        }
        Ok(engagement::targets_text(&e))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct ScopeCheck;

impl Tool for ScopeCheck {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "scope_check".into(),
            description: "Check whether hosts, URLs, IPv4 addresses or ranges, or repositories are in this engagement's scope, \
                          and why. Leeway stops any call that names an out-of-scope or unlisted target, so check before you \
                          plan work on one."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {"targets": {"type": "array", "items": {"type": "string"}, "description": "What to check, such as https://app.example.com, 10.0.0.5 or org/repo."}},
                "required": ["targets"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let e = engagement_of("scope_check", ctx)?;
        let asked: Vec<String> = match args.get("targets") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        if asked.is_empty() {
            return Err("scope_check: name at least one target".into());
        }
        Ok(check_text(&e, &asked))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// One line per thing checked.
pub fn check_text(e: &Engagement, asked: &[String]) -> String {
    let s = Scope::new(e);
    let mut out = vec![];
    for a in asked.iter().take(100) {
        for (name, v) in s.check(a) {
            out.push(match v {
                Verdict::In(t) => format!("{name}: in scope (target {t})"),
                Verdict::Out(t) => format!("{name}: OUT OF SCOPE (listed as out of scope: {t}). Leeway stops any call to it."),
                Verdict::Unlisted => format!("{name}: not an in-scope target. Leeway stops any call to it unless the person adds it."),
                Verdict::Other => format!("{name}: not one of the client's targets (not checked by the guardrail)"),
            });
        }
    }
    out.join("\n")
}

pub struct ScopeChangeDraft;

impl Tool for ScopeChangeDraft {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "scope_change_draft".into(),
            description: "Draft a request to the client to change the scope (add or remove targets), for the person to send. It \
                          changes nothing: only the person changes targets and scope, on the Engagement panel."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "add": {"type": "array", "items": {"type": "string"}, "description": "Targets to ask to bring into scope."},
                    "remove": {"type": "array", "items": {"type": "string"}, "description": "Targets to ask to take out of scope."},
                    "reason": {"type": "string", "description": "Why, in a sentence or two."}
                },
                "required": ["reason"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let e = engagement_of("scope_change_draft", ctx)?;
        let list = |k: &str| -> Vec<String> { args.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default() };
        let (add, remove) = (list("add"), list("remove"));
        if add.is_empty() && remove.is_empty() {
            return Err("scope_change_draft: name targets to add or remove".into());
        }
        let reason = args.get("reason").and_then(Value::as_str).unwrap_or("").trim();
        let to = e.contacts.first().map(|c| c.name.clone()).unwrap_or_else(|| "the client contact".into());
        let mut d = vec![format!("Draft for the person to send to {to} (nothing has been sent or changed):"), String::new()];
        d.push(format!("Subject: Scope change request{}", if e.name.is_empty() { String::new() } else { format!(" for {}", e.name) }));
        d.push(String::new());
        if !add.is_empty() {
            d.push("We'd like to add these to the scope:".into());
            d.extend(add.iter().map(|a| format!("- {a}")));
        }
        if !remove.is_empty() {
            d.push("We'd like to take these out of the scope:".into());
            d.extend(remove.iter().map(|a| format!("- {a}")));
        }
        if !reason.is_empty() {
            d.push(String::new());
            d.push(reason.to_string());
        }
        d.push(String::new());
        d.push("Could you confirm in writing? We won't test these until the scope is updated.".into());
        Ok(d.join("\n"))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engagement::Target;

    #[test]
    fn names_are_unique_and_schemas_are_objects() {
        let specs: Vec<ToolSpec> = all().iter().map(|t| t.spec()).collect();
        let mut names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 4);
        assert!(specs.iter().all(|s| s.parameters["type"] == "object"));
        assert!(all().iter().all(|t| t.reads_only(&json!({}))));
    }

    #[test]
    fn check_text_reads_plainly() {
        let e = Engagement {
            targets: vec![
                Target { value: "app.northwind.example".into(), kind: "web".into(), in_scope: true, notes: String::new() },
                Target { value: "payments.northwind.example".into(), kind: "web".into(), in_scope: false, notes: String::new() },
            ],
            ..Default::default()
        };
        let t = check_text(&e, &["https://app.northwind.example/x".into(), "payments.northwind.example".into(), "www.northwind.example".into(), "nvd.nist.gov".into()]);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[0], "app.northwind.example: in scope (target app.northwind.example)");
        assert!(lines[1].contains("OUT OF SCOPE"));
        assert!(lines[2].contains("not an in-scope target"));
        assert!(lines[3].contains("not one of the client's targets"));
    }
}
