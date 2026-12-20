//! A bot's routines through the backend: make one for a bot, run it, and see the run as a thread of the bot's chat
//! whose report wakes the chat; a routine that keeps failing pauses and the chat is told; a dismissed suggestion is
//! kept; removing the bot takes its routines with it.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::item::Item;
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::session::Session;
use leeway_core::testing::{reply, ScriptedProvider};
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
fn routines_run_as_threads_of_the_bot_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();

    let model = ScriptedProvider::new(vec![
        reply("Hello."),
        reply("Nothing changed on the pricing pages."),
        reply("Nightly check: nothing new."),
        reply("Your release check paused after failing three times."),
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
    let s = |action: &str, args: Value| b.call("schedules", json!({"action": action, "args": args}));
    let transcript = |sid: &str| {
        std::fs::read_to_string(home.join("sessions").join(sid).join("transcript.json")).unwrap_or_default()
    };

    let scout = call("create_bot", json!({"name": "Scout", "purpose": "Watches pricing pages."})).unwrap();
    let bot = scout["id"].as_str().unwrap().to_string();
    let chat = scout["chat"].as_str().unwrap().to_string();
    wait("the greeting", || transcript(&chat).contains("Hello."));

    // A routine is a schedule with the bot's id: it runs in the bot's project. Names are unique within the bot only.
    let draft = json!({"name": "Nightly check", "instructions": "Look over the pricing pages.", "bot": "Scout",
                       "when": {"every": "daily", "times": ["02:00"]}});
    let made = s("create", json!({"draft": draft})).unwrap();
    assert_eq!(made["bot"], bot.as_str());
    assert_eq!(made["project"], bot.as_str());
    assert!(s("create", json!({"draft": draft})).unwrap_err().contains("already a routine"));
    let plain = json!({"name": "Nightly check", "instructions": "x", "when": {"every": "daily", "times": ["03:00"]}});
    let plain = s("create", json!({"draft": plain})).unwrap();
    assert!(plain["bot"].is_null());
    assert!(s("edit", json!({"key": plain["id"], "draft": {"bot": "Scout"}})).unwrap_err().contains("when it is made"));
    s("remove", json!({"key": plain["id"]})).unwrap();
    // One for a while only: it carries its end.
    let temp = json!({"name": "Launch week", "instructions": "x", "bot": "Scout", "when": {"every": "daily", "times": ["09:00"]},
                      "ends": "2099-01-01T09:00"});
    let temp = s("create", json!({"draft": temp})).unwrap();
    assert!(temp["ends_at"].as_f64().is_some() && temp["ended"] == false);
    s("remove", json!({"key": temp["id"]})).unwrap();
    let id = made["id"].as_str().unwrap().to_string();

    // Run it now: the run is a thread of the bot's chat, and its report wakes the chat, which passes it on.
    let run = || -> Value {
        let list = s("list", json!({})).unwrap();
        let sch = list["schedules"].as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).cloned().unwrap();
        sch["runs"].as_array().unwrap().last().cloned().unwrap_or(Value::Null)
    };
    s("run_now", json!({"key": id})).unwrap();
    wait("the run", || run()["status"] == "done");
    let session = run()["session"].as_str().unwrap().to_string();
    let meta = Session::open(&home.join("sessions").join(&session)).unwrap().load_meta().unwrap();
    assert_eq!(meta.thread_of.as_deref(), Some(chat.as_str()));
    assert_eq!(meta.project.as_deref(), Some(bot.as_str()));
    assert_eq!(meta.schedule.as_deref(), Some(id.as_str()));
    let links = leeway_core::thread::Links::load(&home.join("sessions").join(&chat));
    assert!(links.threads.iter().any(|l| l.id == session), "{links:?}");
    let first = model.requests()[1].iter().find_map(|i| match i {
        Item::User { .. } if i.text().contains("[Routine") => Some(i.text()),
        _ => None,
    });
    assert!(first.expect("the run's message").ends_with("Look over the pricing pages."));
    wait("the chat to take the report", || transcript(&chat).contains("Nightly check: nothing new."));
    let shown = call("resume_session", json!({"id": chat})).unwrap();
    assert!(
        shown["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "report" && e["title"].as_str().unwrap_or("").starts_with("Nightly check · ")),
        "{shown}"
    );
    // The chat's thread list holds it; the chats list doesn't.
    let chats = call("list_sessions", json!({})).unwrap();
    assert!(!chats.to_string().contains(&session));

    // A routine whose runs fail three times in a row pauses, and the bot's chat is told.
    let broken = json!({"name": "Release check", "instructions": "x", "bot": bot, "model": "nope/x",
                        "when": {"every": "daily", "times": ["04:00"]}});
    let broken = s("create", json!({"draft": broken})).unwrap();
    let key = broken["id"].as_str().unwrap().to_string();
    let get = |key: &str| -> Value {
        let list = s("list", json!({})).unwrap();
        list["schedules"].as_array().unwrap().iter().find(|x| x["id"] == key).cloned().unwrap()
    };
    for n in 1..=3 {
        s("run_now", json!({"key": key})).unwrap();
        wait("a failed run", || {
            let runs = get(&key)["runs"].as_array().unwrap().clone();
            runs.len() == n && runs[n - 1]["status"] == "failed"
        });
    }
    let after = get(&key);
    assert_eq!(after["paused"], true, "{after}");
    assert!(after["next_run"].is_null());
    wait("the chat to hear of the pause", || transcript(&chat).contains("paused after failing three times"));
    assert!(transcript(&chat).contains("failed 3 times in a row"));

    // A dismissed suggestion is kept on the bot.
    let row = call("bot_dismiss", json!({"id": bot, "key": "abc123"})).unwrap();
    assert_eq!(row["dismissed"], json!(["abc123"]));
    call("bot_dismiss", json!({"id": bot, "key": "abc123"})).unwrap();
    assert_eq!(call("list_bots", json!({})).unwrap()[0]["dismissed"], json!(["abc123"]));

    // Removing the bot takes its routines with it.
    call("remove_bot", json!({"id": bot})).unwrap();
    assert!(s("list", json!({})).unwrap()["schedules"].as_array().unwrap().is_empty());
}

#[test]
fn a_suggested_routine_is_checked() {
    let ok = leeway_app::routines::checked(&json!({
        "name": " Monday  summary ", "instructions": "Summarise.",
        "when": {"every": "weekly", "days": ["mon"], "times": ["9:00"]}
    }))
    .unwrap();
    assert_eq!(ok.0, "Monday summary");
    assert_eq!(ok.2.describe(), "every Mon at 09:00");
    assert!(leeway_app::routines::checked(
        &json!({"name": "x", "instructions": "y", "when": {"every": "interval", "minutes": 1}})
    )
    .is_err());
    assert!(leeway_app::routines::checked(
        &json!({"name": "x", "instructions": " ", "when": {"every": "hourly", "minute": 0}})
    )
    .is_err());
    assert!(leeway_app::routines::checked(
        &json!({"name": "x", "instructions": "y", "when": {"every": "fortnightly"}})
    )
    .is_err());

    // A routine for a while only: it ends at a time on this computer's clock.
    let daily = json!({"every": "daily", "times": ["09:00"]});
    let ends = leeway_app::routines::checked(
        &json!({"name": "x", "instructions": "y", "when": daily, "ends": "2027-01-15T18:00"}),
    )
    .unwrap()
    .3;
    let tz = jiff::tz::TimeZone::system();
    assert_eq!(ends, Some(leeway_app::schedules::parse_end("2027-01-15T18:00", &tz).unwrap()));
    assert_eq!(
        leeway_app::routines::checked(&json!({"name": "x", "instructions": "y", "when": daily})).unwrap().3,
        None
    );
    assert!(leeway_app::routines::checked(&json!({"name": "x", "instructions": "y", "when": daily, "ends": "soon"}))
        .is_err());
}
