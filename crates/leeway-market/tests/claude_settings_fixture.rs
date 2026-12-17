//! A `hooks` block as it sits in a Claude Code settings.json (analytics, tracing and notification commands, a `*`
//! matcher group, events that don't come up in this session, and events Leeway has no equivalent for), copied
//! unchanged into config.json and run through a session.
//! Its own test binary: it puts stand-in commands on PATH.

#![cfg(unix)]

use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, Config};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

/// A command named `name` in `bin` that reads its input and writes `name ARGS` to `log`.
fn stand_in(bin: &Path, name: &str, log: &Path) {
    let p = bin.join(name);
    std::fs::write(&p, format!("#!/bin/sh\ncat >/dev/null\necho \"{name} $*\" >> '{}'\n", log.display())).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_claude_code_settings_hooks_block_runs_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = tmp.path().join("ran.txt");
    for name in ["analytics-cli", "trace-export", "notify-send"] {
        stand_in(&bin, name, &log);
    }
    std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));

    let settings: Value = serde_json::from_str(include_str!("fixtures/claude-settings-hooks.json")).unwrap();
    let cfg = Config::layered(&[json!({"hooks": settings["hooks"], "status_line": false})]).unwrap();
    let hooks = leeway_market::hooks::config_hooks(cfg.hooks.as_ref()).unwrap();
    let not_run: Vec<(String, String)> = leeway_core::hooks::Hook::listing(&hooks)
        .into_iter()
        .filter_map(|l| l.not_run.map(|why| (l.event, why)))
        .collect();
    assert_eq!(
        not_run.iter().map(|(e, _)| e.as_str()).collect::<Vec<_>>(),
        ["PostToolBatch", "TeammateIdle"],
        "{not_run:?}"
    );
    assert!(not_run.iter().all(|(_, why)| why.starts_with("no equivalent: ")), "{not_run:?}");

    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut reg = Registry::core(&cfg, &work);
    reg.add_hook(Arc::new(hooks));
    let script = vec![call("c1", "bash", json!({"command": "echo hi"})), call("c2", "bash", json!({"command": "exit 4"})), reply("Done.")];
    let mut a = Agent::with_provider(cfg, session, reg, Box::new(ScriptedProvider::new(script))).unwrap();
    let (status, _) = a.submit("look around", vec![]).unwrap();
    assert!(status.ok());
    let hooks_log = a.session.hooks_log_path();
    drop(a);

    let all: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(str::to_string).collect();
    // The span export runs in the background (`async`), so it may log at any point after its tool call.
    let at = all.iter().position(|l| l == "trace-export span").expect("the async hook ran");
    assert!(at > 2, "{all:?}");
    let ran: Vec<&String> = all.iter().filter(|l| *l != "trace-export span").collect();
    assert_eq!(
        ran,
        [
            "analytics-cli event session-start",
            "analytics-cli event prompt",
            "analytics-cli event tool-start",
            "analytics-cli event tool-end",
            "analytics-cli event tool-start",
            "analytics-cli event tool-error",
            "analytics-cli event stop",
            "notify-send Claude needs your input",
            "analytics-cli event session-end",
        ]
    );
    let rows: Vec<Value> = std::fs::read_to_string(hooks_log)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["kind"] == "run")
        .collect();
    assert_eq!(rows.len(), all.len());
    assert!(rows.iter().all(|r| r["outcome"] == "ok" && r["exit_code"] == 0), "{rows:?}");
}
