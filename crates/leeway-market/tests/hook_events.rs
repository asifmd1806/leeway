//! The hook events beyond the tool, prompt and session ones: compaction, subagents, permission prompts,
//! notifications, failed turns, interruptions, slash commands and model switches. Each hook here is a small shell
//! script that keeps what it was sent and prints its answer.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_core::permission::{Gate, Mode};
use leeway_core::plugin::Registry;
use leeway_core::provider::{Provider, ProviderError};
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, Config, RunStatus};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

struct TestGate {
    mode: Mode,
    allow: bool,
    asked: Mutex<Vec<String>>,
    /// Set when the person is asked, as if they pressed Stop then.
    stop: Mutex<Option<Arc<AtomicBool>>>,
}

impl Gate for TestGate {
    fn mode(&self) -> Mode {
        self.mode
    }
    fn ask(&self, tool: &str, _args: &Value, _reason: Option<&str>) -> Option<String> {
        self.asked.lock().unwrap().push(tool.to_string());
        if let Some(flag) = self.stop.lock().unwrap().as_ref() {
            flag.store(true, Ordering::SeqCst);
        }
        (!self.allow).then(|| "the person declined".into())
    }
}

fn gate(mode: Mode, allow: bool) -> Arc<TestGate> {
    Arc::new(TestGate { mode, allow, asked: Default::default(), stop: Default::default() })
}

type Script = Vec<Result<leeway_core::Response, ProviderError>>;

struct Run {
    agent: Agent,
    model: ScriptedProvider,
    work: PathBuf,
    dir: PathBuf,
}

impl Run {
    fn last_request(&self) -> String {
        format!("{:?}", self.model.requests().last().cloned().unwrap_or_default())
    }

    /// What the hook script `name` was sent, one JSON object per run.
    fn sent(&self, name: &str) -> Vec<Value> {
        sent(&self.dir, name)
    }
}

