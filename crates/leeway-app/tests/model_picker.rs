//! The message box's model picker through the backend the windows share: the models it offers, and switching a
//! session's model before its first message and between turns.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::session::Session;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn until(rx: &mpsc::Receiver<Value>, kind: &str) -> Vec<Value> {
    let mut seen = vec![];
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        let done = ev["kind"] == kind;
        seen.push(ev);
        if done {
            return seen;
        }
    }
}

/// Events until every kind in `kinds` has been seen, in any order (the title call can end before or after the turn).
fn until_all(rx: &mpsc::Receiver<Value>, kinds: &[&str]) -> Vec<Value> {
    let mut seen: Vec<Value> = vec![];
    while !kinds.iter().all(|k| seen.iter().any(|e| e["kind"] == *k)) {
        seen.push(rx.recv_timeout(Duration::from_secs(20)).expect("events"));
    }
    seen
}

fn values(opened: &Value) -> Vec<String> {
    opened["models"].as_array().unwrap().iter().map(|m| m["value"].as_str().unwrap().to_string()).collect()
}

#[test]
fn pick_a_model_before_and_between_turns() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_MODELS_DEV_URL", "off");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.json"),
        r#"{"provider":"first","model":"m","undo_files":false,"models":["second/other","nowhere/x","first/m"]}"#,
    )
    .unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let a = ScriptedProvider::new(vec![reply("From the first."), reply("Again.")]);
    let b = ScriptedProvider::new(vec![reply("From the second."), reply("\"Second title.\""), reply("Spare.")]);
    let (ma, mb) = (a.clone(), b.clone());
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let (ma, mb) = (ma.clone(), mb.clone());
        r.add_provider("first", Arc::new(move |_: &leeway_core::Config| Ok(Box::new(ma.clone()) as Box<dyn Provider>)));
        r.add_provider(
            "second",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(mb.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let backend = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);

    // The session's own model first, then config.json's `models` that name a known provider, once each.
    let opened = call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    assert_eq!(values(&opened), ["first/m", "second/other"]);
    assert_eq!(opened["models"][1]["provider"], "second");
    assert_eq!(opened["models"][1]["model"], "other");

    // Bad picks are refused before they reach the session.
    assert!(call("set_model", json!({"model": "nowhere/x"})).unwrap_err().contains("unknown provider"));
    assert!(call("set_model", json!({"model": "second/"})).unwrap_err().contains("provider/model"));

    // Before the first message, the pick is what the session starts with.
    call("set_model", json!({"model": "second/other"})).unwrap();
    let seen = until(&rx, "idle");
    let picked = seen.iter().find(|e| e["kind"] == "model").unwrap();
    assert_eq!((picked["provider"].as_str(), picked["model"].as_str()), (Some("second"), Some("other")));
    call("send_message", json!({"text": "hello"})).unwrap();
    // The turn and the title call both go to the pick; the title call may finish before the turn does.
    let seen = until_all(&rx, &["turn_end", "title"]);
    let id = seen.iter().find(|e| e["kind"] == "session").unwrap()["id"].as_str().unwrap().to_string();
    assert_eq!(a.requests().len(), 0);
    assert_eq!(b.requests().len(), 2);
    let session = Session::find(&Session::root(), &id).unwrap();
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(session.config_path()).unwrap()).unwrap();
    assert_eq!((saved["provider"].as_str(), saved["model"].as_str()), (Some("second"), Some("other")));

    // Between turns, the next model call goes to the new pick, and the session keeps it.
    call("set_model", json!({"model": "first/m2"})).unwrap();
    let seen = until(&rx, "idle");
    assert!(seen.iter().any(|e| e["kind"] == "model" && e["model"] == "m2"), "{seen:?}");
    call("send_message", json!({"text": "and again"})).unwrap();
    until(&rx, "turn_end");
    assert_eq!(a.requests().len(), 1);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(session.config_path()).unwrap()).unwrap();
    assert_eq!((saved["provider"].as_str(), saved["model"].as_str()), (Some("first"), Some("m2")));

    // Opened again, the session shows the model it ended with, first in the picker.
    let resumed = call("resume_session", json!({"id": id})).unwrap();
    assert_eq!(resumed["model"], "m2");
    assert_eq!(values(&resumed), ["first/m2", "first/m", "second/other"]);
}
