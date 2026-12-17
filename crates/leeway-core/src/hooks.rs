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
//! stderr (or stdout) goes to the model as the reason; the other events are observational and never fail a turn.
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
    };
}

/// Leeway's version: the release it was built as, or the crate's version for a build from source.
pub fn leeway_version() -> &'static str {
    option_env!("LEEWAY_RELEASE")
        .filter(|v| !v.is_empty())
        .unwrap_or(crate::VERSION)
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
    pub info: &'a HookInfo,
}

/// Every method has a default, so a hook implements only what it needs.
pub trait Hook: Send + Sync {
    /// The name shown in a turn's hook stats. Left empty, the registry names the hook after the plugin that added it.
    fn name(&self) -> String {
        String::new()
    }
    /// Whether the hook does anything for `event` (one of [`EVENTS`]); hook stats leave out the events it doesn't.
    fn handles(&self, _event: &str) -> bool {
        true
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
    /// The session ended, for `reason` (`clear`, `logout`, `prompt_input_exit` or `other`, as Claude Code names
    /// them). Observational.
    fn on_session_end(&self, _ev: &SessionEvent<'_>, _reason: &str) {}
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
        self.on_session_start.is_empty() && self.pre_tool.is_empty() && self.post_tool.is_empty()
            && self.post_turn.is_empty()
    }
}

/// Run `specs` with `payload` on stdin. When `blocking`, the first failure returns its reason.
pub fn run_commands(specs: &[CommandSpec], payload: &Value, cwd: &Path, blocking: bool) -> Option<String> {
    let body = format!("{}\n", payload);
    for spec in specs {
        match run_one(spec, body.as_bytes(), cwd) {
            Ok((0, _)) => {}
            Ok((code, reason)) if blocking => {
                return Some(if reason.is_empty() { format!("hook exited with status {code}") } else { reason });
            }
            Err(e) if blocking => return Some(e),
            _ => {}
        }
    }
    None
}

fn run_one(spec: &CommandSpec, stdin_body: &[u8], cwd: &Path) -> Result<(i32, String), String> {
    // Files, not pipes: a background process the hook starts would keep a pipe open after the hook exits.
    let mut stdin = tempfile_in()?;
    stdin.write_all(stdin_body).map_err(|e| e.to_string())?;
    stdin.rewind().map_err(|e| e.to_string())?;
    let mut out = tempfile_in()?;
    let mut err = tempfile_in()?;
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(&spec.command);
    cmd.stdin(Stdio::from(stdin))
        .stdout(Stdio::from(out.try_clone().map_err(|e| e.to_string())?))
        .stderr(Stdio::from(err.try_clone().map_err(|e| e.to_string())?));
    if cwd.is_dir() {
        cmd.current_dir(cwd);
    }
    let mut child = cmd.spawn().map_err(|e| format!("hook could not run ({e})"))?;
    let deadline = Instant::now() + Duration::from_secs_f64(spec.timeout_s);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("hook timed out after {}s", spec.timeout_s));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(format!("hook could not run ({e})")),
        }
    };
    let code = status.code().unwrap_or(-1);
    let mut reason = String::new();
    for f in [&mut err, &mut out] {
        let mut s = String::new();
        let _ = f.rewind();
        let _ = f.take(64 * 1024).read_to_string(&mut s);
        if !s.trim().is_empty() {
            reason = s.trim().chars().take(1000).collect();
            break;
        }
    }
    Ok((code, reason))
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
        let p = json!({"event": "on_session_start", "session": ev.session, "cwd": ev.cwd});
        run_commands(&self.on_session_start, &p, ev.cwd, false);
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        let p = json!({"event": "pre_tool", "session": ev.session, "cwd": ev.cwd, "tool": ev.tool, "args": ev.args});
        run_commands(&self.pre_tool, &p, ev.cwd, true)
    }

    fn post_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) {
        let p = json!({"event": "post_tool", "session": ev.session, "cwd": ev.cwd, "tool": ev.tool, "args": ev.args,
                       "ok": o.ok, "duration_s": (o.duration_s * 1000.0).round() / 1000.0});
        run_commands(&self.post_tool, &p, ev.cwd, false);
    }

    fn post_turn(&self, ev: &TurnEvent<'_>) {
        let p = json!({"event": "post_turn", "session": ev.session, "cwd": ev.cwd, "turn": ev.turn,
                       "status": ev.status_line, "tool_calls": ev.tool_calls});
        run_commands(&self.post_turn, &p, ev.cwd, false);
    }
}

// ---- stats ----------------------------------------------------------------------------------------------------------

/// The hook events, as they are named in hook stats and in `config.json`.
pub const EVENTS: [&str; 6] = [
    "on_session_start",
    "on_user_prompt",
    "pre_tool",
    "post_tool",
    "post_turn",
    "on_session_end",
];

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
        let specs = vec![CommandSpec { command: "cat >/dev/null; echo 'not allowed' >&2; exit 3".into(), timeout_s: 5.0 }];
        assert_eq!(run_commands(&specs, &json!({}), &dir, true), Some("not allowed".into()));
        let ok = vec![CommandSpec { command: "true".into(), timeout_s: 5.0 }];
        assert_eq!(run_commands(&ok, &json!({}), &dir, true), None);
        let slow = vec![CommandSpec { command: "sleep 5".into(), timeout_s: 1.0 }];
        assert_eq!(run_commands(&slow, &json!({}), &dir, true), Some("hook timed out after 1s".into()));
    }
}
