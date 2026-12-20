//! The session header's actions through the backend the windows share: the model's title after the first reply, and
//! renaming, pinning, the per-session transcript view and deleting a session.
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
fn titles_rename_pin_view_and_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![
        reply("The build was missing an import; fixed."),
        reply("\"Fix missing import.\""),
        reply("Tests pass."),
        reply("Second session."),
    ]);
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

    // A new session shows the first line until the model names it, once, after the first reply.
    let opened = call("new_session", json!({"workdir": workdir})).unwrap();
    assert_eq!(opened["title_by"], "task");
    call("send_message", json!({"text": "the build   is red\nplease look"})).unwrap();
    let seen = until(&rx, "title");
    let started = seen.iter().find(|e| e["kind"] == "session").unwrap();
    assert_eq!(started["title"], "the build is red");
    let id = started["id"].as_str().unwrap().to_string();
    assert_eq!(seen.last().unwrap()["title"], "Fix missing import");
    assert_eq!(seen.last().unwrap()["id"], id.as_str());
    assert!(model.requests()[1][0].text().contains("the build   is red"));
    let meta = Session::find(&Session::root(), &id).unwrap().load_meta().unwrap();
    assert_eq!(meta.title.as_deref(), Some("Fix missing import"));

    // Renaming wins over the model's title and stays when the open session saves again after its next turn, which
    // makes no title call.
    assert_eq!(call("rename_session", json!({"id": id, "title": "  Build   fix "})).unwrap(), "Build fix");
    assert!(call("rename_session", json!({"id": id, "title": "  "})).unwrap_err().contains("empty"));
    call("send_message", json!({"text": "run the tests"})).unwrap();
    until(&rx, "turn_end");
    // Nothing follows the turn but the activity panel's report: no title event.
    while let Ok(ev) = rx.recv_timeout(Duration::from_millis(300)) {
        assert_eq!(ev["kind"], "activity", "{ev}");
    }
    assert_eq!(model.requests().len(), 3);
    let row = |id: &str| {
        call("list_sessions", json!({"include_archived": true}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .cloned()
    };
    assert_eq!(row(&id).unwrap()["title"], "Build fix");
    let resumed = call("resume_session", json!({"id": id})).unwrap();
    assert_eq!((resumed["title"].as_str(), resumed["title_by"].as_str()), (Some("Build fix"), Some("person")));

    // A second, newer session; pinning the first puts it back on top.
    call("new_session", json!({"workdir": workdir})).unwrap();
    call("send_message", json!({"text": "another thing"})).unwrap();
    let other = until(&rx, "turn_end").into_iter().find(|e| e["kind"] == "session").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // The model's script is empty now, so the title call fails and the stand-in stays.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(row(&other).unwrap()["title"], "another thing");
    let rows = call("list_sessions", json!({})).unwrap();
    assert_eq!(rows[0]["id"], other.as_str());
    assert_eq!(call("pin_session", json!({"id": id, "pinned": true})).unwrap(), true);
    let rows = call("list_sessions", json!({})).unwrap();
    assert_eq!((rows[0]["id"].as_str(), rows[0]["pinned"].as_bool()), (Some(id.as_str()), Some(true)));
    assert_eq!(rows[1]["pinned"], false);

    // A transcript view kept for one session; "default" goes back to the setting.
    call("set_session_view", json!({"id": id, "view": "verbose"})).unwrap();
    assert!(call("set_session_view", json!({"id": id, "view": "loud"})).is_err());
    assert_eq!(row(&id).unwrap()["view"], "verbose");
    assert_eq!(call("resume_session", json!({"id": id})).unwrap()["view"], "verbose");
    call("set_session_view", json!({"id": other, "view": "thinking"})).unwrap();
    call("set_session_view", json!({"id": other, "view": "default"})).unwrap();
    assert_eq!(row(&other).unwrap()["view"], Value::Null);

    // Deleting removes the folder and what the app kept; the open session (the first) is closed first.
    let dir = Session::find(&Session::root(), &id).unwrap().dir;
    call("archive_session", json!({"id": id, "archived": true})).unwrap();
    call("delete_session", json!({"id": id})).unwrap();
    assert!(!dir.exists());
    assert!(row(&id).is_none());
    let saved = std::fs::read_to_string(home.join("projects.json")).unwrap();
    assert!(!saved.contains(&id), "{saved}");
    assert!(call("send_message", json!({"text": "hello?"})).unwrap_err().contains("no session"));
    assert!(call("delete_session", json!({"id": id})).is_err());
    assert_eq!(call("list_sessions", json!({})).unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn titles_are_on_unless_turned_off() {
    assert!(leeway_app::settings::SessionPrefs::default().titles);
    let off: leeway_app::settings::SessionPrefs = serde_json::from_value(json!({"titles": false})).unwrap();
    assert!(!off.normalized().titles);
}
