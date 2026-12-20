//! Opening a saved session shows it from its files at once: its tools (MCP servers, plugins) start after, and a
//! message sent before they are up waits for them.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink, Use};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

#[test]
fn a_saved_session_opens_before_its_tools_start() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![reply("First answer."), reply("Other chat."), reply("Second answer.")]);
    let m = model.clone();
    // Once `slow` is set, a session's tools take two seconds to start, as a slow MCP server does.
    let slow = Arc::new(AtomicBool::new(false));
    let s = slow.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, used| {
        if matches!(used, Use::Session) && s.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(2));
        }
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
    let workdir = work.display().to_string();

    call("new_session", json!({"workdir": workdir})).unwrap();
    call("send_message", json!({"text": "first question"})).unwrap();
    let seen = until(&rx, "turn_end");
    let id = seen.iter().find(|e| e["kind"] == "session").unwrap()["id"].as_str().unwrap().to_string();
    call("new_session", json!({"workdir": workdir})).unwrap();
    call("send_message", json!({"text": "another chat"})).unwrap();
    until(&rx, "turn_end");
    while rx.recv_timeout(Duration::from_millis(300)).is_ok() {}

    // The saved session shows at once, with its history, while its tools are still starting.
    slow.store(true, Ordering::SeqCst);
    let t = Instant::now();
    let opened = call("resume_session", json!({"id": id})).unwrap();
    assert!(t.elapsed() < Duration::from_millis(1500), "opening took {:?}", t.elapsed());
    let history = opened["history"].as_array().unwrap();
    assert!(history.iter().any(|e| e["text"] == "first question"), "{history:?}");
    assert!(history.iter().any(|e| e["text"] == "First answer."), "{history:?}");
    assert_eq!(opened["busy"], false);

    // A message sent straight away is answered once the tools are up, with the earlier turn in the model's context.
    call("send_message", json!({"text": "second question"})).unwrap();
    let seen = until(&rx, "turn_end");
    assert!(!seen.iter().any(|e| e["kind"] == "error"), "{seen:?}");
    assert!(t.elapsed() >= Duration::from_secs(2));
    let sent = model.requests().last().unwrap().iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(
        sent.contains("first question") && sent.contains("First answer.") && sent.contains("second question"),
        "{sent}"
    );
}
