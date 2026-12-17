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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
    /// Codex: the command to use on Windows instead.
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

/// How long a hook may run for `event` when it sets no `timeout`, in seconds, as Claude Code has it.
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

/// `CLAUDE_CODE_SESSIONEND_HOOKS_TIMEOUT_MS`, in seconds.
fn session_end_env() -> Option<f64> {
    let ms: f64 = std::env::var("CLAUDE_CODE_SESSIONEND_HOOKS_TIMEOUT_MS").ok()?.trim().parse().ok()?;
    (ms > 0.0).then_some(ms / 1000.0)
}

/// How long a `SessionEnd` hook may run: its own `timeout` (or the default) within the budget the hooks share. The
/// budget is 1.5 s, raised to the highest `timeout` of a hook in config.json (`settings_max`; up to 60 s), or set by
/// `CLAUDE_CODE_SESSIONEND_HOOKS_TIMEOUT_MS` (`env`, in seconds), which also becomes the default.
pub fn session_end_limit(own: Option<f64>, settings_max: Option<f64>, env: Option<f64>) -> f64 {
    let budget = env.unwrap_or_else(|| settings_max.map_or(SESSION_END_S, |m| m.clamp(SESSION_END_S, SESSION_END_MAX_S)));
    own.unwrap_or(env.unwrap_or(SESSION_END_S)).min(budget)
}

/// The events Claude Code tries a hook's `if` on; on any other a hook with `if` doesn't run.
pub const IF_EVENTS: &[&str] = &["PreToolUse", "PostToolUse", "PostToolUseFailure", "PermissionRequest", "PermissionDenied"];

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
    matches_on("", matcher, name)
}

/// [`matches`] for `event`: on `FileChanged` and `StopFailure` a plain list takes only letters, digits, `_` and `|`,
/// so a `-`, `,` or space there makes it a regular expression.
pub fn matches_on(event: &str, matcher: Option<&str>, name: &str) -> bool {
    let m = matcher.unwrap_or("").trim();
    if m.is_empty() || m == "*" {
        return true;
    }
    let narrow = matches!(event, "FileChanged" | "StopFailure");
    let plain = |c: char| c.is_alphanumeric() || c == '_' || c == '|' || (!narrow && (c == '-' || c == ',' || c.is_whitespace()));
    if m.chars().all(plain) {
        let seps: &[char] = if narrow { &['|'] } else { &['|', ','] };
        return m.split(seps).map(str::trim).any(|n| n == name);
    }
    Regex::new(m).map(|r| r.is_match(name)).unwrap_or(false)
}

/// MCP servers that came with a plugin: the server's name in tool names, and the plugin's name.
static PLUGIN_SERVERS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Note that the MCP server `server` came with the plugin `plugin`, so hooks know its tools as Claude Code names a
/// plugin's MCP tools: `mcp__plugin_PLUGIN_SERVER__TOOL`.
pub fn plugin_server(server: &str, plugin: &str) {
    let server = clean_name(server);
    let mut all = PLUGIN_SERVERS.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(s, _)| *s != server);
    all.push((server, plugin.to_string()));
}

/// A name as it appears in a tool's name (see `leeway_mcp::tool::tool_name`).
fn clean_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

/// The name a Claude Code hook knows a Leeway tool by: `Bash` for `bash`, `mcp__SERVER__TOOL` for an MCP tool, and
/// `mcp__plugin_PLUGIN_SERVER__TOOL` for a tool of a plugin's MCP server.
pub fn their_tool_name(tool: &str) -> String {
    if tool == "bash" {
        return "Bash".into();
    }
    if tool.contains("__") && !tool.starts_with("mcp__") {
        let server = tool.split("__").next().unwrap_or("");
        let plugins = PLUGIN_SERVERS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, plugin)) = plugins.iter().find(|(s, _)| s == server) {
            return format!("mcp__plugin_{}_{tool}", clean_name(plugin));
        }
        return format!("mcp__{tool}");
    }
    tool.to_string()
}

