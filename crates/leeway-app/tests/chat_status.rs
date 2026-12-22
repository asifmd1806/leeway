//! What the sidebar's status marks read: whether a chat has a turn running (wherever it runs), and whether a turn
//! ended since the person last opened it; and a failed scheduled run, which waits on the person until they open it.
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

fn until(rx: &mpsc::Receiver<Value>, kind: &str) {
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == kind {
            return;
        }
    }
}

#[test]
fn running_and_unseen() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![reply("Done."), reply("Again.")]);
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
    let row = |id: &str| -> Value {
        let rows = call("list_sessions", json!({"include_archived": true})).unwrap();
        rows.as_array().unwrap().iter().find(|r| r["id"] == id).cloned().expect("row")
    };

    call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    call("send_message", json!({"text": "hello"})).unwrap();
    until(&rx, "turn_end");
    let id = Session::list(&Session::root())[0].1.session_id.clone();

    // The turn ended with no one marking it seen: news.
    let r = row(&id);
    assert_eq!(r["running"], false);
    assert_eq!(r["unseen"], true);
    assert_eq!(call("running_sessions", json!({})).unwrap(), json!([]));

    // Opening it (the window marks it seen) clears the news; it is kept in the session's folder.
    call("mark_seen", json!({"id": id})).unwrap();
    assert_eq!(row(&id)["unseen"], false);
    assert!(call("mark_seen", json!({"id": "nope"})).is_err());

    // A run elsewhere (another process, a scheduled run) shows as running while it holds the mark.
    let session = Session::find(&Session::root(), &id).unwrap();
    let mark = session.mark_running().expect("mark");
    assert_eq!(row(&id)["running"], true);
    assert_eq!(call("running_sessions", json!({})).unwrap(), json!([id]));
    drop(mark);
    assert_eq!(row(&id)["running"], false);

    // The next reply is news again.
    call("send_message", json!({"text": "again"})).unwrap();
    until(&rx, "turn_end");
    assert_eq!(row(&id)["unseen"], true);

    // A schedule whose latest run failed waits on the person until they open the run.
    let now = leeway_core::util::now();
    let run = json!({"id": "run-1", "session": id, "due": now, "started": now, "finished": now, "status": "failed",
        "trigger": "schedule", "summary": "The provider refused the key."});
    let schedules = json!({"schedules": [{"id": "sch-1", "name": "Nightly check", "instructions": "Check.",
        "when": {"every": "hourly", "minute": 0}, "created": now, "updated": now, "runs": [run]}]});
    std::fs::write(home.join("schedules.json"), schedules.to_string()).unwrap();
    let waiting = call("waiting_on_you", json!({})).unwrap();
    assert_eq!(waiting.as_array().unwrap().len(), 1, "{waiting}");
    assert_eq!(waiting[0]["kind"], "failed");
    assert_eq!(waiting[0]["schedule_id"], "sch-1");
    assert_eq!(waiting[0]["what"], "The provider refused the key.");
    call("mark_seen", json!({"id": id})).unwrap();
    assert_eq!(call("waiting_on_you", json!({})).unwrap(), json!([]));
}
