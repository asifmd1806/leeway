//! What hooks in config.json can decide, through a whole session: blocking, permissions, changed
//! input, context for the model, keeping the agent going, ending the turn, and how each run is logged.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_core::agent::Event;
use leeway_core::permission::{Gate, Mode};
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, Config, RunStatus};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct TestGate {
    mode: Mode,
    allow: bool,
    asked: Mutex<Vec<Option<String>>>,
}

impl Gate for TestGate {
    fn mode(&self) -> Mode {
        self.mode
    }
    fn ask(&self, _tool: &str, _args: &Value, reason: Option<&str>) -> Option<String> {
        self.asked.lock().unwrap().push(reason.map(str::to_string));
        (!self.allow).then(|| "the person declined".into())
    }
}

type Said = Arc<Mutex<Vec<(String, Vec<String>)>>>;
type Script = Vec<Result<leeway_core::Response, leeway_core::provider::ProviderError>>;

struct Run {
    agent: Agent,
    model: ScriptedProvider,
    work: PathBuf,
    events: Said,
}

impl Run {
    /// Everything the model was sent in its last call, as text.
    fn last_request(&self) -> String {
        format!("{:?}", self.model.requests().last().cloned().unwrap_or_default())
    }

    /// What hooks said for the person, by event.
    fn messages(&self) -> Vec<String> {
        self.events.lock().unwrap().iter().flat_map(|(_, m)| m.clone()).collect()
    }

    /// The rows of log/hooks.jsonl for each hook command run.
    fn log(&self) -> Vec<Value> {
        std::fs::read_to_string(self.agent.session.hooks_log_path())
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["kind"] == "run")
            .collect()
    }
}

fn session(dir: &Path, hooks: Value, gate: Option<Arc<TestGate>>, script: Script) -> Run {
    std::env::set_var("LEEWAY_HOME", dir.join("home"));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({"hooks": hooks, "status_line": false})]).unwrap();
    let session = Session::create(&dir.join("sessions"), &work, &cfg).unwrap();
    let mut reg = Registry::core(&cfg, &work);
    if let Some(h) = leeway_market::hooks::config_hooks(cfg.hooks.as_ref()) {
        reg.add_hook(Arc::new(h));
    }
    if let Some(g) = gate {
        reg.set_gate(g);
    }
    let model = ScriptedProvider::new(script);
    let mut agent = Agent::with_provider(cfg, session, reg, Box::new(model.clone())).unwrap();
    let events: Said = Default::default();
    let seen = events.clone();
    agent.set_observer(move |ev| {
        if let Event::Hook { event, messages, .. } = ev {
            seen.lock().unwrap().push((event.clone(), messages.clone()));
        }
    });
    Run { agent, model, work, events }
}