/// The name a model-switch matcher is tried on: a Claude model's own name, without a provider's prefix, a date or
/// version suffix, or `[1m]`. None for any other model, whose switch runs every hook whatever its matcher.
pub fn canonical_model(model: &str) -> Option<String> {
    let mut m = model.trim().trim_end_matches("[1m]").to_ascii_lowercase();
    let at = m.find("claude-")?;
    m = m[at..].to_string();
    for cut in ["@", ":"] {
        if let Some(i) = m.find(cut) {
            m.truncate(i);
        }
    }
    let re = Regex::new(r"(-v\d+)$").expect("pattern");
    m = re.replace(&m, "").into_owned();
    let date = Regex::new(r"-\d{8}$").expect("pattern");
    m = date.replace(&m, "").into_owned();
    Some(m)
}

/// Whether a tool call fits a hook's `if` rule, as Claude Code reads permission rules: `Tool` or `Tool(pattern)`.
/// For `Bash` the pattern is tried on each command of the line (`a && b`, `$(...)`, backquotes), after leading
/// `NAME=value`s; a pattern that names more than the program fits anything with `$(...)`, backquotes or `$NAME`, and
/// a line that can't be split always fits. For a file path the pattern is a glob from the working folder (`src/**`).
pub fn fits_if(rule: &str, tool: &str, input: &Value, cwd: &Path) -> bool {
    let rule = rule.trim();
    let (name, pattern) = match rule.find('(') {
        Some(i) if rule.ends_with(')') => (rule[..i].trim(), Some(&rule[i + 1..rule.len() - 1])),
        _ => (rule, None),
    };
    if name != tool {
        return false;
    }
    let Some(pattern) = pattern.map(str::trim).filter(|p| !p.is_empty() && *p != "*") else {
        return true;
    };
    if tool == "Bash" {
        let Some(command) = input.get("command").and_then(Value::as_str) else {
            return true;
        };
        return fits_bash(pattern, command);
    }
    let path = ["file_path", "path", "notebook_path"].iter().find_map(|k| input.get(*k).and_then(Value::as_str));
    match path {
        Some(p) => fits_path(pattern, p, cwd),
        None => true,
    }
}

/// `pattern` (`git *`, `npm run test:*`) against a bash line.
fn fits_bash(pattern: &str, command: &str) -> bool {
    let Some(commands) = leeway_core::shell_check::commands(command) else {
        return true;
    };
    let pattern = match pattern.strip_suffix(":*") {
        Some(p) => format!("{p}*"),
        None => pattern.to_string(),
    };
    let more_than_program = pattern.trim_end_matches('*').trim().contains(' ');
    if more_than_program && (command.contains("$(") || command.contains('`') || has_variable(command)) {
        return true;
    }
    // `git *` also fits a bare `git`.
    let re = match pattern.strip_suffix(" *") {
        Some(program) => {
            let head = glob_regex(program, false);
            let head = head.as_str().trim_end_matches('$');
            Regex::new(&format!("{head}(?: .*)?$")).unwrap_or(head_never())
        }
        None => glob_regex(&pattern, false),
    };
    commands.iter().any(|words| {
        let words: Vec<&String> = words.iter().skip_while(|w| is_assignment(w)).collect();
        if words.is_empty() {
            return false;
        }
        let line = words.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" ");
        re.is_match(&line)
    })
}

fn head_never() -> Regex {
    Regex::new("^$").expect("pattern")
}

fn is_assignment(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !name.starts_with(|c: char| c.is_ascii_digit()),
        None => false,
    }
}

fn has_variable(command: &str) -> bool {
    let b = command.as_bytes();
    b.windows(2).any(|w| w[0] == b'$' && (w[1].is_ascii_alphabetic() || w[1] == b'_' || w[1] == b'{'))
}

/// A file path against a glob from the working folder: `src/**` is `src` in `cwd` and everything under it, and
/// `**/src/**` a `src` at any depth.
fn fits_path(pattern: &str, path: &str, cwd: &Path) -> bool {
    let p = Path::new(path);
    let rel = p.strip_prefix(cwd).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let rel = rel.trim_start_matches("./");
    let pattern = pattern.trim_start_matches("./");
    let re = glob_regex(pattern, true);
    re.is_match(rel) || pattern.strip_suffix("/**").is_some_and(|dir| glob_regex(dir, true).is_match(rel))
}

