//! How hooks run: at the same time, once per handler, within their timeouts, in the background
//! (`async`, `asyncRewake`), only when their `if` rule fits, in the `shell` they name, and with a `statusMessage`
//! while they run. Each hook is a small shell script that logs a line or prints its answer.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_core::agent::Event;
use leeway_core::hooks::{Hook, HookListing};
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, Config};
use leeway_market::hooks::{
    canonical_model, config_hooks, fits_if, hook_rules, matches_on, plugin_server, session_end_limit, their_tool_name,
    PluginHooks,
};
use leeway_market::util::Vars;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Script = Vec<Result<leeway_core::Response, leeway_core::provider::ProviderError>>;

struct Run {
    agent: Agent,
    model: ScriptedProvider,
    dir: PathBuf,
    statuses: Arc<Mutex<Vec<Option<String>>>>,
}

impl Run {
    fn last_request(&self) -> String {
        format!("{:?}", self.model.requests().last().cloned().unwrap_or_default())
    }

    /// The lines hook scripts wrote to `log`.
    fn logged(&self) -> Vec<String> {
        logged(&self.dir)
    }
}

fn logged(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("log")).unwrap_or_default().lines().map(str::to_string).collect()
}

/// The rows of log/hooks.jsonl for each hook command run, read after the agent is gone.
fn runs(hooks_log: &Path) -> Vec<Value> {
    std::fs::read_to_string(hooks_log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["kind"] == "run")
        .collect()
}

/// A session whose config is the `layers` (each a `hooks` block, with `extra` settings first), plus `more` hooks.
fn session(dir: &Path, extra: Value, layers: &[Value], more: Vec<PluginHooks>, script: Script) -> Run {
    std::env::set_var("LEEWAY_HOME", dir.join("home"));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let mut all = vec![{
        let mut base = json!({"status_line": false});
        base.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap_or_default());
        base
    }];
    all.extend(layers.iter().map(|h| json!({"hooks": h})));
    let cfg = Config::layered(&all).unwrap();
    let session = Session::create(&dir.join("sessions"), &work, &cfg).unwrap();
    let mut reg = Registry::core(&cfg, &work);
    if let Some(h) = config_hooks(cfg.hooks.as_ref()) {
        reg.add_hook(Arc::new(h));
    }
    for h in more {
        reg.add_hook(Arc::new(h));
    }
    let model = ScriptedProvider::new(script);
    let mut agent = Agent::with_provider(cfg, session, reg, Box::new(model.clone())).unwrap();
    let statuses: Arc<Mutex<Vec<Option<String>>>> = Default::default();
    let seen = statuses.clone();
    agent.set_observer(move |ev| {
        if let Event::HookStatus { text } = ev {
            seen.lock().unwrap().push(text.clone());
        }
    });
    Run { agent, model, dir: dir.to_path_buf(), statuses }
}

