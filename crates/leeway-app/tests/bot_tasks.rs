//! A bot's tasks through the backend: a task the person adds runs as a thread of the bot's chat and lists with its
//! threads; the routines the bot's chat suggested come back as its suggestions.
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
fn added_tasks_run_as_threads_and_suggestions_come_from_the_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();

    let routine = json!({"name": "Morning prices", "instructions": "Check the pricing pages.",
                         "when": {"every": "daily", "times": ["09:00"]}});
    let model = ScriptedProvider::new(vec![
        tool_call("c1", "suggest_routine", routine.clone()),
        reply("Hello. I suggested a morning check."),
        tool_call(
            "review",
            "task_outcome",
            json!({"kind":"review","reason":"Review the comparison","requires_action":false}),
        ),
        reply("Checked the pricing pages: nothing changed."),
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
    let sink: Sink = Arc::new(|_: Value| {});
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let transcript = |sid: &str| {
        std::fs::read_to_string(home.join("sessions").join(sid).join("transcript.json")).unwrap_or_default()
    };

    let scout = call("create_bot", json!({"name": "Scout", "purpose": "Watches pricing pages."})).unwrap();
    let chat = scout["chat"].as_str().unwrap().to_string();
    wait("the greeting", || transcript(&chat).contains("I suggested a morning check."));

    let suggested = call("chat_suggestions", json!({"chat": chat})).unwrap();
    let suggested = suggested.as_array().unwrap();
    assert_eq!(suggested.len(), 1, "{suggested:?}");
    assert_eq!(suggested[0]["name"], "Morning prices");
    assert_eq!(suggested[0]["instructions"], "Check the pricing pages.");
    assert_eq!(suggested[0]["when"]["every"], "daily");

    assert!(call("add_task", json!({"chat": chat, "text": "  "})).is_err(), "an empty task is refused");
    let task = call("add_task", json!({"chat": chat, "text": "Check the pricing pages now for my review."})).unwrap();
    let task = task.as_str().unwrap().to_string();
    wait("the task's answer", || transcript(&task).contains("nothing changed."));

    let listed = call("session_threads", json!({"id": chat})).unwrap();
    let threads = listed["threads"].as_array().unwrap();
    assert!(threads.iter().any(|t| t["id"] == task.as_str()), "{listed}");
    assert!(call("add_task", json!({"chat": task, "text": "More."})).is_err(), "a task can't have tasks of its own");

    // The person marks the task complete, and it lists as complete until they open it again or it runs again.
    let complete = |id: &str| {
        let listed = call("session_threads", json!({"id": chat})).unwrap();
        listed["threads"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap()["complete"].as_bool().unwrap()
    };
    wait("the task to finish its turn", || {
        call("session_threads", json!({"id": chat})).unwrap()["threads"][0]["state"] == "done"
    });
    assert!(!complete(&task));
    assert!(
        call("complete_task", json!({"id": chat, "complete": true})).is_err(),
        "only a task can be marked complete"
    );
    let listed = call("session_threads", json!({"id": chat})).unwrap();
    let attempt = listed["threads"][0]["attempt_id"].as_str().unwrap().to_string();
    assert!(call("complete_task", json!({"id": task, "complete": true})).is_err());
    assert!(call("complete_task", json!({"id": task, "complete": true, "attempt_id": "stale"})).is_err());
    call("complete_task", json!({"id": task, "complete": true, "attempt_id": attempt})).unwrap();
    assert!(complete(&task));
    call("complete_task", json!({"id": task, "complete": true, "attempt_id": attempt})).unwrap();
    call("complete_task", json!({"id": task, "complete": false, "attempt_id": attempt})).unwrap();
    assert!(!complete(&task));
    assert!(call("complete_task", json!({"id": task, "complete": true, "attempt_id": attempt})).is_err());
}
