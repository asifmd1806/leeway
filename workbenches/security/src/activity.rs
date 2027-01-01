//! What the agent did in a project: every tool call of the project's chats, read from each chat's journal
//! (`sessions/<id>/log/journal.jsonl`, which keeps the arguments with secrets taken out), in time order, with what
//! came of it. A report pulls it in as its `activity` part, so it lists every command, page and lookup behind the
//! findings, whatever the agent remembered to write down.

use leeway_core::session::Session;
use serde_json::Value;
use std::path::Path;

/// Tools that only read or write the reports themselves and the chat's plan: left out, so the list is the work.
const BOOKKEEPING: [&str; 5] = ["report_list", "report_get", "report_write", "report_refresh", "update_plan"];
/// Longest argument shown in full, in characters.
const LONG: usize = 200;
/// Longest "what" kept, in characters.
const MAX_WHAT: usize = 600;

/// One tool call.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    /// Unix time.
    pub t: f64,
    /// The chat's title, or its id.
    pub chat: String,
    pub tool: String,
    /// The command, address or arguments.
    pub what: String,
    /// done, failed, stopped (and why), declined, or empty when it didn't finish.
    pub result: String,
}

impl Action {
    /// "2026-12-22 10:56 UTC".
    pub fn when(&self) -> String {
        let (y, m, d, h, mi, _) = leeway_core::util::civil(self.t.max(0.0) as u64);
        format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02} UTC")
    }
}

/// The call's arguments in a line: a command or address as it is, else each argument as `key: value`.
fn what(args: &Value) -> String {
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string()))
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    };
    let out = match args {
        Value::Object(o) => {
            if let Some(c) = ["command", "url", "query"].iter().find_map(|k| o.get(*k).and_then(Value::as_str)) {
                c.to_string()
            } else {
                // A file's whole new text says less than its path: long values show as "…".
                o.iter()
                    .map(|(k, v)| {
                        let t = text(v);
                        if t.chars().count() > LONG {
                            format!("{k}: …")
                        } else {
                            format!("{k}: {t}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" · ")
            }
        }
        Value::Null => String::new(),
        other => text(other),
    };
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.chars().count() > MAX_WHAT {
        format!("{}…", out.chars().take(MAX_WHAT).collect::<String>())
    } else {
        out
    }
}

/// The tool calls in one chat's journal.
fn of_journal(raw: &str, chat: &str, out: &mut Vec<Action>) {
    let start = out.len();
    for v in raw.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let tool = v["tool"].as_str().unwrap_or("");
        if tool.is_empty() || BOOKKEEPING.contains(&tool) {
            continue;
        }
        let result = match v["kind"].as_str().unwrap_or("") {
            "tool_call" => {
                out.push(Action {
                    t: v["t"].as_f64().unwrap_or(0.0),
                    chat: chat.to_string(),
                    tool: tool.to_string(),
                    what: what(&v["args"]),
                    result: String::new(),
                });
                continue;
            }
            "tool_result" if v["ok"].as_bool() == Some(false) => "failed".to_string(),
            "tool_result" => "done".to_string(),
            "tool_blocked" => format!("stopped: {}", v["reason"].as_str().unwrap_or("")),
            "tool_declined" => "declined".to_string(),
            _ => continue,
        };
        // The earliest call of that tool still waiting for its outcome.
        if let Some(a) = out[start..].iter_mut().find(|a| a.tool == tool && a.result.is_empty()) {
            a.result = result;
        }
    }
}

/// Every tool call of project `project`'s chats under Leeway's home `home`, oldest first.
pub fn of_project(home: &Path, project: &str) -> Vec<Action> {
    of_owner(home, leeway_core::config::WorkspaceOwner::Project(project))
}

pub fn of_space(home: &Path, space: &str) -> Vec<Action> {
    of_owner(home, leeway_core::config::WorkspaceOwner::Space(space))
}

fn of_owner(home: &Path, owner: leeway_core::config::WorkspaceOwner<'_>) -> Vec<Action> {
    let mut out = vec![];
    for (s, m) in Session::list(&home.join("sessions")) {
        if leeway_core::config::WorkspaceOwner::checked(m.project.as_deref(), m.space.as_deref()).ok() != Some(owner) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(s.journal_path()) else { continue };
        let chat = m.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| m.session_id.clone());
        of_journal(&raw, &chat, &mut out);
    }
    out.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pairs_calls_with_what_came_of_them() {
        let lines = [
            json!({"t": 1.0, "kind": "tool_call", "tool": "bash", "args": {"command": "nmap -sV  10.20.0.5"}}),
            json!({"t": 2.0, "kind": "tool_result", "tool": "bash", "ok": true}),
            json!({"t": 3.0, "kind": "tool_call", "tool": "report_get", "args": {}}),
            json!({"t": 4.0, "kind": "tool_call", "tool": "bash", "args": {"command": "curl https://pay.example"}}),
            json!({"t": 4.1, "kind": "tool_blocked", "tool": "bash", "reason": "pay.example is out of scope"}),
            json!({"t": 5.0, "kind": "tool_call", "tool": "vuln_search", "args": {"product": "nginx", "version": "1.18.0"}}),
            json!({"t": 6.0, "kind": "tool_result", "tool": "vuln_search", "ok": false}),
            json!({"t": 7.0, "kind": "tool_call", "tool": "browser_navigate", "args": {"url": "https://app.example/login"}}),
            json!({"t": 8.0, "kind": "tool_call", "tool": "write", "args": {"path": "assessments/a-01-x.md", "content": "x".repeat(500)}}),
        ];
        let raw = lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n");
        let mut out = vec![];
        of_journal(&raw, "Recon", &mut out);
        let got: Vec<(&str, &str, &str)> =
            out.iter().map(|a| (a.tool.as_str(), a.what.as_str(), a.result.as_str())).collect();
        assert_eq!(
            got,
            vec![
                ("bash", "nmap -sV 10.20.0.5", "done"),
                ("bash", "curl https://pay.example", "stopped: pay.example is out of scope"),
                ("vuln_search", "product: nginx · version: 1.18.0", "failed"),
                ("browser_navigate", "https://app.example/login", ""),
                ("write", "content: … · path: assessments/a-01-x.md", ""),
            ]
        );
        assert_eq!(out[0].when(), "1970-01-01 00:00 UTC");
        assert_eq!(out[0].chat, "Recon");
    }

    #[test]
    fn reads_only_the_projects_chats() {
        let home = tempfile::tempdir().unwrap();
        for (id, project, t) in [("s1", "p1", 20.0), ("s2", "p2", 10.0), ("s3", "p1", 10.0)] {
            let s = Session { dir: home.path().join("sessions").join(id) };
            std::fs::create_dir_all(s.dir.join(".state")).unwrap();
            s.save_meta(&leeway_core::session::Meta {
                session_id: id.into(),
                project: Some(project.into()),
                ..Default::default()
            })
            .unwrap();
            std::fs::create_dir_all(s.log_dir()).unwrap();
            let line = json!({"t": t, "kind": "tool_call", "tool": "bash", "args": {"command": format!("echo {id}")}});
            std::fs::write(s.journal_path(), format!("{line}\n")).unwrap();
        }
        let got: Vec<String> = of_project(home.path(), "p1").into_iter().map(|a| a.what).collect();
        assert_eq!(got, vec!["echo s3", "echo s1"]);
    }
}
