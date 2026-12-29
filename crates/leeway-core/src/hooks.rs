//! Lifecycle hooks on the person's side: notifications, audit logs, policy checks. They never change the model's
//! tools or prompt.
//!
//! Two ways to add one: implement [`Hook`] in a plugin, or list shell commands in config.json:
//!
//! ```json
//! {"hooks": {
//!     "pre_tool":  [{"command": "~/.leeway/hooks/check.sh", "timeout_s": 10}],
//!     "post_tool": ["~/.leeway/hooks/log.sh"],
//!     "post_turn": ["~/.leeway/hooks/notify.sh"]
//! }}
//! ```
//!
//! A command hook gets one JSON event object on stdin. A non-zero exit from `pre_tool` blocks the call and its
//! stderr (or stdout) goes to the model as the reason; the other events are observational and never fail a turn,
//! though a failure is shown to the person.
//!
//! Each moment also has a method that returns a [`HookResponse`], the answer of a hook: block, decide a
//! tool call's permission, change its input, add context, show a message or end the turn. Those methods call the
//! older ones by default. Every hook command that runs is a [`HandlerRun`], kept in the session's `log/hooks.jsonl`.
//!
//! The moments, in order:
//!
//! | Method | When |
//! |---|---|
//! | [`Hook::on_session_start`] | a new session starts, before its first message is sent |
//! | [`Hook::on_user_prompt`] | the person sends a message, before the model is called |
//! | [`Hook::pre_tool`] | before a tool call; it can block the call |
//! | [`Hook::post_tool`] | after a tool call, with how it ended and how long it took |
//! | [`Hook::post_turn`] | after each model call and the tool calls it asked for |
//! | [`Hook::on_session_end`] | the session ends (see [`crate::agent::Agent::end_session`]) |
//!
//! Every event carries a [`HookInfo`]: the session's transcript, approval mode, model, provider, the last model call's
//! token counts and how many tool calls the session has made. A field Leeway doesn't know is `None`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What a hook may want to know about the session at the moment it runs. `None` where Leeway doesn't know it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HookInfo {
    /// The session's transcript.json.
    pub transcript_path: Option<PathBuf>,
    /// The approval mode tool calls follow ([`crate::permission::Mode`]); `None` when no gate is set, so every call
    /// runs without asking.
    pub mode: Option<crate::permission::Mode>,
    pub model: Option<String>,
    pub provider: Option<String>,
    /// Input tokens of the last model call, cached ones included; `None` before the first call.
    pub context_input_tokens: Option<u64>,
    /// Input tokens the last model call wrote to the provider's prompt cache; `None` before the first call.
    pub cache_creation_tokens: Option<u64>,
    /// Tool calls the session has made so far, the one an event is about included.
    pub tool_call_seq: u64,
    /// Original MCP identity for tool-specific events, never inferred from a model API name.
    pub mcp_tool: Option<crate::tool::McpIdentity>,
    /// The session's folder, where hooks keep the variables a `SessionStart` hook sets (see [`env_file`]) and
    /// output too long to pass on whole. `None` outside a session.
    pub session_dir: Option<PathBuf>,
    /// In a subagent: its id and its kind (the agent it runs as, or `general-purpose`). `None` in a session.
    pub agent_id: Option<String>,
    pub agent_type: Option<String>,
    /// The reasoning effort the session's model runs at (`low`, `high`, ...); `None` when it uses its own default.
    pub effort: Option<String>,
    /// Where a hook's `statusMessage` goes while it runs; `None` outside a session.
    pub status: Option<StatusLine>,
}

/// Shows the person a line while hooks run: `Some(text)` when a hook with a
/// `statusMessage` starts, `None` when the hooks are done.
#[derive(Clone)]
pub struct StatusLine(pub std::sync::Arc<ShowStatus>);

/// Shows a status line, or takes it away with `None`.
pub type ShowStatus = dyn Fn(Option<&str>) + Send + Sync;

impl StatusLine {
    pub fn show(&self, text: Option<&str>) {
        (self.0)(text)
    }
}

impl std::fmt::Debug for StatusLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StatusLine")
    }
}

/// Any two are alike: where a line goes says nothing about the session.
impl PartialEq for StatusLine {
    fn eq(&self, _: &StatusLine) -> bool {
        true
    }
}