/// A hook script in `dir` that runs `body`; returns its path.
fn script(dir: &Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

/// A hook that reads its input and logs `line`.
fn logs(dir: &Path, name: &str, line: &str) -> String {
    script(dir, name, &format!("cat >/dev/null\necho '{line}' >> '{}'", dir.join("log").display()))
}

fn on(event: &str, matcher: Option<&str>, handlers: Vec<Value>) -> Value {
    json!({event: [{"matcher": matcher, "hooks": handlers}]})
}

fn cmd(command: &str) -> Value {
    json!({"type": "command", "command": command})
}

fn with(command: &str, fields: Value) -> Value {
    let mut h = cmd(command);
    h.as_object_mut().unwrap().extend(fields.as_object().cloned().unwrap());
    h
}

/// A plugin's hooks, read from a hooks.json `hooks` block.
fn plugin(dir: &Path, name: &str, hooks: Value) -> PluginHooks {
    let (rules, _) = hook_rules(&hooks);
    PluginHooks {
        label: format!("plugin {name}@market"),
        rules,
        vars: Vars { root: dir.to_path_buf(), data: dir.to_path_buf(), project: None },
        ..PluginHooks::default()
    }
}

fn listing(hooks: Value) -> Vec<HookListing> {
    config_hooks(Some(&hooks)).unwrap().listing()
}

#[test]
fn the_hooks_for_one_event_run_at_the_same_time() {
    let tmp = tempfile::tempdir().unwrap();
    let slow = |n: &str| {
        script(tmp.path(), n, &format!("cat >/dev/null; sleep 1; echo {n} >> '{}'", tmp.path().join("log").display()))
    };
    let (a, b) = (slow("a"), slow("b"));
    let hooks = on("Stop", None, vec![cmd(&a), cmd(&b)]);
    let mut r = session(tmp.path(), json!({}), &[hooks], vec![], vec![reply("Done.")]);
    let start = Instant::now();
    r.agent.submit("hi", vec![]).unwrap();
    assert!(start.elapsed() < Duration::from_millis(1800), "took {:?}", start.elapsed());
    let mut ran = r.logged();
    ran.sort();
    assert_eq!(ran, ["a", "b"]);
}

#[test]
fn the_same_handler_in_two_config_files_runs_once_but_a_plugins_copy_runs_too() {
    let tmp = tempfile::tempdir().unwrap();
    let shared = logs(tmp.path(), "shared.sh", "ran");
    let home = on("Stop", None, vec![cmd(&shared)]);
    let project = on("Stop", None, vec![cmd(&shared)]);
    let own = plugin(tmp.path(), "guard", on("Stop", None, vec![cmd(&shared)]));
    let mut r = session(tmp.path(), json!({}), &[home, project], vec![own], vec![reply("Done.")]);
    r.agent.submit("hi", vec![]).unwrap();
    assert_eq!(r.logged(), ["ran", "ran"], "once for config.json, once for the plugin");
}

#[test]
fn hooks_from_both_config_files_run() {
    let tmp = tempfile::tempdir().unwrap();
    let home = on("Stop", None, vec![cmd(&logs(tmp.path(), "home.sh", "home"))]);
    let project = on("Stop", None, vec![cmd(&logs(tmp.path(), "project.sh", "project"))]);
    let mut r = session(tmp.path(), json!({}), &[home, project], vec![], vec![reply("Done.")]);
    r.agent.submit("hi", vec![]).unwrap();
    let mut ran = r.logged();
    ran.sort();
    assert_eq!(ran, ["home", "project"]);
}

#[test]
fn each_event_has_its_default_timeout() {
    let all =
        ["PreToolUse", "Stop", "UserPromptSubmit", "Interrupt", "PreModelSwitch", "PostModelSwitch", "SessionEnd"];
    let mut hooks = serde_json::Map::new();
    for e in all {
        hooks.insert(e.into(), json!([{"hooks": [cmd("./h.sh")]}]));
    }
    hooks.insert("Notification".into(), json!([{"hooks": [with("./own.sh", json!({"timeout": 5}))]}]));
    let shown: Vec<(String, f64)> = listing(Value::Object(hooks)).into_iter().map(|l| (l.event, l.timeout_s)).collect();
    for (event, want) in [
        ("PreToolUse", 600.0),
        ("Stop", 600.0),
        ("UserPromptSubmit", 30.0),
        ("Interrupt", 30.0),
        ("PreModelSwitch", 30.0),
        ("PostModelSwitch", 30.0),
        ("Notification", 5.0),
    ] {
        assert!(shown.contains(&(event.to_string(), want)), "{event}: {shown:?}");
    }
    // SessionEnd hooks share 1.5 s unless the env var says otherwise; another test may set it, so only the shape.
    assert!(shown.iter().any(|(e, t)| e == "SessionEnd" && *t > 0.0 && *t <= 60.0));
}

#[test]
fn session_end_hooks_share_a_short_budget() {
    // No timeouts: 1.5 s each.
    assert_eq!(session_end_limit(None, None, None), 1.5);
    // A config.json hook's own timeout raises the budget, up to 60 s; hooks without one keep 1.5 s.
    assert_eq!(session_end_limit(Some(10.0), Some(10.0), None), 10.0);
    assert_eq!(session_end_limit(None, Some(10.0), None), 1.5);
    assert_eq!(session_end_limit(Some(90.0), Some(90.0), None), 60.0);
    // A plugin's timeout doesn't raise it.
    assert_eq!(session_end_limit(Some(10.0), None, None), 1.5);
    // LEEWAY_SESSIONEND_HOOKS_TIMEOUT_MS sets the budget and the default.
    assert_eq!(session_end_limit(None, None, Some(5.0)), 5.0);
    assert_eq!(session_end_limit(Some(10.0), Some(10.0), Some(5.0)), 5.0);

    let tmp = tempfile::tempdir().unwrap();
    let slow = script(
        tmp.path(),
        "slow.sh",
        &format!("cat >/dev/null; sleep 5; echo late >> '{}'", tmp.path().join("log").display()),
    );
    let mut r =
        session(tmp.path(), json!({}), &[on("SessionEnd", None, vec![cmd(&slow)])], vec![], vec![reply("Done.")]);
    r.agent.submit("hi", vec![]).unwrap();
    let hooks_log = r.agent.session.hooks_log_path();
    let start = Instant::now();
    drop(r.agent);
    assert!(start.elapsed() < Duration::from_secs(4), "took {:?}", start.elapsed());
    let rows = runs(&hooks_log);
    assert!(rows.iter().any(|v| v["event"] == "SessionEnd" && v["outcome"] == "timeout"), "{rows:?}");
    assert!(logged(tmp.path()).is_empty());
}

#[test]
fn a_hook_that_times_out_lets_the_action_go_ahead() {
    let tmp = tempfile::tempdir().unwrap();
    let slow =
        script(tmp.path(), "slow.sh", "cat >/dev/null; sleep 5; echo '{\"decision\":\"block\",\"reason\":\"no\"}'");
    let hooks = on("PreToolUse", Some("Bash"), vec![with(&slow, json!({"timeout": 0.3}))]);
    let mut r = session(
        tmp.path(),
        json!({}),
        &[hooks],
        vec![],
        vec![call("c1", "bash", json!({"command": "echo ran-it"})), reply("Done.")],
    );
    r.agent.submit("go", vec![]).unwrap();
    assert!(r.last_request().contains("ran-it"), "{}", r.last_request());
}

#[test]
fn an_async_hook_does_not_hold_the_turn_and_its_context_comes_next_call() {
    let tmp = tempfile::tempdir().unwrap();
    let answer =
        json!({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "The tests passed."}});
    let bg = script(tmp.path(), "bg.sh", &format!("cat >/dev/null; sleep 0.3; echo 'starting'; echo '{answer}'"));
    let hooks = on("PostToolUse", Some("Bash"), vec![with(&bg, json!({"async": true}))]);
    let script = vec![
        call("c1", "bash", json!({"command": "true"})),
        call("c2", "bash", json!({"command": "sleep 1"})),
        reply("Done."),
    ];
    let mut r = session(tmp.path(), json!({}), &[hooks], vec![], script);
    r.agent.submit("go", vec![]).unwrap();
    let calls = r.model.requests();
    assert_eq!(calls.len(), 3);
    let second = format!("{:?}", calls[1]);
    assert!(!second.contains("The tests passed."), "the hook was still running: {second}");
    let third = format!("{:?}", calls[2]);
    assert!(third.contains("PostToolUse hook additional context:\\nThe tests passed."), "{third}");
}

