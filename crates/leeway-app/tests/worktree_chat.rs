//! A chat in a git project that makes a worktree of its own moves into it, and its panels show that worktree and the
//! project's own folder, also once the app has restarted and the chat is opened again.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[path = "common/git.rs"]
mod git_fixture;
use git_fixture::git;

fn backend(model: &ScriptedProvider) -> (Backend, mpsc::Receiver<Value>) {
    let m = model.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = m.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    (Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink), rx)
}

fn folders(b: &Backend) -> Vec<PathBuf> {
    let v = b.call("review", json!({"action": "folders"})).unwrap();
    v.as_array().unwrap().iter().map(|r| PathBuf::from(r["path"].as_str().unwrap())).collect()
}

#[test]
fn a_reopened_chat_shows_its_worktree_and_the_project_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    if !git(&work, &["init", "-q"]) {
        eprintln!("git is not here; skipping");
        return;
    }
    assert!(git(&work, &["config", "user.email", "t@example.com"]) && git(&work, &["config", "user.name", "T"]));
    std::fs::write(work.join("a.txt"), "a\n").unwrap();
    assert!(git(&work, &["add", "."]) && git(&work, &["commit", "-qm", "first"]));
    let work = work.canonicalize().unwrap();

    let model = ScriptedProvider::new(vec![
        tool_call("c1", "bash", json!({"command": "cat a.txt", "description": "Read before editing"})),
        reply("Read only."),
    ]);
    let (b, rx) = backend(&model);
    b.call(
        "save_settings",
        json!({"settings": {"permissions": "bypass", "session": {"titles": false, "suggestions": false}}, "keys": {}}),
    )
    .unwrap();
    let p = b.call("create_project", json!({"name": "Work", "workdir": {"kind": "local", "path": work}})).unwrap();
    b.call("new_session", json!({"workdir": work, "project": p["id"]})).unwrap();
    b.call("send_message", json!({"text": "Inspect the file only."})).unwrap();
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        assert_ne!(ev["kind"], "worktree", "read-only task created a worktree");
        if ev["kind"] == "turn_end" {
            break;
        }
    }
    assert_eq!(folders(&b), vec![work.clone()]);
    let initial = model.last_system.lock().unwrap().clone();
    assert!(initial.contains("Before independent code-changing work"), "{initial}");
    assert_eq!(initial.matches("<worktree_policy>").count(), 1);
    let mut batch = tool_call("c2", "git_create_worktree", json!({})).unwrap();
    batch.items.extend(
        tool_call(
            "c3",
            "bash",
            json!({"command": "echo good > a.txt && pwd", "description": "Write in the recorded checkout"}),
        )
        .unwrap()
        .items,
    );
    model.push(vec![Ok(batch), reply("Ready.")]);
    b.call("send_message", json!({"text": "Now edit the file in its own worktree."})).unwrap();
    let mut moves = 0;
    let id = loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "worktree" {
            moves += 1;
            assert!(ev["branch"].as_str().unwrap().starts_with("leeway/"), "{ev}");
        }
        if ev["kind"] == "turn_end" {
            break b.call("list_sessions", json!({"project":p["id"]})).unwrap()[0]["id"].as_str().unwrap().to_string();
        }
    };
    let branch = format!("leeway/{id}");
    let wt = home.join("worktrees").join("work").join(format!("leeway-{id}"));
    assert_eq!(folders(&b), vec![wt.clone(), work.clone()]);
    assert_eq!(moves, 1, "the real tracked tool emits one move");
    // A following tool in the same response batch runs in the recorded checkout, without a shell gate.
    let requests = model.requests();
    let history = requests.last().unwrap().iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    let owned = model.last_system.lock().unwrap().clone();
    assert!(owned.contains("Continue in that checkout for follow-ups"), "{owned}");
    assert!(!owned.contains("Before independent code-changing work"));
    assert_eq!(owned.matches("<worktree_policy>").count(), 1);
    let initial_prefix = initial.split_once("<worktree_policy>").unwrap().0;
    let owned_prefix = owned.split_once("<worktree_policy>").unwrap().0;
    assert_eq!(initial_prefix, owned_prefix, "moving changes only the worktree section");
    assert!(history.contains(&wt.canonicalize().unwrap().display().to_string()), "{history}");
    assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap().trim(), "a");
    assert_eq!(std::fs::read_to_string(wt.join("a.txt")).unwrap().trim(), "good");

    // The app restarts: a new backend opens the chat from its folder.
    drop(b);
    let (b, rx) = backend(&model);
    let opened = b.call("resume_session", json!({"id": id})).unwrap();
    assert_eq!(opened["branch"], branch);
    assert_eq!(folders(&b), vec![wt, work]);
    model.push(vec![reply("Continued.")]);
    b.call("send_message", json!({"text": "Continue this conversation."})).unwrap();
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        assert_ne!(ev["kind"], "worktree", "resume must not create another worktree");
        if ev["kind"] == "turn_end" {
            break;
        }
    }
    let resumed = model.last_system.lock().unwrap().clone();
    assert!(resumed.contains("Continue in that checkout for follow-ups"), "{resumed}");
    assert!(!resumed.contains("Before independent code-changing work"));
    assert_eq!(resumed.matches("<worktree_policy>").count(), 1);
    assert_eq!(resumed, owned, "model prompt stays byte-stable when reopening with unchanged context");
}
