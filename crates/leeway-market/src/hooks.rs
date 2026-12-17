//! Hooks written for Claude Code and Codex (`hooks/hooks.json`), run by Leeway with the input, matchers and exit
//! codes those harnesses use, so a plugin's hook scripts work unchanged. The same hooks can sit in config.json's
//! `hooks` under Claude Code's event names, with no plugin ([`config_hooks`]); those get `plugin_version` null and no
//! plugin variables.
//!
//! ```json
//! {"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "${CLAUDE_PLUGIN_ROOT}/check.sh"}]}]}}
//! ```
//!
//! | Their event | Leeway moment |
//! |---|---|
//! | `SessionStart` | a session starts (`source` is `startup`) |
//! | `UserPromptSubmit` | the person sends a message, before the model is called (`prompt`); it can drop the message |
//! | `PreToolUse` | before a tool call; it can block the call |
//! | `PostToolUse` | after a tool call that succeeded |
//! | `PostToolUseFailure` | after a tool call that failed |
//! | `Stop` | the model ends its turn with a reply (no more tool calls); it can keep the agent going |
//! | `SessionEnd` | the session ends (`reason`); it can't block |
//!
//! A hook gets one JSON object on stdin. Every event carries the same keys, built in one place
//! ([`PluginHooks::payload`]), with `null` where a value is unknown or doesn't apply to the event:
//!
//! | Key | Value |
//! |---|---|
//! | `session_id`, `cwd`, `hook_event_name`, `transcript_path` | the session, its folder, the event, its transcript.json |
//! | `permission_mode` | Leeway's approval mode as Claude Code names it: Ask is `default`, Auto is `acceptEdits`, Bypass (or no approval gate) is `bypassPermissions` |
//! | `tool_name`, `tool_input`, `tool_use_id` | the tool call (tool events) |
//! | `tool_response` or `error` | how the call ended (`PostToolUse`, `PostToolUseFailure`) |
//! | `duration_ms` | how long the call ran (post-tool events) |
//! | `model`, `provider` | the session's model and provider |
//! | `context_input_tokens`, `cache_creation_input_tokens` | input tokens of the last model call, and those it wrote to the prompt cache |
//! | `tool_call_seq` | tool calls the session has made so far, this one included |
//! | `leeway_version`, `plugin_version` | Leeway's version and the plugin's (`version` in its manifest) |
//!
//! Events add their own keys: `source` (`SessionStart`), `prompt` (`UserPromptSubmit`), `stop_hook_active` and
//! `last_assistant_message` (`Stop`) and `reason` (`SessionEnd`). Leeway's `bash` tool is named `Bash` with `tool_input.command`, and an MCP tool
//! `SERVER__TOOL` is named `mcp__SERVER__TOOL`, so matchers written for Claude Code match. `UserPromptSubmit` and
//! `Stop` ignore matchers, and a `SessionEnd` matcher is tried on `reason`.
//!
//! A hook answers as Claude Code reads answers ([`respond`]): exit 2 blocks with stderr as the reason (a tool call is
//! denied, a message dropped, a tool result gets feedback, the end of a turn is put off), stdout that is exactly one
//! JSON object is read with any exit code (`continue`, `stopReason`, `systemMessage`, `decision`/`reason`, and
//! `hookSpecificOutput` when its `hookEventName` is the event), plain stdout on `SessionStart` and `UserPromptSubmit`
//! is context for the model, and any other exit is a failure the person sees, unless `onFailure` is `block`. On
//! `PreToolUse`, `permissionDecision` `allow` skips the approval step, `ask` asks the person and `deny` blocks.
//!
//! The hook runs in the session's working folder with `CLAUDE_PLUGIN_ROOT`, `CLAUDE_PLUGIN_DATA`, `PLUGIN_ROOT`,
//! `PLUGIN_DATA` and `CLAUDE_PROJECT_DIR` set (and `CLAUDE_ENV_FILE` on `SessionStart`), and those variables are
//! filled in in its command.

use crate::util::Vars;
use leeway_core::hooks::{capped, HandlerRun, Hook, HookInfo, HookListing, HookResponse, Permission, RunResult, SessionEvent, ToolEvent, ToolOutcome, TurnEvent};
use leeway_core::permission::Mode;
use regex::Regex;
use serde_json::{json, Value};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The events Leeway has a moment for.
pub const SUPPORTED_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Stop",
    "SessionEnd",
    "PreCompact",
    "PostCompact",
    "SubagentStart",
    "SubagentStop",
    "PermissionRequest",
    "PermissionDenied",
    "Notification",
    "StopFailure",
    "Interrupt",
    "UserPromptExpansion",
    "PreModelSwitch",
    "PostModelSwitch",
];

/// Claude Code's events that Leeway has no equivalent moment for, and why.
pub const NO_EQUIVALENT: &[(&str, &str)] = &[
    ("Setup", "Leeway has no separate setup run"),
    ("InstructionsLoaded", "Leeway reads its instruction files once, with no event of its own"),
    ("MessageDisplay", "Leeway shows replies as they stream, with no step that could change them"),
    ("TaskCreated", "Leeway has no task list for the model to fill in"),
    ("TaskCompleted", "Leeway has no task list for the model to fill in"),
    ("TeammateIdle", "Leeway has no agent teams"),
    ("ConfigChange", "Leeway reads its settings when a session starts and doesn't watch them"),
    ("CwdChanged", "a Leeway session keeps one folder"),
    ("FileChanged", "Leeway doesn't watch files"),
    ("WorktreeCreate", "Leeway doesn't make worktrees for its agents"),
    ("WorktreeRemove", "Leeway doesn't make worktrees for its agents"),
    ("Elicitation", "Leeway doesn't take form requests from MCP servers"),
    ("ElicitationResult", "Leeway doesn't take form requests from MCP servers"),
    ("DirectoryAdded", "a Leeway session keeps one folder"),
    ("PreSkillShellCommand", "Leeway skills don't run shell commands when they load"),
    ("PostToolBatch", "Leeway runs and reports each tool call on its own, with no batch step"),
];

/// Why Leeway doesn't run `event`'s hooks.
pub fn not_run_reason(event: &str) -> String {
    match NO_EQUIVALENT.iter().find(|(e, _)| *e == event) {
        Some((_, why)) => format!("no equivalent: {why}"),
        None => format!("no equivalent: Leeway has no {event} moment"),
    }
}

/// One command to run for an event.
#[derive(Clone, Debug, PartialEq)]
pub struct Handler {
    /// A shell command, or the program when `args` is given.
    pub command: String,
    /// Run `command` directly with these arguments, with no shell.
    pub args: Option<Vec<String>>,
    /// Codex: the command to use on Windows instead.
    pub command_windows: Option<String>,
    pub timeout_s: f64,
    /// `"onFailure": "block"`: a failure or timeout blocks the action instead of letting it go ahead.
    pub on_failure_block: bool,
}