#[test]
fn an_async_rewake_hook_that_exits_2_tells_the_model() {
    let tmp = tempfile::tempdir().unwrap();
    let bg = script(tmp.path(), "bg.sh", "cat >/dev/null; echo 'lint found 3 errors' >&2; exit 2");
    let hooks = on("PostToolUse", Some("Bash"), vec![with(&bg, json!({"asyncRewake": true}))]);
    let script = vec![
        call("c1", "bash", json!({"command": "true"})),
        call("c2", "bash", json!({"command": "sleep 0.5"})),
        reply("Done."),
    ];
    let mut r = session(tmp.path(), json!({}), &[hooks], vec![], script);
    r.agent.submit("go", vec![]).unwrap();
    assert!(
        r.last_request().contains("running in the background exited with code 2:\\nlint found 3 errors"),
        "{}",
        r.last_request()
    );
}

#[test]
fn an_async_rewake_hook_keeps_its_timeout() {
    let tmp = tempfile::tempdir().unwrap();
    let bg = script(tmp.path(), "bg.sh", "cat >/dev/null; sleep 5; exit 2");
    let hooks = on("PostToolUse", Some("Bash"), vec![with(&bg, json!({"asyncRewake": true, "timeout": 0.3}))]);
    let script = vec![
        call("c1", "bash", json!({"command": "true"})),
        call("c2", "bash", json!({"command": "sleep 1"})),
        reply("Done."),
    ];
    let mut r = session(tmp.path(), json!({}), &[hooks], vec![], script);
    r.agent.submit("go", vec![]).unwrap();
    let hooks_log = r.agent.session.hooks_log_path();
    drop(r.agent);
    let rows = runs(&hooks_log);
    assert!(rows.iter().any(|v| v["outcome"] == "timeout" && v["background"] == true), "{rows:?}");
}

