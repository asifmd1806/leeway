//! Display-only projections of tool calls. Model transcripts, tool arguments, approval execution,
//! and full session output files retain their existing content. Never infer effects of arbitrary commands.
use leeway_core::item::ToolStatus;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Evidence {
    Thread { id: String },
    Artifact { id: String },
    RoutineProposal,
}

fn sensitive(key: &str) -> bool {
    let key: String = key.chars().filter(|c| c.is_ascii_alphanumeric()).flat_map(char::to_lowercase).collect();
    [
        "password",
        "passwd",
        "passphrase",
        "token",
        "secret",
        "apikey",
        "privatekey",
        "credential",
        "authorization",
        "auth",
        "cookie",
    ]
    .iter()
    .any(|suffix| key.ends_with(suffix) || key.ends_with(&format!("{suffix}s")))
}

fn redact_value(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    let redacted =
                        if sensitive(key) { Value::String("[redacted]".into()) } else { redact_value(value) };
                    (leeway_log::redact::ui_text(key), redacted)
                })
                .collect(),
        ),
        Value::Array(values) => Value::Array(values.iter().map(redact_value).collect()),
        Value::String(text) => Value::String(leeway_log::redact::ui_text(text)),
        _ => value.clone(),
    }
}

/// A suggested routine is a user-facing draft, not execution telemetry. Its controls use the
/// actual name/instructions/cadence/end to add or dismiss the proposal. Do not change those values
/// (or leak unrelated args) in the projection; render the draft only in its user-facing card.
pub fn args(name: &str, value: &Value) -> Value {
    if name == crate::routines::SUGGEST {
        let fields = ["name", "instructions", "when", "ends"]
            .into_iter()
            .filter_map(|key| value.get(key).map(|v| (key.to_string(), v.clone())))
            .collect();
        return Value::Object(fields);
    }
    redact_value(value)
}

pub fn output(text: &str) -> String {
    // Some tools return JSON. Redact nested credential fields, even short/unknown secrets.
    if let Ok(value @ (Value::Array(_) | Value::Object(_))) = serde_json::from_str::<Value>(text) {
        let safe = redact_value(&value);
        if safe != value {
            return serde_json::to_string_pretty(&safe).unwrap_or_else(|_| "[redacted]".into());
        }
    }
    leeway_log::redact::ui_text(text)
}

pub fn hook_run(run: &leeway_core::hooks::HandlerRun) -> leeway_core::hooks::HandlerRun {
    let mut safe = run.clone();
    safe.command = leeway_log::redact::ui_text(&run.command);
    safe.stderr = leeway_log::redact::ui_text(&run.stderr);
    safe.decision = redact_value(&run.decision);
    safe.subject = run.subject.as_deref().map(leeway_log::redact::ui_text);
    safe.source = leeway_log::redact::ui_text(&run.source);
    safe.matcher = run.matcher.as_deref().map(leeway_log::redact::ui_text);
    safe.stdout.clear();
    safe
}

