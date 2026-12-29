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
    assert_eq!(
        verdict("PreToolUse", 0, r#"{"decision": "block", "reason": "old"}"#, "").permission,
        Some(Permission::Deny)
    );
    let ask = r#"{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "ask", "updatedInput": {"command": "ls -la"}}}"#;
    let r = verdict("PreToolUse", 0, ask, "");
    assert_eq!((r.permission, r.permission_source.as_deref()), (Some(Permission::Ask), Some("[settings]")));
    assert_eq!(r.updated_input, Some(json!({"command": "ls -la"})));
    assert_eq!(
        verdict("UserPromptSubmit", 0, r#"{"decision": "block", "reason": "why"}"#, "").block.as_deref(),
        Some("why")
    );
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
    let h = Handler {
        command: "missing".into(),
        args: None,
        command_windows: None,
        timeout_s: Some(60.0),
        on_failure_block: true,
        ..Handler::default()
    };
    let m = Moment {
        event: "PreToolUse",
        subject: Some("Bash"),
        source: "config.json",
        ask_label: "[settings]",
        dir: None,
    };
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
fn a_pre_tool_hook_sees_its_input_and_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("check.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\ninput=$(cat)\necho \"$input\" > \"$PLUGIN_DATA/seen.json\"\ncase \"$input\" in *rm\\ -rf*) echo 'no rm -rf' >&2; exit 2;; esac\nexit 0\n",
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
            handler: Handler {
                command: "${PLUGIN_ROOT}/check.sh".into(),
                args: None,
                command_windows: None,
                timeout_s: Some(10.0),
                on_failure_block: false,
                ..Handler::default()
            },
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
    assert_eq!(hooks.pre_tool(&ev), Some("PreToolUse:Bash hook error: [${PLUGIN_ROOT}/check.sh]: no rm -rf".into()));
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
        mcp_tool: None,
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
        vars: Vars { root: std::env::temp_dir(), data: std::env::temp_dir(), project: None },
        ..PluginHooks::default()
    }
}

#[test]
fn permission_modes_take_the_hook_names() {
    assert_eq!(permission_mode(Some(Mode::Ask)), "default");
    assert_eq!(permission_mode(Some(Mode::Auto)), "acceptEdits");
    assert_eq!(permission_mode(Some(Mode::Bypass)), "bypassPermissions");
    assert_eq!(permission_mode(None), "bypassPermissions");
}

#[test]
fn explicit_mcp_identity_keeps_hooks_and_original_names() {
    let h = quiet(None);
    let cwd = Path::new("/w");
    let args = json!({});
    let mut info = info();
    info.mcp_tool = Some(leeway_core::tool::McpIdentity {
        server: "hook-test.server__with_punctuation".into(),
        tool: "write/file".into(),
    });
    // The original server includes a separator and punctuation, so splitting the normalized name is not enough.
    plugin_server("hook-test.server__with_punctuation", "hook-test-plugin");
    let name = "hook-test_server__with_punctuation__write_file";
    let canonical = their_tool_name_in(name, &info);
    assert_eq!(canonical, format!("mcp__plugin_hook-test-plugin_{name}"));
    assert!(matches(Some("mcp__.*"), &canonical));
    let ev = ToolEvent { session: "s1", cwd, tool: name, args: &args, tool_use_id: None, info: &info };
    let payload = h.payload("PreToolUse", "s1", cwd, &info, Some(ToolPart { event: &ev, outcome: None }));
    assert_eq!(payload["tool_name"], canonical);
    assert_eq!(payload["mcp_server"], "hook-test.server__with_punctuation");
    assert_eq!(payload["mcp_tool"], "write/file");
}

#[test]
fn every_payload_has_every_key() {
    let h = quiet(Some("1.2.3"));
    let cwd = Path::new("/w");
    let args = json!({"command": "ls"});
    let ev = ToolEvent { session: "s1", cwd, tool: "bash", args: &args, tool_use_id: Some("toolu_1"), info: &info() };
    let ok = ToolOutcome { ok: true, output: "a\n", duration_s: 0.25 };
    let bad = ToolOutcome { ok: false, output: "boom", duration_s: 1.5 };
    let payloads = [
        h.payload("SessionStart", "s1", cwd, &info(), None),
        h.payload("UserPromptSubmit", "s1", cwd, &info(), None),
        h.payload("PreToolUse", "s1", cwd, &info(), Some(ToolPart { event: &ev, outcome: None })),
        h.payload("PostToolUse", "s1", cwd, &info(), Some(ToolPart { event: &ev, outcome: Some(&ok) })),
        h.payload("PostToolUseFailure", "s1", cwd, &info(), Some(ToolPart { event: &ev, outcome: Some(&bad) })),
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
        for k in ["tool_name", "tool_input", "tool_use_id", "tool_response", "error", "duration_ms"] {
            assert!(p[k].is_null(), "{} {k}", p["hook_event_name"]);
        }
    }
    assert_eq!(
        (pre["tool_name"].as_str(), pre["tool_input"]["command"].as_str(), pre["tool_use_id"].as_str()),
        (Some("Bash"), Some("ls"), Some("toolu_1"))
    );
    assert!(pre["tool_response"].is_null() && pre["error"].is_null() && pre["duration_ms"].is_null());
    assert_eq!(post["tool_response"], json!({"output": "a\n", "success": true}));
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
    let odd = ToolOutcome { ok: true, output: "", duration_s: f64::NAN };
    let p = quiet(None).payload(
        "PostToolUse",
        "s1",
        Path::new("/w"),
        &HookInfo::NONE,
        Some(ToolPart { event: &ev, outcome: Some(&odd) }),
    );
    assert!(p["tool_use_id"].is_null() && p["duration_ms"].is_null());
}

/// Wait for `n` lines in `file`, written by programs a hook left running in the background.
#[cfg(unix)]
fn lines(file: &Path, n: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let got: Vec<String> = std::fs::read_to_string(file).unwrap_or_default().lines().map(str::to_string).collect();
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
    // A matcher on UserPromptSubmit is ignored; SessionEnd's matches the reason.
    let rule = |event: &str, cmd: &str| HookRule {
        event: event.into(),
        matcher: Some(if event == "SessionEnd" { "prompt_input_exit|other" } else { "not used" }.into()),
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
        vars: Vars { root: tmp.path().into(), data: tmp.path().into(), project: None },
        ..PluginHooks::default()
    };
    assert!(h.handles("on_user_prompt") && h.handles("on_session_end"));
    let ev = SessionEvent { session: "s9", cwd: tmp.path(), info: &info() };
    h.on_user_prompt(&ev, "fix the build");
    h.on_session_end(&ev, "prompt_input_exit");
    let got: Vec<Value> = lines(&seen, 2).iter().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(got.len(), 2, "a hook that tries to block doesn't stop the next one");
    assert_eq!(
        (got[0]["hook_event_name"].as_str(), got[0]["prompt"].as_str()),
        (Some("UserPromptSubmit"), Some("fix the build"))
    );
    assert_eq!(
        (got[1]["hook_event_name"].as_str(), got[1]["reason"].as_str()),
        (Some("SessionEnd"), Some("prompt_input_exit"))
    );
    for g in &got {
        assert_eq!(g["plugin_version"], "2.0.0");
    }
}
