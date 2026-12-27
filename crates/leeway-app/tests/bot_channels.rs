//! Person-authored channel histories and reply threads use the same persistent backend as the window.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{Value, json};
use std::sync::Arc;

#[test]
fn channels_and_threads_are_persistent_without_starting_bot_tasks() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let model = ScriptedProvider::new(vec![reply("Hello"), reply("Second hello")]);
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
        r.add_provider("scripted", Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)));
        Ok(r)
    });
    let sink: Sink = Arc::new(|_: Value| {});
    let app = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| app.call(cmd, args);
    let a = call("create_bot", json!({"name":"Scout", "purpose":"Research."})).unwrap();
    let b = call("create_bot", json!({"name":"Writer", "purpose":"Write."})).unwrap();
    let room = call("create_bot_channel", json!({"name":"Research", "description":"Independent research discussion"})).unwrap();
    assert_eq!(room["description"], "Independent research discussion");
    assert!(room["participants"].as_array().unwrap().is_empty());
    assert!(call("create_bot_channel", json!({"name":"Assigned at creation","participants":[a["id"]]})).is_err());
    let id = &room["id"];
    let room = call("update_bot_channel_participants", json!({"id":id,"participants":[a["id"],b["id"],a["id"]]})).unwrap();
    assert_eq!(room["participants"].as_array().unwrap().len(), 2);
    let root = call("post_bot_channel_note", json!({"id":id,"text":"Research the topic"})).unwrap();
    let root_id = &root["messages"][0]["id"];
    let replied = call("post_bot_channel_note", json!({"id":id,"text":"Use primary sources","parent_id":root_id})).unwrap();
    let reply_id = &replied["messages"][1]["id"];
    assert_eq!(replied["messages"][1]["parent_id"], *root_id);
    assert_eq!(replied["messages"][1]["author"], "person");
    assert!(call("post_bot_channel_note", json!({"id":id,"text":"No nesting","parent_id":reply_id})).is_err());
    let another = call("create_bot_channel", json!({"name":"Other","participants":[]})).unwrap();
    assert!(call("post_bot_channel_note", json!({"id":another["id"],"text":"Cross-channel reply","parent_id":root_id})).is_err());
    assert!(call("post_bot_channel_note", json!({"id":id,"text":"Not routed","target":a["id"],"send_as_task":true})).is_err());
    for chat in [&a["chat"], &b["chat"]] {
        assert!(call("session_threads", json!({"id":chat})).unwrap()["threads"].as_array().unwrap().is_empty());
    }
    let saved = call("list_bot_channels", json!({})).unwrap();
    assert_eq!(saved[0]["messages"].as_array().unwrap().len(), 2);
    assert_eq!(saved[0]["messages"][1]["parent_id"], *root_id);
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(home.join("bot-channels.json")).unwrap()).unwrap();
    assert_eq!(raw, saved);
}