fn sent(dir: &Path, name: &str) -> Vec<Value> {
    std::fs::read_to_string(dir.join(format!("{name}.in")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// A hook script that keeps its input in `<name>.in` and prints `out`; returns its path.
fn hook(dir: &Path, name: &str, out: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(format!("{name}.sh"));
    let keep = dir.join(format!("{name}.in"));
    let body =
        format!("#!/bin/sh\ntr -d '\\n' >> '{}'\necho >> '{}'\nprintf '%s' '{out}'\n", keep.display(), keep.display());
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

fn on(event: &str, matcher: Option<&str>, command: &str) -> (String, Value) {
    (event.to_string(), json!([{"matcher": matcher, "hooks": [{"type": "command", "command": command}]}]))
}

fn hooks(list: Vec<(String, Value)>) -> Value {
    Value::Object(list.into_iter().collect())
}

fn config(extra: Value, hooks: &Value) -> Config {
    let mut base = json!({"hooks": hooks, "status_line": false});
    if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
        b.extend(e.clone());
    }
    Config::layered(&[base]).unwrap()
}

fn session_with(
    dir: &Path,
    extra: Value,
    hooks: Value,
    gate: Option<Arc<TestGate>>,
    script: Script,
    reg_extra: impl FnOnce(&mut Registry),
) -> Run {
    std::env::set_var("LEEWAY_HOME", dir.join("home"));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = config(extra, &hooks);
    let session = Session::create(&dir.join("sessions"), &work, &cfg).unwrap();
    let mut reg = Registry::core(&cfg, &work);
    reg_extra(&mut reg);
    if let Some(h) = leeway_market::hooks::config_hooks(cfg.hooks.as_ref()) {
        reg.add_hook(Arc::new(h));
    }
    if let Some(g) = gate {
        reg.set_gate(g);
    }
    let model = ScriptedProvider::new(script);
    let agent = Agent::with_provider(cfg, session, reg, Box::new(model.clone())).unwrap();
    Run { agent, model, work, dir: dir.to_path_buf() }
}

fn session(dir: &Path, hooks: Value, gate: Option<Arc<TestGate>>, script: Script) -> Run {
    session_with(dir, json!({}), hooks, gate, script, |_| {})
}

#[test]
fn pre_compact_can_block_a_compaction() {
    let tmp = tempfile::tempdir().unwrap();
    let block = hook(tmp.path(), "pre", r#"{"decision":"block","reason":"keep everything for now"}"#);
    let mut r = session_with(
        tmp.path(),
        json!({"compaction": {"keep_recent_chars": 10}}),
        hooks(vec![on("PreCompact", Some("manual"), &block)]),
        None,
        vec![reply("one"), reply("two")],
        |_| {},
    );
    r.agent.submit("first", vec![]).unwrap();
    r.agent.submit("second", vec![]).unwrap();
    let err = r.agent.compact().unwrap_err().to_string();
    assert!(err.contains("keep everything for now"), "{err}");
    assert_eq!(r.model.requests().len(), 2, "no summary was asked for");
    let input = &r.sent("pre")[0];
    assert_eq!(input["hook_event_name"], "PreCompact");
    assert_eq!(input["trigger"], "manual");
    assert_eq!(input["custom_instructions"], Value::Null);
}

#[test]
fn pre_compact_output_shapes_the_summary_and_post_compact_gets_it() {
    let tmp = tempfile::tempdir().unwrap();
    let pre = hook(tmp.path(), "pre", "Keep every file name.");
    let post = hook(tmp.path(), "post", "");
    let mut r = session_with(
        tmp.path(),
        json!({"compaction": {"keep_recent_chars": 10}}),
        hooks(vec![on("PreCompact", None, &pre), on("PostCompact", Some("manual"), &post)]),
        None,
        vec![reply("one"), reply("two"), reply("They talked about two files.")],
        |_| {},
    );
    r.agent.submit("first", vec![]).unwrap();
    r.agent.submit("second", vec![]).unwrap();
    assert!(r.agent.compact().unwrap().is_some());
    assert!(r.last_request().contains("Keep every file name."), "{}", r.last_request());
    let input = &r.sent("post")[0];
    assert_eq!(input["trigger"], "manual");
    assert_eq!(input["compact_summary"], "They talked about two files.");
}

#[test]
fn subagent_start_and_stop_run_for_a_subagent_and_its_tool_hooks_name_it() {
    let tmp = tempfile::tempdir().unwrap();
    let start = hook(
        tmp.path(),
        "start",
        r#"{"hookSpecificOutput":{"hookEventName":"SubagentStart","additionalContext":"Answer in one line."}}"#,
    );
    let stop = hook(tmp.path(), "stop", "");
    let main_stop = hook(tmp.path(), "main-stop", "");
    let pre = hook(tmp.path(), "pre", "");
    let child = ScriptedProvider::new(vec![call("k1", "bash", json!({"command": "echo inside"})), reply("Found it.")]);
    let c = child.clone();
    let mut r = session_with(
        tmp.path(),
        json!({"provider": "main", "model": "m"}),
        hooks(vec![
            on("SubagentStart", Some("general-purpose"), &start),
            on("SubagentStop", None, &stop),
            on("Stop", None, &main_stop),
            on("PreToolUse", Some("Bash"), &pre),
        ]),
        None,
        vec![call("c1", "subagent", json!({"task": "Find it."})), reply("Done.")],
        move |reg| {
            reg.add_provider(
                "main",
                Arc::new(move |_: &Config| -> anyhow::Result<Box<dyn Provider>> { Ok(Box::new(c.clone())) }),
            );
        },
    );
    let parent_session = r.agent.session.dir.clone();
    assert_eq!(r.agent.run("Find it").unwrap().0, RunStatus::Done);

    let started = &r.sent("start")[0];
    assert_eq!(started["agent_type"], "general-purpose");
    let agent_id = started["agent_id"].as_str().unwrap().to_string();
    assert!(!agent_id.is_empty());
    let sid = started["session_id"].as_str().unwrap().to_string();
    // The subagent's context gets the hook's words.
    assert!(format!("{:?}", child.requests()[0]).contains("Answer in one line."));

    let stopped = &r.sent("stop")[0];
    assert_eq!(stopped["agent_id"], agent_id.as_str());
    assert_eq!(stopped["agent_type"], "general-purpose");
    assert_eq!(stopped["last_assistant_message"], "Found it.");
    assert_eq!(stopped["stop_hook_active"], false);
    assert_eq!(stopped["session_id"], sid.as_str(), "hooks see the session that started the subagent");
    assert!(stopped["agent_transcript_path"].as_str().unwrap().starts_with(parent_session.to_str().unwrap()));

    // Stop ran once, for the main agent only; the tool call inside the subagent names it.
    let main = r.sent("main-stop");
    assert_eq!(main.len(), 1);
    assert_eq!(main[0]["agent_id"], Value::Null);
    let pre = r.sent("pre");
    assert_eq!(pre.len(), 1);
    assert_eq!(pre[0]["agent_id"], agent_id.as_str());
    assert_eq!(pre[0]["agent_type"], "general-purpose");
}

#[test]
fn subagent_stop_can_keep_the_subagent_going() {
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("kept");
    let body = r#"{"decision":"block","reason":"Check the tests too."}"#;
    // Blocks the first time only.
    let p = tmp.path().join("once.sh");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\ncat >/dev/null\n[ -e '{m}' ] && exit 0\ntouch '{m}'\nprintf '%s' '{body}'\n",
            m = marker.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    let child = ScriptedProvider::new(vec![reply("Found it."), reply("Tests pass too.")]);
    let c = child.clone();
    let mut r = session_with(
        tmp.path(),
        json!({"provider": "main", "model": "m"}),
        hooks(vec![on("SubagentStop", None, p.to_str().unwrap())]),
        None,
        vec![call("c1", "subagent", json!({"task": "Find it."})), reply("Done.")],
        move |reg| {
            reg.add_provider(
                "main",
                Arc::new(move |_: &Config| -> anyhow::Result<Box<dyn Provider>> { Ok(Box::new(c.clone())) }),
            );
        },
    );
    r.agent.run("Find it").unwrap();
    assert_eq!(child.requests().len(), 2);
    assert!(format!("{:?}", child.requests()[1]).contains("Check the tests too."));
    assert!(r.last_request().contains("Tests pass too."), "{}", r.last_request());
}

#[test]
fn permission_request_can_allow_with_changed_input() {
    let tmp = tempfile::tempdir().unwrap();
    let allow = hook(
        tmp.path(),
        "perm",
        r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow","updatedInput":{"command":"touch changed"}}}}"#,
    );
    let g = gate(Mode::Ask, false);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PermissionRequest", Some("Bash"), &allow)]),
        Some(g.clone()),
        vec![call("c1", "bash", json!({"command": "rm -f gone"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(g.asked.lock().unwrap().is_empty(), "the hook answered for the person");
    assert!(r.work.join("changed").exists());
    let input = &r.sent("perm")[0];
    assert_eq!(input["tool_name"], "Bash");
    assert_eq!(input["tool_input"]["command"], "rm -f gone");
    assert_eq!(input["permission_suggestions"], json!([]));
}

#[test]
fn permission_request_deny_with_interrupt_ends_the_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let deny = hook(
        tmp.path(),
        "perm",
        r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"no deleting here","interrupt":true}}}"#,
    );
    let interrupt = hook(tmp.path(), "interrupt", "");
    let g = gate(Mode::Ask, true);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PermissionRequest", None, &deny), on("Interrupt", None, &interrupt)]),
        Some(g.clone()),
        vec![call("c1", "bash", json!({"command": "touch made && rm -f made"})), reply("should not be asked for")],
    );
    let (status, _) = r.agent.run("go").unwrap();
    assert_eq!(status, RunStatus::StoppedByHook);
    assert!(g.asked.lock().unwrap().is_empty());
    assert_eq!(r.model.requests().len(), 1);
    let input = &r.sent("interrupt")[0];
    assert_eq!(input["source"], "system");
    assert_eq!(input["reason"], "permission_denied");
}

#[test]
fn a_plain_deny_tells_the_model_why() {
    let tmp = tempfile::tempdir().unwrap();
    let deny = hook(
        tmp.path(),
        "perm",
        r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"no deleting here"}}}"#,
    );
    let g = gate(Mode::Ask, true);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PermissionRequest", None, &deny)]),
        Some(g.clone()),
        vec![call("c1", "bash", json!({"command": "touch made && rm -f made"})), reply("ok")],
    );
    r.agent.run("go").unwrap();
    assert!(g.asked.lock().unwrap().is_empty());
    assert!(!r.work.join("made").exists());
    assert!(r.last_request().contains("no deleting here"), "{}", r.last_request());
}