/// A hook script in `dir` that runs `body` (stdin holds the event's JSON); returns its path.
fn script(dir: &Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

fn on(event: &str, matcher: Option<&str>, commands: &[&str]) -> (String, Value) {
    let hooks: Vec<Value> = commands.iter().map(|c| json!({"type": "command", "command": c})).collect();
    (event.to_string(), json!([{"matcher": matcher, "hooks": hooks}]))
}

fn hooks(list: Vec<(String, Value)>) -> Value {
    Value::Object(list.into_iter().collect())
}

fn gate(mode: Mode, allow: bool) -> Arc<TestGate> {
    Arc::new(TestGate { mode, allow, asked: Default::default() })
}

fn decision(dir: &Path, name: &str, d: &str, reason: &str) -> String {
    let out = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": d, "permissionDecisionReason": reason}});
    script(dir, name, &format!("cat >/dev/null\necho '{out}'"))
}

#[test]
fn deny_blocks_the_call_even_in_bypass() {
    let tmp = tempfile::tempdir().unwrap();
    let deny = decision(tmp.path(), "deny.sh", "deny", "no writes here");
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PreToolUse", Some("Bash"), &[&deny])]),
        Some(gate(Mode::Bypass, true)),
        vec![call("c1", "bash", json!({"command": "touch made"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(!r.work.join("made").exists());
    assert!(r.last_request().contains("no writes here"), "{}", r.last_request());
}

#[test]
fn allow_skips_the_approval_step() {
    let tmp = tempfile::tempdir().unwrap();
    let allow = decision(tmp.path(), "allow.sh", "allow", "fine");
    let g = gate(Mode::Ask, false);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PreToolUse", Some("Bash"), &[&allow])]),
        Some(g.clone()),
        vec![call("c1", "bash", json!({"command": "rm -f nothing-here"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(g.asked.lock().unwrap().is_empty(), "the person isn't asked");
    assert!(!r.last_request().contains("not run"), "{}", r.last_request());
}

#[test]
fn ask_puts_the_call_to_the_person_with_the_hooks_source() {
    let tmp = tempfile::tempdir().unwrap();
    let ask = decision(tmp.path(), "ask.sh", "ask", "check this one");
    let g = gate(Mode::Bypass, false);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PreToolUse", Some("Bash"), &[&ask])]),
        Some(g.clone()),
        vec![call("c1", "bash", json!({"command": "touch made"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert_eq!(*g.asked.lock().unwrap(), vec![Some("[settings] check this one".to_string())]);
    assert!(!r.work.join("made").exists());
}

#[test]
fn deny_wins_over_ask_and_ask_over_allow() {
    let tmp = tempfile::tempdir().unwrap();
    let allow = decision(tmp.path(), "allow.sh", "allow", "fine");
    let ask = decision(tmp.path(), "ask.sh", "ask", "check");
    let deny = decision(tmp.path(), "deny.sh", "deny", "never");
    let g = gate(Mode::Ask, true);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PreToolUse", Some("*"), &[&allow, &ask])]),
        Some(g.clone()),
        vec![call("c1", "bash", json!({"command": "touch one"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert_eq!(g.asked.lock().unwrap().len(), 1, "ask beats allow");
    assert!(r.work.join("one").exists(), "the person allowed it");

    let tmp = tempfile::tempdir().unwrap();
    let g = gate(Mode::Ask, true);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PreToolUse", Some("*"), &[&allow, &ask, &deny])]),
        Some(g.clone()),
        vec![call("c1", "bash", json!({"command": "touch two"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(g.asked.lock().unwrap().is_empty(), "deny beats ask");
    assert!(!r.work.join("two").exists());
}

#[test]
fn updated_input_replaces_the_arguments_and_context_reaches_the_model() {
    let tmp = tempfile::tempdir().unwrap();
    let out = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow",
                    "updatedInput": {"command": "echo changed > changed.txt"}, "additionalContext": "the hook changed it"}});
    let h = script(tmp.path(), "rewrite.sh", &format!("cat >/dev/null\necho '{out}'"));
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PreToolUse", Some("Bash"), &[&h])]),
        None,
        vec![call("c1", "bash", json!({"command": "echo original > original.txt"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(r.work.join("changed.txt").exists());
    assert!(!r.work.join("original.txt").exists());
    assert!(r.last_request().contains("the hook changed it"));
}

#[test]
fn a_prompt_hook_can_drop_the_message_before_the_model_sees_it() {
    let tmp = tempfile::tempdir().unwrap();
    let h = script(tmp.path(), "guard.sh", "grep -q secret && { echo 'no secrets in prompts' >&2; exit 2; }; exit 0");
    let mut r = session(tmp.path(), hooks(vec![on("UserPromptSubmit", None, &[&h])]), None, vec![reply("never")]);
    let (status, why) = r.agent.run("here is my secret").unwrap();
    assert_eq!(status, RunStatus::StoppedByHook);
    assert!(why.contains("no secrets in prompts"), "{why}");
    assert!(r.model.requests().is_empty(), "the model wasn't called");
    assert!(r.messages().iter().any(|m| m.contains("no secrets in prompts")));
    let transcript = std::fs::read_to_string(r.agent.session.transcript_path()).unwrap_or_default();
    assert!(!transcript.contains("here is my secret"));
}

#[test]
fn a_prompt_hook_blocks_with_json_and_adds_context_with_plain_stdout() {
    let tmp = tempfile::tempdir().unwrap();
    let block =
        script(tmp.path(), "block.sh", "cat >/dev/null\necho '{\"decision\": \"block\", \"reason\": \"not today\"}'");
    let mut r = session(tmp.path(), hooks(vec![on("UserPromptSubmit", None, &[&block])]), None, vec![reply("never")]);
    let (status, why) = r.agent.run("hello").unwrap();
    assert_eq!((status, why.contains("not today")), (RunStatus::StoppedByHook, true));

    let tmp = tempfile::tempdir().unwrap();
    let ctx = script(tmp.path(), "ctx.sh", "cat >/dev/null\necho 'The build is red on main.'");
    let mut r = session(tmp.path(), hooks(vec![on("UserPromptSubmit", None, &[&ctx])]), None, vec![reply("ok")]);
    r.agent.run("hello").unwrap();
    assert!(r.last_request().contains("The build is red on main."));
}

#[test]
fn session_start_context_and_env_file_reach_later_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let h = script(tmp.path(), "start.sh", "cat >/dev/null\necho 'export HOOK_TEST_VALUE=from-hook' >> \"$LEEWAY_ENV_FILE\"\necho 'Use the staging database.'");
    let mut r = session(
        tmp.path(),
        hooks(vec![on("SessionStart", None, &[&h])]),
        None,
        vec![call("c1", "bash", json!({"command": "echo \"$HOOK_TEST_VALUE\" > seen.txt"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(r.last_request().contains("Use the staging database."));
    assert_eq!(std::fs::read_to_string(r.work.join("seen.txt")).unwrap().trim(), "from-hook");
}

#[test]
fn post_tool_feedback_goes_to_the_model_with_the_result() {
    let tmp = tempfile::tempdir().unwrap();
    let lint = script(tmp.path(), "lint.sh", "cat >/dev/null\necho 'line 3 is too long' >&2\nexit 2");
    let fail = script(
        tmp.path(),
        "fail.sh",
        "cat >/dev/null\necho '{\"decision\": \"block\", \"reason\": \"try --verbose\"}'",
    );
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PostToolUse", Some("Bash"), &[&lint]), on("PostToolUseFailure", Some("Bash"), &[&fail])]),
        None,
        vec![
            call("c1", "bash", json!({"command": "echo hi"})),
            call("c2", "bash", json!({"command": "exit 3"})),
            reply("ok"),
        ],
    );
    r.agent.run("go").unwrap();
    let sent = r.last_request();
    assert!(sent.contains("PostToolUse hook feedback") && sent.contains("line 3 is too long"), "{sent}");
    assert!(sent.contains("PostToolUseFailure hook feedback") && sent.contains("try --verbose"), "{sent}");
}

#[test]
fn a_stop_hook_keeps_the_agent_going_once() {
    let tmp = tempfile::tempdir().unwrap();
    let seen = tmp.path().join("stop.jsonl");
    let h = script(
        tmp.path(),
        "stop.sh",
        &format!(
            "input=$(cat)\necho \"$input\" >> '{}'\necho \"$input\" | grep -q '\"stop_hook_active\":true' && exit 0\necho 'run the tests first' >&2\nexit 2",
            seen.display()
        ),
    );
    let mut r = session(tmp.path(), hooks(vec![on("Stop", None, &[&h])]), None, vec![reply("first"), reply("second")]);
    let (status, _) = r.agent.run("go").unwrap();
    assert!(status.ok());
    assert_eq!(r.model.requests().len(), 2);
    assert!(r.last_request().contains("run the tests first"));
    let got: Vec<Value> =
        std::fs::read_to_string(&seen).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(got.len(), 2);
    assert_eq!(
        (got[0]["stop_hook_active"].clone(), got[0]["last_assistant_message"].clone()),
        (json!(false), json!("first"))
    );
    assert_eq!(
        (got[1]["stop_hook_active"].clone(), got[1]["last_assistant_message"].clone()),
        (json!(true), json!("second"))
    );
}

#[test]
fn stop_hooks_keep_the_agent_going_at_most_eight_times() {
    let tmp = tempfile::tempdir().unwrap();
    let h = script(tmp.path(), "never.sh", "cat >/dev/null\necho 'keep going' >&2\nexit 2");
    let script: Vec<_> = (0..12).map(|i| reply(&format!("reply {i}"))).collect();
    let mut r = session(tmp.path(), hooks(vec![on("Stop", None, &[&h])]), None, script);
    r.agent.run("go").unwrap();
    assert_eq!(r.model.requests().len(), 1 + leeway_core::agent::STOP_CONTINUATIONS_MAX as usize);
    assert!(r.messages().iter().any(|m| m.contains("8 times in a row")));
}

#[test]
fn continue_false_ends_the_turn_with_the_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let h = script(
        tmp.path(),
        "enough.sh",
        "cat >/dev/null\necho '{\"continue\": false, \"stopReason\": \"Build budget used up\"}'",
    );
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PostToolUse", Some("Bash"), &[&h])]),
        None,
        vec![
            call("c1", "bash", json!({"command": "echo one"})),
            call("c2", "bash", json!({"command": "touch two"})),
            reply("ok"),
        ],
    );
    let (status, _) = r.agent.run("go").unwrap();
    assert_eq!(status, RunStatus::StoppedByHook);
    assert_eq!(r.model.requests().len(), 1, "no model call after the hook ended the turn");
    assert!(!r.work.join("two").exists());
    assert!(r.messages().iter().any(|m| m.contains("Build budget used up")));
}

#[test]
fn a_failing_hook_is_reported_and_the_call_goes_ahead() {
    let tmp = tempfile::tempdir().unwrap();
    let h = script(tmp.path(), "broken.sh", "cat >/dev/null\necho 'config missing' >&2\nexit 1");
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PreToolUse", Some("Bash"), &[&h])]),
        None,
        vec![call("c1", "bash", json!({"command": "touch made"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(r.work.join("made").exists());
    assert!(
        r.messages().iter().any(|m| m.starts_with("PreToolUse:Bash hook failed") && m.contains("config missing")),
        "{:?}",
        r.messages()
    );
    let log = r.log();
    let row = log.iter().find(|v| v["event"] == "PreToolUse").unwrap();
    assert_eq!(
        (row["outcome"].as_str(), row["exit_code"].as_i64(), row["source"].as_str()),
        (Some("failed"), Some(1), Some("config.json"))
    );
    assert_eq!(row["matcher"], "Bash");
    assert!(row["duration_ms"].is_u64());
    assert!(row["stderr"].as_str().unwrap().contains("config missing"));
}

#[test]
fn on_failure_block_blocks_when_the_hook_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let h = script(tmp.path(), "broken.sh", "cat >/dev/null\nexit 1");
    let mut r = session(
        tmp.path(),
        json!({"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": h, "onFailure": "block"}]}]}),
        None,
        vec![call("c1", "bash", json!({"command": "touch made"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(!r.work.join("made").exists());
    assert!(r.last_request().contains("blocking because onFailure is"), "{}", r.last_request());
}

#[test]
fn system_messages_are_shown_and_every_run_is_logged() {
    let tmp = tempfile::tempdir().unwrap();
    let h = script(tmp.path(), "note.sh", "cat >/dev/null\necho '{\"systemMessage\": \"Formatter ran\"}'");
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PostToolUse", Some("*"), &[&h]), on("Stop", None, &[&h])]),
        None,
        vec![call("c1", "bash", json!({"command": "echo hi"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert_eq!(r.messages().iter().filter(|m| *m == "Formatter ran").count(), 2);
    let events: Vec<String> = r
        .log()
        .iter()
        .map(|v| format!("{}:{}", v["event"].as_str().unwrap(), v["outcome"].as_str().unwrap()))
        .collect();
    assert_eq!(events, ["PostToolUse:ok", "Stop:ok"]);
}