impl Handler {
    pub fn shown(&self) -> String {
        match &self.args {
            Some(a) if !a.is_empty() => format!("{} {}", self.command, a.join(" ")),
            _ => self.command.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HookRule {
    pub event: String,
    pub matcher: Option<String>,
    pub handler: Handler,
}

/// The hooks of one plugin.
pub struct PluginHooks {
    pub label: String,
    /// `version` in the plugin's manifest.
    pub version: Option<String>,
    pub rules: Vec<HookRule>,
    /// The hooks in its files that Leeway doesn't run, for `leeway hooks list`.
    pub skipped: Vec<HookListing>,
    pub vars: Vars,
}

/// Leeway's approval mode as Claude Code's `permission_mode` names it. With no approval gate every call runs.
pub fn permission_mode(mode: Option<Mode>) -> &'static str {
    match mode {
        Some(Mode::Ask) => "default",
        Some(Mode::Auto) => "acceptEdits",
        Some(Mode::Bypass) | None => "bypassPermissions",
    }
}

/// The tool call a payload is about, and how it ended when it has.
pub struct ToolPart<'a> {
    pub event: &'a ToolEvent<'a>,
    pub outcome: Option<&'a ToolOutcome<'a>>,
}

/// Whether `matcher` picks `name`. Empty or `*` picks everything; a list of plain names (`Edit|Write`, `a, b`)
/// picks those exactly; anything else is a regular expression that may match anywhere in the name.
pub fn matches(matcher: Option<&str>, name: &str) -> bool {
    let m = matcher.unwrap_or("").trim();
    if m.is_empty() || m == "*" {
        return true;
    }
    if m.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '|' || c == ',' || c.is_whitespace()) {
        return m.split(['|', ',']).map(str::trim).any(|n| n == name);
    }
    Regex::new(m).map(|r| r.is_match(name)).unwrap_or(false)
}

/// The name a Claude Code hook knows a Leeway tool by.
pub fn their_tool_name(tool: &str) -> String {
    if tool == "bash" {
        return "Bash".into();
    }
    if tool.contains("__") && !tool.starts_with("mcp__") {
        return format!("mcp__{tool}");
    }
    tool.to_string()
}

/// What [`hook_rules`] found: the hooks Leeway runs, the ones it doesn't (each with why, for `leeway hooks list`),
/// and a note for each of those and for anything it runs differently.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    pub rules: Vec<HookRule>,
    pub skipped: Vec<HookListing>,
    pub notes: Vec<String>,
}

/// The hook rules in `{Event: [{matcher, hooks: [{type, command, ...}]}]}`, and a note for each hook Leeway won't run.
pub fn hook_rules(v: &Value) -> (Vec<HookRule>, Vec<String>) {
    let r = read_rules(v);
    (r.rules, r.notes)
}

/// [`hook_rules`], keeping the hooks Leeway won't run for listing.
pub fn read_rules(v: &Value) -> Rules {
    let (mut rules, mut notes, mut skipped) = (vec![], vec![], vec![]);
    let Some(events) = v.as_object() else {
        return Rules::default();
    };
    for (event, groups) in events {
        if event == "description" {
            continue;
        }
        let supported = SUPPORTED_EVENTS.contains(&event.as_str());
        for group in groups.as_array().into_iter().flatten() {
            let matcher = group
                .get("matcher")
                .and_then(Value::as_str)
                .map(str::to_string);
            for h in group
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let ty = h.get("type").and_then(Value::as_str).unwrap_or("command");
                let shown = h.get("command").and_then(Value::as_str).unwrap_or(ty);
                let why = if !supported {
                    Some(not_run_reason(event))
                } else if ty != "command" {
                    Some(format!("hooks of type {ty} are not run, only command hooks"))
                } else {
                    None
                };
                if let Some(why) = why {
                    notes.push(format!("{event} hook ({shown}) is not run: {why}"));
                    skipped.push(HookListing {
                        event: event.clone(),
                        matcher: matcher.clone(),
                        command: shown.to_string(),
                        source: String::new(),
                        timeout_s: h.get("timeout").and_then(Value::as_f64).unwrap_or(60.0),
                        not_run: Some(why),
                    });
                    continue;
                }
                let command = h
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if command.is_empty() {
                    continue;
                }
                let args = h.get("args").and_then(Value::as_array).map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                });
                let timeout_s = h
                    .get("timeout")
                    .and_then(Value::as_f64)
                    .unwrap_or(60.0)
                    .clamp(1.0, 600.0);
                if h.get("async").and_then(Value::as_bool) == Some(true) {
                    notes.push(format!("{event} hook ({command}) asks to run in the background; Leeway waits for it"));
                }
                rules.push(HookRule {
                    event: event.clone(),
                    matcher: matcher.clone(),
                    handler: Handler {
                        command,
                        args,
                        command_windows: h
                            .get("commandWindows")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        timeout_s,
                        on_failure_block: h.get("onFailure").and_then(Value::as_str) == Some("block"),
                    },
                });
            }
        }
    }
    Rules { rules, skipped, notes }
}

/// The keys of Leeway's own command hooks in config.json (see [`leeway_core::hooks::CommandHooks`]).
const LEEWAY_HOOK_KEYS: &[&str] = &["on_session_start", "pre_tool", "post_tool", "post_turn"];

/// The hooks written in Claude Code's format in config.json's `hooks`, beside Leeway's own keys, which are left to
/// [`leeway_core::hooks::CommandHooks`]. They get the same JSON and exit codes as a plugin's hooks, with no plugin
/// variables and `plugin_version` null. None when there are none.
pub fn config_hooks(raw: Option<&Value>) -> Option<PluginHooks> {
    let theirs: serde_json::Map<String, Value> = raw?
        .as_object()?
        .iter()
        .filter(|(k, _)| !LEEWAY_HOOK_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let r = read_rules(&Value::Object(theirs));
    for n in &r.notes {
        tracing::warn!(target: "hook", "config.json hooks: {n}");
    }
    if r.rules.is_empty() && r.skipped.is_empty() {
        return None;
    }
    Some(PluginHooks {
        label: CONFIG_LABEL.into(),
        version: None,
        rules: r.rules,
        skipped: r.skipped,
        vars: Vars::default(),
    })
}

/// The name Claude Code format hooks from config.json go under in hook stats and logs.
pub const CONFIG_LABEL: &str = "config.json Claude Code hooks";

/// What one hook command printed and how it ended.
#[derive(Clone, Debug, Default)]
pub struct Ran {
    /// None when it didn't start or timed out.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    /// Why it couldn't start.
    pub start_error: Option<String>,
    pub took: Duration,
}

/// The moment a hook ran for, as [`respond`] needs it.
#[derive(Clone, Copy, Debug)]
pub struct Moment<'a> {
    /// Claude Code's event name.
    pub event: &'a str,
    /// The tool's name (as hooks know it) for tool events, the reason for `SessionEnd`.
    pub subject: Option<&'a str>,
    /// `config.json` or `plugin@version`.
    pub source: &'a str,
    /// How a question a hook asks for is labelled: `[settings]` or `[plugin:NAME]`.
    pub ask_label: &'a str,
    /// The session's folder, for output too long to pass on whole.
    pub dir: Option<&'a Path>,
}

/// The events whose action a hook can stop.
pub fn can_block(event: &str) -> bool {
    matches!(
        event,
        "PreToolUse"
            | "UserPromptSubmit"
            | "PostToolUse"
            | "PostToolUseFailure"
            | "Stop"
            | "SubagentStop"
            | "UserPromptExpansion"
            | "PreCompact"
            | "PreModelSwitch"
    )
}

