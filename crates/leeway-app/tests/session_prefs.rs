//! The Session settings through the backend the windows share: prompt suggestions after a turn, and archiving
//! sessions that have been quiet for a while.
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

#[test]
fn suggestions_and_archiving_follow_the_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![reply("Done."), reply("\"Run the tests\""), reply("Old reply.")]);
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
    let workdir = work.display().to_string();

    // With suggestions on, a finished turn is followed by a suggested next message, cleaned of its quotes.
    call("save_settings", json!({"settings": {"session": {"suggestions": true, "titles": false}}, "keys": {}}))
        .unwrap();
    call("new_session", json!({"workdir": workdir})).unwrap();
    call("send_message", json!({"text": "fix the build"})).unwrap();
    until(&rx, "turn_end");
    let ev = until(&rx, "suggestion").pop().unwrap();
    assert_eq!(ev["text"], "Run the tests");
    assert_eq!(model.requests().len(), 2);
    assert!(model.requests()[1][0].text().contains("Done."));

    // With them off, no extra call is made.
    call("save_settings", json!({"settings": {"session": {"suggestions": false, "titles": false}}, "keys": {}}))
        .unwrap();
    call("new_session", json!({"workdir": workdir})).unwrap();
    call("send_message", json!({"text": "an old question"})).unwrap();
    let old = until(&rx, "turn_end").into_iter().find(|e| e["kind"] == "session").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Only the activity panel's report follows the turn, no suggestion.
    while let Ok(ev) = rx.recv_timeout(Duration::from_millis(300)) {
        assert_eq!(ev["kind"], "activity", "{ev}");
    }
    assert_eq!(model.requests().len(), 3);

    // Make the second session look 40 days quiet; archiving after 30 days hides it, but not the first.
    let s = Session::find(&Session::root(), &old).unwrap();
    let mut meta: Value = serde_json::from_str(&std::fs::read_to_string(s.meta_path()).unwrap()).unwrap();
    meta["updated"] = json!(leeway_core::util::now() - 40.0 * 86_400.0);
    std::fs::write(s.meta_path(), meta.to_string()).unwrap();
    // The open session is never archived, even when it is old.
    call("resume_session", json!({"id": old})).unwrap();
    call("save_settings", json!({"settings": {"session": {"archive_after_days": 30, "titles": false}}, "keys": {}}))
        .unwrap();
    assert_eq!(call("list_sessions", json!({})).unwrap().as_array().unwrap().len(), 2);
    call("new_session", json!({"workdir": workdir})).unwrap();
    call("save_settings", json!({"settings": {"session": {"archive_after_days": 30, "titles": false}}, "keys": {}}))
        .unwrap();
    let rows = call("list_sessions", json!({})).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_ne!(rows[0]["id"], old.as_str());
    let all = call("list_sessions", json!({"include_archived": true})).unwrap();
    assert!(all.as_array().unwrap().iter().any(|r| r["id"] == old.as_str() && r["archived"] == true));
}
