//! Sending one of the person's earlier messages again, changed, in place: the backend goes back to just before it
//! (dropping it and what came after) and sends the new text in the same session.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Events up to the end of the next turn (or an error).
fn wait_turn(rx: &mpsc::Receiver<Value>, session_id: &mut Option<String>) -> Vec<Value> {
    let mut seen = vec![];
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "session" {
            *session_id = ev["id"].as_str().map(str::to_string);
        }
        let end = ev["kind"] == "turn_end" || ev["kind"] == "error";
        seen.push(ev);
        if end {
            return seen;
        }
    }
}

#[test]
fn an_earlier_message_is_sent_again_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![reply("First."), reply("Second."), reply("Third."), reply("Two, again.")]);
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
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    call("save_settings", json!({"settings": {"session": {"titles": false}}, "keys": {}})).unwrap();
    call("new_session", json!({"workdir": work})).unwrap();
    let mut sid = None;
    for text in ["one", "two", "three"] {
        call("send_message", json!({"text": text})).unwrap();
        wait_turn(&rx, &mut sid);
    }
    let sid = sid.unwrap();

    assert!(
        call("edit_message", json!({"message": 1, "text": "two", "new_text": "  "})).is_err(),
        "an empty message isn't sent"
    );
    call("edit_message", json!({"message": 1, "text": "two", "new_text": "two, changed"})).unwrap();
    let events = wait_turn(&rx, &mut Some(sid.clone()));
    assert!(!events.iter().any(|e| e["kind"] == "error"), "{events:?}");

    // The model sees the first turn and the changed message, and nothing of the dropped turns.
    let last: Vec<String> = model.requests().last().unwrap().iter().map(|i| i.text()).collect();
    assert!(last.iter().any(|t| t.ends_with("one")), "{last:?}");
    assert!(last.iter().any(|t| t == "First."), "{last:?}");
    assert!(last.iter().any(|t| t == "two, changed"), "{last:?}");
    assert!(!last.iter().any(|t| t == "two" || t == "Second." || t == "three" || t == "Third."), "{last:?}");

    // The same session, saved that way: resuming it shows one, First., the changed message and its reply.
    let opened = call("resume_session", json!({"id": sid})).unwrap();
    assert_eq!(opened["session_id"], sid);
    let said: Vec<String> =
        opened["history"].as_array().unwrap().iter().filter_map(|e| e["text"].as_str().map(str::to_string)).collect();
    let said: Vec<&str> = said.iter().map(String::as_str).filter(|t| !t.starts_with("[harness]")).collect();
    assert_eq!(said, ["one", "First.", "two, changed", "Two, again."], "{said:?}");

    // A message that isn't there: the turn doesn't start, and the chat is sent back as it is.
    call("edit_message", json!({"message": 9, "text": "never sent", "new_text": "x"})).unwrap();
    let events = wait_turn(&rx, &mut None);
    assert!(events.iter().any(|e| e["kind"] == "history"), "{events:?}");
    assert!(events.last().unwrap()["message"].as_str().unwrap().contains("could not edit"), "{events:?}");
}
