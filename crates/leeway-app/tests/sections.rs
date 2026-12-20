//! Sections and many chats at once, through the backend the windows share: sections are made, renamed, reordered
//! and removed, projects are filed under them, and a project's chats are archived, brought back and deleted together.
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
fn sections_and_chats_in_bulk() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();

    let model = ScriptedProvider::new(vec![reply("One."), reply("Two."), reply("Three.")]);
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
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    // Sections: made in order, names unique, renamed, moved, listed.
    assert_eq!(call("list_sections", json!({})).unwrap(), json!([]));
    let work_s = call("create_section", json!({"name": "Work"})).unwrap();
    let side = call("create_section", json!({"name": " Side  projects "})).unwrap();
    assert_eq!(side["name"], "Side projects");
    assert!(call("create_section", json!({"name": "work"})).unwrap_err().contains("already"));
    call("rename_section", json!({"id": side["id"], "name": "Later"})).unwrap();
    call("move_section", json!({"id": side["id"], "to": 0})).unwrap();
    let names: Vec<Value> =
        call("list_sections", json!({})).unwrap().as_array().unwrap().iter().map(|s| s["name"].clone()).collect();
    assert_eq!(names, vec![json!("Later"), json!("Work")]);

    // A project filed under a section when made, moved, and taken out.
    let folder = json!({"kind": "local", "path": work});
    let p = call("create_project", json!({"name": "Billing", "workdir": folder, "section": work_s["id"]})).unwrap();
    assert_eq!(p["section"], work_s["id"]);
    let id = p["id"].as_str().unwrap().to_string();
    let moved = call("update_project", json!({"id": id, "edit": {"section": "later"}})).unwrap();
    assert_eq!(moved["section"], side["id"]);
    let out = call("update_project", json!({"id": id, "edit": {"section": null}})).unwrap();
    assert!(out.get("section").is_none());
    call("update_project", json!({"id": id, "edit": {"section": work_s["id"]}})).unwrap();

    // Three chats in the project.
    let mut ids = vec![];
    for text in ["a", "b", "c"] {
        call("new_session", json!({"project": id})).unwrap();
        call("send_message", json!({"text": text})).unwrap();
        let mut sid = None;
        loop {
            let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
            if ev["kind"] == "session" {
                sid = ev["id"].as_str().map(str::to_string);
            }
            if ev["kind"] == "turn_end" {
                break;
            }
        }
        ids.push(sid.unwrap());
    }

    // Archive two at once, bring one back.
    assert_eq!(
        call("archive_sessions", json!({"ids": [ids[0], ids[1], "no-such-session"], "archived": true})).unwrap(),
        2
    );
    assert_eq!(call("list_sessions", json!({"project": id})).unwrap().as_array().unwrap().len(), 1);
    assert_eq!(call("archive_sessions", json!({"ids": [ids[1]], "archived": false})).unwrap(), 1);
    assert_eq!(call("list_projects", json!({})).unwrap()[0]["archived_chats"], 1);

    // Delete two at once, the open one among them; an unknown id is reported, not fatal.
    let gone = call("delete_sessions", json!({"ids": [ids[0], ids[2], "no-such-session"]})).unwrap();
    assert_eq!(gone["deleted"], json!([ids[0], ids[2]]));
    assert_eq!(gone["failed"].as_array().unwrap().len(), 1);
    let left = call("list_sessions", json!({"project": id, "include_archived": true})).unwrap();
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert_eq!(left[0]["id"], ids[1].as_str());

    // Removing a section keeps its projects, without a section.
    assert_eq!(call("remove_section", json!({"id": work_s["id"]})).unwrap(), 1);
    assert!(call("list_projects", json!({})).unwrap()[0].get("section").is_none());
    assert_eq!(call("list_sections", json!({})).unwrap().as_array().unwrap().len(), 1);
}