/// The events whose plain stdout (exit 0, not JSON) goes to the model as context, or for `PreCompact` to the
/// compaction summary as instructions.
fn stdout_is_context(event: &str) -> bool {
    matches!(event, "SessionStart" | "UserPromptSubmit" | "UserPromptExpansion" | "PostModelSwitch" | "PreCompact")
}

/// The events whose exit code, stderr and output Claude Code ignores: a run is logged and nothing else.
/// (`PermissionDenied` reads only `retry` from JSON output.)
fn output_ignored(event: &str) -> bool {
    matches!(event, "Notification" | "StopFailure" | "Interrupt" | "PermissionDenied")
}

/// The events whose `systemMessage` and `continue` Claude Code discards.
fn discards_messages(event: &str) -> bool {
    matches!(event, "Notification" | "PreCompact" | "PostCompact" | "StopFailure" | "Interrupt" | "PermissionDenied")
}

/// The events whose `hookSpecificOutput.additionalContext` reaches the model.
fn takes_context(event: &str) -> bool {
    matches!(
        event,
        "PreToolUse"
            | "UserPromptSubmit"
            | "UserPromptExpansion"
            | "SessionStart"
            | "SubagentStart"
            | "PostToolUse"
            | "PostToolUseFailure"
            | "Stop"
            | "SubagentStop"
            | "PostModelSwitch"
    )
}

/// How Claude Code reads a hook's stdout.
#[derive(Debug, PartialEq)]
enum Stdout {
    Json(serde_json::Map<String, Value>),
    Text,
    Unreadable(String),
}

/// JSON output fields Claude Code knows, for telling a JSON line from text.
const OUTPUT_FIELDS: &[&str] = &[
    "continue",
    "stopReason",
    "suppressOutput",
    "systemMessage",
    "terminalSequence",
    "decision",
    "reason",
    "hookSpecificOutput",
];

/// Stdout is JSON only when it is one object with nothing around it but whitespace.
fn read_stdout(stdout: &str) -> Stdout {
    let t = stdout.trim();
    if !(t.starts_with('{') && t.ends_with('}')) {
        return Stdout::Text;
    }
    match serde_json::from_str::<Value>(t) {
        Ok(Value::Object(o)) => Stdout::Json(o),
        Ok(_) => Stdout::Text,
        Err(e) => {
            let lines: Vec<Value> = t.lines().filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str(l).ok()).collect();
            if lines.len() >= 2 && lines.len() == t.lines().filter(|l| !l.trim().is_empty()).count() {
                let sets_a_field = lines.iter().any(|v| v.as_object().is_some_and(|o| o.keys().any(|k| OUTPUT_FIELDS.contains(&k.as_str()))));
                return match sets_a_field {
                    true => Stdout::Unreadable("print one JSON object with nothing else on stdout".into()),
                    false => Stdout::Text,
                };
            }
            Stdout::Unreadable(format!("stdout is not valid JSON ({e})"))
        }
    }
}

fn first(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

/// A command as logs show it: the first 120 characters.
pub fn short_command(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 120 {
        return s.to_string();
    }
    format!("{}…", s.chars().take(119).collect::<String>())
}

/// What one hook command's run means, read as Claude Code reads it: exit codes, JSON output, plain stdout and
/// `onFailure`. `stop_hook_active` is the `Stop` event's input of that name.
pub fn respond(m: &Moment<'_>, h: &Handler, ran: &Ran) -> HookResponse {
    let mut r = HookResponse::default();
    let mut run = HandlerRun {
        event: m.event.into(),
        subject: m.subject.map(str::to_string),
        source: m.source.into(),
        matcher: None,
        command: short_command(&h.shown()),
        exit_code: ran.code,
        duration_ms: ran.took.as_millis() as u64,
        outcome: RunResult::Ok,
        decision: Value::Null,
        stderr: first(&ran.stderr, 500),
        stdout: ran.stdout.clone(),
    };
    let label = run.label();
    let cmd = run.command.clone();
    // A failure: the action goes ahead with a notice, or, with `onFailure: "block"`, is blocked.
    let fail = |r: &mut HookResponse, run: &mut HandlerRun, why: String, timeout: bool| {
        run.outcome = if timeout { RunResult::Timeout } else { RunResult::Failed };
        if run.stderr.is_empty() {
            run.stderr = first(&why, 500);
        }
        let blocks = (h.on_failure_block && can_block(m.event) && !matches!(m.event, "Stop" | "SubagentStop"))
            || (timeout && m.event == "PreModelSwitch");
        if blocks {
            let what = if timeout { "timed out" } else { "failed" };
            r.block = Some(format!("[{cmd}]: {what}; blocking because onFailure is \"block\": {why}"));
        } else {
            r.notices.push(format!("{label} hook failed: [{cmd}]: {why}"));
        }
    };
    if output_ignored(m.event) {
        // Logged as it ran; nothing reaches the person or the model, apart from `retry` on `PermissionDenied`.
        if ran.start_error.is_some() || ran.timed_out || ran.code != Some(0) {
            run.outcome = if ran.timed_out { RunResult::Timeout } else { RunResult::Failed };
            if run.stderr.is_empty() {
                run.stderr = first(ran.start_error.as_deref().unwrap_or(""), 500);
            }
        }
        if m.event == "PermissionDenied" {
            if let Stdout::Json(o) = read_stdout(&ran.stdout) {
                if check(m.event, &o).is_ok() {
                    apply(m, &o, &mut r, &mut run);
                }
            }
        }
        r.runs.push(run);
        return r;
    }
    if let Some(e) = &ran.start_error {
        fail(&mut r, &mut run, e.clone(), false);
        r.runs.push(run);
        return r;
    }
    if ran.timed_out {
        fail(&mut r, &mut run, format!("timed out after {}s", h.timeout_s), true);
        r.runs.push(run);
        return r;
    }
    let code = ran.code.unwrap_or(-1);
    let stderr = ran.stderr.trim();
    let parsed = read_stdout(&ran.stdout);
    match (code, parsed) {
        (2, parsed) => {
            let missing = matches!(m.event, "Stop" | "SubagentStop") && ran.stdout.trim().is_empty() && {
                let e = stderr.to_lowercase();
                e.contains("no such file") || e.contains("can't open")
            };
            if missing || !can_block(m.event) {
                let why = if stderr.is_empty() { "exit 2".to_string() } else { first(stderr, 2000) };
                fail(&mut r, &mut run, why, false);
            } else {
                // Exit 2 blocks; a blocking decision in its JSON gives the reason instead of stderr.
                if let Stdout::Json(o) = parsed {
                    apply(m, &o, &mut r, &mut run);
                }
                let reason = r.block.take().or_else(|| (r.permission == Some(Permission::Deny)).then(|| r.permission_reason.clone()).flatten());
                let reason = reason.unwrap_or_else(|| {
                    let why = if stderr.is_empty() { "blocked by a hook".to_string() } else { first(stderr, 2000) };
                    if m.event == "PreToolUse" {
                        format!("{label} hook error: [{cmd}]: {why}")
                    } else {
                        why
                    }
                });
                r.block = Some(reason);
                run.outcome = RunResult::Blocked;
            }
        }
        (_, Stdout::Unreadable(why)) => fail(&mut r, &mut run, why, false),
        (0, Stdout::Text) => {
            let text = ran.stdout.trim();
            if stdout_is_context(m.event) && !text.is_empty() {
                r.additional_context.push(capped(text, m.dir));
            }
        }
        (code, Stdout::Text) => {
            let why = if stderr.is_empty() { format!("exit {code}") } else { first(stderr, 2000) };
            fail(&mut r, &mut run, why, false);
        }
        (code, Stdout::Json(o)) => {
            if code != 0 && h.on_failure_block {
                fail(&mut r, &mut run, format!("exit {code}"), false);
            } else if let Err(why) = check(m.event, &o) {
                fail(&mut r, &mut run, why, false);
            } else {
                apply(m, &o, &mut r, &mut run);
                if r.block.is_some() || r.permission == Some(Permission::Deny) {
                    run.outcome = RunResult::Blocked;
                }
            }
        }
    }
    r.runs.push(run);
    r
}

/// What makes JSON output fail Claude Code's checks: `hookSpecificOutput` without the event's `hookEventName`.
fn check(event: &str, o: &serde_json::Map<String, Value>) -> Result<(), String> {
    match o.get("hookSpecificOutput") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Object(h)) => match h.get("hookEventName").and_then(Value::as_str) {
            Some(n) if n == event => Ok(()),
            Some(n) => Err(format!("hookSpecificOutput.hookEventName is \"{n}\", not \"{event}\"")),
            None => Err(format!("hookSpecificOutput needs \"hookEventName\": \"{event}\"")),
        },
        Some(_) => Err("hookSpecificOutput must be an object".into()),
    }
}

