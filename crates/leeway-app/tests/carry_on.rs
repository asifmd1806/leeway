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
    an_update_takes_over_running_turns();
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
    assert!(seen.iter().any(|t| t.contains(&leeway_core::agent::carry_on_note())), "{seen:?}");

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

/// Events until one of `kind` (or the time runs out).
fn wait_for(rx: &mpsc::Receiver<Value>, kind: &str) -> Vec<Value> {
    let mut seen = vec![];
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(20)) {
        let found = ev["kind"] == kind;
        seen.push(ev);
        if found {
            return seen;
        }
    }
    panic!("no {kind}: {seen:?}");
}

fn an_update_takes_over_running_turns() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let record = tmp.path().join("turns.json");

    // A turn running a command: the command finishes, and the turn ends before its next model call.
    let model = ScriptedProvider::new(vec![
        call("c1", "bash", json!({"command": "sleep 2 && echo built", "description": "build"})),
        reply("Built."),
    ]);
    let (old, rx) = backend(&model);
    old.call("save_settings", json!({"settings": {"session": {"titles": false}, "permissions": "bypass"}, "keys": {}}))
        .unwrap();
    old.call("new_session", json!({"workdir": work})).unwrap();
    old.record_turns(record.clone());
    old.call("send_message", json!({"text": "build it"})).unwrap();
    wait_for(&rx, "tool_start");
    assert_eq!(old.hand_over(), 1);
    let events = wait_turn(&rx);
    assert_eq!(events.last().unwrap()["status"], "handed_over", "{events:?}");
    assert_eq!(model.requests().len(), 1, "no model call after the hand-over");
    old.last_record();
    let kept: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert_eq!(kept["turns"].as_array().unwrap().len(), 1, "{kept}");

    // The new program carries it on, with the command's output.
    let (new, rx) = backend(&model);
    assert_eq!(new.carry_on_from(&record), 1);
    let events = wait_turn(&rx);
    assert!(!events.iter().any(|e| e["kind"] == "error"), "{events:?}");
    let seen: Vec<String> = model.requests().last().unwrap().iter().map(|i| i.text()).collect();
    assert!(seen.iter().any(|t| t.contains("built")), "{seen:?}");

    // A turn waiting for the person's yes stops waiting, and asks again in the new program.
    let model = ScriptedProvider::new(vec![
        call("c2", "bash", json!({"command": "touch deployed.txt", "description": "deploy"})),
        call("c3", "bash", json!({"command": "touch deployed.txt", "description": "deploy"})),
    ]);
    let (old, rx) = backend(&model);
    old.call("save_settings", json!({"settings": {"session": {"titles": false}, "permissions": "ask"}, "keys": {}}))
        .unwrap();
    old.call("new_session", json!({"workdir": work})).unwrap();
    let record = tmp.path().join("turns2.json");
    old.record_turns(record.clone());
    old.call("send_message", json!({"text": "deploy it"})).unwrap();
    wait_for(&rx, "approval");
    old.hand_over();
    let events = wait_turn(&rx);
    assert_eq!(events.last().unwrap()["status"], "handed_over", "{events:?}");
    old.last_record();
    let (new, rx) = backend(&model);
    assert_eq!(new.carry_on_from(&record), 1);
    wait_for(&rx, "approval");
    let seen: Vec<String> = model.requests().last().unwrap().iter().map(|i| i.text()).collect();
    assert!(seen.iter().any(|t| t.contains("Leeway was updated")), "{seen:?}");
    new.call("interrupt", json!({})).ok();
}