#[test]
fn background_hooks_still_running_stop_when_the_session_ends() {
    let tmp = tempfile::tempdir().unwrap();
    let bg = script(
        tmp.path(),
        "bg.sh",
        &format!("cat >/dev/null; sleep 30; echo late >> '{}'", tmp.path().join("log").display()),
    );
    let hooks = on("UserPromptSubmit", None, vec![with(&bg, json!({"async": true}))]);
    let mut r = session(tmp.path(), json!({}), &[hooks], vec![], vec![reply("Done.")]);
    r.agent.submit("go", vec![]).unwrap();
    let hooks_log = r.agent.session.hooks_log_path();
    let start = Instant::now();
    drop(r.agent);
    assert!(start.elapsed() < Duration::from_secs(4), "took {:?}", start.elapsed());
    let rows = runs(&hooks_log);
    assert!(rows.iter().any(|v| v["event"] == "UserPromptSubmit" && v["outcome"] == "cancelled"), "{rows:?}");
    assert!(logged(tmp.path()).is_empty());
}

#[test]
fn an_if_rule_picks_the_calls_a_hook_runs_for() {
    let tmp = tempfile::tempdir().unwrap();
    let deny = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "ask before git"}});
    let guard = script(tmp.path(), "guard.sh", &format!("cat >/dev/null; echo '{deny}'"));
    let hooks = on("PreToolUse", Some("Bash"), vec![with(&guard, json!({"if": "Bash(git *)"}))]);
    let script = vec![
        call("c1", "bash", json!({"command": "echo plain-ran"})),
        call("c2", "bash", json!({"command": "GIT_PAGER=cat git log"})),
        reply("Done."),
    ];
    let mut r = session(tmp.path(), json!({}), &[hooks], vec![], script);
    r.agent.submit("go", vec![]).unwrap();
    let sent = r.last_request();
    assert!(sent.contains("plain-ran"), "{sent}");
    assert!(sent.contains("ask before git"), "{sent}");
}

#[test]
fn if_rules_read_each_subcommand() {
    let cwd = Path::new("/work");
    let bash = |c: &str| json!({"command": c});
    let fits = |rule: &str, c: &str| fits_if(rule, "Bash", &bash(c), cwd);
    assert!(fits("Bash", "anything"));
    assert!(fits("Bash(git *)", "git push"));
    assert!(fits("Bash(git *)", "git"));
    assert!(fits("Bash(git push *)", "npm test && git push origin"));
    assert!(fits("Bash(git *)", "FOO=1 BAR=2 git status"));
    assert!(fits("Bash(rm *)", "echo $(rm -rf x)"));
    assert!(!fits("Bash(git *)", "echo git"));
    assert!(!fits("Bash(git push *)", "git status"));
    // A pattern with more than the program can't be ruled out past `$(...)`, backquotes or `$NAME`.
    assert!(fits("Bash(git push *)", "$CMD origin"));
    assert!(fits("Bash(git push *)", "echo `date`"));
    // A line that can't be split always fits.
    assert!(fits("Bash(git *)", "echo 'unclosed"));
    // Another tool's rule doesn't fit a shell call.
    assert!(!fits("Edit(src/**)", "git push"));
    // File paths are globs from the working folder.
    let edit = |p: &str| json!({"file_path": p});
    assert!(fits_if("Edit(src/**)", "Edit", &edit("/work/src/a/b.rs"), cwd));
    assert!(!fits_if("Edit(src/**)", "Edit", &edit("/work/docs/a.md"), cwd));
    assert!(fits_if("Read(*.md)", "Read", &edit("/work/notes.md"), cwd));
}

#[test]
fn an_if_rule_on_an_event_without_a_tool_is_listed_as_not_run() {
    let l = listing(on("Stop", None, vec![with("./h.sh", json!({"if": "Bash(git *)"}))]));
    let why = l.iter().find(|l| l.event == "Stop").and_then(|l| l.not_run.clone()).unwrap_or_default();
    assert!(why.contains("\"if\""), "{l:?}");
}

#[test]
fn a_shell_other_than_bash_or_powershell_is_listed_as_not_run() {
    let l = listing(on("Stop", None, vec![with("./h.sh", json!({"shell": "fish"}))]));
    let why = l.iter().find(|l| l.event == "Stop").and_then(|l| l.not_run.clone()).unwrap_or_default();
    assert!(why.contains("fish"), "{l:?}");
}

