//! A user's explicit channel task targets only one local bot; notes never start tasks.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn channel_notes_and_tasks_use_the_persons_authority() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let model = ScriptedProvider::new(vec![reply("Hello"), reply("Second hello"), reply("Task answered")]);
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
        r.add_provider("scripted", Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)));
        Ok(r)
    });
    let sink: Sink = Arc::new(|_: Value| {});
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let a = call("create_bot", json!({"name":"Scout", "purpose":"Research."})).unwrap();
    let b = call("create_bot", json!({"name":"Writer", "purpose":"Write."})).unwrap();
    let channel = call("create_bot_channel", json!({"name":"Research", "participants":[a["id"], b["id"]]})).unwrap();
    let id = &channel["id"];
    let note = call("post_bot_channel_note", json!({"id":id, "target":a["id"], "text":"A note, not a task"})).unwrap();
    assert_eq!(note["messages"][0]["author"], "person");
    assert!(note["messages"][0]["task_id"].is_null());
    let task_count = |chat: &Value| call("session_threads", json!({"id":chat})).unwrap()["threads"].as_array().unwrap().len();
    assert_eq!(task_count(&a["chat"]), 0);
    assert_eq!(task_count(&b["chat"]), 0);
    assert!(call("post_bot_channel_note", json!({"id":id, "target":"unknown", "text":"Reject", "send_as_task":true})).is_err());
    let sent = call("post_bot_channel_note", json!({"id":id, "target":a["id"], "text":"Research the topic", "send_as_task":true})).unwrap();
    let message = &sent["messages"][1];
    assert_eq!(message["delivery"], "submitted");
    let sid = message["task_id"].as_str().unwrap();
    assert_eq!(task_count(&a["chat"]), 1);
    assert_eq!(task_count(&b["chat"]), 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let path = home.join("sessions").join(sid).join("transcript.json");
    while !std::fs::read_to_string(&path).unwrap_or_default().contains("Research the topic") {
        assert!(Instant::now() < deadline, "task's message was not written");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!std::fs::read_to_string(path).unwrap().contains("A note, not a task"));
    let saved = call("list_bot_channels", json!({})).unwrap();
    assert_eq!(saved[0]["messages"][1]["task_id"], sid);
}