#[test]
fn permission_denied_runs_for_a_flagged_call_and_can_offer_a_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let retry =
        hook(tmp.path(), "denied", r#"{"hookSpecificOutput":{"hookEventName":"PermissionDenied","retry":true}}"#);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PermissionDenied", Some("Bash"), &retry)]),
        Some(gate(Mode::Auto, false)),
        vec![
            call("c1", "bash", json!({"command": "python3 -c 'print(2)'"})),
            reply("ASK: wipes the database"),
            reply("ok"),
        ],
    );
    r.agent.run("go").unwrap();
    let input = &r.sent("denied")[0];
    assert_eq!(input["tool_name"], "Bash");
    assert_eq!(input["tool_use_id"], "c1");
    assert_eq!(input["tool_input"]["command"], "python3 -c 'print(2)'");
    assert_eq!(input["reason"], "wipes the database", "the Auto mode check's reason");
    assert!(r.last_request().contains("may try this tool call again"), "{}", r.last_request());
}

#[test]
fn notification_runs_when_the_person_is_asked_and_when_a_reply_waits_on_them() {
    let tmp = tempfile::tempdir().unwrap();
    let notify = hook(tmp.path(), "notify", "");
    let mut r = session(
        tmp.path(),
        hooks(vec![on("Notification", Some("permission_prompt|idle_prompt"), &notify)]),
        Some(gate(Mode::Ask, false)),
        vec![call("c1", "bash", json!({"command": "rm -f x"})), reply("ok")],
    );
    r.agent.submit("go", vec![]).unwrap();
    let kinds: Vec<Value> = r.sent("notify").iter().map(|v| v["notification_type"].clone()).collect();
    assert_eq!(kinds, [json!("permission_prompt"), json!("idle_prompt")]);
    assert!(r.sent("notify").iter().all(|v| v["message"].as_str().is_some_and(|m| !m.is_empty())));
}

