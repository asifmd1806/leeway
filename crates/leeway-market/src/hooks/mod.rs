//! Event hooks: commands that run at Leeway's moments, given the event as JSON on stdin and answering through their
//! exit code and output. They come from a plugin's `hooks/hooks.json`, or from config.json's `hooks` under event names
//! with no plugin ([`config_hooks`]); those get `plugin_version` null and no plugin variables.
//!
//! ```json
//! {"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "${PLUGIN_ROOT}/check.sh"}]}]}}
//! ```
//!
//! | Event | Leeway moment |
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
//! | `permission_mode` | Leeway's approval mode: Ask is `default`, Auto is `acceptEdits`, Bypass (or no approval gate) is `bypassPermissions` |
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
//! `SERVER__TOOL` is named `mcp__SERVER__TOOL`. `UserPromptSubmit` and
//! `Stop` ignore matchers, and a `SessionEnd` matcher is tried on `reason`.
//!
//! How a hook's answer is read ([`respond`]): exit 2 blocks with stderr as the reason (a tool call is
//! denied, a message dropped, a tool result gets feedback, the end of a turn is put off), stdout that is exactly one
//! JSON object is read with any exit code (`continue`, `stopReason`, `systemMessage`, `decision`/`reason`, and
//! `hookSpecificOutput` when its `hookEventName` is the event), plain stdout on `SessionStart` and `UserPromptSubmit`
//! is context for the model, and any other exit is a failure the person sees, unless `onFailure` is `block`. On
//! `PreToolUse`, `permissionDecision` `allow` skips the approval step, `ask` asks the person and `deny` blocks.
//!
//! The hook runs in the session's working folder with `PLUGIN_ROOT`,
//! `PLUGIN_DATA` and `LEEWAY_PROJECT_DIR` set (and `LEEWAY_ENV_FILE` on `SessionStart`), and those variables are
//! filled in in its command.

use crate::util::Vars;
use leeway_core::hooks::{
    capped, HandlerRun, Hook, HookInfo, HookListing, HookResponse, Permission, RunResult, SessionEvent, ToolEvent,
    ToolOutcome, TurnEvent,
};
use leeway_core::permission::Mode;
use regex::Regex;
use serde_json::{json, Value};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod matching;
mod plugin;
mod respond;
mod rules;
mod run;
#[cfg(test)]
mod tests;

pub use matching::*;
pub use respond::*;
pub use rules::*;
use run::run_command;
pub use run::*;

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

/// Events that Leeway has no moment for, and why.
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

/// Whether a hook runs in the background, and what then comes of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Background {
    /// The moment waits for it.
    #[default]
    No,
    /// `async`: the moment goes on at once; its `additionalContext` and `systemMessage` reach the model with the
    /// next model call. Its `timeout` isn't enforced.
    Async,
    /// `asyncRewake`: as `async`, and an exit 2 tells the model what it printed. Its `timeout` is enforced.
    Rewake,
}

/// The shell a hook's command runs in (`shell`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// `sh` on macOS and Linux, Git Bash on Windows.
    Bash,
    PowerShell,
}

/// One command to run for an event.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Handler {
    /// A shell command, or the program when `args` is given.
    pub command: String,
    /// Run `command` directly with these arguments, with no shell.
    pub args: Option<Vec<String>>,
    /// The command to use on Windows instead (`commandWindows`).
    pub command_windows: Option<String>,
    /// `timeout` in seconds, when set; otherwise the event's default ([`default_timeout`]).
    pub timeout_s: Option<f64>,
    /// `"onFailure": "block"`: a failure or timeout blocks the action instead of letting it go ahead.
    pub on_failure_block: bool,
    /// `if`: one permission rule (`Bash(git *)`) the tool call must fit for the hook to run (see [`fits_if`]).
    pub if_rule: Option<String>,
    /// `statusMessage`: shown to the person while it runs.
    pub status_message: Option<String>,
    /// `shell`; `None` for the default.
    pub shell: Option<Shell>,
    pub background: Background,
}

