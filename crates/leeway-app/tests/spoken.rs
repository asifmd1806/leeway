//! A message said out loud in talking mode comes with a note to answer in a sentence or two of plain speech; a typed
//! one doesn't.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn turn_end(rx: &mpsc::Receiver<Value>) {
    loop {
        if rx.recv_timeout(Duration::from_secs(20)).expect("events")["kind"] == "turn_end" {
            return;
        }
    }
}

#[test]
fn a_spoken_message_asks_for_a_quick_answer() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![reply("On it."), reply("Sure."), reply("Done.")]);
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
    call("save_settings", json!({"settings": {"session": {"suggestions": false, "titles": false}}, "keys": {}}))
        .unwrap();
    call("new_session", json!({"workdir": work.display().to_string()})).unwrap();

    let said = |i: usize| model.requests()[i].iter().map(|it| it.text()).collect::<Vec<_>>().join("\n");
    let note = "said their last message out loud";

    // The first message, spoken.
    call("send_message", json!({"text": "fix the build", "spoken": true})).unwrap();
    turn_end(&rx);
    assert!(said(0).contains(note), "{}", said(0));

    // A typed one gets no new note.
    call("send_message", json!({"text": "and the docs"})).unwrap();
    turn_end(&rx);
    assert_eq!(said(1).matches(note).count(), 1);

    // A later spoken one gets its own.
    call("send_message", json!({"text": "how's it going", "spoken": true})).unwrap();
    turn_end(&rx);
    assert_eq!(said(2).matches(note).count(), 2);
}
