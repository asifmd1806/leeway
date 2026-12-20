//! A bot on an SSH host: its tasks open in the window, also the ones the window wasn't told about as they were made
//! (a task the bot's chat or a routine started there), and once the app has started again. While the host isn't
//! connected, they say so.
//!
//! The host is this test program run again as a relay (`serve_as_host`), with its own Leeway folder.
#![allow(clippy::unwrap_used)]

use leeway_app::relay;
use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn registry(model: ScriptedProvider) -> BaseRegistry {
    Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
        r.add_provider(
            "scripted",
            Arc::new(
                move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn leeway_core::provider::Provider>),
            ),
        );
        Ok(r)
    })
}

fn plugins() -> Vec<PluginInfo> {
    vec![PluginInfo { name: "none".into(), description: String::new() }]
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(90);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn transcript(home: &Path, id: &str) -> String {
    std::fs::read_to_string(home.join("sessions").join(id).join("transcript.json")).unwrap_or_default()
}

/// The host's side: a relay on standard input and output. Does nothing unless `a_host_bots_tasks_open_here` started it.
#[test]
fn serve_as_host() {
    let Ok(home) = std::env::var("LEEWAY_TEST_HOST_TASKS_HOME") else {
        return;
    };
    std::env::set_var("LEEWAY_HOME", &home);
    let model = ScriptedProvider::new(vec![reply("Hi, I'm Scout."), reply("Globex charges $35.")]);
    println!();
    let out = relay::output(Box::new(std::io::stdout()));
    let events = out.clone();
    let sink: Sink = Arc::new(move |v: Value| {
        if let Ok(mut w) = events.lock() {
            let _ = writeln!(w, "{}", json!({ "event": v }));
            let _ = w.flush();
        }
    });
    let backend = Arc::new(Backend::new(registry(model), plugins(), sink));
    relay::serve_with(backend, Box::new(BufReader::new(std::io::stdin())), out);
}

#[test]
fn a_host_bots_tasks_open_here() {
    let tmp = tempfile::tempdir().unwrap();
    let here = tmp.path().join("here");
    let there = tmp.path().join("there");
    for d in [&here, &there] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::env::set_var("LEEWAY_HOME", &here);
    std::env::set_var("HOME", tmp.path());
    std::fs::write(
        here.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(registry(ScriptedProvider::new(vec![])), plugins(), sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);
    call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}))
        .unwrap();

    let mut host = Command::new(std::env::current_exe().unwrap());
    host.args(["serve_as_host", "--exact", "--nocapture", "--test-threads=1"])
        .env("LEEWAY_TEST_HOST_TASKS_HOME", &there)
        .env("LEEWAY_HOME", &there);
    backend.remote_hosts().adopt("testbox", host).unwrap();
    let scout = call(
        "create_bot",
        json!({"name": "Scout", "purpose": "Watches pricing pages.",
        "workdir": {"kind": "ssh", "host": "testbox", "path": ""}}),
    )
    .unwrap();
    let chat = scout["chat"].as_str().unwrap().to_string();
    eventually("Scout's greeting on the host", || transcript(&there, &chat).contains("Scout."));
    eventually("the greeting to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());

    // A task made on the host without this window hearing of it, as the bot's chat or a routine makes one there.
    let relay = backend.remote_hosts().relay("testbox").unwrap();
    let task = relay
        .call("add_task", json!({"chat": chat, "text": "What does Globex charge?"}), Duration::from_secs(30))
        .unwrap();
    let task = task.as_str().unwrap().to_string();
    eventually("the task's answer on the host", || transcript(&there, &task).contains("Globex charges $35."));

    // The bot's tasks list it, and it opens: in the side panel and in the main view.
    let listed = call("session_threads", json!({"id": chat})).unwrap();
    assert_eq!(listed["threads"][0]["id"], task.as_str(), "{listed}");
    let shown = call("read_session", json!({"id": task})).unwrap();
    assert!(shown.to_string().contains("Globex charges $35."), "{shown}");
    let opened = call("resume_session", json!({"id": task})).unwrap();
    assert_eq!(opened["session_id"], task.as_str(), "{opened}");

    // One more made there, opened straight from its id, as a tab kept from before the app started again does.
    let other = relay.call("add_task", json!({"chat": chat, "text": "And Initech?"}), Duration::from_secs(30)).unwrap();
    let other = other.as_str().unwrap().to_string();
    eventually("the second task to end", || {
        call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty()
    });
    assert!(call("read_session", json!({"id": other})).is_ok());

    // A conversation that is nowhere says so.
    let gone = call("read_session", json!({"id": "20260101-000000-abcdef"})).unwrap_err();
    assert!(gone.contains("isn't on this computer or on a connected one"), "{gone}");

    // With the host gone, its tasks say where they are rather than that they don't exist.
    backend.remote_hosts().stop("testbox");
    eventually("the host to go", || backend.remote_hosts().relay("testbox").is_none());
    let offline = call("read_session", json!({"id": task})).unwrap_err();
    assert_eq!(offline, "This conversation is on testbox, which isn't connected. Connect to testbox to open it.");
    assert_eq!(call("resume_session", json!({"id": other})).unwrap_err(), offline);

    // The app started again: it still knows which host the tasks are on, and once the host is back they open, and
    // the task's chat (its list of tasks) is read there too.
    let again = Backend::new(registry(ScriptedProvider::new(vec![])), plugins(), Arc::new(|_| {}));
    let call = |cmd: &str, args: Value| again.call(cmd, args);
    assert_eq!(call("read_session", json!({"id": task})).unwrap_err(), offline);
    let mut host = Command::new(std::env::current_exe().unwrap());
    host.args(["serve_as_host", "--exact", "--nocapture", "--test-threads=1"])
        .env("LEEWAY_TEST_HOST_TASKS_HOME", &there)
        .env("LEEWAY_HOME", &there);
    again.remote_hosts().adopt("testbox", host).unwrap();
    let shown = call("read_session", json!({"id": other})).unwrap();
    assert_eq!(shown["thread_of"]["id"], chat.as_str(), "{shown}");
    let listed = call("session_threads", json!({"id": chat})).unwrap();
    assert_eq!(listed["threads"].as_array().unwrap().len(), 2, "{listed}");
    let opened = call("resume_session", json!({"id": task})).unwrap();
    assert_eq!(opened["session_id"], task.as_str(), "{opened}");
    again.remote_hosts().stop("testbox");
}
