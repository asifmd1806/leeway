//! A turn that stopped because the program running it ended (the computer restarted) goes on in the program that
//! starts next: the running turns are kept in a file, and the next backend carries each on from where it stopped.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn backend(model: &ScriptedProvider) -> (Arc<Backend>, mpsc::Receiver<Value>) {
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
    (Arc::new(b), rx)
}

/// Events up to the end of the next turn (or an error).
fn wait_turn(rx: &mpsc::Receiver<Value>) -> Vec<Value> {
    let mut seen = vec![];
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        let end = ev["kind"] == "turn_end" || ev["kind"] == "error";
        seen.push(ev);
        if end {
            return seen;
        }
    }
}

// One test: each sets LEEWAY_HOME, which tests running side by side would share.
#[test]
fn turns_running_are_kept_and_carried_on_after_a_restart() {
    the_turns_running_are_kept_while_they_run();
    a_turn_a_restart_stopped_carries_on();
}

fn a_turn_a_restart_stopped_carries_on() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    // The first program runs a turn, then the person's next message is saved and the program ends before replying.
    let model = ScriptedProvider::new(vec![reply("First."), reply("Carried on.")]);
    let (first, rx) = backend(&model);
    first.call("save_settings", json!({"settings": {"session": {"titles": false}}, "keys": {}})).unwrap();
    let sid = first.call("new_session", json!({"workdir": work})).unwrap()["id"].as_str().map(str::to_string);
    first.call("send_message", json!({"text": "one"})).unwrap();
    let events = wait_turn(&rx);
    let sid = sid
        .or_else(|| events.iter().find(|e| e["kind"] == "session").and_then(|e| e["id"].as_str().map(str::to_string)))
        .unwrap();
    let transcript = leeway_core::session::Session::root().join(&sid).join("transcript.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&transcript).unwrap()).unwrap();
    let items = saved["items"].as_array_mut().unwrap();
    items.push(serde_json::to_value(leeway_core::item::Item::user_text("two")).unwrap());
    std::fs::write(&transcript, serde_json::to_vec(&saved).unwrap()).unwrap();
    let record = tmp.path().join("turns.json");
    std::fs::write(&record, json!({"turns": [{"session": sid, "mode": "auto"}]}).to_string()).unwrap();

    // The next program carries the turn on: the model is told why, and sees the message it hadn't answered.
    let (next, rx) = backend(&model);
    assert_eq!(next.carry_on_from(&record), 1);
    let events = wait_turn(&rx);
    assert!(!events.iter().any(|e| e["kind"] == "error"), "{events:?}");
    let seen: Vec<String> = model.requests().last().unwrap().iter().map(|i| i.text()).collect();
    assert!(seen.iter().any(|t| t == "two"), "{seen:?}");
    assert!(seen.iter().any(|t| t.contains(leeway_core::agent::CARRY_ON_NOTE)), "{seen:?}");

    // A turn that had ended isn't run again.
    std::thread::sleep(Duration::from_millis(300));
    let asked = model.requests().len();
    next.carry_on_from(&record);
    assert!(rx.recv_timeout(Duration::from_secs(2)).map_or(true, |e| e["kind"] != "turn_start"));
    assert_eq!(model.requests().len(), asked);
}

fn the_turns_running_are_kept_while_they_run() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![
        call("c1", "bash", json!({"command": "sleep 5", "description": "wait"})),
        reply("Done."),
    ]);
    let (b, rx) = backend(&model);
    b.call("save_settings", json!({"settings": {"session": {"titles": false}, "permissions": "bypass"}, "keys": {}}))
        .unwrap();
    b.call("new_session", json!({"workdir": work})).unwrap();
    let record = tmp.path().join("turns.json");
    b.call("send_message", json!({"text": "wait a bit"})).unwrap();
    b.record_turns(record.clone());
    // The window that started it closes; the turn goes on in the background, and is still kept.
    std::thread::sleep(Duration::from_millis(500));
    b.forget_view("");
    // The record is looked at every few seconds, and the turn runs for five.
    let started = std::time::Instant::now();
    while !record.exists() && started.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let kept: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert_eq!(kept["turns"].as_array().unwrap().len(), 1, "{kept}");
    assert_eq!(kept["turns"][0]["mode"], "bypass", "{kept}");
    let events = wait_turn(&rx);
    assert!(!events.iter().any(|e| e["kind"] == "error"), "{events:?}");
    std::thread::sleep(Duration::from_secs(4));
    assert!(!record.exists(), "no turn runs, so nothing is kept");
}
