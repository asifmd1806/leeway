//! `leeway hooks`: the hooks a session here would run (`list`), a dry run of one event's hooks with a sample input
//! and no model (`test`), and what a session's hooks did (`log`).

use clap::Subcommand;
use leeway_core::hooks::{
    HandlerRun, Hook, HookInfo, HookListing, HookResponse, SessionEvent, ToolEvent, ToolOutcome, TurnEvent,
};
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

#[derive(Subcommand, Debug)]
pub enum HooksCmd {
    /// Every hook a session here would run, by event, and the ones Leeway doesn't run with why.
    List {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Fire the hooks of one EVENT with a sample input, without a model: each hook's exit code, stdout and stderr,
    /// then what they came to together.
    Test {
        /// Any event Leeway runs: SessionStart, UserPromptSubmit, UserPromptExpansion, PreToolUse,
        /// PermissionRequest, PermissionDenied, PostToolUse, PostToolUseFailure, Notification, SubagentStart,
        /// SubagentStop, Stop, StopFailure, Interrupt, PreCompact, PostCompact, PreModelSwitch, PostModelSwitch,
        /// PreCommit, PostCommit, TaskCreated, TaskReadyForReview, TaskCompleted or SessionEnd (Leeway's own
        /// on_session_start, pre_tool, post_tool and post_turn work too).
        event: String,
        /// The tool, by its hook name (tool events; default Bash).
        #[arg(long)]
        tool: Option<String>,
        /// The tool's input as JSON (tool events; default {"command": "echo hello"} for Bash).
        #[arg(long)]
        input: Option<String>,
        /// What the event is about: the message (UserPromptSubmit), the /command (UserPromptExpansion), the reply
        /// (Stop, SubagentStop), the reason (SessionEnd, PermissionDenied), the notification type (Notification), the
        /// agent (SubagentStart, SubagentStop), the error type (StopFailure), the source (Interrupt), the trigger
        /// (PreCompact, PostCompact), the model switched to (PreModelSwitch, PostModelSwitch), the commit message
        /// (PreCommit, PostCommit) or the task's first message (TaskCreated, TaskReadyForReview, TaskCompleted).
        #[arg(long)]
        text: Option<String>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// What a session's hooks did, one line per hook run, oldest first (default: this folder's latest session).
    Log {
        /// A session id, or the start of one.
        session: Option<String>,
        /// Print the log rows as JSON lines.
        #[arg(long)]
        json: bool,
    },
}

const ORDER: &[&str] = &[
    "SessionStart",
    "on_session_start",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "PreToolUse",
    "pre_tool",
    "PermissionRequest",
    "PermissionDenied",
    "Notification",
    "PostToolUse",
    "PostToolUseFailure",
    "post_tool",
    "SubagentStart",
    "SubagentStop",
    "Stop",
    "post_turn",
    "StopFailure",
    "Interrupt",
    "PreCompact",
    "PostCompact",
    "PreModelSwitch",
    "PostModelSwitch",
    "PreCommit",
    "PostCommit",
    "TaskCreated",
    "TaskReadyForReview",
    "TaskCompleted",
    "SessionEnd",
];

fn rank(event: &str) -> usize {
    ORDER.iter().position(|e| *e == event).unwrap_or(ORDER.len())
}

/// The hooks that have commands to show, from the registry a session here would get.
fn configured(r: &Registry) -> Vec<Arc<dyn Hook>> {
    r.hooks().iter().filter(|h| !h.listing().is_empty()).cloned().collect()
}

/// `off` says why every hook is off, when `disable_all_hooks` or `--no-hooks` turned them off.
pub fn run(action: &HooksCmd, r: &Registry, off: Option<&str>, cwd: &Path, root: &Path) -> anyhow::Result<i32> {
    match (action, off) {
        (HooksCmd::List { json: false } | HooksCmd::Test { json: false, .. }, Some(why)) => {
            println!("All hooks are off: {why}.");
            Ok(0)
        }
        (HooksCmd::List { json }, _) => Ok(list(r, *json)),
        (HooksCmd::Test { event, tool, input, text, json }, _) => {
            test(r, cwd, event, tool.as_deref(), input.as_deref(), text.as_deref(), *json)
        }
        (HooksCmd::Log { session, json }, _) => log(root, cwd, session.as_deref(), *json),
    }
}

fn list(r: &Registry, json_out: bool) -> i32 {
    let mut all: Vec<HookListing> = configured(r).iter().flat_map(|h| h.listing()).collect();
    all.sort_by_key(|l| (l.not_run.is_some(), rank(&l.event)));
    if json_out {
        println!("{}", serde_json::to_string_pretty(&all).unwrap_or_default());
        return 0;
    }
    if all.is_empty() {
        println!(
            "No hooks. Add them under \"hooks\" in {}.",
            leeway_core::config::home().join("config.json").display()
        );
        return 0;
    }
    let (run, skipped): (Vec<_>, Vec<_>) = all.iter().partition(|l| l.not_run.is_none());
    for l in &run {
        let matcher = l.matcher.as_deref().filter(|m| !m.is_empty()).map(|m| format!(" ({m})")).unwrap_or_default();
        println!("{}{matcher}  [{}]  {}, timeout {}s", l.event, l.command, l.source, l.timeout_s);
    }
    if !skipped.is_empty() {
        if !run.is_empty() {
            println!();
        }
        println!("Not run:");
        for l in &skipped {
            println!("  {}  [{}]  {}: {}", l.event, l.command, l.source, l.not_run.as_deref().unwrap_or(""));
        }
    }
    0
}

/// Leeway's name for a tool hooks call `name`.
fn our_tool_name(name: &str) -> String {
    if name == "Bash" {
        return "bash".into();
    }
    name.strip_prefix("mcp__").unwrap_or(name).to_string()
}

fn test(
    r: &Registry,
    cwd: &Path,
    event: &str,
    tool: Option<&str>,
    input: Option<&str>,
    text: Option<&str>,
    json_out: bool,
) -> anyhow::Result<i32> {
    let hooks = configured(r);
    let dir = std::env::temp_dir().join(format!("leeway-hooks-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let info = HookInfo { session_dir: Some(dir.clone()), ..HookInfo::NONE };
    let session = "hooks-test";
    let tool_name = tool.unwrap_or("Bash");
    let args: Value = match input {
        Some(s) => serde_json::from_str(s).map_err(|e| anyhow::anyhow!("--input is not JSON: {e}"))?,
        None if tool_name == "Bash" => json!({"command": "echo hello"}),
        None => json!({}),
    };
    let ours = our_tool_name(tool_name);
    let sev = SessionEvent { session, cwd, info: &info };
    let tev = ToolEvent { session, cwd, tool: &ours, args: &args, tool_use_id: Some("toolu_test"), info: &info };
    let fire = |f: &dyn Fn(&dyn Hook) -> HookResponse| {
        let mut all = HookResponse::default();
        for h in &hooks {
            all.merge(f(h.as_ref()));
        }
        all
    };
    let mut got = match event {
        "SessionStart" | "on_session_start" => {
            let _ = std::fs::remove_file(leeway_core::hooks::env_file(&dir));
            fire(&|h| h.session_start(&sev))
        }
        "UserPromptSubmit" | "on_user_prompt" => fire(&|h| h.user_prompt(&sev, text.unwrap_or("Hello"))),
        "PreToolUse" | "pre_tool" => fire(&|h| h.before_tool(&tev)),
        "PostToolUse" | "post_tool" => {
            fire(&|h| h.after_tool(&tev, &ToolOutcome { ok: true, output: "hello", duration_s: 0.01 }))
        }
        "PostToolUseFailure" => {
            fire(&|h| h.after_tool(&tev, &ToolOutcome { ok: false, output: "command failed", duration_s: 0.01 }))
        }
        "Stop" | "post_turn" => {
            let ev = TurnEvent {
                session,
                cwd,
                turn: 1,
                status_line: "",
                tool_calls: 0,
                last_assistant_message: text.unwrap_or("Done."),
                stop_hook_active: false,
                info: &info,
            };
            fire(&|h| h.turn_end(&ev))
        }
        "SessionEnd" | "on_session_end" => fire(&|h| h.session_end(&sev, text.unwrap_or("other"))),
        other => match sample(other, text, tool_name, &args) {
            Some((subject, fields)) => {
                // A subagent's events are told who it is.
                let agent = fields.get("agent_type").and_then(Value::as_str).map(str::to_string);
                let info = HookInfo {
                    agent_id: agent.as_ref().map(|_| "agent-test".to_string()),
                    agent_type: agent,
                    ..info.clone()
                };
                let ev = SessionEvent { session, cwd, info: &info };
                fire(&|h| h.moment(&ev, other, &subject, &fields))
            }
            None => {
                eprintln!("leeway: unknown hook event {event:?}; `leeway hooks test --help` lists the events");
                return Ok(2);
            }
        },
    };
    // `async` hooks run in the background in a session; here they are waited for, so what they said is shown.
    while hooks.iter().any(|h| h.running_in_background(session)) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for h in &hooks {
        got.merge(h.background(session));
    }
    let env = if matches!(event, "SessionStart" | "on_session_start") {
        leeway_core::hooks::read_env_file(&leeway_core::hooks::env_file(&dir))
    } else {
        vec![]
    };
    let _ = std::fs::remove_dir_all(&dir);
    if json_out {
        let runs: Vec<Value> = got.runs.iter().map(HandlerRun::response_event).collect();
        println!("{}", serde_json::to_string_pretty(&json!({"runs": runs, "result": summary(&got, &env)}))?);
        return Ok(0);
    }
    if got.runs.is_empty() {
        println!("No hooks ran for {event}. `leeway hooks list` shows what is set.");
        return Ok(0);
    }
    for run in &got.runs {
        let matcher =
            run.matcher.as_deref().filter(|m| !m.is_empty()).map(|m| format!(", matcher {m}")).unwrap_or_default();
        let bg = if run.background { ", in the background" } else { "" };
        println!("{} [{}] ({}{matcher}{bg})", run.label(), run.command, run.source);
        let code = run.exit_code.map(|c| format!("exit {c}")).unwrap_or_else(|| "no exit code".into());
        println!(
            "  {code}, {}ms, {}",
            run.duration_ms,
            serde_json::to_value(run.outcome).unwrap_or_default().as_str().unwrap_or("")
        );
        for (name, text) in [("stdout", &run.stdout), ("stderr", &run.stderr)] {
            let t = text.trim_end();
            if !t.is_empty() {
                println!("  {name}:");
                for l in t.lines().take(40) {
                    println!("    {l}");
                }
            }
        }
    }
    println!();
    let s = summary(&got, &env);
    let lines = s.as_object().map(|o| o.len()).unwrap_or(0);
    if lines == 0 {
        println!("Result: nothing to apply; the event goes ahead.");
    } else {
        println!("Result:");
        for (k, v) in s.as_object().into_iter().flatten() {
            let shown = match v {
                Value::String(t) => t.clone(),
                other => other.to_string(),
            };
            println!("  {k}: {shown}");
        }
    }
    Ok(0)
}

/// What `leeway hooks test` sends one of the other events: what its matcher is tried on, and its input.
fn sample(event: &str, text: Option<&str>, tool: &str, args: &Value) -> Option<(String, Value)> {
    let t = |default: &str| text.unwrap_or(default).to_string();
    let (subject, fields) = match event {
        "UserPromptExpansion" => {
            let typed = t("/review 42");
            let rest = typed.trim().trim_start_matches('/');
            let (name, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let source = if name.contains(':') { "plugin" } else { "skill" };
            let fields = json!({"expansion_type": "slash_command", "command_name": name, "command_args": rest.trim(),
                                "command_source": source, "prompt": typed});
            (name.to_string(), fields)
        }
        "PermissionRequest" => {
            (tool.into(), json!({"tool_name": tool, "tool_input": args, "permission_suggestions": []}))
        }
        "PermissionDenied" => {
            let fields = json!({"tool_name": tool, "tool_input": args, "tool_use_id": "toolu_test",
                                "reason": t("It deletes files.")});
            (tool.into(), fields)
        }
        "Notification" => {
            let kind = t("permission_prompt");
            let message = match kind.as_str() {
                "idle_prompt" => "Leeway is waiting for your input".to_string(),
                _ => format!("Leeway needs your permission to use {tool}"),
            };
            (kind.clone(), json!({"notification_type": kind, "title": "Leeway", "message": message}))
        }
        "SubagentStart" => {
            let kind = t("general-purpose");
            (kind.clone(), json!({"agent_id": "agent-test", "agent_type": kind}))
        }
        "SubagentStop" => {
            let fields = json!({"stop_hook_active": false, "agent_id": "agent-test", "agent_type": "general-purpose",
                                "agent_transcript_path": null, "last_assistant_message": t("Done.")});
            ("general-purpose".into(), fields)
        }
        "StopFailure" => {
            let kind = t("rate_limit");
            let fields =
                json!({"error": kind, "error_details": null, "last_assistant_message": "the model call failed"});
            (kind, fields)
        }
        "Interrupt" => {
            let source = t("user");
            (source.clone(), json!({"source": source, "reason": "stop", "via": "client"}))
        }
        "PreCompact" => {
            let trigger = t("manual");
            (trigger.clone(), json!({"trigger": trigger, "custom_instructions": null}))
        }
        "PostCompact" => {
            let trigger = t("manual");
            (trigger.clone(), json!({"trigger": trigger, "compact_summary": "A summary of the conversation so far."}))
        }
        "PreModelSwitch" | "PostModelSwitch" => {
            let to = t("test-model");
            let fields = json!({"from_model": "current-model", "to_model": to, "requested_model": to, "source": "picker",
                                "context_tokens": 0, "prompt_cache_warm": false, "cache_ttl": "5m",
                                "estimated_cache_write_usd": 0.0, "pricing": "default"});
            (to, fields)
        }
        "PreCommit" | "PostCommit" => {
            let message = t("Fix the parser");
            let mut fields = json!({"source": "git_client", "repo": "/path/to/repo", "branch": "main",
                                    "message": message, "amend": false});
            if event == "PreCommit" {
                fields["head"] = json!("0000000000000000000000000000000000000000");
                fields["push"] = json!(false);
                fields["staged_files"] = json!(["src/parser.rs"]);
            } else {
                fields["commit"] = json!("1111111111111111111111111111111111111111");
                fields["pushed"] = Value::Null;
                fields["files"] = json!(["src/parser.rs"]);
            }
            ("git_client".into(), fields)
        }
        "TaskCreated" | "TaskReadyForReview" | "TaskCompleted" => {
            let mut fields = json!({"task_id": "task-test", "task_subject": "Look over the release notes",
                                    "task_description": t("Look over the release notes"), "source": "person",
                                    "project": "Release bot", "bot": "Release bot", "asked_by": null,
                                    "parent_session_id": "chat-test"});
            if event == "TaskReadyForReview" {
                fields["last_assistant_message"] = json!("Done.");
                fields["stop_hook_active"] = json!(false);
            }
            ("person".into(), fields)
        }
        _ => return None,
    };
    Some((subject, fields))
}

/// What the hooks came to together, with only the parts that are set.
fn summary(r: &HookResponse, env: &[(String, String)]) -> Value {
    let mut o = serde_json::Map::new();
    if let Some(b) = &r.block {
        o.insert("block".into(), json!(b));
    }
    if let Some(p) = r.permission {
        o.insert("permission".into(), json!(p));
        if let Some(why) = &r.permission_reason {
            o.insert("permission_reason".into(), json!(why));
        }
    }
    if let Some(u) = &r.updated_input {
        o.insert("updated_input".into(), u.clone());
    }
    if !r.additional_context.is_empty() {
        o.insert("additional_context".into(), json!(r.additional_context.join("\n")));
    }
    if !r.system_message.is_empty() {
        o.insert("system_message".into(), json!(r.system_message.join("\n")));
    }
    if let Some(s) = &r.stop_turn {
        o.insert("stop_turn".into(), json!(s));
    }
    if r.retry {
        o.insert("retry".into(), json!(true));
    }
    if !r.notices.is_empty() {
        o.insert("notices".into(), json!(r.notices.join("\n")));
    }
    if !env.is_empty() {
        let vars: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        o.insert("env".into(), json!(vars.join(" ")));
    }
    Value::Object(o)
}

fn log(root: &Path, cwd: &Path, id: Option<&str>, json_out: bool) -> anyhow::Result<i32> {
    let session = match id {
        Some(id) => Session::find(root, id)?,
        None => match Session::latest_for(root, cwd) {
            Some(s) => s,
            None => {
                println!("No session in this folder yet. Give a session id: `leeway sessions --all` lists them.");
                return Ok(0);
            }
        },
    };
    let rows: Vec<Value> = std::fs::read_to_string(session.hooks_log_path())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("kind").and_then(Value::as_str) == Some("run"))
        .collect();
    if json_out {
        for r in &rows {
            println!("{r}");
        }
        return Ok(0);
    }
    if rows.is_empty() {
        println!("No hook has run in session {}.", session.dir.file_name().unwrap_or_default().to_string_lossy());
        return Ok(0);
    }
    for row in rows {
        let t = row.get("t").and_then(Value::as_f64).unwrap_or(0.0);
        let when = utc_clock(t);
        let Ok(run) = serde_json::from_value::<HandlerRun>(row.clone()) else { continue };
        let outcome = serde_json::to_value(run.outcome).unwrap_or_default();
        let mut line = format!(
            "{when}  {}  {}  [{}]  {}ms  {}",
            run.label(),
            run.source,
            run.command,
            run.duration_ms,
            outcome.as_str().unwrap_or("")
        );
        if let Some(c) = run.exit_code {
            line.push_str(&format!(" (exit {c})"));
        }
        if !run.decision.is_null() {
            line.push_str(&format!("  {}", run.decision));
        }
        println!("{line}");
        let err = run.stderr.trim();
        if !err.is_empty() && run.outcome != leeway_core::hooks::RunResult::Ok {
            println!("    {}", err.lines().next().unwrap_or(""));
        }
    }
    Ok(0)
}

/// `HH:MM:SS` (UTC) of a unix time.
fn utc_clock(t: f64) -> String {
    let s = t as u64 % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_other_event_has_a_sample_input() {
        for (event, _) in leeway_core::hooks::MOMENTS {
            let (subject, fields) =
                sample(event, None, "Bash", &json!({"command": "ls"})).unwrap_or_else(|| panic!("{event}"));
            assert!(!subject.is_empty() && fields.is_object(), "{event}");
        }
        assert!(sample("TeammateIdle", None, "Bash", &json!({})).is_none());
    }
}
