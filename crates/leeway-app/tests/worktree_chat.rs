//! A chat in a git project works in a worktree of its own, and its panels show that worktree and the project's own
//! folder, also once the app has restarted and the chat is opened again.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git").arg("-C").arg(dir).args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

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

    let model = ScriptedProvider::new(vec![reply("Ready.")]);
    let (b, rx) = backend(&model);
    b.call(
        "save_settings",
        json!({"settings": {"permissions": "bypass", "session": {"titles": false, "suggestions": false}}, "keys": {}}),
    )
    .unwrap();
    b.call("new_session", json!({"workdir": work})).unwrap();
    b.call("send_message", json!({"text": "Start."})).unwrap();
    let id = loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "session" {
            assert!(ev["branch"].as_str().unwrap().starts_with("leeway/"), "{ev}");
        }
        if ev["kind"] == "turn_end" {
            break b.call("list_sessions", json!({})).unwrap()[0]["id"].as_str().unwrap().to_string();
        }
    };
    let wt = home.join("worktrees").join("work").join(&id);
    assert_eq!(folders(&b), vec![wt.clone(), work.clone()]);

    // The app restarts: a new backend opens the chat from its folder.
    drop(b);
    let (b, _rx) = backend(&model);
    let opened = b.call("resume_session", json!({"id": id})).unwrap();
    assert_eq!(opened["branch"], format!("leeway/{id}"));
    assert_eq!(folders(&b), vec![wt, work]);
}