/// A mixed-version remote worker may send old, raw UI DTOs. Project only known event/history
/// fields at the window boundary, preserving routing/worker identifiers and approval semantics.
pub fn remote_ui(value: &mut Value) {
    let Some(fields) = value.as_object_mut() else {
        return;
    };
    let kind = fields.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
    if matches!(kind.as_str(), "tool_start" | "tool" | "approval") {
        let key = if kind == "approval" { "tool" } else { "name" };
        let name = fields.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(original) = fields.get_mut("args") {
            *original = args(&name, original);
        }
        if kind == "tool"
            && !fields.contains_key("evidence")
            && matches!(fields.get("outcome").and_then(Value::as_str), None | Some("unknown"))
        {
            if let (Some(raw), Some(draft)) = (fields.get("output").and_then(Value::as_str), fields.get("args")) {
                if name == crate::routines::SUGGEST
                    && crate::routines::checked(draft).is_ok()
                    && evidence(&name, raw, ToolStatus::Unknown) == Some(Evidence::RoutineProposal)
                {
                    fields.insert("evidence".into(), serde_json::json!({"kind":"routine_proposal"}));
                }
            }
        }
    }
    // Older workers reported a real live success boolean but did not have evidence DTOs. Preserve native thread
    // navigation for those confirmed live results only. Historical entries and explicit new outcomes are not
    // promoted and sandbox/permission blocks never create a receipt.
    if kind == "tool_end"
        && !fields.contains_key("evidence")
        && !fields.contains_key("outcome")
        && fields.get("ok").and_then(Value::as_bool) == Some(true)
    {
        if let (Some(name), Some(raw)) =
            (fields.get("name").and_then(Value::as_str), fields.get("output").and_then(Value::as_str))
        {
            if matches!(name, "start_thread" | "message_bot")
                && !raw.lines().any(|line| line.starts_with("[sandbox] blocked:"))
            {
                if let Some(receipt @ Evidence::Thread { .. }) = evidence(name, raw, ToolStatus::Succeeded) {
                    if let Ok(value) = serde_json::to_value(receipt) {
                        fields.insert("evidence".into(), value);
                    }
                }
            }
        }
    }
    for key in match kind.as_str() {
        "tool" | "tool_end" => &["output"][..],
        "approval" | "retry" => &["reason"][..],
        "note" | "hook_status" => &["text"][..],
        _ => &[][..],
    } {
        if let Some(text) = fields.get_mut(*key) {
            if let Some(raw) = text.as_str() {
                *text = Value::String(output(raw));
            }
        }
    }
    if kind == "hook" {
        if let Some(messages) = fields.get_mut("messages").and_then(Value::as_array_mut) {
            for message in messages {
                if let Some(raw) = message.as_str() {
                    *message = Value::String(output(raw));
                }
            }
        }
        if let Some(runs) = fields.get_mut("runs").and_then(Value::as_array_mut) {
            for run in runs {
                *run = serde_json::from_value::<leeway_core::hooks::HandlerRun>(run.clone())
                    .ok()
                    .and_then(|r| serde_json::to_value(hook_run(&r)).ok())
                    .unwrap_or_else(|| redact_value(run));
            }
        }
    }
    // An Opened answer carries history and pending approval. A history refresh event carries entries.
    for key in ["history", "entries"] {
        if let Some(entries) = fields.get_mut(key).and_then(Value::as_array_mut) {
            for entry in entries {
                remote_ui(entry);
            }
        }
    }
    if let Some(asking) = fields.get_mut("asking") {
        remote_ui(asking);
    }
}

fn session_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == 3
        && parts[0].len() == 8
        && parts[1].len() == 6
        && parts[2].len() == 6
        && parts[0].bytes().all(|b| b.is_ascii_digit())
        && parts[1].bytes().all(|b| b.is_ascii_digit())
        && parts[2].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Only native result formats, with a typed observed outcome, can become receipts. No inference