#[test]
fn shell_bash_runs_the_command_in_sh() {
    let tmp = tempfile::tempdir().unwrap();
    let line = format!("cat >/dev/null; echo shell-ran >> '{}'", tmp.path().join("log").display());
    let hooks = on("Stop", None, vec![with(&line, json!({"shell": "bash"}))]);
    let mut r = session(tmp.path(), json!({}), &[hooks], vec![], vec![reply("Done.")]);
    r.agent.submit("hi", vec![]).unwrap();
    assert_eq!(r.logged(), ["shell-ran"]);
}

#[test]
fn a_status_message_shows_while_the_hook_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let slow = script(tmp.path(), "slow.sh", "cat >/dev/null; sleep 0.2");
    let hooks = on("Stop", None, vec![with(&slow, json!({"statusMessage": "Checking the build"}))]);
    let mut r = session(tmp.path(), json!({}), &[hooks], vec![], vec![reply("Done.")]);
    r.agent.submit("hi", vec![]).unwrap();
    assert_eq!(*r.statuses.lock().unwrap(), [Some("Checking the build".to_string()), None]);
}

#[test]
fn matchers_follow_the_matcher_rules() {
    // Letters, digits, `_` and `|`: an exact name or a list.
    assert!(matches_on("PreToolUse", Some("Bash|Edit"), "Edit"));
    assert!(!matches_on("PreToolUse", Some("Bash"), "BashOutput"));
    // Anything else is a regular expression.
    assert!(matches_on("PreToolUse", Some("mcp__memory__.*"), "mcp__memory__create"));
    assert!(!matches_on("PreToolUse", Some("mcp__memory"), "mcp__memory__create"));
    // On StopFailure and FileChanged only `|` separates names: a comma or space makes it a regular expression.
    assert!(matches_on("StopFailure", Some("rate_limit|server_error"), "rate_limit"));
    assert!(!matches_on("StopFailure", Some("rate_limit, server_error"), "rate_limit"));
    assert!(matches_on("Notification", Some("idle_prompt, auth_success"), "auth_success"));
}

#[test]
fn model_switch_matchers_see_the_models_own_name() {
    assert_eq!(canonical_model("claude-opus-5-5[1m]").as_deref(), Some("claude-opus-5-5"));
    assert_eq!(canonical_model("anthropic.claude-opus-5-5-20261101-v1:0").as_deref(), Some("claude-opus-5-5"));
    assert_eq!(canonical_model("claude-sonnet-5-5@20261101").as_deref(), Some("claude-sonnet-5-5"));
    assert_eq!(canonical_model("gpt-6"), None);
}

#[test]
fn a_plugins_mcp_tools_take_plugin_names() {
    plugin_server("tracker", "issue-tools");
    assert_eq!(their_tool_name("tracker__create_issue"), "mcp__plugin_issue-tools_tracker__create_issue");
    assert_eq!(their_tool_name("other__list"), "mcp__other__list");
    assert_eq!(their_tool_name("bash"), "Bash");
}

#[test]
fn hooks_get_the_effort_level() {
    let tmp = tempfile::tempdir().unwrap();
    let keep = |name: &str| {
        let out = tmp.path().join(format!("{name}.in"));
        script(tmp.path(), name, &format!("tr -d '\\n' >> '{0}'; echo \" $LEEWAY_EFFORT\" >> '{0}'", out.display()))
    };
    let (pre, prompt) = (keep("pre"), keep("prompt"));
    let mut hooks = on("PreToolUse", Some("Bash"), vec![cmd(&pre)]);
    hooks
        .as_object_mut()
        .unwrap()
        .extend(on("UserPromptSubmit", None, vec![cmd(&prompt)]).as_object().cloned().unwrap());
    let script = vec![call("c1", "bash", json!({"command": "true"})), reply("Done.")];
    let mut r = session(tmp.path(), json!({"reasoning_effort": "high"}), &[hooks], vec![], script);
    r.agent.submit("go", vec![]).unwrap();
    let read = |name: &str| -> (Value, String) {
        let line = std::fs::read_to_string(tmp.path().join(format!("{name}.in"))).unwrap();
        let (j, env) = line.trim_end().rsplit_once(' ').unwrap();
        (serde_json::from_str(j).unwrap(), env.to_string())
    };
    let (input, env) = read("pre");
    assert_eq!(input["effort"], json!({"level": "high"}));
    assert_eq!(env, "high");
    let (input, env) = read("prompt");
    assert!(input["effort"].is_null(), "{input}");
    assert_eq!(env, "high");
}
