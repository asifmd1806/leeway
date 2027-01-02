//! An explicit approval policy survives the same chat's worker and backend, not its new/forked siblings.
#![allow(clippy::unwrap_used)]

#[path = "common/scripted_backend.rs"]
mod scripted_backend;
use leeway_app::{Backend, Sink};
use leeway_core::session::Session;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use scripted_backend::{enter, scripted_backend, scripted_home};
use serde_json::{json, Value};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

fn backend(model: &ScriptedProvider) -> (Backend, mpsc::Receiver<Value>) {
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    (scripted_backend(model, sink), rx)
}

fn settings(b: &Backend, mode: &str) {
    b.call(
        "save_settings",
        json!({"settings":{"permissions": mode, "session":{"titles": false, "suggestions": false}}, "keys":{}}),
    )
    .unwrap();
}

fn turn(rx: &mpsc::Receiver<Value>) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(30)).expect("turn events");
        assert_ne!(ev["kind"], "error", "{ev}");
        assert_ne!(ev["kind"], "approval", "explicit Approve all was lost: {ev}");
        let done = ev["kind"] == "turn_end";
        events.push(ev);
        if done {
            return events;
        }
    }
}

#[test]
fn explicit_mode_survives_same_session_and_not_a_fork_or_policy_change() {
    if !enter("explicit_mode_survives_same_session_and_not_a_fork_or_policy_change", false) {
        return;
    }
    let tmp = scripted_home();
    let work = tmp.join("work");
    let model = ScriptedProvider::new(vec![
        tool_call("c1", "bash", json!({"command": "touch first.txt", "description": "test"})),
        reply("First."),
        tool_call("c2", "bash", json!({"command": "touch restarted.txt", "description": "test"})),
        reply("Restarted."),
    ]);

    let (first, rx) = backend(&model);
    settings(&first, "ask");
    let opened = first.call("new_session", json!({"workdir":work})).unwrap();
    assert_eq!(opened["permission"], "ask");
    assert_eq!(opened["permission_own"], false);
    assert!(opened["session_id"].is_null());
    // Pick a mode before the first message; it must become durable when the session gets its id.
    assert_eq!(first.call("set_permission", json!({"mode":"bypass"})).unwrap(), "bypass");
    first.call("send_message", json!({"text":"first"})).unwrap();
    let events = turn(&rx);
    let sid = events.iter().find(|e| e["kind"] == "session").unwrap()["id"].as_str().unwrap().to_string();
    assert!(work.join("first.txt").exists());
    let sibling = first.call("new_session", json!({"workdir":work})).unwrap();
    assert_eq!(sibling["permission"], "ask");
    assert_eq!(first.call("read_session", json!({"id":sid})).unwrap()["permission"], "bypass");
    // Inactive side-panel changes are real writes, not just a temporary map entry.
    assert_eq!(first.call("set_session_permission", json!({"id":sid, "mode":"auto"})).unwrap(), "auto");
    assert_eq!(first.call("resume_session", json!({"id":sid})).unwrap()["permission"], "auto");
    assert_eq!(first.call("set_permission", json!({"mode":"bypass"})).unwrap(), "bypass");
    first.call("new_session", json!({"workdir":work})).unwrap();
    let fork = Session::find_exact(&Session::root(), &sid).unwrap().fork(&Session::root()).unwrap();
    let fork_id = fork.load_meta().unwrap().session_id;
    assert_eq!(first.call("read_session", json!({"id":fork_id})).unwrap()["permission"], "ask");
    drop(first);

    let (second, rx) = backend(&model);
    let restored = second.call("resume_session", json!({"id":sid})).unwrap();
    assert_eq!(restored["permission"], "bypass");
    assert_eq!(restored["permission_own"], true);
    // Saving unchanged defaults (e.g. another settings tab) must not revoke a deliberate choice.
    settings(&second, "ask");
    second.call("send_message", json!({"text":"after restart"})).unwrap();
    turn(&rx);
    assert!(work.join("restarted.txt").exists());

    // Tightening or changing the parent policy invalidates an old choice for good: no resurrection after cycling it.
    settings(&second, "auto");
    settings(&second, "ask");
    second.call("new_session", json!({"workdir":work})).unwrap();
    let restored = second.call("resume_session", json!({"id":sid})).unwrap();
    assert_eq!(restored["permission"], "ask");
    assert_eq!(restored["permission_own"], false);

    // Changing the global default to a broader policy must not silently widen
    // a deliberate, stricter choice on the existing chat.
    second.call("set_permission", json!({"mode":"ask"})).unwrap();
    settings(&second, "bypass");
    assert_eq!(second.call("read_session", json!({"id":sid})).unwrap()["permission"], "ask");
    second.call("new_session", json!({"workdir":work})).unwrap();
    let restored = second.call("resume_session", json!({"id":sid})).unwrap();
    assert_eq!(restored["permission"], "ask");
    assert_eq!(restored["permission_own"], true);
}