impl HookInfo {
    /// Nothing known: for hooks run outside a session, and for tests.
    pub const NONE: HookInfo = HookInfo {
        transcript_path: None,
        mode: None,
        model: None,
        provider: None,
        context_input_tokens: None,
        cache_creation_tokens: None,
        tool_call_seq: 0,
        mcp_tool: None,
        session_dir: None,
        agent_id: None,
        agent_type: None,
        effort: None,
        status: None,
    };
}

/// Leeway's version: the release it was built as, or the crate's version for a build from source.
pub fn leeway_version() -> &'static str {
    crate::VERSION
}

/// A session starting, ending, or getting a message from the person.
#[derive(Clone, Debug)]
pub struct SessionEvent<'a> {
    pub session: &'a str,
    pub cwd: &'a Path,
    pub info: &'a HookInfo,
}

/// A tool call about to run, or just finished.
#[derive(Clone, Debug)]
pub struct ToolEvent<'a> {
    pub session: &'a str,
    pub cwd: &'a Path,
    pub tool: &'a str,
    pub args: &'a Value,
    /// The id the model gave the call.
    pub tool_use_id: Option<&'a str>,
    pub info: &'a HookInfo,
}

/// How a tool call ended.
#[derive(Clone, Debug)]
pub struct ToolOutcome<'a> {
    pub ok: bool,
    pub output: &'a str,
    pub duration_s: f64,
}

/// The end of one model turn.
#[derive(Clone, Debug)]
pub struct TurnEvent<'a> {
    pub session: &'a str,
    pub cwd: &'a Path,
    pub turn: u64,
    pub status_line: &'a str,
    pub tool_calls: usize,
    /// The model's reply in this turn ("" when it only called tools).
    pub last_assistant_message: &'a str,
    /// The turn goes on because a hook kept it going at the end of the last one (see [`HookResponse::block`]).
    pub stop_hook_active: bool,
    pub info: &'a HookInfo,
}

/// What a hook asks for a tool call. Later variants win when hooks disagree: deny over ask over allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    /// Run the call without asking the person (blocks and the sandbox still apply).
    Allow,
    /// Put the call to the person, whatever the approval mode.
    Ask,
    /// Don't run the call, even in Bypass.
    Deny,
}

/// How one hook command's run ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunResult {
    #[default]
    Ok,
    Blocked,
    Failed,
    Timeout,
    /// It ran in the background and was stopped when the session ended.
    Cancelled,
}

/// One hook command's run, as `log/hooks.jsonl`, `leeway hooks log` and the reply's hook details show it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HandlerRun {
    /// The event's name (`PreToolUse`).
    pub event: String,
    /// What the event was about: the tool's name for tool events, the reason for `SessionEnd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// Where the hook is set: `config.json`, or `plugin@version`.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    /// The command, shortened.
    pub command: String,
    /// None when it didn't start or timed out.
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub outcome: RunResult,
    /// It ran in the background (`async` or `asyncRewake`): the moment didn't wait for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// The decision fields it printed (`decision`, `reason`, `permissionDecision`, `continue`, ...), when any.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub decision: Value,
    /// The start of its stderr, or why it failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stderr: String,
    /// Its whole stdout, for `leeway hooks test`; not kept in the log.
    #[serde(skip)]
    pub stdout: String,
}

impl HandlerRun {
    /// `PreToolUse:Bash`, or the event alone.
    pub fn label(&self) -> String {
        match &self.subject {
            Some(s) if !s.is_empty() => format!("{}:{s}", self.event),
            _ => self.event.clone(),
        }
    }

    /// The line written to the debug log for a run.
    pub fn debug_line(&self) -> String {
        let how = match (self.outcome, self.exit_code) {
            (RunResult::Timeout, _) => format!("timed out after {}ms", self.duration_ms),
            (RunResult::Cancelled, _) => format!("cancelled after {}ms", self.duration_ms),
            (_, Some(code)) => format!("finished with status {code} ({}ms)", self.duration_ms),
            (_, None) => format!("failed to start ({}ms)", self.duration_ms),
        };
        format!("Hooks: {} [{}] {how}", self.label(), self.command)
    }

    /// The `hook_response` line `leeway -p --json` prints for a run.
    pub fn response_event(&self) -> Value {
        serde_json::json!({
            "event": "hook_response",
            "hook_event": self.event,
            "hook_name": self.label(),
            "source": self.source,
            "matcher": self.matcher,
            "command": self.command,
            "exit_code": self.exit_code,
            "duration_ms": self.duration_ms,
            "outcome": self.outcome,
            "decision": self.decision,
            "stdout": self.stdout,
            "stderr": self.stderr,
        })
    }
}

