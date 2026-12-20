//! The activity panel's "open folder" action: the desktop app may open the open session's own folders, nothing else,
//! and the web app's server has no such command.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn only_the_open_sessions_folders_and_not_from_the_web() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();

    let model = ScriptedProvider::new(vec![reply("Hi.")]);
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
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

    // Nothing is open yet.
    assert!(b.open_folder(&work.display().to_string()).is_err());

    b.call("save_settings", json!({"settings": {"session": {"titles": false}}, "keys": {}})).unwrap();
    b.call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    b.call("send_message", json!({"text": "hello"})).unwrap();
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "turn_end" {
            break;
        }
    }

    // A folder the session doesn't name is refused before anything is launched.
    let refused = b.open_folder(&elsewhere.display().to_string()).unwrap_err();
    assert!(refused.contains("not one of this session's folders"), "{refused}");
    assert!(b.open_folder(&work.join("../elsewhere").display().to_string()).is_err());

    // The web app goes through `call`, which doesn't know the command.
    let web = b.call("open_folder", json!({"path": work.display().to_string()})).unwrap_err();
    assert!(web.contains("unknown command"), "{web}");
}
