//! The message box through the backend the windows share: the slash menu, the @ menu's files and the session's
//! own permission mode.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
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
fn slash_menu_files_and_permission_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(home.join("skills/greet")).unwrap();
    std::fs::write(
        home.join("skills/greet/SKILL.md"),
        "---\nname: greet\ndescription: Say hello nicely\n---\nHello.\n",
    )
    .unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(work.join("src/lib")).unwrap();
    std::fs::create_dir_all(work.join("node_modules/pkg")).unwrap();
    std::fs::write(work.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(work.join("src/lib/parse.rs"), "pub fn parse() {}\n").unwrap();
    std::fs::write(work.join("README.md"), "# Hi\n").unwrap();
    std::fs::write(work.join("node_modules/pkg/index.js"), "x").unwrap();

    let provider = ScriptedProvider::new(vec![
        tool_call("c1", "bash", json!({"command": "touch one.txt", "description": "first"})),
        reply("Asked first."),
        tool_call("c2", "bash", json!({"command": "echo two", "description": "second"})),
        reply("Ran it."),
    ]);
    let p = provider.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let p = p.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(p.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let backend = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);

    // Nothing is open yet.
    assert!(call("slash_commands", json!({})).is_err());
    assert!(call("set_permission", json!({"mode": "ask"})).is_err());

    call(
        "save_settings",
        json!({"settings": {"permissions": "bypass", "session": {"titles": false, "suggestions": false}}, "keys": {}}),
    )
    .unwrap();
    let opened = call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    assert_eq!(opened["permission"], "bypass", "a new session follows the setting");

    // The slash menu: Leeway's own commands, then the skills.
    let slash = call("slash_commands", json!({})).unwrap();
    let names: Vec<&str> = slash.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names[..3], ["undo", "compact", "fork"]);
    let greet = slash.as_array().unwrap().iter().find(|c| c["name"] == "greet").expect("the skill is offered");
    assert_eq!((greet["description"].as_str(), greet["kind"].as_str()), (Some("Say hello nicely"), Some("yours")));

    // The @ menu: files and folders of the working folder, without the big folders a walk skips.
    let found = |q: &str| -> Vec<String> {
        let v = call("files", json!({"action": "mention", "args": {"query": q}})).unwrap();
        v["found"].as_array().unwrap().iter().map(|m| m["insert"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(found(""), ["src/", "README.md", "src/lib/", "src/main.rs", "src/lib/parse.rs"]);
    assert_eq!(found("parse")[0], "src/lib/parse.rs");
    assert!(found("index").is_empty());
    // A file made a moment ago may wait for the next walk; the menu stays fast meanwhile.
    std::fs::write(work.join("new.rs"), "").unwrap();
    assert!(found("new.rs").len() <= 1);

    // The session's own mode: ask before each tool call, though the setting says not to.
    assert!(call("set_permission", json!({"mode": "maybe"})).unwrap_err().contains("auto, bypass or ask"));
    assert_eq!(call("set_permission", json!({"mode": "ask"})).unwrap(), "ask");
    call("send_message", json!({"text": "run it"})).unwrap();
    let seen = until(&rx, "approval");
    let worker = seen.last().unwrap()["worker"].as_u64().unwrap();
    call("answer_approval", json!({"worker": worker, "allow": true})).unwrap();
    until(&rx, "turn_end");

    // Back to running tools without asking: the next call runs straight away.
    assert_eq!(call("set_permission", json!({"mode": "bypass"})).unwrap(), "bypass");
    call("send_message", json!({"text": "again"})).unwrap();
    let seen = until(&rx, "turn_end");
    assert!(!seen.iter().any(|e| e["kind"] == "approval"), "{seen:?}");
    assert!(seen.iter().any(|e| e["kind"] == "tool_end" && e["ok"] == true), "{seen:?}");

    // Another session starts from the setting again.
    let other = call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    assert_eq!(other["permission"], "bypass");
}