/// The longest a piece of hook output (context, a message) is passed on, in characters.
pub const OUTPUT_MAX: usize = 10_000;

/// What the hooks for one moment came to, merged across every hook that ran.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HookResponse {
    /// Stop what the moment is about, for this reason: block a tool call, drop the person's message, or (at the end
    /// of a turn) keep the agent going with the reason as its next instruction. After a tool call, the reason goes to
    /// the model with the result.
    pub block: Option<String>,
    /// What a hook decided about a tool call, why, and which hook (`[settings]`, `[plugin:NAME]`).
    pub permission: Option<Permission>,
    pub permission_reason: Option<String>,
    pub permission_source: Option<String>,
    /// The tool call's arguments to use instead of the model's.
    pub updated_input: Option<Value>,
    /// Text for the model, added before its next call.
    pub additional_context: Vec<String>,
    /// Messages for the person.
    pub system_message: Vec<String>,
    /// End the turn now and show the person this reason (`"continue": false`).
    pub stop_turn: Option<String>,
    /// What went wrong running a hook, for the person ("PreToolUse hook failed: ...").
    pub notices: Vec<String>,
    /// A hook told the model it may try a refused call again (`PermissionDenied`'s `retry`).
    pub retry: bool,
    /// Each hook command that ran.
    pub runs: Vec<HandlerRun>,
}

impl HookResponse {
    pub fn blocked(reason: impl Into<String>) -> HookResponse {
        HookResponse { block: Some(reason.into()), ..HookResponse::default() }
    }

    pub fn is_empty(&self) -> bool {
        *self == HookResponse::default()
    }

    /// Add what another hook said: the first block and stop win, the strongest permission wins (deny over ask over
    /// allow), the last changed arguments win, and the lists add up.
    pub fn merge(&mut self, other: HookResponse) {
        if self.block.is_none() {
            self.block = other.block;
        }
        if other.permission.is_some() && other.permission > self.permission {
            self.permission = other.permission;
            self.permission_reason = other.permission_reason;
            self.permission_source = other.permission_source;
        }
        if other.updated_input.is_some() {
            self.updated_input = other.updated_input;
        }
        self.additional_context.extend(other.additional_context);
        self.system_message.extend(other.system_message);
        if self.stop_turn.is_none() {
            self.stop_turn = other.stop_turn;
        }
        self.notices.extend(other.notices);
        self.retry |= other.retry;
        self.runs.extend(other.runs);
    }

    /// What the person should see: messages, then failures, then why the turn stopped.
    pub fn for_person(&self) -> Vec<String> {
        let mut v: Vec<String> = self.system_message.clone();
        v.extend(self.notices.iter().cloned());
        v
    }
}

/// How much of an over-long hook output is passed on with the path of the file that holds all of it.
pub const PREVIEW_CHARS: usize = 2_000;

/// `s` when it fits in [`OUTPUT_MAX`] characters. Longer, it is saved whole to a file in `dir` (the session's
/// folder) and replaced with that file's path and its first [`PREVIEW_CHARS`] characters.
pub fn capped(s: &str, dir: Option<&Path>) -> String {
    let n = s.chars().count();
    if n <= OUTPUT_MAX {
        return s.to_string();
    }
    let preview: String = s.chars().take(PREVIEW_CHARS).collect();
    let saved = dir.and_then(|d| {
        let folder = d.join("hook-output");
        std::fs::create_dir_all(&folder).ok()?;
        let path = folder.join(format!("{}-{}.txt", crate::util::now() as u64, reply_key(s)));
        std::fs::write(&path, s).ok().map(|_| path)
    });
    match saved {
        Some(p) => format!(
            "Hook output ({n} characters) saved to {}. First {PREVIEW_CHARS} characters:\n{preview}",
            p.display()
        ),
        None => format!("{preview}\n[hook output cut: {} more characters]", n - PREVIEW_CHARS),
    }
}

/// Whether hook runs go to the debug log too (`--debug-hooks`, or `LEEWAY_DEBUG_HOOKS=1`), one line each (see
/// [`HandlerRun::debug_line`]).
pub fn debug_on() -> bool {
    std::env::var("LEEWAY_DEBUG_HOOKS").map(|v| !v.is_empty() && v != "0" && v != "false").unwrap_or(false)
}

/// The file a `SessionStart` hook writes `export NAME=value` lines to (`LEEWAY_ENV_FILE`); later commands the
/// session runs get those variables.
pub fn env_file(session_dir: &Path) -> PathBuf {
    session_dir.join("hooks-env.sh")
}