impl Handler {
    pub fn shown(&self) -> String {
        match &self.args {
            Some(a) if !a.is_empty() => format!("{} {}", self.command, a.join(" ")),
            _ => self.command.clone(),
        }
    }

    /// The same handler, for running it once when it is set in more than one place: the same command, arguments,
    /// shell and `if`.
    pub fn same_as(&self, o: &Handler) -> bool {
        self.command == o.command
            && self.args == o.args
            && self.command_windows == o.command_windows
            && self.shell == o.shell
            && self.if_rule == o.if_rule
    }

    /// How long it may run for `event`, before the `SessionEnd` budget (see [`session_end_limit`]).
    pub fn timeout_for(&self, event: &str) -> f64 {
        self.timeout_s.unwrap_or_else(|| default_timeout(event))
    }
}

/// How long a hook may run for `event` when it sets no `timeout`, in seconds.
pub fn default_timeout(event: &str) -> f64 {
    match event {
        "UserPromptSubmit" | "Interrupt" | "PreModelSwitch" | "PostModelSwitch" => 30.0,
        "SessionEnd" => session_end_env().unwrap_or(SESSION_END_S),
        _ => 600.0,
    }
}

/// The time `SessionEnd` hooks share, in seconds, unless raised.
pub const SESSION_END_S: f64 = 1.5;

/// The most a `timeout` on a settings hook raises the `SessionEnd` budget to, in seconds.
pub const SESSION_END_MAX_S: f64 = 60.0;

/// `LEEWAY_SESSIONEND_HOOKS_TIMEOUT_MS`, in seconds.
fn session_end_env() -> Option<f64> {
    let ms: f64 = std::env::var("LEEWAY_SESSIONEND_HOOKS_TIMEOUT_MS").ok()?.trim().parse().ok()?;
    (ms > 0.0).then_some(ms / 1000.0)
}

/// How long a `SessionEnd` hook may run: its own `timeout` (or the default) within the budget the hooks share. The
/// budget is 1.5 s, raised to the highest `timeout` of a hook in config.json (`settings_max`; up to 60 s), or set by
/// `LEEWAY_SESSIONEND_HOOKS_TIMEOUT_MS` (`env`, in seconds), which also becomes the default.
pub fn session_end_limit(own: Option<f64>, settings_max: Option<f64>, env: Option<f64>) -> f64 {
    let budget =
        env.unwrap_or_else(|| settings_max.map_or(SESSION_END_S, |m| m.clamp(SESSION_END_S, SESSION_END_MAX_S)));
    own.unwrap_or(env.unwrap_or(SESSION_END_S)).min(budget)
}

/// The events a hook's `if` is tried on; on any other a hook with `if` doesn't run.
pub const IF_EVENTS: &[&str] =
    &["PreToolUse", "PostToolUse", "PostToolUseFailure", "PermissionRequest", "PermissionDenied"];

#[derive(Clone, Debug, PartialEq)]
pub struct HookRule {
    pub event: String,
    pub matcher: Option<String>,
    pub handler: Handler,
}

/// The hooks of one plugin, or the ones in config.json.
#[derive(Default)]
pub struct PluginHooks {
    pub label: String,
    /// `version` in the plugin's manifest.
    pub version: Option<String>,
    pub rules: Vec<HookRule>,
    /// The hooks in its files that Leeway doesn't run, for `leeway hooks list`.
    pub skipped: Vec<HookListing>,
    pub vars: Vars,
    /// Its hooks running in the background, and what finished ones said.
    pub running: Arc<Mutex<Running>>,
}

/// Hooks running in the background (`async`, `asyncRewake`), by session.
#[derive(Default)]
pub struct Running {
    /// Each one still running: its session, and the flag that stops it.
    now: Vec<(String, Arc<AtomicBool>)>,
    /// What each finished one said, for its session's next model call.
    done: Vec<(String, HookResponse)>,
}

/// Leeway's approval mode as `permission_mode` names it. With no approval gate every call runs.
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