#[test]
fn bot_and_space_policies_are_scoped_and_bot_revision_cannot_resurrect_a_pick() {
    if !enter("bot_and_space_policies_are_scoped_and_bot_revision_cannot_resurrect_a_pick", false) {
        return;
    }
    let tmp = scripted_home();
    let work = tmp.join("work");
    let model = ScriptedProvider::new(vec![reply("Bot chat.")]);
    let (first, rx) = backend(&model);
    settings(&first, "ask");
    let work_space = tmp.join("space");
    let work_bot = tmp.join("bot");
    std::fs::create_dir_all(&work_space).unwrap();
    std::fs::create_dir_all(&work_bot).unwrap();

    // A Space's durable reserved Primary is available before the first message.
    let space = first
        .call(
            "create_space_with_resources",
            json!({"draft":{"name":"Space test", "workdir":{"kind":"local","path":work_space}}}),
        )
        .unwrap();
    let space_id = space["id"].as_str().unwrap();
    let primary = first.call("open_space_primary", json!({"id":space_id})).unwrap();
    let primary_id = primary["session_id"].as_str().unwrap();
    assert_eq!(primary["permission"], "ask");
    first.call("set_permission", json!({"mode":"auto"})).unwrap();
    first.call("new_session", json!({"workdir":work})).unwrap();
    assert_eq!(first.call("open_space_primary", json!({"id":space_id})).unwrap()["permission"], "auto");

    // Create bot metadata without running its greeting; start only the chat this test exercises.
    let path = leeway_core::project::default_path();
    let mut store = leeway_core::project::Projects::load(&path).unwrap();
    let draft = serde_json::from_value(
        json!({"name":"Policy Bot", "purpose":"Synthetic", "workdir":{"kind":"local","path":work_bot}}),
    )
    .unwrap();
    let (bot, _) = leeway_core::bot::create(&mut store, draft).unwrap();
    store.save(&path).unwrap();
    let b = first.call("new_session", json!({"project":bot.id})).unwrap();
    assert_eq!(b["permission"], "auto");
    assert_eq!(b["permission_own"], true);
    first.call("set_permission", json!({"mode":"bypass"})).unwrap();
    first.call("send_message", json!({"text":"Bot"})).unwrap();
    let events = turn(&rx);
    let sid = events.iter().find(|e| e["kind"] == "session").unwrap()["id"].as_str().unwrap().to_string();
    // Unrelated Bot edits, including a same-value permission sync, leave the explicit policy intact.
    first.call("update_bot", json!({"id":bot.id, "purpose":"Still synthetic", "permissions":"allow_safe"})).unwrap();
    first.call("new_session", json!({"workdir":work})).unwrap();
    drop(first);

    let (second, _) = backend(&model);
    assert_eq!(second.call("resume_session", json!({"id":primary_id})).unwrap()["permission"], "auto");
    assert_eq!(second.call("resume_session", json!({"id":sid})).unwrap()["permission"], "bypass");
    assert_eq!(second.call("new_session", json!({"project":bot.id})).unwrap()["permission"], "auto");
    // The global policy does not replace this Bot's independent setting.
    settings(&second, "bypass");
    assert_eq!(second.call("resume_session", json!({"id":sid})).unwrap()["permission"], "bypass");
    // An actual Bot default change and change back invalidates the old session override.
    second.call("update_bot", json!({"id":bot.id, "permissions":"always_allow"})).unwrap();
    second.call("update_bot", json!({"id":bot.id, "permissions":"allow_safe"})).unwrap();
    second.call("new_session", json!({"workdir":work})).unwrap();
    let restored = second.call("resume_session", json!({"id":sid})).unwrap();
    assert_eq!(restored["permission"], "auto");
    assert_eq!(restored["permission_own"], true);
}
