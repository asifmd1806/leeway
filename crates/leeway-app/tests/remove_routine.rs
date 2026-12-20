//! A bot's chat removes one of its routines with `remove_routine`: only its own, and only once the person confirms.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_bot_removes_a_routine_once_the_person_confirms() {
    use std::sync::{mpsc, Mutex};
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();

    let model = ScriptedProvider::new(vec![
        reply("Hello."),
        reply("Hi, Ledger here."),
        tool_call("r1", "remove_routine", json!({"name": "Weekly digest"})),
        tool_call("r2", "remove_routine", json!({"name": "nightly  CHECK"})),
        reply("Kept it."),
        tool_call("r3", "remove_routine", json!({"name": "Nightly check"})),
        reply("Removed it."),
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
    let s = |action: &str, args: Value| b.call("schedules", json!({"action": action, "args": args}));
    let transcript = |sid: &str| {
        std::fs::read_to_string(home.join("sessions").join(sid).join("transcript.json")).unwrap_or_default()
    };
    let names = || -> Vec<String> {
        let list = s("list", json!({})).unwrap();
        list["schedules"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect()
    };
    // Events up to and including the next of `kind`.
    let until = |kind: &str| -> Vec<Value> {
        let mut seen = vec![];
        loop {
            let ev = rx.recv_timeout(Duration::from_secs(30)).expect("events");
            let done = ev["kind"] == kind;
            seen.push(ev);
            if done {
                return seen;
            }
        }
    };
    call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}))
        .unwrap();

    let scout = call("create_bot", json!({"name": "Scout", "purpose": "Watches pricing pages."})).unwrap();
    let chat = scout["chat"].as_str().unwrap().to_string();
    wait("the greeting", || transcript(&chat).contains("Hello."));
    wait("the greeting to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());
    let daily = json!({"every": "daily", "times": ["02:00"]});
    s("create", json!({"draft": {"name": "Nightly check", "instructions": "x", "bot": "Scout", "when": daily}}))
        .unwrap();
    s("create", json!({"draft": {"name": "Morning prices", "instructions": "x", "bot": "Scout", "when": daily}}))
        .unwrap();
    // Another bot's routine and a plain schedule aren't this bot's to remove.
    let ledger = call("create_bot", json!({"name": "Ledger", "purpose": "Files receipts."})).unwrap();
    wait("Ledger's greeting", || transcript(ledger["chat"].as_str().unwrap()).contains("Ledger here."));
    wait("that greeting to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());
    s("create", json!({"draft": {"name": "Weekly digest", "instructions": "x", "bot": "Ledger", "when": daily}}))
        .unwrap();
    s("create", json!({"draft": {"name": "Backups", "instructions": "x", "when": daily}})).unwrap();
    while rx.try_recv().is_ok() {}

    // The bot's chat runs in Auto-approve. A name that isn't one of its routines asks nothing and names the ones it
    // has; removing one is put to the person, and declining keeps it.
    call("resume_session", json!({"id": chat})).unwrap();
    call("send_message", json!({"text": "Stop the nightly check."})).unwrap();
    let seen = until("approval");
    let asked = seen.last().unwrap().clone();
    assert_eq!(seen.iter().filter(|e| e["kind"] == "approval").count(), 1, "{seen:?}");
    assert_eq!(asked["tool"], "remove_routine");
    assert!(
        asked["reason"].as_str().unwrap().contains("Removes the routine \"Nightly check\" (every day at 02:00)"),
        "{asked}"
    );
    call("answer_approval", json!({"worker": asked["worker"], "allow": false})).unwrap();
    until("turn_end");
    let t = transcript(&chat);
    assert!(
        t.contains(r#"no routine named \"Weekly digest\"; yours are \"Nightly check\", \"Morning prices\""#),
        "{t}"
    );
    assert!(t.contains("declined"), "{t}");
    assert!(names().contains(&"Nightly check".to_string()));

    // Allowed, it's gone, and the window hears of it; the rest stay.
    call("send_message", json!({"text": "Yes, remove it."})).unwrap();
    let seen = until("approval");
    call("answer_approval", json!({"worker": seen.last().unwrap()["worker"], "allow": true})).unwrap();
    let seen = until("turn_end");
    assert!(seen.iter().any(|e| e["kind"] == "schedules"), "{seen:?}");
    wait("the answer", || transcript(&chat).contains("Removed it."));
    assert!(transcript(&chat).contains(r#"Removed the routine \"Nightly check\""#));
    let mut left = names();
    left.sort();
    assert_eq!(left, ["Backups", "Morning prices", "Weekly digest"]);
}