/// The variables a sourced env file sets or changes, read by running it in `sh`. Empty when it sets none or can't
/// be read.
pub fn read_env_file(path: &Path) -> Vec<(String, String)> {
    if !path.is_file() || std::fs::metadata(path).map(|m| m.len() == 0).unwrap_or(true) {
        return vec![];
    }
    if cfg!(windows) {
        return parse_exports(&std::fs::read_to_string(path).unwrap_or_default());
    }
    let out = Command::new("sh")
        .arg("-c")
        .arg(". \"$1\" >/dev/null 2>&1; env -0")
        .arg("sh")
        .arg(path)
        .stdin(Stdio::null())
        .output();
    let Ok(out) = out else { return vec![] };
    let before: std::collections::HashMap<String, String> = std::env::vars().collect();
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter_map(|kv| kv.split_once('='))
        .filter(|(k, v)| {
            !k.is_empty()
                && *k != "_"
                && *k != "SHLVL"
                && *k != "PWD"
                && *k != "OLDPWD"
                && before.get(*k).map(String::as_str) != Some(*v)
        })
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// `export NAME=value` lines, without running them.
fn parse_exports(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim().strip_prefix("export ").unwrap_or(l.trim());
            let (k, v) = l.split_once('=')?;
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(v);
            (!k.trim().is_empty() && !k.contains(' ')).then(|| (k.trim().to_string(), v.to_string()))
        })
        .collect()
}

/// One configured hook command, as `leeway hooks list` shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HookListing {
    /// The event as it is written in the config (`PreToolUse`, or Leeway's own `pre_tool`).
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    pub command: String,
    /// Where it is set: `config.json`, or `plugin@version`.
    pub source: String,
    pub timeout_s: f64,
    /// Why Leeway doesn't run it, when it doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_run: Option<String>,
}

