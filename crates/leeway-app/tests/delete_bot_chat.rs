//! Deleting a bot's chat through the backend: nothing goes on pointing at the deleted chat. The bot lists with no
//! chat, its notifications from that chat are gone, and opening it again starts a new chat with a new greeting.
//! Deleting a session also waits for workers of it that were let go a moment ago and are still starting.
#![allow(clippy::unwrap_used)]

use leeway_app::notifications::{self, Note, Prefs, Priority, Store};
use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::{Provider, ProviderError, Response};
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

// The tests set the home folder for the whole process, so they run one at a time.
static ONE: Mutex<()> = Mutex::new(());

fn one() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

#[path = "common/poll.rs"]
mod poll;
use poll::wait;

fn backend(replies: Vec<Result<Response, ProviderError>>) -> Backend {
    let model = ScriptedProvider::new(replies);
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let sink: Sink = Arc::new(|_: Value| {});
    Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink)
}

#[test]
fn a_deleted_bot_chat_leaves_nothing_pointing_at_it() {
    let _one = one();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();

    let b = backend(vec![reply("Hello, I'm Scout."), reply("Hello again, I'm Scout.")]);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let transcript = |sid: &str| {
        std::fs::read_to_string(home.join("sessions").join(sid).join("transcript.json")).unwrap_or_default()
    };
    let idle = |sid: &str| call("read_session", json!({"id": sid})).is_ok_and(|v| v["busy"] == false);

    let scout = call("create_bot", json!({"name": "Scout", "purpose": "Watches pricing pages."})).unwrap();
    let bot = scout["id"].as_str().unwrap().to_string();
    let chat = scout["chat"].as_str().unwrap().to_string();
    wait("the greeting", || transcript(&chat).contains("I'm Scout.") && idle(&chat));

    // The bot told the person something from its chat.
    let path = notifications::default_path();
    Store::update(&path, |s| {
        let note = Note {
            bot: bot.clone(),
            bot_name: "Scout".into(),
            session: chat.clone(),
            title: "Prices changed".into(),
            body: String::new(),
            priority: Priority::Low,
            group: String::new(),
        };
        s.add(note, &Prefs::default(), leeway_core::util::now());
        Ok(())
    })
    .unwrap();
    assert_eq!(call("notifications", json!({})).unwrap()["items"].as_array().unwrap().len(), 1);

    // The real Settings save path suppresses a pending notification before
    // delivery, keeps its history, and never replays it when switched back On.
    let mut settings = leeway_app::settings::DesktopSettings::load(&home);
    settings.notifications.bots.insert(bot.clone(), notifications::BotSetting::Off);
    b.save_settings(settings.clone(), Default::default()).unwrap();
    assert_eq!(call("notifications_due", json!({"looking":null})).unwrap(), json!([]));
    let muted = call("notifications", json!({})).unwrap();
    assert_eq!(muted["unread"], 0);
    assert_eq!(muted["items"][0]["state"], "listed");
    settings.notifications.bots.remove(&bot);
    b.save_settings(settings, Default::default()).unwrap();
    assert_eq!(call("notifications_due", json!({"looking":null})).unwrap(), json!([]));
    assert_eq!(call("notifications", json!({})).unwrap()["items"].as_array().unwrap().len(), 1);

    // The person has the chat open, then deletes it.
    call("resume_session", json!({"id": chat})).unwrap();
    call("delete_session", json!({"id": chat})).unwrap();
    assert!(!home.join("sessions").join(&chat).exists());

    // The bot has no chat now, wherever it's read, so the window stops asking for the deleted one.
    assert_eq!(call("get_bot", json!({"id": bot})).unwrap()["chat"], Value::Null);
    let bots = call("list_bots", json!({})).unwrap();
    assert_eq!(bots[0]["chat"], Value::Null, "{bots}");
    let saved = std::fs::read_to_string(home.join("projects").join(&bot).join("bot.json")).unwrap_or_default();
    assert!(!saved.contains(&chat), "{saved}");
    assert!(call("session_threads", json!({"id": chat})).is_err());
    assert!(call("notifications", json!({})).unwrap()["items"].as_array().unwrap().is_empty());

    // Opening the bot again starts a new chat, with a new greeting.
    let fresh = call("bot_chat", json!({"id": bot})).unwrap().as_str().unwrap().to_string();
    assert_ne!(fresh, chat);
    wait("the new greeting", || transcript(&fresh).contains("Hello again") && idle(&fresh));
    assert_eq!(call("get_bot", json!({"id": bot})).unwrap()["chat"], fresh.as_str());
    assert_eq!(call("bot_chat", json!({"id": bot})).unwrap(), fresh.as_str());
}

#[test]
fn a_chat_whose_folder_is_gone_is_no_chat() {
    let _one = one();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();

    let b = backend(vec![reply("Hi."), reply("Hi again.")]);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let made = call("create_bot", json!({"name": "Ledger", "purpose": "Keeps the books."})).unwrap();
    let (bot, chat) = (made["id"].as_str().unwrap().to_string(), made["chat"].as_str().unwrap().to_string());
    wait("the greeting", || {
        call("read_session", json!({"id": chat}))
            .is_ok_and(|v| v["busy"] == false && v["history"].as_array().is_some_and(|h| !h.is_empty()))
    });
    // Removed outside the app (by hand, or by another program).
    std::fs::remove_dir_all(home.join("sessions").join(&chat)).unwrap();
    assert_eq!(call("get_bot", json!({"id": bot})).unwrap()["chat"], Value::Null);
}

#[test]
fn deleting_waits_for_workers_still_starting() {
    let _one = one();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let workdir = work.display().to_string();

    let b = backend((0..40).map(|i| reply(&format!("Reply {i}."))).collect());
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let mut ids = vec![];
    for _ in 0..10 {
        call("new_session", json!({"workdir": workdir})).unwrap();
        call("send_message", json!({"text": "hello"})).unwrap();
        let id = loop {
            let rows = call("list_sessions", json!({"include_archived": true})).unwrap();
            if let Some(id) = rows
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|r| r["id"].as_str())
                .find(|id| !ids.contains(&id.to_string()))
            {
                break id.to_string();
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        wait("the reply", || call("read_session", json!({"id": id})).is_ok_and(|v| v["busy"] == false));
        ids.push(id);
    }
    // Each session is opened (its agent starts in the background) and at once another is shown, which lets the
    // first go while it may still be starting; the first is deleted straight after.
    for (i, id) in ids.iter().enumerate() {
        call("resume_session", json!({"id": id})).unwrap();
        call("new_session", json!({"workdir": workdir})).unwrap();
        call("delete_session", json!({"id": id})).unwrap_or_else(|e| panic!("deleting session {i}: {e}"));
        assert!(!home.join("sessions").join(id).exists(), "session {i} came back");
    }
}