/// Apply a hook's JSON output fields for its event. Fields at the wrong level are ignored, as Claude Code does.
fn apply(m: &Moment<'_>, o: &serde_json::Map<String, Value>, r: &mut HookResponse, run: &mut HandlerRun) {
    let s = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    let hso = o.get("hookSpecificOutput").and_then(Value::as_object).filter(|h| h.get("hookEventName").and_then(Value::as_str) == Some(m.event));
    let mut decision = serde_json::Map::new();
    for k in ["continue", "stopReason", "decision", "reason"] {
        if let Some(v) = o.get(k) {
            decision.insert(k.into(), short_value(v));
        }
    }
    if let Some(h) = hso {
        for k in ["permissionDecision", "permissionDecisionReason"] {
            if let Some(v) = h.get(k) {
                decision.insert(k.into(), short_value(v));
            }
        }
        if h.get("updatedInput").is_some_and(Value::is_object) {
            decision.insert("updatedInput".into(), json!(true));
        }
        if let Some(d) = h.get("decision").and_then(Value::as_object) {
            let mut shown = serde_json::Map::new();
            for (k, v) in d {
                let v = match k.as_str() {
                    "updatedInput" | "updatedPermissions" => json!(true),
                    _ => short_value(v),
                };
                shown.insert(k.clone(), v);
            }
            decision.insert("decision".into(), Value::Object(shown));
        }
        if let Some(v) = h.get("retry") {
            decision.insert("retry".into(), v.clone());
        }
    }
    if !decision.is_empty() {
        run.decision = Value::Object(decision);
    }
    let messages = !discards_messages(m.event);
    if messages && o.get("continue").and_then(Value::as_bool) == Some(false) {
        r.stop_turn = Some(s(o.get("stopReason")).filter(|x| !x.trim().is_empty()).unwrap_or_else(|| format!("{} hook stopped the turn", m.event)));
    }
    if let Some(msg) = s(o.get("systemMessage")).filter(|x| messages && !x.trim().is_empty()) {
        r.system_message.push(capped(&msg, m.dir));
    }
    let context = hso.and_then(|h| s(h.get("additionalContext"))).filter(|x| !x.trim().is_empty());
    let decision = s(o.get("decision"));
    let reason = s(o.get("reason")).filter(|x| !x.trim().is_empty());
    match m.event {
        "PreToolUse" | "PreModelSwitch" => {
            let (mut perm, mut why) = (None, None);
            if let Some(h) = hso {
                perm = match h.get("permissionDecision").and_then(Value::as_str) {
                    Some("allow") => Some(Permission::Allow),
                    Some("ask") => Some(Permission::Ask),
                    Some("deny") => Some(Permission::Deny),
                    _ => None,
                };
                why = s(h.get("permissionDecisionReason")).filter(|x| !x.trim().is_empty());
                if let Some(input) = h.get("updatedInput").filter(|v| v.is_object() && m.event == "PreToolUse") {
                    r.updated_input = Some(input.clone());
                }
            }
            // The older top-level form: "approve" and "block"; a model switch takes "block" only.
            if perm.is_none() {
                perm = match decision.as_deref() {
                    Some("approve") if m.event == "PreToolUse" => Some(Permission::Allow),
                    Some("block") => Some(Permission::Deny),
                    _ => None,
                };
                why = why.or(reason);
            }
            if let Some(p) = perm {
                r.permission = Some(p);
                r.permission_reason = Some(why.unwrap_or_else(|| match p {
                    Permission::Deny => "denied by a hook".into(),
                    Permission::Ask => "a hook asks for your approval".into(),
                    Permission::Allow => "allowed by a hook".into(),
                }));
                r.permission_source = Some(m.ask_label.to_string());
            }
        }
        "PermissionRequest" => {
            // Exit 2 and a top-level decision aren't read here: only `decision.behavior`.
            if let Some(d) = hso.and_then(|h| h.get("decision")).and_then(Value::as_object) {
                match d.get("behavior").and_then(Value::as_str) {
                    Some("allow") => {
                        r.permission = Some(Permission::Allow);
                        r.permission_reason = Some("allowed by a hook".into());
                        if let Some(input) = d.get("updatedInput").filter(|v| v.is_object()) {
                            r.updated_input = Some(input.clone());
                        }
                    }
                    Some("deny") => {
                        let why = s(d.get("message")).filter(|x| !x.trim().is_empty()).unwrap_or_else(|| "denied by a hook".into());
                        if d.get("interrupt").and_then(Value::as_bool) == Some(true) {
                            r.stop_turn = Some(why.clone());
                        }
                        r.permission = Some(Permission::Deny);
                        r.permission_reason = Some(why);
                    }
                    _ => {}
                }
                if r.permission.is_some() {
                    r.permission_source = Some(m.ask_label.to_string());
                }
            }
        }
        "PermissionDenied" => {
            if hso.and_then(|h| h.get("retry")).and_then(Value::as_bool) == Some(true) {
                r.retry = true;
            }
        }
        "UserPromptSubmit" | "UserPromptExpansion" | "PostToolUse" | "PostToolUseFailure" | "Stop" | "SubagentStop" | "PreCompact"
            if decision.as_deref() == Some("block") =>
        {
            r.block = Some(reason.unwrap_or_else(|| "blocked by a hook".into()));
        }
        _ => {}
    }
    if let Some(c) = context {
        if takes_context(m.event) {
            r.additional_context.push(capped(&c, m.dir));
        }
    }
}

fn short_value(v: &Value) -> Value {
    match v {
        Value::String(s) => json!(first(s, 500)),
        other => other.clone(),
    }
}

