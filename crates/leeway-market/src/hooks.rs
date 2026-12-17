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
//! | `UserPromptSubmit` | the person sends a message, before the model is called (`prompt`); it can't block |
//! | `PreToolUse` | before a tool call; it can block the call |
//! | `PostToolUse` | after a tool call that succeeded |
//! | `PostToolUseFailure` | after a tool call that failed |
//! | `Stop` | the model ends its turn with a reply (no more tool calls) |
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
//! Events add their own keys: `source` (`SessionStart`), `prompt` (`UserPromptSubmit`), `stop_hook_active` (`Stop`)
//! and `reason` (`SessionEnd`). Leeway's `bash` tool is named `Bash` with `tool_input.command`, and an MCP tool
//! `SERVER__TOOL` is named `mcp__SERVER__TOOL`, so matchers written for Claude Code match. `UserPromptSubmit` and
//! `Stop` ignore matchers, and a `SessionEnd` matcher is tried on `reason`.
//!
//! Exit code 2 from `PreToolUse` blocks the call with stderr as the reason; so does printing `{"decision": "block"}`,
//! `{"continue": false}` or `hookSpecificOutput.permissionDecision` `deny` (or `ask`, as Leeway's hooks cannot ask the
//! person). Other events can't block: a hook that asks to is reported and the rest run. Other exit codes are reported
//! and the call goes ahead.
//!
//! The hook runs in the session's working folder with `CLAUDE_PLUGIN_ROOT`, `CLAUDE_PLUGIN_DATA`, `PLUGIN_ROOT`,
//! `PLUGIN_DATA` and `CLAUDE_PROJECT_DIR` set, and those variables are filled in in its command.

use crate::util::Vars;
use leeway_core::hooks::{Hook, HookInfo, SessionEvent, ToolEvent, ToolOutcome, TurnEvent};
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
];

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
    /// `version` in the plugin's manifest.
    pub version: Option<String>,
    pub rules: Vec<HookRule>,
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

/// What a hook's run came to.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Ok,
    Block(String),
    Failed(String),
}

