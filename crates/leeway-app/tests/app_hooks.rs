//! The hook events the app runs itself, through the backend the windows share: the git panel's commits run the
//! `PreCommit` and `PostCommit` hooks, and a bot's task runs its task hooks, `TaskCompleted` when the person marks it
//! done.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

#[path = "common/poll.rs"]
mod poll;
use poll::wait;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A hook script that keeps its input in `<name>.in`, then runs `body`.
fn hook(dir: &Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(format!("{name}.sh"));
    let keep = dir.join(format!("{name}.in"));
    let script = format!("#!/bin/sh\ntr -d '\\n' >> '{}'\necho >> '{}'\n{body}\n", keep.display(), keep.display());
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

fn sent(dir: &Path, name: &str) -> Vec<Value> {
    std::fs::read_to_string(dir.join(format!("{name}.in")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn on(command: &str) -> Value {
    json!([{"hooks": [{"type": "command", "command": command}]}])
}

#[test]
fn the_git_panel_and_bot_tasks_run_their_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    for (k, v) in [("GIT_AUTHOR_NAME", "t"), ("GIT_AUTHOR_EMAIL", "t@e"), ("GIT_COMMITTER_NAME", "t")] {
        std::env::set_var(k, v);
    }
    std::env::set_var("GIT_COMMITTER_EMAIL", "t@e");
    std::fs::create_dir_all(&home).unwrap();
    let hooks_dir = tmp.path().join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    let d = &hooks_dir;
    let pre_in = d.join("pre.in");
    let pre = hook(
        d,
        "pre",
        &format!(
            "tail -n1 '{}' | grep -q '\"message\":\"WIP' && {{ echo 'no WIP commits' >&2; exit 2; }}; exit 0",
            pre_in.display()
        ),
    );
    let post = hook(d, "post", r#"printf '{"systemMessage": "Sent to the build server."}'"#);
    let created = hook(d, "created", "exit 0");
    let review = hook(d, "review", "exit 0");
    let flag = d.join("asked-once");
    let completed = hook(
        d,
        "completed",
        &format!(
            "[ -e '{0}' ] && exit 0; touch '{0}'; echo 'the release notes need a link' >&2; exit 2",
            flag.display()
        ),
    );
    let config = json!({"provider": "scripted", "model": "m", "undo_files": false, "hooks": {
        "PreCommit": on(&pre), "PostCommit": on(&post), "TaskCreated": on(&created),
        "TaskReadyForReview": on(&review), "TaskCompleted": on(&completed)}});
    std::fs::write(home.join("config.json"), config.to_string()).unwrap();

    let model = ScriptedProvider::new(vec![
        reply("Hello."),
        tool_call(
            "review",
            "task_outcome",
            json!({"kind":"review","reason":"Review the notes","requires_action":false}),
        ),
        reply("Checked the notes."),
    ]);
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        if let Some(h) = leeway_market::hooks::config_hooks(config.hooks.as_ref()) {
            r.add_hook(Arc::new(h));
        }
        let m = model.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let sink: Sink = Arc::new(|_: Value| {});
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    // The git panel: a PreCommit hook stops one commit, and the next goes in with PostCommit's message.
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    std::fs::write(work.join("a.txt"), "one\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "start"]);
    std::fs::write(work.join("a.txt"), "two\n").unwrap();
    call("create_project", json!({"name": "Shop", "workdir": {"kind": "local", "path": work}})).unwrap();
    call("new_session", json!({"workdir": "", "project": "shop"})).unwrap();
    let review_call = |action: &str, args: Value| call("review", json!({"action": action, "args": args}));
    review_call("stage", json!({"paths": ["a.txt"]})).unwrap();
    let err = review_call("commit", json!({"message": "WIP more"})).unwrap_err();
    assert!(err.contains("A PreCommit hook stopped the commit: no WIP commits"), "{err}");
    assert_eq!(git(&work, &["log", "--format=%s"]), "start");
    let done = review_call("commit", json!({"message": "Two"})).unwrap();
    assert_eq!(done["hook_messages"], json!(["Sent to the build server."]));
    let before = &sent(d, "pre")[1];
    assert_eq!(before["source"], "git_client");
    assert_eq!(before["staged_files"], json!(["a.txt"]));
    let after = &sent(d, "post")[0];
    assert_eq!(after["commit"], git(&work, &["rev-parse", "HEAD"]));
    assert_eq!(after["message"], "Two");

    // A bot's task: TaskCreated and TaskReadyForReview run in it, and TaskCompleted can keep it open once.
    let scout = call("create_bot", json!({"name": "Scout", "purpose": "Reads the release notes."})).unwrap();
    let chat = scout["chat"].as_str().unwrap().to_string();
    let transcript = |sid: &str| {
        std::fs::read_to_string(home.join("sessions").join(sid).join("transcript.json")).unwrap_or_default()
    };
    wait("the greeting", || transcript(&chat).contains("Hello."));
    let task = call("add_task", json!({"chat": chat, "text": "Check the release notes."})).unwrap();
    let task = task.as_str().unwrap().to_string();
    wait("the task to finish its turn", || {
        call("session_threads", json!({"id": chat})).unwrap()["threads"][0]["state"] == "done"
    });
    let made = &sent(d, "created")[0];
    assert_eq!((made["task_id"].as_str(), made["source"].as_str()), (Some(task.as_str()), Some("person")));
    assert_eq!(made["bot"], "Scout");
    assert_eq!(made["task_description"], "Check the release notes.");
    assert_eq!(sent(d, "review")[0]["last_assistant_message"], "Checked the notes.");
    let row = &call("session_threads", json!({"id": chat})).unwrap()["threads"][0];
    let attempt = row["attempt_id"].as_str().expect("task attempt").to_string();
    let err = call("complete_task", json!({"id": task, "complete": true, "attempt_id": attempt})).unwrap_err();
    assert!(err.contains("A TaskCompleted hook kept the task open: the release notes need a link"), "{err}");
    let retry = call("complete_task", json!({"id": task, "complete": true, "attempt_id": attempt})).unwrap_err();
    assert!(retry.contains("the review is blocked; request a fresh review"), "{retry}");
    assert_eq!(sent(d, "completed").len(), 1);
    assert_eq!(sent(d, "completed")[0]["source"], "person");
    let row = &call("session_threads", json!({"id": chat})).unwrap()["threads"][0];
    assert_eq!(row["complete"], false);
    assert!(row["outcome"]["completion_error"].as_str().unwrap().contains("release notes need a link"));
}