/// A glob as a whole-string regular expression. In a path `*` stays within a folder and `**` crosses folders; in a
/// command `*` matches anything.
fn glob_regex(glob: &str, path: bool) -> Regex {
    let mut re = String::from("^");
    let chars: Vec<char> = glob.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if path && chars.get(i + 1) == Some(&'*') => {
                i += 1;
                if chars.get(i + 1) == Some(&'/') {
                    i += 1;
                    re.push_str("(?:.*/)?");
                } else {
                    re.push_str(".*");
                }
            }
            '*' if path => re.push_str("[^/]*"),
            '*' => re.push_str(".*"),
            '?' => re.push_str(if path { "[^/]" } else { "." }),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    re.push('$');
    Regex::new(&re).unwrap_or_else(|_| head_never())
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
                let if_rule = h.get("if").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
                let shell = match h.get("shell").and_then(Value::as_str) {
                    None => Ok(None),
                    Some("bash") => Ok(Some(Shell::Bash)),
                    Some("powershell") => Ok(Some(Shell::PowerShell)),
                    Some(other) => Err(other.to_string()),
                };
                let timeout_s = h.get("timeout").and_then(Value::as_f64).filter(|t| *t > 0.0).map(|t| t.min(86_400.0));
                let why = if !supported {
                    Some(not_run_reason(event))
                } else if ty != "command" {
                    Some(format!("hooks of type {ty} are not run, only command hooks"))
                } else if if_rule.is_some() && !IF_EVENTS.contains(&event.as_str()) {
                    Some(format!("a hook with \"if\" runs only on {}", IF_EVENTS.join(", ")))
                } else if let Err(other) = &shell {
                    Some(format!("shell \"{other}\" is not \"bash\" or \"powershell\""))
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
                        timeout_s: timeout_s.unwrap_or_else(|| default_timeout(event)),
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
                let on = |k: &str| h.get(k).and_then(Value::as_bool) == Some(true);
                let background = match (on("asyncRewake"), on("async")) {
                    (true, _) => Background::Rewake,
                    (false, true) => Background::Async,
                    _ => Background::No,
                };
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
                        if_rule,
                        status_message: h.get("statusMessage").and_then(Value::as_str).map(str::to_string).filter(|m| !m.trim().is_empty()),
                        shell: shell.unwrap_or(None),
                        background,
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
        ..PluginHooks::default()
    })
}

/// The name Claude Code format hooks from config.json go under in hook stats and logs.
pub const CONFIG_LABEL: &str = "config.json Claude Code hooks";