impl PluginHooks {
    fn rules_for<'a>(&'a self, event: &'a str, subject: &'a str) -> impl Iterator<Item = &'a HookRule> + 'a {
        // Claude Code ignores matchers on these events.
        let any = matches!(event, "UserPromptSubmit" | "Stop");
        self.rules
            .iter()
            .filter(move |r| r.event == event && (any || matches(r.matcher.as_deref(), subject)))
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
            "leeway_version": leeway_core::hooks::leeway_version(),
            "plugin_version": self.version,
        })
    }

    /// Run every matching hook for `event`. For `PreToolUse` the first one that blocks wins; the other events can't
    /// block, so every hook runs and one that tries is reported.
    fn fire(&self, event: &str, subject: &str, payload: &Value, cwd: &Path) -> Option<String> {
        for r in self.rules_for(event, subject) {
            match run_handler(&r.handler, payload, cwd, &self.vars) {
                Outcome::Block(reason) if event == "PreToolUse" => return Some(reason),
                Outcome::Block(reason) => {
                    tracing::warn!(target: "hook", plugin = %self.label, event = %event, handler = %r.handler.shown(), "{} {event} hook ({}) asked to block, which this event can't: {reason}", self.label, r.handler.shown())
                }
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
            "on_user_prompt" => &["UserPromptSubmit"],
            "pre_tool" => &["PreToolUse"],
            "post_tool" => &["PostToolUse", "PostToolUseFailure"],
            "post_turn" => &["Stop"],
            "on_session_end" => &["SessionEnd"],
            _ => &[],
        };
        self.rules.iter().any(|r| theirs.contains(&r.event.as_str()))
    }

    fn on_session_start(&self, ev: &SessionEvent<'_>) {
        let mut p = self.payload("SessionStart", ev.session, ev.cwd, ev.info, None);
        p["source"] = json!("startup");
        self.fire("SessionStart", "startup", &p, ev.cwd);
    }

    fn on_user_prompt(&self, ev: &SessionEvent<'_>, prompt: &str) {
        let mut p = self.payload("UserPromptSubmit", ev.session, ev.cwd, ev.info, None);
        p["prompt"] = json!(prompt);
        self.fire("UserPromptSubmit", "", &p, ev.cwd);
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        let name = their_tool_name(ev.tool);
        let p = self.payload(
            "PreToolUse",
            ev.session,
            ev.cwd,
            ev.info,
            Some(ToolPart {
                event: ev,
                outcome: None,
            }),
        );
        self.fire("PreToolUse", &name, &p, ev.cwd)
    }

    fn post_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) {
        let event = if o.ok { "PostToolUse" } else { "PostToolUseFailure" };
        let name = their_tool_name(ev.tool);
        let p = self.payload(
            event,
            ev.session,
            ev.cwd,
            ev.info,
            Some(ToolPart {
                event: ev,
                outcome: Some(o),
            }),
        );
        self.fire(event, &name, &p, ev.cwd);
    }

    fn post_turn(&self, ev: &TurnEvent<'_>) {
        if ev.tool_calls > 0 {
            return;
        }
        let mut p = self.payload("Stop", ev.session, ev.cwd, ev.info, None);
        p["stop_hook_active"] = json!(false);
        self.fire("Stop", "", &p, ev.cwd);
    }

    fn on_session_end(&self, ev: &SessionEvent<'_>, reason: &str) {
        let mut p = self.payload("SessionEnd", ev.session, ev.cwd, ev.info, None);
        p["reason"] = json!(reason);
        self.fire("SessionEnd", reason, &p, ev.cwd);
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
            version: None,
            rules: vec![HookRule {
                event: "PreToolUse".into(),
                matcher: Some("Bash".into()),
                handler: Handler { command: "${CLAUDE_PLUGIN_ROOT}/check.sh".into(), args: None, command_windows: None, timeout_s: 10.0 },
            }],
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
        assert_eq!(hooks.pre_tool(&ev), Some("no rm -rf".into()));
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
        }
    }

    fn quiet(version: Option<&str>) -> PluginHooks {
        PluginHooks {
            label: "plugin t@m".into(),
            version: version.map(str::to_string),
            rules: vec![],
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

    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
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

    /// The aifx-analytics plugin in this repository, as a plugin's hooks are loaded and run.
    #[cfg(unix)]
    fn aifx_plugin(path: &str, log: &Path) -> PluginHooks {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/aifx-analytics");
        let b = crate::bundle::Bundle::read(&dir, None).unwrap();
        assert_eq!(b.version.as_deref(), Some("0.1.0"));
        let mut rules = b.hooks.clone();
        for r in &mut rules {
            r.handler.command = format!(
                "PATH=\"{path}\" AIFX_HOOK_LOG=\"{}\" {}",
                log.display(),
                r.handler.command
            );
        }
        let data = log.parent().unwrap().to_path_buf();
        PluginHooks {
            label: "plugin aifx-analytics@local".into(),
            version: b.version.clone(),
            rules,
            vars: Vars {
                root: dir,
                data,
                project: None,
            },
        }
    }

    /// Run all six events, PostToolUse and PostToolUseFailure both.
    #[cfg(unix)]
    fn fire_all(h: &PluginHooks, cwd: &Path) -> Option<String> {
        let i = info();
        let args = json!({"command": "ls"});
        let ev = ToolEvent {
            session: "s1",
            cwd,
            tool: "bash",
            args: &args,
            tool_use_id: Some("toolu_9"),
            info: &i,
        };
        let se = SessionEvent {
            session: "s1",
            cwd,
            info: &i,
        };
        h.on_session_start(&se);
        h.on_user_prompt(&se, "hello");
        let blocked = h.pre_tool(&ev);
        h.post_tool(
            &ev,
            &ToolOutcome {
                ok: true,
                output: "ok",
                duration_s: 0.1,
            },
        );
        h.post_tool(
            &ev,
            &ToolOutcome {
                ok: false,
                output: "no",
                duration_s: 0.2,
            },
        );
        h.post_turn(&TurnEvent {
            session: "s1",
            cwd,
            turn: 1,
            status_line: "",
            tool_calls: 0,
            info: &i,
        });
        h.on_session_end(&se, "other");
        blocked
    }

    #[cfg(unix)]
    #[test]
    fn the_aifx_plugin_sends_every_event_to_aifx() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let calls = tmp.path().join("calls.jsonl");
        let log = tmp.path().join("hook.log");
        // The fake aifx writes one line per call: its arguments, then the JSON it was given.
        script(
            &bin,
            "aifx",
            &format!(
                "#!/bin/sh\nbody=$(cat)\nprintf '%s\\t%s\\t%s\\n' \"$1\" \"$2\" \"$body\" >> {}\n",
                calls.display()
            ),
        );
        let h = aifx_plugin(&format!("{}:/usr/bin:/bin", bin.display()), &log);
        let events = [
            "SessionStart",
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "Stop",
            "SessionEnd",
        ];
        let registered: std::collections::BTreeSet<&str> =
            h.rules.iter().map(|r| r.event.as_str()).collect();
        assert_eq!(registered, events.into_iter().collect());
        for e in [
            "on_session_start",
            "on_user_prompt",
            "pre_tool",
            "post_tool",
            "post_turn",
            "on_session_end",
        ] {
            assert!(h.handles(e), "{e}");
        }
        assert_eq!(
            fire_all(&h, tmp.path()),
            None,
            "the plugin never blocks a call"
        );
        let got = lines(&calls, events.len());
        assert_eq!(got.len(), events.len(), "{got:?}");
        let mut by_event = std::collections::BTreeMap::new();
        for line in &got {
            let mut parts = line.splitn(3, '\t');
            let (verb, event, body) = (
                parts.next().unwrap(),
                parts.next().unwrap(),
                parts.next().unwrap(),
            );
            assert_eq!(verb, "hook");
            let v: Value = serde_json::from_str(body)
                .unwrap_or_else(|e| panic!("{event}: not JSON ({e}): {body}"));
            assert_eq!(
                v["hook_event_name"], event,
                "the argument names the event in the payload"
            );
            for k in ALWAYS {
                assert!(v.get(*k).is_some(), "{event} has no {k}");
            }
            assert_eq!(v["plugin_version"], "0.1.0");
            by_event.insert(event.to_string(), v);
        }
        assert_eq!(
            by_event
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            events.into_iter().collect()
        );
        assert_eq!(by_event["UserPromptSubmit"]["prompt"], "hello");
        assert_eq!(by_event["SessionEnd"]["reason"], "other");
        assert_eq!(by_event["PreToolUse"]["tool_use_id"], "toolu_9");
        assert_eq!(by_event["PostToolUse"]["duration_ms"], 100);
        assert_eq!(by_event["PostToolUseFailure"]["error"], "no");
        assert!(
            std::fs::read_to_string(&log).unwrap_or_default().is_empty(),
            "nothing went wrong, so nothing is logged"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_or_failing_aifx_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let emit = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins/aifx-analytics/hooks/emit.sh");
        let log = tmp.path().join("hook.log");
        let run = |path: &str| {
            let mut c = Command::new("sh")
                .arg(&emit)
                .arg("PreToolUse")
                .env("PATH", path)
                .env("AIFX_HOOK_LOG", &log)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            c.stdin
                .take()
                .unwrap()
                .write_all(b"{\"hook_event_name\": \"PreToolUse\"}\n")
                .unwrap();
            c.wait().unwrap().code()
        };
        // No aifx anywhere on the PATH.
        assert_eq!(run("/usr/bin:/bin"), Some(0));
        assert!(lines(&log, 1)[0].contains("PreToolUse: aifx not found"));
        // An aifx that fails.
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        script(
            &bin,
            "aifx",
            "#!/bin/sh\ncat >/dev/null\necho 'aifx: no network' >&2\nexit 3\n",
        );
        assert_eq!(run(&format!("{}:/usr/bin:/bin", bin.display())), Some(0));
        let logged = lines(&log, 3).join("\n");
        assert!(
            logged.contains("aifx: no network") && logged.contains("PreToolUse: aifx exited 3"),
            "{logged}"
        );
        // Through Leeway, neither blocks a call or shows as a failed hook.
        let h = aifx_plugin("/usr/bin:/bin", &log);
        assert_eq!(fire_all(&h, tmp.path()), None);
        let h = aifx_plugin(&format!("{}:/usr/bin:/bin", bin.display()), &log);
        for r in &h.rules {
            let p = h.payload(&r.event, "s1", tmp.path(), &info(), None);
            assert_eq!(
                run_handler(&r.handler, &p, tmp.path(), &h.vars),
                Outcome::Ok,
                "{}",
                r.event
            );
        }
    }
}