impl PluginHooks {
    fn rules_for<'a>(&'a self, event: &'a str, subject: &'a str) -> impl Iterator<Item = &'a HookRule> + 'a {
        // Claude Code ignores matchers on these events.
        let any = matches!(event, "UserPromptSubmit" | "Stop");
        self.rules
            .iter()
            .filter(move |r| r.event == event && (any || matches(r.matcher.as_deref(), subject)))
    }

    /// Where these hooks are set, as logs show it: `config.json`, or `plugin@version`.
    pub fn source(&self) -> String {
        if self.label == CONFIG_LABEL {
            return "config.json".into();
        }
        let id = self.label.strip_prefix("plugin ").unwrap_or(&self.label);
        let name = id.split('@').next().unwrap_or(id);
        format!("{name}@{}", self.version.as_deref().unwrap_or("unversioned"))
    }

    /// How a question these hooks ask is labelled for the person, as Claude Code does.
    pub fn ask_label(&self) -> String {
        if self.label == CONFIG_LABEL {
            return "[settings]".into();
        }
        let id = self.label.strip_prefix("plugin ").unwrap_or(&self.label);
        format!("[plugin:{}]", id.split('@').next().unwrap_or(id))
    }

    /// The JSON every event sends: each key is always there, `null` where the value is unknown or doesn't apply.
    pub fn payload(
        &self,
        event: &str,
        session: &str,
        cwd: &Path,
        info: &HookInfo,
        tool: Option<ToolPart<'_>>,
    ) -> Value {
        let (mut tool_name, mut tool_input, mut tool_use_id) =
            (Value::Null, Value::Null, Value::Null);
        let (mut tool_response, mut error, mut duration_ms) =
            (Value::Null, Value::Null, Value::Null);
        if let Some(t) = tool {
            tool_name = json!(their_tool_name(t.event.tool));
            tool_input = t.event.args.clone();
            tool_use_id = json!(t.event.tool_use_id);
            if let Some(o) = t.outcome {
                let output: String = o.output.chars().take(100_000).collect();
                if o.ok {
                    tool_response = json!({"output": output, "success": true});
                } else {
                    error = json!(output);
                }
                if o.duration_s.is_finite() && o.duration_s >= 0.0 {
                    duration_ms = json!((o.duration_s * 1000.0).round() as u64);
                }
            }
        }
        json!({
            "session_id": session,
            "cwd": cwd,
            "hook_event_name": event,
            "transcript_path": info.transcript_path,
            "permission_mode": permission_mode(info.mode),
            "tool_name": tool_name,
            "tool_input": tool_input,
            "tool_use_id": tool_use_id,
            "tool_response": tool_response,
            "error": error,
            "duration_ms": duration_ms,
            "model": info.model,
            "provider": info.provider,
            "context_input_tokens": info.context_input_tokens,
            "cache_creation_input_tokens": info.cache_creation_tokens,
            "tool_call_seq": info.tool_call_seq,
            "agent_id": info.agent_id,
            "agent_type": info.agent_type,
            "leeway_version": leeway_core::hooks::leeway_version(),
            "plugin_version": self.version,
        })
    }

    /// Run every matching hook for `event` and merge what they say.
    pub fn fire(&self, event: &str, subject: &str, payload: &Value, cwd: &Path, info: &HookInfo) -> HookResponse {
        let (source, ask) = (self.source(), self.ask_label());
        let dir = info.session_dir.as_deref();
        let shown_subject = (!subject.is_empty() && !matches!(event, "UserPromptSubmit" | "Stop" | "SessionStart" | "PreCompact" | "PostCompact")).then_some(subject);
        let m = Moment { event, subject: shown_subject, source: &source, ask_label: &ask, dir };
        let mut env: Vec<(String, String)> = vec![];
        if event == "SessionStart" {
            if let Some(d) = dir {
                env.push(("CLAUDE_ENV_FILE".into(), leeway_core::hooks::env_file(d).display().to_string()));
            }
        }
        let mut out = HookResponse::default();
        for r in self.rules_for(event, subject) {
            let ran = exec(&r.handler, payload, cwd, &self.vars, &env);
            let mut resp = respond(&m, &r.handler, &ran);
            for run in &mut resp.runs {
                run.matcher = r.matcher.clone();
            }
            out.merge(resp);
        }
        out
    }
}

impl Hook for PluginHooks {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn handles(&self, event: &str) -> bool {
        let theirs: &[&str] = match event {
            "on_session_start" => &["SessionStart"],
            "on_user_prompt" => &["UserPromptSubmit"],
            "pre_tool" => &["PreToolUse"],
            "post_tool" => &["PostToolUse", "PostToolUseFailure"],
            "post_turn" => &["Stop"],
            "on_session_end" => &["SessionEnd"],
            other => return self.rules.iter().any(|r| r.event == other),
        };
        self.rules.iter().any(|r| theirs.contains(&r.event.as_str()))
    }

    fn listing(&self) -> Vec<HookListing> {
        let source = self.source();
        let run = self.rules.iter().map(|r| HookListing {
            event: r.event.clone(),
            matcher: r.matcher.clone(),
            command: r.handler.shown(),
            source: source.clone(),
            timeout_s: r.handler.timeout_s,
            not_run: None,
        });
        let skipped = self.skipped.iter().map(|l| HookListing { source: source.clone(), ..l.clone() });
        run.chain(skipped).collect()
    }

    fn on_session_start(&self, ev: &SessionEvent<'_>) {
        self.session_start(ev);
    }

    fn on_user_prompt(&self, ev: &SessionEvent<'_>, prompt: &str) {
        self.user_prompt(ev, prompt);
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        let r = self.before_tool(ev);
        r.block.or_else(|| (r.permission == Some(Permission::Deny)).then(|| r.permission_reason.unwrap_or_default()))
    }

    fn post_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) {
        self.after_tool(ev, o);
    }

    fn post_turn(&self, ev: &TurnEvent<'_>) {
        self.turn_end(ev);
    }

    fn on_session_end(&self, ev: &SessionEvent<'_>, reason: &str) {
        self.session_end(ev, reason);
    }

    fn session_start(&self, ev: &SessionEvent<'_>) -> HookResponse {
        // A subagent starts with `SubagentStart`.
        if ev.info.agent_id.is_some() {
            return HookResponse::default();
        }
        let mut p = self.payload("SessionStart", ev.session, ev.cwd, ev.info, None);
        p["source"] = json!("startup");
        self.fire("SessionStart", "startup", &p, ev.cwd, ev.info)
    }

    fn user_prompt(&self, ev: &SessionEvent<'_>, prompt: &str) -> HookResponse {
        let mut p = self.payload("UserPromptSubmit", ev.session, ev.cwd, ev.info, None);
        p["prompt"] = json!(prompt);
        self.fire("UserPromptSubmit", "", &p, ev.cwd, ev.info)
    }

    fn before_tool(&self, ev: &ToolEvent<'_>) -> HookResponse {
        let name = their_tool_name(ev.tool);
        let p = self.payload("PreToolUse", ev.session, ev.cwd, ev.info, Some(ToolPart { event: ev, outcome: None }));
        self.fire("PreToolUse", &name, &p, ev.cwd, ev.info)
    }

    fn after_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) -> HookResponse {
        let event = if o.ok { "PostToolUse" } else { "PostToolUseFailure" };
        let name = their_tool_name(ev.tool);
        let p = self.payload(event, ev.session, ev.cwd, ev.info, Some(ToolPart { event: ev, outcome: Some(o) }));
        self.fire(event, &name, &p, ev.cwd, ev.info)
    }

    fn turn_end(&self, ev: &TurnEvent<'_>) -> HookResponse {
        // A subagent ends with `SubagentStop`.
        if ev.tool_calls > 0 || ev.info.agent_id.is_some() {
            return HookResponse::default();
        }
        let mut p = self.payload("Stop", ev.session, ev.cwd, ev.info, None);
        p["stop_hook_active"] = json!(ev.stop_hook_active);
        p["last_assistant_message"] = json!(ev.last_assistant_message);
        self.fire("Stop", "", &p, ev.cwd, ev.info)
    }

    fn session_end(&self, ev: &SessionEvent<'_>, reason: &str) -> HookResponse {
        let mut p = self.payload("SessionEnd", ev.session, ev.cwd, ev.info, None);
        p["reason"] = json!(reason);
        self.fire("SessionEnd", reason, &p, ev.cwd, ev.info)
    }

    fn moment(&self, ev: &SessionEvent<'_>, event: &str, subject: &str, fields: &Value) -> HookResponse {
        if !SUPPORTED_EVENTS.contains(&event) || !self.rules.iter().any(|r| r.event == event) {
            return HookResponse::default();
        }
        let mut p = self.payload(event, ev.session, ev.cwd, ev.info, None);
        for (k, v) in fields.as_object().into_iter().flatten() {
            p[k.as_str()] = match k.as_str() {
                "tool_name" => json!(v.as_str().map(their_tool_name)),
                _ => v.clone(),
            };
        }
        let subject = match event {
            "PermissionRequest" | "PermissionDenied" => their_tool_name(subject),
            _ => subject.to_string(),
        };
        self.fire(event, &subject, &p, ev.cwd, ev.info)
    }
}