/// Every method has a default, so a hook implements only what it needs. The methods that return a [`HookResponse`]
/// are the ones the agent calls; by default they run the older methods, so a hook written against those works
/// unchanged.
pub trait Hook: Send + Sync {
    /// The name shown in a turn's hook stats. Left empty, the registry names the hook after the plugin that added it.
    fn name(&self) -> String {
        String::new()
    }
    /// Whether the hook does anything for `event` (one of [`EVENTS`]); hook stats leave out the events it doesn't.
    fn handles(&self, _event: &str) -> bool {
        true
    }
    /// The commands the hook would run, for `leeway hooks list`. Hooks written in Rust have none to show.
    fn listing(&self) -> Vec<HookListing> {
        vec![]
    }
    fn on_session_start(&self, _ev: &SessionEvent<'_>) {}
    /// The person sent `prompt`; the model has not been called yet. Observational: it can't block the message.
    fn on_user_prompt(&self, _ev: &SessionEvent<'_>, _prompt: &str) {}
    /// Return `Some(reason)` to block the call; the reason is shown to the model.
    fn pre_tool(&self, _ev: &ToolEvent<'_>) -> Option<String> {
        None
    }
    fn post_tool(&self, _ev: &ToolEvent<'_>, _outcome: &ToolOutcome<'_>) {}
    fn post_turn(&self, _ev: &TurnEvent<'_>) {}
    /// The session ended, for `reason` (`clear`, `logout`, `prompt_input_exit` or `other`).
    /// Observational.
    fn on_session_end(&self, _ev: &SessionEvent<'_>, _reason: &str) {}

    /// A session starts. Context it returns goes to the model with the first message.
    fn session_start(&self, ev: &SessionEvent<'_>) -> HookResponse {
        self.on_session_start(ev);
        HookResponse::default()
    }
    /// The person sent `prompt`. A block drops the message before the model sees it.
    fn user_prompt(&self, ev: &SessionEvent<'_>, prompt: &str) -> HookResponse {
        self.on_user_prompt(ev, prompt);
        HookResponse::default()
    }
    /// Before a tool call: block it, decide its permission, or change its arguments.
    fn before_tool(&self, ev: &ToolEvent<'_>) -> HookResponse {
        self.pre_tool(ev).map(HookResponse::blocked).unwrap_or_default()
    }
    /// After a tool call. A block's reason goes to the model with the result.
    fn after_tool(&self, ev: &ToolEvent<'_>, outcome: &ToolOutcome<'_>) -> HookResponse {
        self.post_tool(ev, outcome);
        HookResponse::default()
    }
    /// After each model call and its tool calls. When the model has stopped (no tool calls), a block keeps it going
    /// with the reason as its next instruction.
    fn turn_end(&self, ev: &TurnEvent<'_>) -> HookResponse {
        self.post_turn(ev);
        HookResponse::default()
    }
    /// The session ended.
    fn session_end(&self, ev: &SessionEvent<'_>, reason: &str) -> HookResponse {
        self.on_session_end(ev, reason);
        HookResponse::default()
    }
    /// One of the other events (see [`MOMENTS`]), under its own name: `subject` is what the event's
    /// matcher is tried on, and `fields` are the event's own input keys. Only event hooks answer.
    fn moment(&self, _ev: &SessionEvent<'_>, _event: &str, _subject: &str, _fields: &Value) -> HookResponse {
        HookResponse::default()
    }
    /// What hooks that ran in the background for `session` said since the last call: their runs, and the context
    /// and messages for the model's next call (in [`HookResponse::additional_context`]). Asked before each model call.
    fn background(&self, _session: &str) -> HookResponse {
        HookResponse::default()
    }
    /// Whether any of its hooks still runs in the background for `session`.
    fn running_in_background(&self, _session: &str) -> bool {
        false
    }
}

/// The events beyond the ones with a method of their own, each run by [`Hook::moment`], with when Leeway
/// runs it.
pub const MOMENTS: &[(&str, &str)] = &[
    ("PreCompact", "before the transcript is compacted"),
    ("PostCompact", "after the transcript is compacted"),
    ("SubagentStart", "a subagent starts"),
    ("SubagentStop", "a subagent ends its turn with a reply"),
    ("PermissionRequest", "Leeway is about to ask you about a tool call"),
    ("PermissionDenied", "a call the Auto mode check flagged is refused"),
    ("Notification", "Leeway asks you about a tool call, or a turn ends waiting for you"),
    ("StopFailure", "a turn ends because a model call failed"),
    ("Interrupt", "you stop a turn, or a hook ends it"),
    ("UserPromptExpansion", "a /command you typed becomes the skill's prompt"),
    ("PreModelSwitch", "before the session's model or provider changes"),
    ("PostModelSwitch", "after the session's model or provider changed"),
    ("PreCommit", "before a commit from the git panel or an agent's `git commit`"),
    ("PostCommit", "after a commit from the git panel or an agent's `git commit` went in"),
    ("TaskCreated", "a task starts, before it does any work"),
    ("TaskReadyForReview", "a task's turn ends with a reply, and it waits for your review"),
    ("TaskCompleted", "you mark a task done"),
];

/// Run `event` (one of [`MOMENTS`]) on `hooks` where no agent is running it: a commit from the git panel, or a task
/// the person marks done. The hooks run one after another and their answers are merged; each run goes to
/// `session`'s hooks log and journal.
pub fn fire_moment(
    hooks: &[std::sync::Arc<dyn Hook>],
    ev: &SessionEvent<'_>,
    event: &str,
    subject: &str,
    fields: &Value,
    session: Option<&crate::session::Session>,
) -> HookResponse {
    let mut out = HookResponse::default();
    for h in hooks {
        out.merge(h.moment(ev, event, subject, fields));
    }
    if let Some(s) = session {
        for run in &out.runs {
            s.log_hook_run(run);
        }
        if !out.runs.is_empty() {
            s.journal("hooks", json!({"event": event, "runs": out.runs, "messages": out.for_person()}));
        }
    }
    out
}

pub const DEFAULT_TIMEOUT_S: f64 = 15.0;
pub const MAX_TIMEOUT_S: f64 = 120.0;

#[derive(Clone, Debug, PartialEq)]
pub struct CommandSpec {
    pub command: String,
    pub timeout_s: f64,
}

/// Shell-command hooks read from the `hooks` setting.
#[derive(Clone, Debug, Default)]
pub struct CommandHooks {
    /// The name in hook stats (see [`Hook::name`]).
    pub label: String,
    pub on_session_start: Vec<CommandSpec>,
    pub pre_tool: Vec<CommandSpec>,
    pub post_tool: Vec<CommandSpec>,
    pub post_turn: Vec<CommandSpec>,
}

impl CommandHooks {
    pub fn from_setting(raw: Option<&Value>) -> CommandHooks {
        let get = |event: &str| -> Vec<CommandSpec> {
            let Some(entries) = raw.and_then(|r| r.get(event)) else { return vec![] };
            let list: Vec<Value> = match entries {
                Value::Array(a) => a.clone(),
                Value::String(_) | Value::Object(_) => vec![entries.clone()],
                _ => vec![],
            };
            list.iter()
                .filter_map(|item| match item {
                    Value::String(s) if !s.trim().is_empty() => {
                        Some(CommandSpec { command: s.trim().to_string(), timeout_s: DEFAULT_TIMEOUT_S })
                    }
                    Value::Object(o) => {
                        let cmd = o.get("command")?.as_str()?.trim();
                        if cmd.is_empty() {
                            return None;
                        }
                        let t = o.get("timeout_s").and_then(Value::as_f64).unwrap_or(DEFAULT_TIMEOUT_S);
                        Some(CommandSpec { command: cmd.to_string(), timeout_s: t.clamp(1.0, MAX_TIMEOUT_S) })
                    }
                    _ => None,
                })
                .collect()
        };
        CommandHooks {
            label: String::new(),
            on_session_start: get("on_session_start"),
            pre_tool: get("pre_tool"),
            post_tool: get("post_tool"),
            post_turn: get("post_turn"),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.on_session_start.is_empty()
            && self.pre_tool.is_empty()
            && self.post_tool.is_empty()
            && self.post_turn.is_empty()
    }
}

/// Run `specs` with `payload` on stdin. When `blocking`, the first failure returns its reason.
pub fn run_commands(specs: &[CommandSpec], payload: &Value, cwd: &Path, blocking: bool) -> Option<String> {
    let body = format!("{}\n", payload);
    for spec in specs {
        match run_one(spec, body.as_bytes(), cwd) {
            Ok(r) if r.code == 0 => {}
            Ok(r) if blocking => {
                let reason = r.reason();
                return Some(if reason.is_empty() { format!("hook exited with status {}", r.code) } else { reason });
            }
            Err((e, _)) if blocking => return Some(e),
            _ => {}
        }
    }
    None
}

/// [`run_commands`], with a [`HandlerRun`] row for each command (`event` is Leeway's own key, `pre_tool`).
fn run_logged(
    specs: &[CommandSpec],
    payload: &Value,
    cwd: &Path,
    blocking: bool,
    event: &str,
    subject: Option<&str>,
) -> HookResponse {
    let body = format!("{}\n", payload);
    let mut r = HookResponse::default();
    for spec in specs {
        let start = Instant::now();
        let got = run_one(spec, body.as_bytes(), cwd);
        let mut run = HandlerRun {
            event: event.to_string(),
            subject: subject.map(str::to_string),
            source: "config.json".into(),
            command: spec.command.chars().take(120).collect(),
            duration_ms: start.elapsed().as_millis() as u64,
            ..HandlerRun::default()
        };
        let failed = match got {
            Ok(out) => {
                run.exit_code = Some(out.code);
                run.stderr = out.stderr.chars().take(500).collect();
                run.stdout = out.stdout.clone();
                (out.code != 0).then(|| {
                    let reason = out.reason();
                    if reason.is_empty() {
                        format!("hook exited with status {}", out.code)
                    } else {
                        reason
                    }
                })
            }
            Err((e, timed_out)) => {
                run.outcome = if timed_out { RunResult::Timeout } else { RunResult::Failed };
                run.stderr = e.clone();
                Some(e)
            }
        };
        if let Some(why) = failed {
            if blocking && r.block.is_none() {
                if run.outcome == RunResult::Ok {
                    run.outcome = RunResult::Blocked;
                }
                r.block = Some(why);
            } else {
                if run.outcome == RunResult::Ok {
                    run.outcome = RunResult::Failed;
                }
                r.notices.push(format!("{} hook failed: [{}]: {why}", run.label(), run.command));
            }
        }
        r.runs.push(run);
        if blocking && r.block.is_some() {
            break;
        }
    }
    r
}

struct CommandOutput {
    code: i32,
    stdout: String,
    stderr: String,
}

impl CommandOutput {
    /// Why it failed: its stderr, else its stdout.
    fn reason(&self) -> String {
        let s = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        s.trim().chars().take(1000).collect()
    }
}

/// How the command ended, or why it didn't run and whether that was a timeout.
fn run_one(spec: &CommandSpec, stdin_body: &[u8], cwd: &Path) -> Result<CommandOutput, (String, bool)> {
    let fail = |e: String| (e, false);
    // Files, not pipes: a background process the hook starts would keep a pipe open after the hook exits.
    let mut stdin = tempfile_in().map_err(fail)?;
    stdin.write_all(stdin_body).map_err(|e| fail(e.to_string()))?;
    stdin.rewind().map_err(|e| fail(e.to_string()))?;
    let mut out = tempfile_in().map_err(fail)?;
    let mut err = tempfile_in().map_err(fail)?;
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(&spec.command);
    cmd.stdin(Stdio::from(stdin))
        .stdout(Stdio::from(out.try_clone().map_err(|e| fail(e.to_string()))?))
        .stderr(Stdio::from(err.try_clone().map_err(|e| fail(e.to_string()))?));
    if cwd.is_dir() {
        cmd.current_dir(cwd);
    }
    let mut child = cmd.spawn().map_err(|e| fail(format!("hook could not run ({e})")))?;
    let deadline = Instant::now() + Duration::from_secs_f64(spec.timeout_s);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err((format!("hook timed out after {}s", spec.timeout_s), true));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(fail(format!("hook could not run ({e})"))),
        }
    };
    let read = |f: &mut std::fs::File| {
        let mut s = String::new();
        let _ = f.rewind();
        let _ = f.take(64 * 1024).read_to_string(&mut s);
        s
    };
    Ok(CommandOutput { code: status.code().unwrap_or(-1), stdout: read(&mut out), stderr: read(&mut err) })
}

fn tempfile_in() -> Result<std::fs::File, String> {
    let dir = std::env::temp_dir();
    for attempt in 0..100u32 {
        let p: PathBuf = dir.join(format!("leeway-hook-{}-{}-{attempt}", std::process::id(), crate::util::now()));
        match std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&p) {
            Ok(f) => {
                let _ = std::fs::remove_file(&p);
                return Ok(f);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("could not create a temporary file".into())
}

impl Hook for CommandHooks {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn listing(&self) -> Vec<HookListing> {
        let all = [
            ("on_session_start", &self.on_session_start),
            ("pre_tool", &self.pre_tool),
            ("post_tool", &self.post_tool),
            ("post_turn", &self.post_turn),
        ];
        all.iter()
            .flat_map(|(event, specs)| {
                specs.iter().map(move |c| HookListing {
                    event: event.to_string(),
                    matcher: None,
                    command: c.command.clone(),
                    source: "config.json".into(),
                    timeout_s: c.timeout_s,
                    not_run: None,
                })
            })
            .collect()
    }

    fn handles(&self, event: &str) -> bool {
        match event {
            "on_session_start" => !self.on_session_start.is_empty(),
            "pre_tool" => !self.pre_tool.is_empty(),
            "post_tool" => !self.post_tool.is_empty(),
            "post_turn" => !self.post_turn.is_empty(),
            _ => false,
        }
    }

    fn on_session_start(&self, ev: &SessionEvent<'_>) {
        self.session_start(ev);
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        self.before_tool(ev).block
    }

    fn post_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) {
        self.after_tool(ev, o);
    }

    fn post_turn(&self, ev: &TurnEvent<'_>) {
        self.turn_end(ev);
    }

    fn session_start(&self, ev: &SessionEvent<'_>) -> HookResponse {
        let p = json!({"event": "on_session_start", "session": ev.session, "cwd": ev.cwd});
        run_logged(&self.on_session_start, &p, ev.cwd, false, "on_session_start", None)
    }

    fn before_tool(&self, ev: &ToolEvent<'_>) -> HookResponse {
        let mut p =
            json!({"event": "pre_tool", "session": ev.session, "cwd": ev.cwd, "tool": ev.tool, "args": ev.args});
        if let Some(identity) = &ev.info.mcp_tool {
            p["mcp_server"] = json!(identity.server);
            p["mcp_tool"] = json!(identity.tool);
        }
        run_logged(&self.pre_tool, &p, ev.cwd, true, "pre_tool", Some(ev.tool))
    }

    fn after_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) -> HookResponse {
        let mut p = json!({"event": "post_tool", "session": ev.session, "cwd": ev.cwd, "tool": ev.tool, "args": ev.args,
                       "ok": o.ok, "duration_s": (o.duration_s * 1000.0).round() / 1000.0});
        if let Some(identity) = &ev.info.mcp_tool {
            p["mcp_server"] = json!(identity.server);
            p["mcp_tool"] = json!(identity.tool);
        }
        run_logged(&self.post_tool, &p, ev.cwd, false, "post_tool", Some(ev.tool))
    }

    fn turn_end(&self, ev: &TurnEvent<'_>) -> HookResponse {
        let p = json!({"event": "post_turn", "session": ev.session, "cwd": ev.cwd, "turn": ev.turn,
                       "status": ev.status_line, "tool_calls": ev.tool_calls});
        run_logged(&self.post_turn, &p, ev.cwd, false, "post_turn", None)
    }
}

// ---- stats ----------------------------------------------------------------------------------------------------------

/// The hook events, as they are named in hook stats and in `config.json`.
pub const EVENTS: [&str; 6] =
    ["on_session_start", "on_user_prompt", "pre_tool", "post_tool", "post_turn", "on_session_end"];

/// What one hook did for one event during a turn: how often it ran, for how long, and how many tool calls it blocked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HookStat {
    pub hook: String,
    pub event: String,
    pub runs: u32,
    pub total_ms: f64,
    pub max_ms: f64,
    #[serde(default)]
    pub blocked: u32,
}

/// The hooks that ran during one turn: what the person sent and everything the agent did until it replied.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HookStats {
    pub rows: Vec<HookStat>,
}

impl HookStats {
    /// Count one run of `hook` for `event`.
    pub fn record(&mut self, hook: &str, event: &str, took: Duration, blocked: bool) {
        let ms = took.as_secs_f64() * 1000.0;
        let row = match self.rows.iter_mut().position(|r| r.hook == hook && r.event == event) {
            Some(i) => &mut self.rows[i],
            None => {
                self.rows.push(HookStat { hook: hook.into(), event: event.into(), ..HookStat::default() });
                self.rows.last_mut().expect("just pushed")
            }
        };
        row.runs += 1;
        row.total_ms += ms;
        row.max_ms = row.max_ms.max(ms);
        if blocked {
            row.blocked += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Round the times to 0.1 ms, for storing.
    pub fn rounded(mut self) -> HookStats {
        for r in &mut self.rows {
            r.total_ms = (r.total_ms * 10.0).round() / 10.0;
            r.max_ms = (r.max_ms * 10.0).round() / 10.0;
        }
        self
    }
}

/// A short key for a reply's text: FNV-1a (32 bits) over its UTF-16 code units, as 8 hex digits. The window computes
/// the same key in JavaScript to find a reply's hook stats and bookmarks without sending the whole text around.
pub fn reply_key(text: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for unit in text.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_setting_forms() {
        let h = CommandHooks::from_setting(Some(&json!({
            "pre_tool": "check.sh",
            "post_tool": [{"command": "log.sh", "timeout_s": 999}, "", 5],
        })));
        assert_eq!(h.pre_tool, vec![CommandSpec { command: "check.sh".into(), timeout_s: 15.0 }]);
        assert_eq!(h.post_tool, vec![CommandSpec { command: "log.sh".into(), timeout_s: 120.0 }]);
        assert!(h.post_turn.is_empty());
    }

    #[test]
    fn stats_add_up_per_hook_and_event() {
        let mut s = HookStats::default();
        s.record("a", "pre_tool", Duration::from_millis(2), false);
        s.record("a", "pre_tool", Duration::from_millis(6), true);
        s.record("a", "post_turn", Duration::from_millis(1), false);
        let s = s.rounded();
        assert_eq!(s.rows.len(), 2);
        assert_eq!((s.rows[0].runs, s.rows[0].total_ms, s.rows[0].max_ms, s.rows[0].blocked), (2, 8.0, 6.0, 1));
        assert_eq!(s.rows[1].event, "post_turn");
    }

    #[test]
    fn reply_keys_match_the_window() {
        // The same values as replyKey() in apps/desktop/ui/src/lib/format.ts.
        assert_eq!(reply_key(""), "811c9dc5");
        assert_eq!(reply_key("Done."), reply_key("Done."));
        assert_ne!(reply_key("Done."), reply_key("Done!"));
        assert_eq!(reply_key("héllo 👋"), "18f6b3e1");
    }

    #[test]
    fn blocking_hook_returns_reason() {
        let dir = std::env::temp_dir();
        let specs =
            vec![CommandSpec { command: "cat >/dev/null; echo 'not allowed' >&2; exit 3".into(), timeout_s: 5.0 }];
        assert_eq!(run_commands(&specs, &json!({}), &dir, true), Some("not allowed".into()));
        let ok = vec![CommandSpec { command: "true".into(), timeout_s: 5.0 }];
        assert_eq!(run_commands(&ok, &json!({}), &dir, true), None);
        let slow = vec![CommandSpec { command: "sleep 5".into(), timeout_s: 1.0 }];
        assert_eq!(run_commands(&slow, &json!({}), &dir, true), Some("hook timed out after 1s".into()));
    }
}
