//! Hooks in config.json, run through a whole session.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, Config};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

const KEYS: &[&str] = &[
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

fn agent(
    dir: &Path,
    cfg: Value,
    script: Vec<Result<leeway_core::Response, leeway_core::provider::ProviderError>>,
) -> Agent {
    std::env::set_var("LEEWAY_HOME", dir.join("home"));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[cfg]).unwrap();
    let session = Session::create(&dir.join("sessions"), &work, &cfg).unwrap();
    let mut reg = Registry::core(&cfg, &work);
    if let Some(h) = leeway_market::hooks::config_hooks(cfg.hooks.as_ref()) {
        reg.add_hook(Arc::new(h));
    }
    Agent::with_provider(cfg, session, reg, Box::new(ScriptedProvider::new(script))).unwrap()
}

fn group(matcher: Option<&str>, command: &str) -> Value {
    json!([{"matcher": matcher, "hooks": [{"type": "command", "command": command}]}])
}

#[test]
fn hooks_in_config_get_the_same_json() {
    let tmp = tempfile::tempdir().unwrap();
    let seen = tmp.path().join("seen.jsonl");
    let native = tmp.path().join("native.txt");
    let env = tmp.path().join("env.txt");
    let rec = format!("cat >> '{}'", seen.display());
    let mut hooks = serde_json::Map::new();
    for event in ["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "Stop", "SessionEnd"] {
        hooks.insert(event.into(), group(None, &rec));
    }
    hooks.insert(
        "PostToolUseFailure".into(),
        group(
            Some("Bash"),
            &format!("cat >/dev/null; printenv PLUGIN_ROOT >> '{0}' || echo none >> '{0}'", env.display()),
        ),
    );
    // Leeway's own keys still work beside them.
    hooks.insert("post_turn".into(), json!([format!("cat >/dev/null; echo turn >> '{}'", native.display())]));
    let mut a = agent(
        tmp.path(),
        json!({"hooks": hooks}),
        vec![
            call("c1", "bash", json!({"command": "echo hi"})),
            call("c2", "bash", json!({"command": "exit 3"})),
            reply("Done."),
        ],
    );
    a.run("say hi").unwrap();
    drop(a);

    let got: Vec<Value> =
        std::fs::read_to_string(&seen).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let events: Vec<&str> = got.iter().map(|g| g["hook_event_name"].as_str().unwrap()).collect();
    assert_eq!(
        events,
        ["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PreToolUse", "Stop", "SessionEnd"]
    );
    for g in &got {
        for k in KEYS {
            assert!(g.get(*k).is_some(), "{k} missing from {g}");
        }
        assert!(g["plugin_version"].is_null(), "config hooks have no plugin version");
        assert!(g["leeway_version"].is_string());
    }
    assert_eq!(got[1]["prompt"], "say hi");
    assert_eq!((got[2]["tool_name"].as_str(), got[2]["tool_use_id"].as_str()), (Some("Bash"), Some("c1")));
    assert_eq!(got[3]["tool_input"]["command"], "echo hi");
    assert!(got[3]["duration_ms"].is_u64());
    assert_eq!(got[6]["reason"], "other");
    assert_eq!(std::fs::read_to_string(&env).unwrap().trim(), "none", "no plugin folder for config hooks");
    assert_eq!(
        std::fs::read_to_string(&native).unwrap().lines().count(),
        3,
        "Leeway's own post_turn hook runs every turn"
    );
}

#[test]
fn a_config_pre_tool_hook_can_block() {
    let tmp = tempfile::tempdir().unwrap();
    let hooks =
        json!({"PreToolUse": group(Some("Bash"), "grep -q 'rm -rf' && { echo 'no rm -rf' >&2; exit 2; }; exit 0")});
    let mut a = agent(
        tmp.path(),
        json!({"hooks": hooks}),
        vec![call("c1", "bash", json!({"command": "rm -rf nothing"})), reply("Stopped.")],
    );
    a.run("clean up").unwrap();
    let transcript = std::fs::read_to_string(a.session.transcript_path()).unwrap();
    assert!(transcript.contains("no rm -rf"), "{transcript}");
}

#[test]
fn disable_all_hooks_turns_off_config_hooks_but_not_leeways_own() {
    let tmp = tempfile::tempdir().unwrap();
    let ran = tmp.path().join("ran.txt");
    let log = format!("echo ran >> '{}'", ran.display());
    let hooks = json!({
        "PreToolUse": group(Some("Bash"), "echo 'blocked' >&2; exit 2"),
        "post_turn": [log],
    });
    let mut a = agent(
        tmp.path(),
        json!({"hooks": hooks, "disable_all_hooks": true}),
        vec![call("c1", "bash", json!({"command": "echo through"})), reply("Done.")],
    );
    assert!(a.registry.hooks_off());
    assert!(a.registry.hooks().iter().all(|h| h.listing().is_empty()), "no hook the person set up is left");
    a.run("say hi").unwrap();
    let transcript = std::fs::read_to_string(a.session.transcript_path()).unwrap();
    assert!(!transcript.contains("blocked"), "{transcript}");
    assert!(transcript.contains("through"), "{transcript}");
    assert!(!ran.exists(), "config.json's own post_turn hook is off too");

    struct Own;
    impl leeway_core::hooks::Hook for Own {}
    let cfg = Config::layered(&[json!({"disable_all_hooks": true})]).unwrap();
    let mut reg = Registry::core(&cfg, tmp.path());
    reg.add_hook(Arc::new(Own));
    assert_eq!(reg.hooks().len(), 1, "a hook written in Rust is Leeway's own and still runs");
}

#[test]
fn only_leeways_own_keys_make_no_event_hooks() {
    assert!(leeway_market::hooks::config_hooks(Some(&json!({"pre_tool": ["./check.sh"], "post_turn": ["./n.sh"]})))
        .is_none());
    assert!(leeway_market::hooks::config_hooks(None).is_none());
    let h = leeway_market::hooks::config_hooks(Some(&json!({
        "pre_tool": ["./check.sh"],
        "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "./cc.sh"}]}],
        "TeammateIdle": [{"hooks": [{"type": "command", "command": "./n.sh"}]}]
    })))
    .unwrap();
    assert_eq!(h.rules.len(), 1, "TeammateIdle has no Leeway moment, and pre_tool is Leeway's own");
    assert_eq!(h.rules[0].handler.command, "./cc.sh");
    assert_eq!(h.version, None);
}