/// Run one hook command with `payload` on stdin, and `env` added to its environment.
pub fn exec(h: &Handler, payload: &Value, cwd: &Path, vars: &Vars, env: &[(String, String)]) -> Ran {
    let t0 = Instant::now();
    let failed = |e: String| Ran { start_error: Some(e), took: t0.elapsed(), ..Ran::default() };
    let mut vars = vars.clone();
    if vars.project.is_none() {
        vars.project = Some(cwd.to_path_buf());
    }
    let mut cmd = match (&h.args, &h.command_windows) {
        (Some(args), _) => {
            let mut c = Command::new(vars.expand(&h.command));
            c.args(args.iter().map(|a| vars.expand(a)));
            c
        }
        (None, Some(win)) if cfg!(windows) => {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(vars.expand(win));
            c
        }
        (None, _) if cfg!(windows) => {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(vars.expand(&h.command));
            c
        }
        (None, _) => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(vars.expand(&h.command));
            c
        }
    };
    for (k, v) in vars.env().into_iter().chain(env.iter().cloned()) {
        cmd.env(k, v);
    }
    if cwd.is_dir() {
        cmd.current_dir(cwd);
    }
    // Files, not pipes: a background process the hook starts would keep a pipe open after the hook exits.
    let (Ok(mut stdin), Ok(mut out), Ok(mut err)) = (temp(), temp(), temp()) else {
        return failed("could not make temporary files".into());
    };
    let _ = stdin.write_all(format!("{payload}\n").as_bytes());
    let _ = stdin.rewind();
    let (Ok(o2), Ok(e2)) = (out.try_clone(), err.try_clone()) else { return failed("could not make temporary files".into()) };
    cmd.stdin(Stdio::from(stdin)).stdout(Stdio::from(o2)).stderr(Stdio::from(e2));
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(format!("could not start: {e}")),
    };
    let deadline = t0 + Duration::from_secs_f64(h.timeout_s);
    let read = |f: &mut std::fs::File| {
        let mut s = String::new();
        let _ = f.rewind();
        let _ = f.take(256 * 1024).read_to_string(&mut s);
        s
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran { timed_out: true, stderr: read(&mut err), took: t0.elapsed(), ..Ran::default() };
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return failed(e.to_string()),
        }
    };
    Ran { code: Some(status.code().unwrap_or(-1)), stdout: read(&mut out), stderr: read(&mut err), took: t0.elapsed(), ..Ran::default() }
}

/// Read a hook's exit code and output as Claude Code does, for an event with no session behind it (tests, `leeway
/// hooks test`).
pub fn verdict(event: &str, code: i32, stdout: &str, stderr: &str) -> HookResponse {
    let h = Handler { command: "hook".into(), args: None, command_windows: None, timeout_s: 60.0, on_failure_block: false };
    let m = Moment { event, subject: None, source: "test", ask_label: "[settings]", dir: None };
    respond(&m, &h, &Ran { code: Some(code), stdout: stdout.into(), stderr: stderr.into(), ..Ran::default() })
}