/// from generic tool name suffixes, model arguments, or arbitrary shell/MCP output. `run_tests`
/// can run arbitrary multiline shell commands, so use its observed success/failure only, without
/// claiming an exit code or count from potentially forged textual diagnostics.
pub fn evidence(name: &str, text: &str, outcome: ToolStatus) -> Option<Evidence> {
    let first = text.lines().next()?;
    if name == crate::routines::SUGGEST
        && matches!(outcome, ToolStatus::Succeeded | ToolStatus::Unknown)
        && first.starts_with("Shown to the person as a suggested routine, ")
        && first.ends_with(". It runs once they press Add.")
    {
        // This receipt means a proposal, not that a routine was created. History additionally validates its draft.
        return Some(Evidence::RoutineProposal);
    }
    if !outcome.succeeded() {
        return None;
    }
    if name == "start_thread" {
        let id = first.strip_prefix("Started thread ")?.split(|c: char| c.is_whitespace() || c == '.').next()?;
        return session_id(id).then(|| Evidence::Thread { id: id.into() });
    }
    if name == "message_bot" {
        let sent = first.strip_prefix("Sent to ")?;
        // Native local and remote delivery, plus follow-up to an existing local thread.
        let tail = sent.rsplit_once(" as thread ").or_else(|| sent.rsplit_once(" (thread "))?.1;
        let id = tail.split(|c: char| c.is_whitespace() || c == '.' || c == ')').next()?;
        return session_id(id).then(|| Evidence::Thread { id: id.into() });
    }
    if name == leeway_core::canvas::WRITE || name == leeway_core::canvas::EDIT {
        let tail = if name == leeway_core::canvas::WRITE {
            first.strip_prefix("Made canvas ").or_else(|| first.strip_prefix("Wrote canvas "))?
        } else {
            first.strip_prefix("Canvas ")?
        };
        let (id, _) = tail.split_once(' ')?;
        return (id.len() == 12 && id.starts_with('c') && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| Evidence::Artifact { id: id.into() });
    }
    if name == leeway_core::artifact::SAVE {
        let tail = first.strip_prefix("Saved artifact ").or_else(|| first.strip_prefix("Already an artifact "))?;
        let (id, rest) = tail.split_once(' ')?;
        return (id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()) && rest.starts_with('['))
            .then(|| Evidence::Artifact { id: id.into() });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nested_short_credentials_and_command_headers_are_not_displayed() {
        let v = json!({"target": "/work/file", "headers": {"Authorization": "Basic a:b", "Accept": "json"}, "nested": [{"password": "short"}], "command":"curl -H 'Authorization: Bearer real-secret-123' https://example.test/"});
        let safe = args("mcp_tool", &v).to_string();
        assert!(!safe.contains("short") && !safe.contains("real-secret") && !safe.contains("Basic a:b"), "{safe}");
        assert!(safe.contains("/work/file") && safe.contains("https://example.test/"));
        assert!(!output(r#"{"password":"x","target":"/work/file"}"#).contains("\"x\""));
        assert_eq!(v["nested"][0]["password"], "short");
    }

    #[test]
    fn evidence_requires_native_format_and_observed_outcome() {
        let id = "20270102-123456-a123bc";
        let text = format!("Started thread {id}. It works in the background");
        assert_eq!(evidence("start_thread", &text, ToolStatus::Succeeded), Some(Evidence::Thread { id: id.into() }));
        assert_eq!(evidence("start_thread", &text, ToolStatus::Unknown), None);
        assert_eq!(evidence("bash", &text, ToolStatus::Succeeded), None);
        assert_eq!(
            evidence("artifact_save", "Saved artifact abcdef123456 [file] Report.md", ToolStatus::Succeeded),
            Some(Evidence::Artifact { id: "abcdef123456".into() })
        );
        assert_eq!(
            evidence("run_tests", "$ cargo test\nexit 7 in 1.2s; 100 passed, 0 failed", ToolStatus::Failed),
            None
        );
        assert_eq!(evidence("run_tests", "$ echo 1\nexit 0 in 1.2s", ToolStatus::Unknown), None);
    }

    #[test]
    fn old_remote_tool_dtos_are_sanitized_without_inventing_success() {
        let mut opened = json!({"worker":1,"history":[{"kind":"tool","name":"bash","args":{"password":"short"},"output":"TOKEN=abcdef"}],"asking":{"kind":"approval","tool":"bash","args":{"command":"touch /work/file","token":"xyz"},"reason":"Need confirmation"}});
        remote_ui(&mut opened);
        let text = opened.to_string();
        assert!(!text.contains("short") && !text.contains("abcdef") && !text.contains("xyz"), "{opened}");
        assert!(text.contains("/work/file") && text.contains("Need confirmation"));
        assert!(opened["history"][0].get("outcome").is_none());
        assert_eq!(opened["worker"], 1);
        let mut blocked = json!({"kind":"tool","name":"suggest_routine", "args":{"name":"Check","instructions":"check", "when":{"every":"daily","times":["09:00"]}}, "output":"Shown to the person as a suggested routine, Check, daily. It runs once they press Add.", "outcome":"blocked"});
        remote_ui(&mut blocked);
        assert!(blocked.get("evidence").is_none(), "a typed denial cannot become a proposal receipt");
    }

    #[test]
    fn old_live_native_thread_receipts_preserve_open_without_promoting_history() {
        let id = "20270102-123456-a123bc";
        for (name, raw) in [
            ("start_thread", format!("Started thread {id}. It works in the background")),
            ("message_bot", format!("Sent to another bot as thread {id}. Its answer will arrive")),
        ] {
            let mut live = json!({"kind":"tool_end","name":name,"ok":true,"output":raw});
            remote_ui(&mut live);
            assert_eq!(live["evidence"], json!({"kind":"thread","id":id}));
            // Keep the original boolean; do not synthesize a durable typed outcome in a legacy event.
            assert!(live.get("outcome").is_none());
            let mut history = json!({"kind":"tool","name":name,"ok":true,"output":raw,"args":{}});
            remote_ui(&mut history);
            assert!(history.get("evidence").is_none());
            let mut failed = json!({"kind":"tool_end","name":name,"ok":false,"output":raw});
            remote_ui(&mut failed);
            assert!(failed.get("evidence").is_none());
            let mut blocked = json!({"kind":"tool_end","name":name,"ok":true,"outcome":"blocked","output":raw});
            remote_ui(&mut blocked);
            assert!(blocked.get("evidence").is_none());
            let mut sandbox =
                json!({"kind":"tool_end","name":name,"ok":true,"output":format!("{raw}\n[sandbox] blocked: path")});
            remote_ui(&mut sandbox);
            assert!(sandbox.get("evidence").is_none());
        }
    }

    #[test]
    fn suggestion_draft_keeps_exact_operational_fields() {
        let r = json!({"name":"Check", "instructions":"Use TOKEN=example to check", "when":{"every":"daily","times":["09:00"]}, "ends":"", "other": "not proposal"});
        let got = args(crate::routines::SUGGEST, &r);
        assert_eq!(got["instructions"], r["instructions"]);
        assert!(got.get("other").is_none());
        assert_eq!(got["when"], r["when"]);
    }
}