/// What one hook command printed and how it ended.
#[derive(Clone, Debug, Default)]
pub struct Ran {
    /// None when it didn't start, timed out or was stopped.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    /// It ran in the background and was stopped when the session ended.
    pub cancelled: bool,
    /// How long it was allowed, in seconds; 0 for no limit.
    pub limit_s: f64,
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
        background: false,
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
        fail(&mut r, &mut run, format!("timed out after {}s", ran.limit_s), true);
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
        // Claude Code ignores matchers on these events, and runs every model-switch hook when the model isn't one
        // whose name it knows.
        let any = matches!(event, "UserPromptSubmit" | "Stop")
            || (matches!(event, "PreModelSwitch" | "PostModelSwitch") && canonical_model(subject).is_none());
        let subject = match event {
            "PreModelSwitch" | "PostModelSwitch" => canonical_model(subject).unwrap_or_default(),
            _ => subject.to_string(),
        };
        self.rules
            .iter()
            .filter(move |r| r.event == event && (any || matches_on(event, r.matcher.as_deref(), &subject)))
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
        // The effort level, on the events of a turn's work, as Claude Code sends it.
        let effort = match (&info.effort, event) {
            (Some(level), "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "PermissionRequest" | "PermissionDenied" | "Stop" | "SubagentStop") => {
                json!({"level": level})
            }
            _ => Value::Null,
        };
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
            "effort": effort,
            "leeway_version": leeway_core::hooks::leeway_version(),
            "plugin_version": self.version,
        })
    }

    /// Run every matching hook for `event` at once and merge what they say, in the order they are set. A handler set
    /// more than once runs once; one with `if` runs only when the tool call fits it; `async` and `asyncRewake`
    /// handlers start in the background and the moment goes on without them (see [`PluginHooks::background`]).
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
        if let Some(e) = &info.effort {
            env.push(("CLAUDE_EFFORT".into(), e.clone()));
        }
        let tool = payload.get("tool_name").and_then(Value::as_str).unwrap_or("");
        let input = payload.get("tool_input").unwrap_or(&Value::Null);
        let mut chosen: Vec<&HookRule> = vec![];
        for r in self.rules_for(event, subject) {
            if let Some(rule) = &r.handler.if_rule {
                if !IF_EVENTS.contains(&event) || !fits_if(rule, tool, input, cwd) {
                    continue;
                }
            }
            if chosen.iter().any(|c| c.handler.same_as(&r.handler)) {
                continue;
            }
            chosen.push(r);
        }
        let limit = |h: &Handler| self.limit(event, h);
        // Claude Code waits for every hook on `Interrupt`.
        let waits = |r: &&&HookRule| r.handler.background == Background::No || event == "Interrupt";
        for r in chosen.iter().filter(|r| !waits(r)) {
            self.start_background(r, &m, payload, cwd, &env, limit(&r.handler));
        }
        let now: Vec<&HookRule> = chosen.iter().filter(waits).copied().collect();
        if let Some(status) = &info.status {
            for r in &now {
                if let Some(text) = &r.handler.status_message {
                    status.show(Some(text));
                }
            }
        }
        let rans: Vec<Ran> = std::thread::scope(|s| {
            let started: Vec<_> = now
                .iter()
                .map(|r| {
                    let (env, limit) = (&env, limit(&r.handler));
                    s.spawn(move || run_command(&r.handler, payload, cwd, &self.vars, env, Some(limit), None))
                })
                .collect();
            started.into_iter().map(|t| t.join().unwrap_or_default()).collect()
        });
        let mut out = HookResponse::default();
        for (r, ran) in now.iter().zip(rans) {
            let mut resp = respond(&m, &r.handler, &ran);
            for run in &mut resp.runs {
                run.matcher = r.matcher.clone();
            }
            out.merge(resp);
        }
        out
    }

    /// How long `h` may run for `event`. `SessionEnd` hooks share a budget that only config.json's hooks raise.
    pub fn limit(&self, event: &str, h: &Handler) -> f64 {
        if event != "SessionEnd" {
            return h.timeout_for(event);
        }
        let settings_max = (self.label == CONFIG_LABEL)
            .then(|| self.rules.iter().filter(|r| r.event == "SessionEnd").filter_map(|r| r.handler.timeout_s).reduce(f64::max))
            .flatten();
        session_end_limit(h.timeout_s, settings_max, session_end_env())
    }

    /// Start `r` in the background: what it says is kept for its session's next model call.
    fn start_background(&self, r: &HookRule, m: &Moment<'_>, payload: &Value, cwd: &Path, env: &[(String, String)], limit: f64) {
        let session = payload.get("session_id").and_then(Value::as_str).unwrap_or("").to_string();
        let stop = Arc::new(AtomicBool::new(false));
        self.running.lock().unwrap_or_else(|e| e.into_inner()).now.push((session.clone(), stop.clone()));
        let (r, payload, cwd, env, vars, running) =
            (r.clone(), payload.clone(), cwd.to_path_buf(), env.to_vec(), self.vars.clone(), self.running.clone());
        let (event, subject, source, ask, dir) =
            (m.event.to_string(), m.subject.map(str::to_string), m.source.to_string(), m.ask_label.to_string(), m.dir.map(Path::to_path_buf));
        // `async` runs to the end; `asyncRewake` keeps its `timeout`.
        let limit = (r.handler.background == Background::Rewake).then_some(limit);
        std::thread::spawn(move || {
            let ran = run_command(&r.handler, &payload, &cwd, &vars, &env, limit, Some(&stop));
            let m = Moment { event: &event, subject: subject.as_deref(), source: &source, ask_label: &ask, dir: dir.as_deref() };
            let mut said = respond_background(&m, &r.handler, &ran);
            for run in &mut said.runs {
                run.matcher = r.matcher.clone();
            }
            let mut all = running.lock().unwrap_or_else(|e| e.into_inner());
            all.now.retain(|(_, f)| !Arc::ptr_eq(f, &stop));
            all.done.push((session, said));
        });
    }

    /// What hooks that ran in the background for `session` said since this was last asked.
    pub fn finished(&self, session: &str) -> HookResponse {
        let mut all = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = HookResponse::default();
        let mut kept = vec![];
        for (s, r) in std::mem::take(&mut all.done) {
            if s == session {
                out.merge(r);
            } else {
                kept.push((s, r));
            }
        }
        all.done = kept;
        out
    }

    /// Stop the hooks still running in the background for `session`, and wait a moment for them to end. Returns
    /// their runs, and those of any that finished since the last model call.
    pub fn stop_background(&self, session: &str) -> Vec<HandlerRun> {
        let stopping: Vec<Arc<AtomicBool>> = {
            let all = self.running.lock().unwrap_or_else(|e| e.into_inner());
            all.now.iter().filter(|(s, _)| s == session).map(|(_, f)| f.clone()).collect()
        };
        for f in &stopping {
            f.store(true, Ordering::SeqCst);
        }
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            let left = self.running.lock().unwrap_or_else(|e| e.into_inner()).now.iter().any(|(_, f)| stopping.iter().any(|s| Arc::ptr_eq(s, f)));
            if !left {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.finished(session).runs
    }
}