fn temp() -> std::io::Result<std::fs::File> {
    let dir = std::env::temp_dir();
    for attempt in 0..100u32 {
        let p: PathBuf = dir.join(format!("leeway-phook-{}-{}-{attempt}", std::process::id(), leeway_core::util::now()));
        match std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&p) {
            Ok(f) => {
                let _ = std::fs::remove_file(&p);
                return Ok(f);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no temporary file"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matchers() {
        assert!(matches(None, "Bash"));
        assert!(matches(Some("*"), "Bash"));
        assert!(matches(Some("Edit|Write|Bash"), "Bash"));
        assert!(matches(Some("Edit, Bash"), "Bash"));
        assert!(!matches(Some("Bas"), "Bash"));
        assert!(matches(Some("mcp__.*"), "mcp__files__read"));
        assert!(matches(Some("Ba.h"), "Bash"));
        assert!(!matches(Some("Write"), "Bash"));
        assert_eq!(their_tool_name("bash"), "Bash");
        assert_eq!(their_tool_name("files__read"), "mcp__files__read");
        assert_eq!(their_tool_name("ticket_search"), "ticket_search");
    }

    #[test]
    fn verdicts() {
        let r = verdict("PreToolUse", 0, "", "");
        assert!(r.block.is_none() && r.permission.is_none() && r.notices.is_empty() && r.runs.len() == 1);
        let r = verdict("PreToolUse", 2, "", "no rm -rf");
        assert_eq!(r.block.as_deref(), Some("PreToolUse hook error: [hook]: no rm -rf"));
        assert_eq!(r.runs[0].outcome, RunResult::Blocked);
        let r = verdict("PreToolUse", 1, "", "oops");
        assert_eq!((r.block.clone(), r.notices.clone()), (None, vec!["PreToolUse hook failed: [hook]: oops".to_string()]));
        assert_eq!(r.runs[0].outcome, RunResult::Failed);
        let deny = r#"{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "nope"}}"#;
        let r = verdict("PreToolUse", 0, deny, "");
        assert_eq!((r.permission, r.permission_reason.as_deref()), (Some(Permission::Deny), Some("nope")));
        // Valid JSON decides even with exit 1.
        assert_eq!(verdict("PreToolUse", 1, deny, "").permission, Some(Permission::Deny));
        // hookSpecificOutput without hookEventName is a failure, and nothing in it applies.
        let r = verdict("PreToolUse", 0, r#"{"hookSpecificOutput": {"permissionDecision": "deny"}}"#, "");
        assert_eq!((r.permission, r.notices.len()), (None, 1));
        // Fields at the wrong level are ignored.
        assert_eq!(verdict("PreToolUse", 0, r#"{"permissionDecision": "deny"}"#, "").permission, None);
        assert_eq!(verdict("PreToolUse", 0, r#"{"decision": "block", "reason": "old"}"#, "").permission, Some(Permission::Deny));
        let ask = r#"{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "ask", "updatedInput": {"command": "ls -la"}}}"#;
        let r = verdict("PreToolUse", 0, ask, "");
        assert_eq!((r.permission, r.permission_source.as_deref()), (Some(Permission::Ask), Some("[settings]")));
        assert_eq!(r.updated_input, Some(json!({"command": "ls -la"})));
        assert_eq!(verdict("UserPromptSubmit", 0, r#"{"decision": "block", "reason": "why"}"#, "").block.as_deref(), Some("why"));
        assert_eq!(verdict("UserPromptSubmit", 0, "plain text", "").additional_context, vec!["plain text".to_string()]);
        assert!(verdict("PreToolUse", 0, "plain text", "").additional_context.is_empty());
        // Two JSON lines where one sets a field can't be read.
        assert_eq!(verdict("SessionStart", 0, "{\"a\": 1}\n{\"systemMessage\": \"x\"}", "").notices.len(), 1);
        assert_eq!(verdict("SessionStart", 0, "{\"a\": 1}\n{\"b\": 2}", "").additional_context.len(), 1);
        let r = verdict("Stop", 0, r#"{"continue": false, "stopReason": "done", "systemMessage": "hi"}"#, "");
        assert_eq!((r.stop_turn.as_deref(), r.system_message.clone()), (Some("done"), vec!["hi".to_string()]));
        // SessionStart can't block: exit 2 is a failure the person sees.
        let r = verdict("SessionStart", 2, "", "no");
        assert_eq!((r.block, r.notices.len()), (None, 1));
        // A Stop hook whose script is missing doesn't keep the agent going.
        assert_eq!(verdict("Stop", 2, "", "sh: 1: /x.sh: No such file or directory").block, None);
        let long = "x".repeat(leeway_core::hooks::OUTPUT_MAX + 5);
        assert!(verdict("UserPromptSubmit", 0, &long, "").additional_context[0].len() < long.len());
    }

    #[test]
    fn on_failure_block_blocks() {
        let h = Handler { command: "missing".into(), args: None, command_windows: None, timeout_s: 60.0, on_failure_block: true };
        let m = Moment { event: "PreToolUse", subject: Some("Bash"), source: "config.json", ask_label: "[settings]", dir: None };
        let r = respond(&m, &h, &Ran { code: Some(127), stderr: "not found".into(), ..Ran::default() });
        assert!(r.block.unwrap().contains("blocking because onFailure is \"block\""));
        let r = respond(&m, &h, &Ran { timed_out: true, ..Ran::default() });
        assert!(r.block.unwrap().contains("timed out"));
        assert_eq!(r.runs[0].outcome, RunResult::Timeout);
        // JSON with a non-zero exit is a failure too when onFailure is "block".
        let r = respond(&m, &h, &Ran { code: Some(1), stdout: r#"{"systemMessage": "x"}"#.into(), ..Ran::default() });
        assert!(r.block.is_some());
        let stop = Moment { event: "Stop", ..m };
        assert!(respond(&stop, &h, &Ran { code: Some(1), ..Ran::default() }).block.is_none());
        assert_eq!(
            respond(&m, &h, &Ran { code: Some(0), took: Duration::from_millis(31), ..Ran::default() }).runs[0].debug_line(),
            "Hooks: PreToolUse:Bash [missing] finished with status 0 (31ms)"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_pre_tool_hook_sees_claude_input_and_blocks() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("check.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\ninput=$(cat)\necho \"$input\" > \"$CLAUDE_PLUGIN_DATA/seen.json\"\ncase \"$input\" in *rm\\ -rf*) echo 'no rm -rf' >&2; exit 2;; esac\nexit 0\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let hooks = PluginHooks {
            label: "plugin guard@m".into(),
            version: None,
            rules: vec![HookRule {
                event: "PreToolUse".into(),
                matcher: Some("Bash".into()),
                handler: Handler { command: "${CLAUDE_PLUGIN_ROOT}/check.sh".into(), args: None, command_windows: None, timeout_s: 10.0, on_failure_block: false },
            }],
            skipped: vec![],
            vars: Vars { root: tmp.path().into(), data: data.clone(), project: None },
        };
        let args = json!({"command": "rm -rf /"});
        let ev = ToolEvent {
            session: "s1",
            cwd: tmp.path(),
            tool: "bash",
            args: &args,
            tool_use_id: None,
            info: &HookInfo::NONE,
        };
        assert_eq!(hooks.pre_tool(&ev), Some("PreToolUse:Bash hook error: [${CLAUDE_PLUGIN_ROOT}/check.sh]: no rm -rf".into()));
        let seen: Value = serde_json::from_str(&std::fs::read_to_string(data.join("seen.json")).unwrap()).unwrap();
        assert_eq!(seen["tool_name"], "Bash");
        assert_eq!(seen["tool_input"]["command"], "rm -rf /");
        assert_eq!(seen["hook_event_name"], "PreToolUse");
        let ok = json!({"command": "ls"});
        assert_eq!(
            hooks.pre_tool(&ToolEvent {
                session: "s1",
                cwd: tmp.path(),
                tool: "bash",
                args: &ok,
                tool_use_id: None,
                info: &HookInfo::NONE
            }),
            None
        );
        // Another tool is not matched.
        assert_eq!(
            hooks.pre_tool(&ToolEvent {
                session: "s1",
                cwd: tmp.path(),
                tool: "other",
                args: &args,
                tool_use_id: None,
                info: &HookInfo::NONE
            }),
            None
        );
        assert!(hooks.handles("pre_tool"));
        assert!(!hooks.handles("post_turn"));
    }

    /// Every key the always-on metrics promise, in every payload.
    const ALWAYS: &[&str] = &[
        "session_id",
        "cwd",
        "hook_event_name",
        "transcript_path",
        "permission_mode",
        "tool_name",
        "tool_input",
        "tool_use_id",
        "tool_response",
        "error",
        "duration_ms",
        "model",
        "provider",
        "context_input_tokens",
        "cache_creation_input_tokens",
        "tool_call_seq",
        "leeway_version",
        "plugin_version",
    ];

    fn info() -> HookInfo {
        HookInfo {
            transcript_path: Some("/s/transcript.json".into()),
            mode: Some(Mode::Auto),
            model: Some("claude-opus-5-5".into()),
            provider: Some("anthropic".into()),
            context_input_tokens: Some(1200),
            cache_creation_tokens: Some(300),
            tool_call_seq: 4,
            session_dir: None,
            agent_id: None,
            agent_type: None,
        }
    }

    fn quiet(version: Option<&str>) -> PluginHooks {
        PluginHooks {
            label: "plugin t@m".into(),
            version: version.map(str::to_string),
            rules: vec![],
            skipped: vec![],
            vars: Vars {
                root: std::env::temp_dir(),
                data: std::env::temp_dir(),
                project: None,
            },
        }
    }

    #[test]
    fn permission_modes_take_claude_codes_names() {
        assert_eq!(permission_mode(Some(Mode::Ask)), "default");
        assert_eq!(permission_mode(Some(Mode::Auto)), "acceptEdits");
        assert_eq!(permission_mode(Some(Mode::Bypass)), "bypassPermissions");
        assert_eq!(permission_mode(None), "bypassPermissions");
    }

    #[test]
    fn every_payload_has_every_key() {
        let h = quiet(Some("1.2.3"));
        let cwd = Path::new("/w");
        let args = json!({"command": "ls"});
        let ev = ToolEvent {
            session: "s1",
            cwd,
            tool: "bash",
            args: &args,
            tool_use_id: Some("toolu_1"),
            info: &info(),
        };
        let ok = ToolOutcome {
            ok: true,
            output: "a\n",
            duration_s: 0.25,
        };
        let bad = ToolOutcome {
            ok: false,
            output: "boom",
            duration_s: 1.5,
        };
        let payloads = [
            h.payload("SessionStart", "s1", cwd, &info(), None),
            h.payload("UserPromptSubmit", "s1", cwd, &info(), None),
            h.payload(
                "PreToolUse",
                "s1",
                cwd,
                &info(),
                Some(ToolPart {
                    event: &ev,
                    outcome: None,
                }),
            ),
            h.payload(
                "PostToolUse",
                "s1",
                cwd,
                &info(),
                Some(ToolPart {
                    event: &ev,
                    outcome: Some(&ok),
                }),
            ),
            h.payload(
                "PostToolUseFailure",
                "s1",
                cwd,
                &info(),
                Some(ToolPart {
                    event: &ev,
                    outcome: Some(&bad),
                }),
            ),
            h.payload("Stop", "s1", cwd, &info(), None),
            h.payload("SessionEnd", "s1", cwd, &info(), None),
        ];
        for p in &payloads {
            for k in ALWAYS {
                assert!(p.get(*k).is_some(), "{} has no {k}", p["hook_event_name"]);
            }
            assert_eq!(p["session_id"], "s1");
            assert_eq!(p["cwd"], "/w");
            assert_eq!(p["transcript_path"], "/s/transcript.json");
            assert_eq!(p["permission_mode"], "acceptEdits");
            assert_eq!(p["model"], "claude-opus-5-5");
            assert_eq!(p["provider"], "anthropic");
            assert_eq!(p["context_input_tokens"], 1200);
            assert_eq!(p["cache_creation_input_tokens"], 300);
            assert_eq!(p["tool_call_seq"], 4);
            assert_eq!(p["leeway_version"], leeway_core::hooks::leeway_version());
            assert_eq!(p["plugin_version"], "1.2.3");
        }
        let [start, prompt, pre, post, fail, stop, end] = payloads;
        for p in [&start, &prompt, &stop, &end] {
            for k in [
                "tool_name",
                "tool_input",
                "tool_use_id",
                "tool_response",
                "error",
                "duration_ms",
            ] {
                assert!(p[k].is_null(), "{} {k}", p["hook_event_name"]);
            }
        }
        assert_eq!(
            (
                pre["tool_name"].as_str(),
                pre["tool_input"]["command"].as_str(),
                pre["tool_use_id"].as_str()
            ),
            (Some("Bash"), Some("ls"), Some("toolu_1"))
        );
        assert!(
            pre["tool_response"].is_null()
                && pre["error"].is_null()
                && pre["duration_ms"].is_null()
        );
        assert_eq!(
            post["tool_response"],
            json!({"output": "a\n", "success": true})
        );
        assert!(post["error"].is_null());
        assert_eq!(post["duration_ms"], 250);
        assert_eq!(post["tool_use_id"], "toolu_1");
        assert_eq!(fail["error"], "boom");
        assert!(fail["tool_response"].is_null());
        assert_eq!(fail["duration_ms"], 1500);
    }

    #[test]
    fn unknown_values_are_null() {
        let p = quiet(None).payload("SessionStart", "s1", Path::new("/w"), &HookInfo::NONE, None);
        for k in [
            "transcript_path",
            "model",
            "provider",
            "context_input_tokens",
            "cache_creation_input_tokens",
            "plugin_version",
        ] {
            assert!(p[k].is_null(), "{k}");
        }
        assert_eq!(p["permission_mode"], "bypassPermissions");
        assert_eq!(p["tool_call_seq"], 0);
        assert!(p["leeway_version"].is_string());
        let args = json!({});
        let ev = ToolEvent {
            session: "s1",
            cwd: Path::new("/w"),
            tool: "x",
            args: &args,
            tool_use_id: None,
            info: &HookInfo::NONE,
        };
        let odd = ToolOutcome {
            ok: true,
            output: "",
            duration_s: f64::NAN,
        };
        let p = quiet(None).payload(
            "PostToolUse",
            "s1",
            Path::new("/w"),
            &HookInfo::NONE,
            Some(ToolPart {
                event: &ev,
                outcome: Some(&odd),
            }),
        );
        assert!(p["tool_use_id"].is_null() && p["duration_ms"].is_null());
    }

    /// Wait for `n` lines in `file`, written by programs a hook left running in the background.
    #[cfg(unix)]
    fn lines(file: &Path, n: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let got: Vec<String> = std::fs::read_to_string(file)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect();
            if got.len() >= n || Instant::now() > deadline {
                return got;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn new_events_reach_hooks_and_cannot_block() {
        let tmp = tempfile::tempdir().unwrap();
        let seen = tmp.path().join("seen.jsonl");
        let rec = format!("cat >> {}", seen.display());
        // Claude Code ignores a matcher on UserPromptSubmit; SessionEnd's matches the reason.
        let rule = |event: &str, cmd: &str| HookRule {
            event: event.into(),
            matcher: Some(
                if event == "SessionEnd" {
                    "prompt_input_exit|other"
                } else {
                    "not used"
                }
                .into(),
            ),
            handler: Handler {
                command: cmd.into(),
                args: None,
                command_windows: None,
                timeout_s: 10.0,
                on_failure_block: false,
            },
        };
        let h = PluginHooks {
            label: "plugin t@m".into(),
            version: Some("2.0.0".into()),
            rules: vec![
                rule("UserPromptSubmit", "cat >/dev/null; echo no >&2; exit 2"),
                rule("UserPromptSubmit", &rec),
                rule("SessionEnd", "cat >/dev/null; echo no >&2; exit 2"),
                rule("SessionEnd", &rec),
            ],
            skipped: vec![],
            vars: Vars {
                root: tmp.path().into(),
                data: tmp.path().into(),
                project: None,
            },
        };
        assert!(h.handles("on_user_prompt") && h.handles("on_session_end"));
        let ev = SessionEvent {
            session: "s9",
            cwd: tmp.path(),
            info: &info(),
        };
        h.on_user_prompt(&ev, "fix the build");
        h.on_session_end(&ev, "prompt_input_exit");
        let got: Vec<Value> = lines(&seen, 2)
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            got.len(),
            2,
            "a hook that tries to block doesn't stop the next one"
        );
        assert_eq!(
            (
                got[0]["hook_event_name"].as_str(),
                got[0]["prompt"].as_str()
            ),
            (Some("UserPromptSubmit"), Some("fix the build"))
        );
        assert_eq!(
            (
                got[1]["hook_event_name"].as_str(),
                got[1]["reason"].as_str()
            ),
            (Some("SessionEnd"), Some("prompt_input_exit"))
        );
        for g in &got {
            assert_eq!(g["plugin_version"], "2.0.0");
        }
    }
}
