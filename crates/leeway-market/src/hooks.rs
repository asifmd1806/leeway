//! Hooks written for Claude Code and Codex (`hooks/hooks.json`), run by Leeway with the input, matchers and exit
//! codes those harnesses use, so a plugin's hook scripts work unchanged.
//!
//! ```json
//! {"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "${CLAUDE_PLUGIN_ROOT}/check.sh"}]}]}}
//! ```
//!
//! | Their event | Leeway moment |
//! |---|---|
//! | `SessionStart` | a session starts (`source` is `startup`) |
//! | `PreToolUse` | before a tool call; it can block the call |
//! | `PostToolUse` | after a tool call that succeeded |
//! | `PostToolUseFailure` | after a tool call that failed |
//! | `Stop` | the model ends its turn with a reply (no more tool calls) |
//!
//! A hook gets one JSON object on stdin: `session_id`, `cwd`, `hook_event_name`, `permission_mode`, and for tool
//! events `tool_name` and `tool_input` (plus `tool_response` after the call). Leeway's `bash` tool is named `Bash`
//! with `tool_input.command`, and an MCP tool `SERVER__TOOL` is named `mcp__SERVER__TOOL`, so matchers written for
//! Claude Code match. Exit code 2 from `PreToolUse` blocks the call with stderr as the reason; so does printing
//! `{"decision": "block"}`, `{"continue": false}` or `hookSpecificOutput.permissionDecision` `deny` (or `ask`, as
//! Leeway's hooks cannot ask the person). Other exit codes are reported and the call goes ahead.
//!
//! The hook runs in the session's working folder with `CLAUDE_PLUGIN_ROOT`, `CLAUDE_PLUGIN_DATA`, `PLUGIN_ROOT`,
//! `PLUGIN_DATA` and `CLAUDE_PROJECT_DIR` set, and those variables are filled in in its command.

use crate::util::Vars;
use leeway_core::hooks::{Hook, ToolEvent, ToolOutcome, TurnEvent};
use regex::Regex;
use serde_json::{json, Value};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The events Leeway has a moment for.
pub const SUPPORTED_EVENTS: &[&str] = &["SessionStart", "PreToolUse", "PostToolUse", "PostToolUseFailure", "Stop"];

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
    pub rules: Vec<HookRule>,
    pub vars: Vars,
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

/// What a hook's run came to.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Ok,
    Block(String),
    Failed(String),
}

impl PluginHooks {
    fn rules_for<'a>(&'a self, event: &'a str, subject: &'a str) -> impl Iterator<Item = &'a HookRule> + 'a {
        self.rules.iter().filter(move |r| r.event == event && matches(r.matcher.as_deref(), subject))
    }

    fn payload(&self, event: &str, session: &str, cwd: &Path) -> Value {
        json!({
            "session_id": session,
            "cwd": cwd,
            "hook_event_name": event,
            "permission_mode": "default",
        })
    }

    /// Run every matching hook for `event`; the first one that blocks wins.
    fn fire(&self, event: &str, subject: &str, payload: &Value, cwd: &Path) -> Option<String> {
        for r in self.rules_for(event, subject) {
            match run_handler(&r.handler, payload, cwd, &self.vars) {
                Outcome::Block(reason) => return Some(reason),
                Outcome::Failed(e) => {
                    tracing::warn!(target: "hook", plugin = %self.label, event = %event, handler = %r.handler.shown(), "{} {event} hook ({}): {e}", self.label, r.handler.shown())
                }
                Outcome::Ok => {}
            }
        }
        None
    }
}

impl Hook for PluginHooks {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn handles(&self, event: &str) -> bool {
        let theirs: &[&str] = match event {
            "on_session_start" => &["SessionStart"],
            "pre_tool" => &["PreToolUse"],
            "post_tool" => &["PostToolUse", "PostToolUseFailure"],
            "post_turn" => &["Stop"],
            _ => &[],
        };
        self.rules.iter().any(|r| theirs.contains(&r.event.as_str()))
    }

    fn on_session_start(&self, session: &str, cwd: &Path) {
        let mut p = self.payload("SessionStart", session, cwd);
        p["source"] = json!("startup");
        self.fire("SessionStart", "startup", &p, cwd);
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        let name = their_tool_name(ev.tool);
        let mut p = self.payload("PreToolUse", ev.session, ev.cwd);
        p["tool_name"] = json!(name);
        p["tool_input"] = ev.args.clone();
        self.fire("PreToolUse", &name, &p, ev.cwd)
    }

    fn post_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) {
        let event = if o.ok { "PostToolUse" } else { "PostToolUseFailure" };
        let name = their_tool_name(ev.tool);
        let mut p = self.payload(event, ev.session, ev.cwd);
        p["tool_name"] = json!(name);
        p["tool_input"] = ev.args.clone();
        let output: String = o.output.chars().take(100_000).collect();
        if o.ok {
            p["tool_response"] = json!({"output": output, "success": true});
        } else {
            p["error"] = json!(output);
        }
        self.fire(event, &name, &p, ev.cwd);
    }

    fn post_turn(&self, ev: &TurnEvent<'_>) {
        if ev.tool_calls > 0 {
            return;
        }
        let mut p = self.payload("Stop", ev.session, ev.cwd);
        p["stop_hook_active"] = json!(false);
        self.fire("Stop", "", &p, ev.cwd);
    }
}