/// What a hook that ran in the background said: its run, and for the model's next call the `additionalContext` and
/// `systemMessage` of its JSON (alone on stdout, or on a line of its own). Its decisions have no effect. An
/// `asyncRewake` hook that exits 2 also tells the model its stderr, or its stdout when stderr is empty.
pub fn respond_background(m: &Moment<'_>, h: &Handler, ran: &Ran) -> HookResponse {
    let json = json_line(&ran.stdout);
    let r = respond(m, h, &Ran { stdout: json.clone().unwrap_or_default(), ..ran.clone() });
    let mut out = HookResponse::default();
    for mut run in r.runs {
        run.background = true;
        run.stdout = ran.stdout.clone();
        if ran.cancelled {
            run.outcome = RunResult::Cancelled;
        } else if run.outcome == RunResult::Blocked {
            run.outcome = RunResult::Ok;
        }
        out.runs.push(run);
    }
    if ran.cancelled || ran.timed_out {
        return out;
    }
    if json.is_some() {
        for c in r.additional_context {
            out.additional_context.push(format!("{} hook additional context:\n{c}", m.event));
        }
        for s in r.system_message {
            out.additional_context.push(format!("{} hook message:\n{s}", m.event));
        }
    }
    if h.background == Background::Rewake && ran.code == Some(2) {
        let text = if ran.stderr.trim().is_empty() { ran.stdout.trim() } else { ran.stderr.trim() };
        out.additional_context.push(format!("{} hook [{}] running in the background exited with code 2:\n{}", m.event, short_command(&h.shown()), capped(text, m.dir)));
    }
    out
}

/// A background hook's JSON answer: all of stdout when that is one object, else the last line that is one.
fn json_line(stdout: &str) -> Option<String> {
    if let Stdout::Json(_) = read_stdout(stdout) {
        return Some(stdout.trim().to_string());
    }
    stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with('{') && matches!(serde_json::from_str::<Value>(l), Ok(Value::Object(_))))
        .map(str::to_string)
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
            timeout_s: self.limit(&r.event, &r.handler),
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
        let mut r = self.fire("SessionEnd", reason, &p, ev.cwd, ev.info);
        // What runs in the background ends with the session.
        r.runs.extend(self.stop_background(ev.session));
        r
    }

    fn background(&self, session: &str) -> HookResponse {
        self.finished(session)
    }

    fn running_in_background(&self, session: &str) -> bool {
        self.running.lock().unwrap_or_else(|e| e.into_inner()).now.iter().any(|(s, _)| s == session)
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

/// Run one hook command with `payload` on stdin, and `env` added to its environment, for at most `limit` seconds
/// (the handler's `timeout`, or 600, when `None`).
pub fn exec(h: &Handler, payload: &Value, cwd: &Path, vars: &Vars, env: &[(String, String)], limit: Option<f64>) -> Ran {
    let limit = limit.or(h.timeout_s).unwrap_or(600.0);
    run_command(h, payload, cwd, vars, env, Some(limit), None)
}

/// [`exec`] with no limit when `limit` is `None`, stopped when `stop` is set.
fn run_command(h: &Handler, payload: &Value, cwd: &Path, vars: &Vars, env: &[(String, String)], limit: Option<f64>, stop: Option<&AtomicBool>) -> Ran {
    let t0 = Instant::now();
    let limit_s = limit.unwrap_or(0.0);
    let failed = |e: String| Ran { start_error: Some(e), took: t0.elapsed(), limit_s, ..Ran::default() };
    let mut vars = vars.clone();
    if vars.project.is_none() {
        vars.project = Some(cwd.to_path_buf());
    }
    let mut cmd = command(h, &vars);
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
    let deadline = limit.map(|l| t0 + Duration::from_secs_f64(l));
    let read = |f: &mut std::fs::File| {
        let mut s = String::new();
        let _ = f.rewind();
        let _ = f.take(256 * 1024).read_to_string(&mut s);
        s
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if deadline.is_some_and(|d| Instant::now() >= d) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran { timed_out: true, stderr: read(&mut err), took: t0.elapsed(), limit_s, ..Ran::default() };
            }
            Ok(None) if stop.is_some_and(|s| s.load(Ordering::SeqCst)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran { cancelled: true, stdout: read(&mut out), stderr: read(&mut err), took: t0.elapsed(), limit_s, ..Ran::default() };
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return failed(e.to_string()),
        }
    };
    Ran { code: Some(status.code().unwrap_or(-1)), stdout: read(&mut out), stderr: read(&mut err), took: t0.elapsed(), limit_s, ..Ran::default() }
}

