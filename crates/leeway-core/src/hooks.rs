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

use serde_json::{json, Value};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A tool call about to run, or just finished.
#[derive(Clone, Debug)]
pub struct ToolEvent<'a> {
    pub session: &'a str,
    pub cwd: &'a Path,
    pub tool: &'a str,
    pub args: &'a Value,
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
}

/// Every method has a default, so a hook implements only what it needs.
pub trait Hook: Send + Sync {
    fn on_session_start(&self, _session: &str, _cwd: &Path) {}
    /// Return `Some(reason)` to block the call; the reason is shown to the model.
    fn pre_tool(&self, _ev: &ToolEvent<'_>) -> Option<String> {
        None
    }
    fn post_tool(&self, _ev: &ToolEvent<'_>, _outcome: &ToolOutcome<'_>) {}
    fn post_turn(&self, _ev: &TurnEvent<'_>) {}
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
    fn on_session_start(&self, session: &str, cwd: &Path) {
        let p = json!({"event": "on_session_start", "session": session, "cwd": cwd});
        run_commands(&self.on_session_start, &p, cwd, false);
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