#[test]
fn stop_failure_runs_when_the_model_call_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let failed = hook(tmp.path(), "failed", "");
    let mut r = session(
        tmp.path(),
        hooks(vec![on("StopFailure", Some("authentication_failed"), &failed)]),
        None,
        vec![Err(ProviderError::Http { status: 401, body: "bad key".into(), retry_after: None })],
    );
    let _ = r.agent.run("go");
    let input = &r.sent("failed")[0];
    assert_eq!(input["error"], "authentication_failed");
    assert!(input["error_details"].as_str().unwrap().contains("bad key"), "{input}");
}

#[test]
fn interrupt_runs_when_a_hook_or_the_person_stops_the_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let stop = hook(tmp.path(), "pre", r#"{"continue":false,"stopReason":"enough"}"#);
    let interrupt = hook(tmp.path(), "interrupt", "");
    let mut r = session(
        tmp.path(),
        hooks(vec![on("PreToolUse", None, &stop), on("Interrupt", Some("system"), &interrupt)]),
        None,
        vec![call("c1", "bash", json!({"command": "echo hi"})), reply("ok")],
    );
    assert_eq!(r.agent.run("go").unwrap().0, RunStatus::StoppedByHook);
    let input = &r.sent("interrupt")[0];
    assert_eq!(
        (input["source"].as_str(), input["reason"].as_str(), input["via"].as_str()),
        (Some("system"), Some("other"), Some("client"))
    );

    let tmp = tempfile::tempdir().unwrap();
    let interrupt = hook(tmp.path(), "interrupt", "");
    let g = gate(Mode::Ask, true);
    let mut r = session(
        tmp.path(),
        hooks(vec![on("Interrupt", Some("user"), &interrupt)]),
        Some(g.clone()),
        vec![call("c1", "bash", json!({"command": "rm -f x"})), reply("ok")],
    );
    *g.stop.lock().unwrap() = Some(r.agent.cancel_handle());
    assert_eq!(r.agent.run("go").unwrap().0, RunStatus::Interrupted);
    let input = &r.sent("interrupt")[0];
    assert_eq!((input["source"].as_str(), input["reason"].as_str()), (Some("user"), Some("stop")));
}

fn greet_skill(dir: &Path) {
    let d = dir.join("work").join(".agents").join("skills").join("greet");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("SKILL.md"), "---\nname: greet\ndescription: Greets someone.\n---\nSay hello.\n").unwrap();
}

#[test]
fn user_prompt_expansion_runs_for_a_slash_command_and_can_add_context() {
    let tmp = tempfile::tempdir().unwrap();
    greet_skill(tmp.path());
    let expand = hook(tmp.path(), "expand", "They prefer first names.");
    let prompt = hook(tmp.path(), "prompt", "");
    let mut r = session(
        tmp.path(),
        hooks(vec![on("UserPromptExpansion", Some("greet"), &expand), on("UserPromptSubmit", None, &prompt)]),
        None,
        vec![reply("Hello Sam.")],
    );
    r.agent.submit("/greet Sam", vec![]).unwrap();
    let input = &r.sent("expand")[0];
    assert_eq!(input["expansion_type"], "slash_command");
    assert_eq!(input["command_name"], "greet");
    assert_eq!(input["command_args"], "Sam");
    assert_eq!(input["command_source"], "skill");
    assert_eq!(input["prompt"], "/greet Sam");
    assert_eq!(r.sent("prompt").len(), 1);
    assert!(r.last_request().contains("They prefer first names."), "{}", r.last_request());

    // A message that isn't a command doesn't run it.
    r.model.push(vec![reply("ok")]);
    r.agent.submit("thanks", vec![]).unwrap();
    assert_eq!(r.sent("expand").len(), 1);
}

