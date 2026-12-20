//! The actions on a reply, through the backend the windows share: the hook stats of its turn, forking the session at
//! it (or before one of the person's messages), and bookmarks.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::hooks::reply_key;
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn wait_turn(rx: &mpsc::Receiver<Value>, session_id: &mut Option<String>) {
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "session" {
            *session_id = ev["id"].as_str().map(str::to_string);
        }
        if ev["kind"] == "turn_end" {
            return;
        }
    }
}

#[test]
fn replies_have_stats_forks_and_bookmarks() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"hooks":{"post_turn":["true"]}}"#,
    )
    .unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![
        reply("First."),
        reply("Second."),
        reply("Third, in the fork."),
        reply("Two, again."),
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

    // No model-written titles, so the scripted replies all go to the turns.
    call("save_settings", json!({"settings": {"session": {"titles": false}}, "keys": {}})).unwrap();
    call("new_session", json!({"workdir": work})).unwrap();
    let mut sid = None;
    call("send_message", json!({"text": "one"})).unwrap();
    wait_turn(&rx, &mut sid);
    call("send_message", json!({"text": "two"})).unwrap();
    wait_turn(&rx, &mut sid);
    let sid = sid.unwrap();

    // Each turn's hook stats are kept with its reply: the config hook ran once after each turn.
    let first = call("hook_stats", json!({"session_id": sid, "reply_key": reply_key("First.")})).unwrap();
    assert_eq!(first["found"], true, "{first}");
    let rows = first["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{first}");
    assert_eq!(rows[0]["hook"], "config.json hooks");
    assert_eq!(rows[0]["event"], "post_turn");
    assert_eq!(rows[0]["runs"], 1);
    let none = call("hook_stats", json!({"session_id": sid, "reply_key": reply_key("never said")})).unwrap();
    assert_eq!(none["found"], false);

    // Bookmarks: added once per reply, listed with the session's title, removed by id.
    let bm = call("add_bookmark", json!({"session_id": sid, "turn": 0, "text": "First.", "message": "one"})).unwrap();
    let again =
        call("add_bookmark", json!({"session_id": sid, "turn": 0, "text": "First.", "message": "one"})).unwrap();
    assert_eq!(bm["id"], again["id"]);
    assert!(call("add_bookmark", json!({"session_id": sid, "text": "  "})).is_err());
    let list = call("list_bookmarks", json!({})).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["exists"], true);
    assert_eq!(list[0]["reply_key"], reply_key("First."));
    assert_eq!(list[0]["message"], "one");

    // Fork at the first reply: the fork holds the first turn only and is opened; the original keeps both.
    let opened = call("fork_session", json!({"session_id": sid, "turn": 0, "reply_key": reply_key("First.")})).unwrap();
    let fork_id = opened["session_id"].as_str().unwrap().to_string();
    assert_ne!(fork_id, sid);
    let said: Vec<&str> = opened["history"].as_array().unwrap().iter().filter_map(|e| e["text"].as_str()).collect();
    assert!(said.contains(&"First.") && !said.contains(&"Second.") && !said.contains(&"two"), "{said:?}");
    assert!(opened["title"].as_str().unwrap_or("").ends_with("(fork)"), "{}", opened["title"]);
    // The fork carries the hook stats of the turns it kept.
    assert_eq!(
        call("hook_stats", json!({"session_id": fork_id, "reply_key": reply_key("First.")})).unwrap()["found"],
        true
    );
    // A reply that isn't in the session can't be forked at.
    assert!(call("fork_session", json!({"session_id": sid, "turn": 0, "reply_key": reply_key("nope")})).is_err());

    // The fork goes on from the first turn: the model sees "one", "First." and the new message, not "two".
    let mut fid = Some(fork_id.clone());
    call("send_message", json!({"text": "three"})).unwrap();
    wait_turn(&rx, &mut fid);
    let last = model.requests().last().unwrap().iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    assert!(
        last.contains("one") && last.contains("First.") && last.contains("three") && !last.contains("Second."),
        "{last}"
    );

    // The original session is as it was.
    let back = call("resume_session", json!({"id": sid})).unwrap();
    let said: Vec<&str> = back["history"].as_array().unwrap().iter().filter_map(|e| e["text"].as_str()).collect();
    assert!(said.contains(&"Second.") && !said.contains(&"three"), "{said:?}");
    // The sidebar knows the fork's parent, and the fork's header names it.
    let rows = call("list_sessions", json!({})).unwrap();
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == fork_id.as_str()).unwrap().clone();
    assert_eq!(row["forked_from"], sid.as_str());
    let reopened = call("resume_session", json!({"id": fork_id})).unwrap();
    assert_eq!(reopened["forked_from"]["id"], sid.as_str());
    assert_eq!(reopened["forked_from"]["exists"], true);
    assert!(back["forked_from"].is_null());

    // Fork before the second message: the fork holds the first turn and ends before "two", for "two" to be sent again,
    // changed. The model then sees "one", "First." and the new message.
    let opened = call("fork_before_message", json!({"session_id": sid, "message": 1, "text": "two"})).unwrap();
    let said: Vec<&str> = opened["history"].as_array().unwrap().iter().filter_map(|e| e["text"].as_str()).collect();
    assert!(said.starts_with(&["one", "First."]) && !said.contains(&"two") && !said.contains(&"Second."), "{said:?}");
    let mut eid = opened["session_id"].as_str().map(str::to_string);
    call("send_message", json!({"text": "two, changed"})).unwrap();
    wait_turn(&rx, &mut eid);
    let last = model.requests().last().unwrap().iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    assert!(last.contains("First.") && last.contains("two, changed") && !last.contains("Second."), "{last}");
    // /fork: a copy of the whole conversation, titled as a fork, with the original's id as its parent.
    let copy = call("fork_copy", json!({"session_id": sid})).unwrap();
    let said: Vec<&str> = copy["history"].as_array().unwrap().iter().filter_map(|e| e["text"].as_str()).collect();
    assert!(said.contains(&"two") && said.contains(&"Second."), "{said:?}");
    assert_eq!(copy["forked_from"]["id"], sid.as_str());
    // A message that isn't in the session can't be forked before, once compaction could have moved it.
    assert!(call("fork_before_message", json!({"session_id": sid, "message": 7, "text": "never sent"})).is_err());

    // A bookmark whose session is gone still lists, marked as missing.
    std::fs::remove_dir_all(
        leeway_core::session::Session::find_exact(&leeway_core::session::Session::root(), &sid).unwrap().dir.clone(),
    )
    .ok();
    let list = call("list_bookmarks", json!({})).unwrap();
    assert_eq!(list[0]["exists"], false);
    assert_eq!(call("remove_bookmark", json!({"id": bm["id"]})).unwrap(), true);
    assert_eq!(call("remove_bookmark", json!({"id": bm["id"]})).unwrap(), false);
    assert!(call("list_bookmarks", json!({})).unwrap().as_array().unwrap().is_empty());
}
