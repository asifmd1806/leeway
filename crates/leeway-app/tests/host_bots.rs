//! A bot made on an SSH host: its copy, chat, memory and runs are the host's, and this computer keeps its entry and
//! settings. With "Keep running when this computer is off", the host runs its routines by itself, and their runs
//! come back here.
//!
//! The host is this test program run again as a relay (`serve_as_bot_host`), with its own Leeway folder.

use leeway_app::relay;
use leeway_app::schedules::Schedules;
use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn registry(script: ScriptedProvider) -> BaseRegistry {
    Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = script.clone();
        r.add_provider("scripted", Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)));
        Ok(r)
    })
}

fn plugins() -> Vec<PluginInfo> {
    vec![PluginInfo { name: "none".into(), description: String::new() }]
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The host's side: a relay on standard input and output. Does nothing unless `a_bot_runs_on_its_host` started it.
#[test]
fn serve_as_bot_host() {
    let Ok(home) = std::env::var("LEEWAY_TEST_BOT_HOST_HOME") else {
        return;
    };
    std::env::set_var("LEEWAY_HOME", &home);
    let script = ScriptedProvider::new(vec![
        reply("Hi, I'm Scout, on the host."),
        reply("Routine done on the host."),
        reply("Passed on."),
        reply("Passed on."),
    ]);
    println!();
    let out = relay::output(Box::new(std::io::stdout()));
    let events = out.clone();
    let sink: Sink = Arc::new(move |v: Value| {
        if let Ok(mut w) = events.lock() {
            let _ = writeln!(w, "{}", json!({ "event": v }));
            let _ = w.flush();
        }
    });
    let backend = Arc::new(Backend::new(registry(script), plugins(), sink));
    relay::serve_with(backend, Box::new(BufReader::new(std::io::stdin())), out);
}

#[test]
fn a_bot_runs_on_its_host() {
    let tmp = tempfile::tempdir().unwrap();
    let here = tmp.path().join("here");
    let there = tmp.path().join("there");
    for d in [&here, &there] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::env::set_var("LEEWAY_HOME", &here);
    std::env::set_var("HOME", tmp.path());
    std::fs::write(here.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#).unwrap();
    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(registry(ScriptedProvider::new(vec![reply("Hi, I'm Ledger.")])), plugins(), sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);
    call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}})).unwrap();

    // A bot on this computer, so the host's copy has another bot to know about.
    call("create_bot", json!({"name": "Ledger", "purpose": "Keeps the books."})).unwrap();

    // Without the host connected, a bot can't be made there.
    let draft = json!({"name": "Scout", "purpose": "Watches pricing pages.",
        "workdir": {"kind": "ssh", "host": "testbox", "path": ""}});
    assert!(call("create_bot", draft.clone()).unwrap_err().contains("isn't connected"));
    assert_eq!(call("list_bots", json!({})).unwrap().as_array().unwrap().len(), 1);

    let mut host = Command::new(std::env::current_exe().unwrap());
    host.args(["serve_as_bot_host", "--exact", "--nocapture", "--test-threads=1"])
        .env("LEEWAY_TEST_BOT_HOST_HOME", &there)
        .env("LEEWAY_HOME", &there);
    backend.remote_hosts().adopt("testbox", host).unwrap();

    // Made on the host: its folder, its copy (a bot there) and its chat, which greets the person there.
    let scout = call("create_bot", draft).unwrap();
    let bot = scout["id"].as_str().unwrap().to_string();
    assert_eq!(scout["workdir"]["kind"], "ssh");
    let home = scout["workdir"]["path"].as_str().unwrap().to_string();
    assert!(home.ends_with("/leeway-bots/scout"), "{home}");
    let chat = scout["chat"].as_str().unwrap().to_string();
    let relay = backend.remote_hosts().relay("testbox").unwrap();
    let theirs = relay.call("list_bots", json!({}), Duration::from_secs(10)).unwrap();
    let theirs = theirs.as_array().unwrap();
    assert_eq!(theirs.len(), 1);
    assert_eq!((theirs[0]["name"].as_str(), theirs[0]["chat"].as_str()), (Some("Scout"), Some(chat.as_str())));
    let their_id = theirs[0]["id"].as_str().unwrap().to_string();
    assert!(there.join("sessions").join(&chat).exists(), "the chat is kept on the host");
    assert!(!here.join("sessions").join(&chat).exists(), "and not here");
    assert_eq!(call("bot_chat", json!({"id": bot})).unwrap(), json!(chat));
    let rows = call("list_sessions", json!({"project": bot})).unwrap();
    assert!(rows.as_array().unwrap().iter().any(|r| r["id"] == chat.as_str()), "{rows}");

    // The host's copy knows the other bots, and follows changes made here.
    let copy_file = there.join("projects").join(&their_id).join("bot.json");
    let copy = || serde_json::from_str::<Value>(&std::fs::read_to_string(&copy_file).unwrap()).unwrap();
    eventually("the host's copy to know Ledger", || copy()["roster"] == json!([{"name": "Ledger", "purpose": "Keeps the books."}]));
    call("update_bot", json!({"id": bot, "purpose": "Watches pricing pages daily.", "permissions": "always_allow"})).unwrap();
    eventually("the change to reach the host", || {
        copy()["purpose"] == "Watches pricing pages daily." && copy()["permissions"] == "always_allow"
    });

    // Its memory is the host's.
    let mem = call("project_page", json!({"action": "memory", "args": {"project": bot}})).unwrap();
    assert!(mem["dir"].as_str().unwrap().starts_with(there.to_str().unwrap()), "{mem}");

    // Keep running: the host gets the bot's routines and runs them by itself; their runs come back here.
    assert!(call("update_bot", json!({"id": "Ledger", "keep_running": true})).is_err(), "only a bot on a host");
    call("update_bot", json!({"id": bot, "keep_running": true})).unwrap();
    assert_eq!(call("get_bot", json!({"id": bot})).unwrap()["keep_running"], true);
    let routine = call("schedules", json!({"action": "create", "args": {"draft": {"name": "Daily check",
        "instructions": "Look over the pricing pages.", "bot": bot, "when": {"every": "daily", "times": ["3:00"]}}}}))
    .unwrap();
    let rid = routine["id"].as_str().unwrap().to_string();
    backend.start_scheduler("app");
    let kept = there.join("kept-routines.json");
    eventually("the host to get the routine", || {
        Schedules::load(&kept).is_ok_and(|all| all.get(&rid).is_some_and(|s| s.bot.as_deref() == Some(their_id.as_str())))
    });
    // It comes due on the host.
    Schedules::update(&kept, |all| {
        let s = all.schedules.iter_mut().find(|s| s.id == rid).unwrap();
        s.next_run = Some(leeway_core::util::now() - 1.0);
        Ok(())
    })
    .unwrap();
    let local_path = here.join("schedules.json");
    let last = || Schedules::load(&local_path).unwrap().get(&rid).and_then(|s| s.runs.last().cloned());
    eventually("the host's run to come back here", || last().is_some_and(|r| r.status == "done"));
    let run = last().unwrap();
    assert_eq!(run.summary.as_deref(), Some("Routine done on the host."));
    assert_eq!(run.runner.as_deref(), Some("host:testbox"));
    assert!(there.join("sessions").join(run.session.as_deref().unwrap()).exists(), "the run's session is the host's");

    // Off again: the host lets the routine go.
    call("update_bot", json!({"id": bot, "keep_running": false})).unwrap();
    eventually("the host to drop the routine", || Schedules::load(&kept).is_ok_and(|all| all.schedules.is_empty()));

    // Removing the bot here removes the host's copy too.
    call("remove_bot", json!({"id": bot})).unwrap();
    let theirs = relay.call("list_bots", json!({}), Duration::from_secs(10)).unwrap();
    assert_eq!(theirs, json!([]));
}
