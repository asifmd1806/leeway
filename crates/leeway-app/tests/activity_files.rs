//! The activity panel's file view saves the user's edits: only a file already in the session's memory folder, or one
//! of the instruction files the session was sent, and nothing else.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn saves_memory_and_instruction_files_and_nothing_else() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(home.join("memory")).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    std::fs::write(home.join("memory/MEMORY.md"), "- old note\n").unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("AGENTS.md"), "Be brief.\n").unwrap();
    std::fs::write(work.join("other.md"), "untouched").unwrap();

    let model = ScriptedProvider::new(vec![reply("Hi.")]);
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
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
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);

    // Nothing is open yet.
    assert!(b.call("save_activity_file", json!({"memory": "MEMORY.md", "text": "x"})).is_err());

    b.call("save_settings", json!({"settings": {"session": {"titles": false}}, "keys": {}})).unwrap();
    b.call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    b.call("send_message", json!({"text": "hello"})).unwrap();
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "turn_end" {
            break;
        }
    }

    // A memory file: saved, and the report carries its new text and size at once.
    b.call("save_activity_file", json!({"memory": "MEMORY.md", "text": "- a much longer note than before\n"})).unwrap();
    assert_eq!(std::fs::read_to_string(home.join("memory/MEMORY.md")).unwrap(), "- a much longer note than before\n");
    let a = b.call("session_activity", json!({})).unwrap();
    let files = a["memory"]["files"].as_array().unwrap();
    assert_eq!(files[0]["text"], "- a much longer note than before\n");
    // No new memory files, and nothing outside the folder.
    for bad in ["new.md", "../config.json", "/etc/passwd"] {
        assert!(b.call("save_activity_file", json!({"memory": bad, "text": "x"})).is_err(), "{bad}");
    }
    assert!(!home.join("memory/new.md").exists());

    // An instruction file the session was sent, by the path the report names.
    let agents = a["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|f| f["path"].as_str().filter(|p| p.ends_with("AGENTS.md")))
        .expect("AGENTS.md was sent")
        .to_string();
    b.call("save_activity_file", json!({"path": agents, "text": "Be very brief.\n"})).unwrap();
    assert_eq!(std::fs::read_to_string(work.join("AGENTS.md")).unwrap(), "Be very brief.\n");
    // Any other file is refused.
    let refused = b
        .call("save_activity_file", json!({"path": work.join("other.md").display().to_string(), "text": "x"}))
        .unwrap_err();
    assert!(refused.contains("not one of this session's instruction files"), "{refused}");
    assert_eq!(std::fs::read_to_string(work.join("other.md")).unwrap(), "untouched");
}
