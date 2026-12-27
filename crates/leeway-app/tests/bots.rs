//! Bots through the backend: add one (its home folder is made, its purpose and picture kept in bot.json), see it start
//! its one chat with a greeting, list it apart from projects' own list, and remove it (its home folder stays).
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::Arc;

#[test]
fn bots_are_projects_of_kind_bot() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();

    let model = ScriptedProvider::new(vec![reply("Hello.")]);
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
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    // A purpose is needed; the home folder defaults to ~/leeway-bots/NAME and is made.
    assert!(call("create_bot", json!({"name": "Scout", "purpose": "  "})).unwrap_err().contains("what the bot is for"));
    let scout = call(
        "create_bot",
        json!({"name": "Scout", "purpose": " Watches pricing pages. ", "picture": {"kind": "icon", "name": "avatar-atlas"}, "model": "scripted/m"}),
    )
    .unwrap();
    let id = scout["id"].as_str().unwrap().to_string();
    assert_eq!(scout["kind"], "bot");
    assert_eq!(scout["purpose"], "Watches pricing pages.");
    assert_eq!(scout["picture"], json!({"kind": "icon", "name": "avatar-atlas"}));
    assert_eq!(scout["model"], "scripted/m");
    let folder = tmp.path().join("leeway-bots").join("scout");
    assert!(folder.is_dir());
    assert_eq!(scout["workdir"]["path"], folder.canonicalize().unwrap().to_string_lossy().as_ref());
    let saved = home.join("projects").join(&id).join("bot.json");
    assert!(std::fs::read_to_string(&saved).unwrap().contains("avatar-atlas"));

    // The bot starts at once: its one chat is made, named after it, and greets before the person writes. The window
    // shows the greeting; the app's ask that started it is a note for the Verbose view.
    let chat = scout["chat"].as_str().expect("the bot's chat").to_string();
    assert_eq!(call("bot_chat", json!({"id": "Scout"})).unwrap(), chat.as_str());
    for _ in 0..200 {
        if !call("running_sessions", json!({})).unwrap().as_array().unwrap().iter().any(|v| v == chat.as_str()) {
            let t =
                std::fs::read_to_string(home.join("sessions").join(&chat).join("transcript.json")).unwrap_or_default();
            if t.contains("Hello.") {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let shown = call("resume_session", json!({"id": chat})).unwrap();
    assert_eq!(shown["title"], "Scout");
    assert_eq!(shown["project"], id.as_str());
    let kinds: Vec<&str> =
        shown["history"].as_array().unwrap().iter().map(|e| e["kind"].as_str().unwrap_or("")).collect();
    assert!(!kinds.contains(&"user"), "{kinds:?}");
    assert!(shown["history"].as_array().unwrap().iter().any(|e| e["kind"] == "assistant" && e["text"] == "Hello."));

    // A bot on an SSH host is made only while the host is connected (see host_bots.rs); names are shared with projects.
    assert!(call(
        "create_bot",
        json!({"name": "Far", "purpose": "p", "workdir": {"kind": "ssh", "host": "box", "path": "/srv"}})
    )
    .unwrap_err()
    .contains("isn't connected"));
    assert_eq!(call("list_bots", json!({})).unwrap().as_array().unwrap().len(), 1);
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    call("create_project", json!({"name": "Billing", "workdir": {"kind": "local", "path": work}})).unwrap();
    assert!(call("create_bot", json!({"name": "billing", "purpose": "p"})).unwrap_err().contains("already a project"));
    assert!(call("create_project", json!({"name": "SCOUT", "workdir": {"kind": "local", "path": work}}))
        .unwrap_err()
        .contains("already a bot"));

    // list_bots has only bots; list_projects marks the bot so the window can keep it off the projects list.
    let bots = call("list_bots", json!({})).unwrap();
    assert_eq!(bots.as_array().unwrap().len(), 1);
    assert_eq!(bots[0]["name"], "Scout");
    assert_eq!(bots[0]["chat"], chat.as_str());
    let projects = call("list_projects", json!({})).unwrap();
    let kinds: Vec<_> =
        projects.as_array().unwrap().iter().map(|p| p["kind"].as_str().unwrap_or("project").to_string()).collect();
    assert_eq!(kinds.len(), 2);
    assert!(kinds.contains(&"bot".to_string()) && kinds.contains(&"project".to_string()));
    assert_eq!(call("get_bot", json!({"id": "scout"})).unwrap()["id"], id.as_str());
    assert!(call("get_bot", json!({"id": "Billing"})).unwrap_err().contains("no bot"));

    // A chat in the bot starts in its home folder and counts as the bot's.
    let opened = call("new_session", json!({"project": id})).unwrap();
    assert_eq!(opened["workdir"], folder.canonicalize().unwrap().to_string_lossy().as_ref());

    // A chat in the bot follows its permission setting: Allow safe, ask otherwise (Auto-approve) to begin with.
    assert_eq!(opened["permission"], "auto");
    assert_eq!(scout["permissions"], "allow_safe");
    assert_eq!(scout["paused"], false);

    // Settings: name, purpose, picture, permissions, model and pause, each checked.
    let avatar = call("update_bot", json!({"id": id, "picture": {"kind": "icon", "name": "avatar-lumen"}})).unwrap();
    assert_eq!(avatar["picture"], json!({"kind": "icon", "name": "avatar-lumen"}));
    assert!(std::fs::read_to_string(&saved).unwrap().contains("avatar-lumen"));
    assert!(call("update_bot", json!({"id": id, "picture": {"kind": "icon", "name": "avatar-fake"}})).is_err());
    assert!(call("update_bot", json!({"id": id, "picture": {"kind": "icon", "name": "search"}})).is_ok());
    assert!(call("update_bot", json!({"id": id, "picture": {"kind": "letter", "tone": 1}})).is_ok());
    let png = "data:image/png;base64,iVBORw0KGgo=";
    let edited = call(
        "update_bot",
        json!({"id": id, "name": "Scout 2", "purpose": "Watches launches.", "picture": {"kind": "image", "data": png},
               "permissions": "always_allow", "paused": true, "model": null}),
    )
    .unwrap();
    assert_eq!(edited["name"], "Scout 2");
    assert_eq!(edited["purpose"], "Watches launches.");
    assert_eq!(edited["picture"], json!({"kind": "image", "data": png}));
    assert_eq!(edited["permissions"], "always_allow");
    assert_eq!(edited["paused"], true);
    assert!(edited["model"].is_null());
    assert_eq!(call("new_session", json!({"project": id})).unwrap()["permission"], "bypass");
    assert!(call("update_bot", json!({"id": id, "purpose": " "})).is_err());
    assert!(
        call("update_bot", json!({"id": id, "picture": {"kind": "image", "data": "data:text/html;base64,x"}})).is_err()
    );
    assert!(call("update_bot", json!({"id": id, "name": "Billing"})).unwrap_err().contains("already"));
    let back = call("update_bot", json!({"id": id, "name": "Scout", "paused": false, "model": "scripted/m"})).unwrap();
    assert_eq!(
        (back["name"].as_str(), back["paused"].as_bool(), back["model"].as_str()),
        (Some("Scout"), Some(false), Some("scripted/m"))
    );
    assert_eq!(back["purpose"], "Watches launches.");
    // Its own voice model, and back to the one in Settings > Voice.
    assert!(back["voice_model"].is_null());
    let own = call("update_bot", json!({"id": id, "voice_model": "openai/gpt-realtime"})).unwrap();
    assert_eq!(own["voice_model"], "openai/gpt-realtime");
    assert_eq!(call("update_bot", json!({"id": id, "name": "Scout"})).unwrap()["voice_model"], "openai/gpt-realtime");
    assert!(call("update_bot", json!({"id": id, "voice_model": null})).unwrap()["voice_model"].is_null());

    // Remove: bot.json goes, the home folder stays; a project can't be removed as a bot.
    assert!(call("remove_bot", json!({"id": "Billing"})).is_err());
    call("remove_bot", json!({"id": id})).unwrap();
    assert!(!home.join("projects").join(&id).join("bot.json").exists());
    assert!(folder.is_dir());
    assert_eq!(call("list_bots", json!({})).unwrap(), json!([]));
}