/// Run one hook command with `payload` on stdin and read its verdict.
pub fn run_handler(h: &Handler, payload: &Value, cwd: &Path, vars: &Vars) -> Outcome {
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
    for (k, v) in vars.env() {
        cmd.env(k, v);
    }
    if cwd.is_dir() {
        cmd.current_dir(cwd);
    }
    // Files, not pipes: a background process the hook starts would keep a pipe open after the hook exits.
    let (Ok(mut stdin), Ok(mut out), Ok(mut err)) = (temp(), temp(), temp()) else {
        return Outcome::Failed("could not make temporary files".into());
    };
    let _ = stdin.write_all(format!("{payload}\n").as_bytes());
    let _ = stdin.rewind();
    let (Ok(o2), Ok(e2)) = (out.try_clone(), err.try_clone()) else { return Outcome::Failed("could not make temporary files".into()) };
    cmd.stdin(Stdio::from(stdin)).stdout(Stdio::from(o2)).stderr(Stdio::from(e2));
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Outcome::Failed(format!("could not run: {e}")),
    };
    let deadline = Instant::now() + Duration::from_secs_f64(h.timeout_s);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Outcome::Failed(format!("timed out after {}s", h.timeout_s));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Outcome::Failed(e.to_string()),
        }
    };
    let read = |f: &mut std::fs::File| {
        let mut s = String::new();
        let _ = f.rewind();
        let _ = f.take(256 * 1024).read_to_string(&mut s);
        s.trim().to_string()
    };
    let (stdout, stderr) = (read(&mut out), read(&mut err));
    verdict(status.code().unwrap_or(-1), &stdout, &stderr)
}

/// Read a hook's exit code and output as Claude Code does.
pub fn verdict(code: i32, stdout: &str, stderr: &str) -> Outcome {
    let short = |s: &str| s.chars().take(2000).collect::<String>();
    if code == 2 {
        return Outcome::Block(if stderr.is_empty() { "blocked by a plugin hook".into() } else { short(stderr) });
    }
    if code != 0 {
        return Outcome::Failed(format!("exit {code}{}", if stderr.is_empty() { String::new() } else { format!(": {}", short(stderr)) }));
    }
    let Ok(v) = serde_json::from_str::<Value>(stdout) else { return Outcome::Ok };
    let reason = |keys: &[&str]| keys.iter().find_map(|k| v.pointer(k).and_then(Value::as_str)).map(short);
    if v.get("continue").and_then(Value::as_bool) == Some(false) {
        return Outcome::Block(reason(&["/stopReason", "/reason"]).unwrap_or_else(|| "stopped by a plugin hook".into()));
    }
    if v.get("decision").and_then(Value::as_str) == Some("block") {
        return Outcome::Block(reason(&["/reason"]).unwrap_or_else(|| "blocked by a plugin hook".into()));
    }
    match v.pointer("/hookSpecificOutput/permissionDecision").and_then(Value::as_str) {
        Some("deny") => Outcome::Block(reason(&["/hookSpecificOutput/permissionDecisionReason", "/reason"]).unwrap_or_else(|| "denied by a plugin hook".into())),
        Some("ask") => Outcome::Block(format!(
            "a plugin hook asked for the person's approval, which Leeway hooks cannot ask for{}",
            reason(&["/hookSpecificOutput/permissionDecisionReason"]).map(|r| format!(": {r}")).unwrap_or_default()
        )),
        _ => Outcome::Ok,
    }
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
        assert_eq!(verdict(0, "", ""), Outcome::Ok);
        assert_eq!(verdict(2, "", "no rm -rf"), Outcome::Block("no rm -rf".into()));
        assert!(matches!(verdict(1, "", "oops"), Outcome::Failed(_)));
        assert_eq!(
            verdict(0, r#"{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "nope"}}"#, ""),
            Outcome::Block("nope".into())
        );
        assert_eq!(verdict(0, r#"{"decision": "block", "reason": "why"}"#, ""), Outcome::Block("why".into()));
        assert!(matches!(verdict(0, r#"{"hookSpecificOutput": {"permissionDecision": "ask"}}"#, ""), Outcome::Block(_)));
        assert_eq!(verdict(0, r#"{"hookSpecificOutput": {"permissionDecision": "allow"}}"#, ""), Outcome::Ok);
        assert_eq!(verdict(0, "plain text", ""), Outcome::Ok);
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
            rules: vec![HookRule {
                event: "PreToolUse".into(),
                matcher: Some("Bash".into()),
                handler: Handler { command: "${CLAUDE_PLUGIN_ROOT}/check.sh".into(), args: None, command_windows: None, timeout_s: 10.0 },
            }],
            vars: Vars { root: tmp.path().into(), data: data.clone(), project: None },
        };
        let args = json!({"command": "rm -rf /"});
        let ev = ToolEvent { session: "s1", cwd: tmp.path(), tool: "bash", args: &args };
        assert_eq!(hooks.pre_tool(&ev), Some("no rm -rf".into()));
        let seen: Value = serde_json::from_str(&std::fs::read_to_string(data.join("seen.json")).unwrap()).unwrap();
        assert_eq!(seen["tool_name"], "Bash");
        assert_eq!(seen["tool_input"]["command"], "rm -rf /");
        assert_eq!(seen["hook_event_name"], "PreToolUse");
        let ok = json!({"command": "ls"});
        assert_eq!(hooks.pre_tool(&ToolEvent { session: "s1", cwd: tmp.path(), tool: "bash", args: &ok }), None);
        // Another tool is not matched.
        assert_eq!(hooks.pre_tool(&ToolEvent { session: "s1", cwd: tmp.path(), tool: "other", args: &args }), None);
        assert!(hooks.handles("pre_tool"));
        assert!(!hooks.handles("post_turn"));
    }
}