/// The process a hook runs as: its program with `args` and no shell; otherwise its command in the shell it names, or
/// by default `sh` (on Windows Git Bash, or PowerShell when that isn't there, or `cmd` for a Codex
/// `commandWindows`).
fn command(h: &Handler, vars: &Vars) -> Command {
    if let Some(args) = &h.args {
        let mut c = Command::new(vars.expand(&h.command));
        c.args(args.iter().map(|a| vars.expand(a)));
        return c;
    }
    let powershell = |line: String| {
        let mut c = Command::new(if cfg!(windows) { "powershell" } else { "pwsh" });
        c.args(["-NoProfile", "-NonInteractive", "-Command"]).arg(line);
        c
    };
    match (h.shell, &h.command_windows) {
        (Some(Shell::PowerShell), _) => powershell(vars.expand(&h.command)),
        (None, Some(win)) if cfg!(windows) => {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(vars.expand(win));
            c
        }
        (shell, _) if cfg!(windows) => match git_bash() {
            Some(bash) => {
                let mut c = Command::new(bash);
                c.arg("-c").arg(vars.expand(&h.command));
                c
            }
            None if shell == Some(Shell::Bash) => {
                let mut c = Command::new("bash.exe");
                c.arg("-c").arg(vars.expand(&h.command));
                c
            }
            None => powershell(vars.expand(&h.command)),
        },
        _ => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(vars.expand(&h.command));
            c
        }
    }
}

/// Git Bash on Windows: `CLAUDE_CODE_GIT_BASH_PATH`, or the `bash.exe` beside the `git` on PATH, or the usual install.
fn git_bash() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let from_git = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).find_map(|d| {
            let git = d.join("git.exe");
            git.is_file().then(|| d.parent().map(|root| root.join("bin").join("bash.exe"))).flatten().filter(|b| b.is_file())
        })
    });
    from_git.or_else(|| {
        let p = PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into())).join("Git").join("bin").join("bash.exe");
        p.is_file().then_some(p)
    })
}

/// Read a hook's exit code and output as Claude Code does, for an event with no session behind it (tests, `leeway
/// hooks test`).
pub fn verdict(event: &str, code: i32, stdout: &str, stderr: &str) -> HookResponse {
    let h = Handler { command: "hook".into(), ..Handler::default() };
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
        let h = Handler { command: "missing".into(), args: None, command_windows: None, timeout_s: Some(60.0), on_failure_block: true, ..Handler::default() };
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
                handler: Handler { command: "${CLAUDE_PLUGIN_ROOT}/check.sh".into(), args: None, command_windows: None, timeout_s: Some(10.0), on_failure_block: false, ..Handler::default() },
            }],
            skipped: vec![],
            vars: Vars { root: tmp.path().into(), data: data.clone(), project: None },
            ..PluginHooks::default()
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
            effort: None,
            status: None,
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
            ..PluginHooks::default()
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
                timeout_s: Some(10.0),
                on_failure_block: false,
                ..Handler::default()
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
            ..PluginHooks::default()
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