#[test]
fn user_prompt_expansion_can_block_the_command() {
    let tmp = tempfile::tempdir().unwrap();
    greet_skill(tmp.path());
    let block = hook(tmp.path(), "expand", r#"{"decision":"block","reason":"not this one"}"#);
    let mut r = session(tmp.path(), hooks(vec![on("UserPromptExpansion", None, &block)]), None, vec![reply("never")]);
    let (status, why) = r.agent.submit("/greet Sam", vec![]).unwrap();
    assert_eq!(status, RunStatus::StoppedByHook);
    assert!(why.contains("not this one"), "{why}");
    assert!(r.model.requests().is_empty());
}

fn switch_to(r: &mut Run, model: &str, hooks: &Value) -> anyhow::Result<()> {
    let cfg = config(json!({"model": model}), hooks);
    r.agent.reconfigure(cfg, Box::new(r.model.clone()))
}

#[test]
fn pre_model_switch_can_refuse_a_switch() {
    for answer in [
        r#"{"hookSpecificOutput":{"hookEventName":"PreModelSwitch","permissionDecision":"deny","permissionDecisionReason":"stay on a"}}"#,
        r#"{"hookSpecificOutput":{"hookEventName":"PreModelSwitch","permissionDecision":"ask","permissionDecisionReason":"stay on a"}}"#,
        r#"{"decision":"block","reason":"stay on a"}"#,
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let pre = hook(tmp.path(), "pre", answer);
        let h = hooks(vec![on("PreModelSwitch", Some("b"), &pre)]);
        let mut r = session_with(tmp.path(), json!({"model": "a"}), h.clone(), None, vec![], |_| {});
        let err = switch_to(&mut r, "b", &h).unwrap_err().to_string();
        assert!(err.contains("stay on a"), "{err}");
        assert_eq!(r.agent.config.model, "a");
        let input = &r.sent("pre")[0];
        assert_eq!((input["from_model"].as_str(), input["to_model"].as_str()), (Some("a"), Some("b")));
        assert_eq!(input["source"], "picker");
        assert_eq!(input["cache_ttl"], "5m");
    }
}

#[test]
fn post_model_switch_context_reaches_the_new_model() {
    let tmp = tempfile::tempdir().unwrap();
    let pre = hook(tmp.path(), "pre", "");
    let post = hook(tmp.path(), "post", "The new model should keep answers short.");
    let h = hooks(vec![on("PreModelSwitch", None, &pre), on("PostModelSwitch", None, &post)]);
    let mut r =
        session_with(tmp.path(), json!({"model": "a"}), h.clone(), None, vec![reply("hi"), reply("ok")], |_| {});
    r.agent.submit("hello", vec![]).unwrap();
    switch_to(&mut r, "b", &h).unwrap();
    assert_eq!(r.agent.config.model, "b");
    assert_eq!(r.sent("post")[0]["to_model"], "b");
    r.agent.submit("again", vec![]).unwrap();
    assert!(r.last_request().contains("The new model should keep answers short."), "{}", r.last_request());
    // The same model again is no switch.
    switch_to(&mut r, "b", &h).unwrap();
    assert_eq!(r.sent("pre").len(), 1);
}

#[test]
fn events_with_no_equivalent_are_listed_with_why() {
    let h = leeway_market::hooks::config_hooks(Some(&json!({
        "FileChanged": [{"hooks": [{"type": "command", "command": "./f.sh"}]}],
        "Notification": [{"hooks": [{"type": "command", "command": "./n.sh"}]}]
    })))
    .unwrap();
    let listed = leeway_core::hooks::Hook::listing(&h);
    let file = listed.iter().find(|l| l.event == "FileChanged").unwrap();
    assert!(file.not_run.as_deref().unwrap().starts_with("no equivalent: "), "{:?}", file.not_run);
    let note = listed.iter().find(|l| l.event == "Notification").unwrap();
    assert_eq!(note.not_run, None);
}
