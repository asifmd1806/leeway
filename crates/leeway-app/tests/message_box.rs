//! The message box through the backend the windows share: the slash menu, the @ menu's files and the session's
//! own permission mode.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{ScriptedProvider, call as tool_call, reply};
use serde_json::{Value, json};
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

    let mut first = tool_call("c1", "bash", json!({"command": "touch one.txt", "description": "first"})).unwrap();
    first.items.extend(
        tool_call("c1b", "bash", json!({"command": "touch other.txt", "description": "second queued"})).unwrap().items,
    );
    let provider = ScriptedProvider::new(vec![
        Ok(first),
        // An OpenAI-compatible provider can reuse a call id after returning another model response.
        tool_call("c1", "bash", json!({"command": "touch reused.txt", "description": "new response with reused id"})),
        reply("Asked first."),
        tool_call("c2", "bash", json!({"command": "echo two", "description": "second"})),
        reply("Ran it."),
        tool_call("c3", "bash", json!({"command": "echo PASSWORD=short; exit 7", "description": "failing command"})),
        reply("It failed."),
        tool_call("c4", "bash", json!({"command": "touch declined.txt", "description": "ask again"})),
        reply("It was declined."),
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
    let id = seen.iter().find(|e| e["kind"] == "session").unwrap()["id"].as_str().unwrap().to_string();
    let worker = seen.last().unwrap()["worker"].as_u64().unwrap();
    assert_eq!(seen.last().unwrap()["call_id"], "c1");
    let first_approval = seen.last().unwrap()["approval_id"].as_str().unwrap().to_string();
    let shown = call("resume_session", json!({"id": id})).unwrap();
    assert_eq!(shown["asking"]["call_id"], "c1");
    assert_eq!(shown["asking"]["approval_id"], first_approval);
    assert_eq!(shown["doing"]["call_id"], "c1");
    let first_response = shown["doing"]["response_turn"].as_u64().unwrap();
    call("answer_approval", json!({"worker": worker, "allow": true, "call_id": "c1", "approval_id": first_approval}))
        .unwrap();
    let second = until(&rx, "approval");
    assert_eq!(second.last().unwrap()["call_id"], "c1b");
    let second_approval = second.last().unwrap()["approval_id"].as_str().unwrap().to_string();
    assert_ne!(first_approval, second_approval);
    assert_eq!(second.last().unwrap()["worker"], worker);
    let shown = call("resume_session", json!({"id": id})).unwrap();
    assert_eq!(shown["asking"]["call_id"], "c1b");
    assert_eq!(shown["doing"]["call_id"], "c1b");
    assert_eq!(shown["doing"]["response_turn"], first_response);
    assert_eq!(shown["asking"]["args"]["command"], "touch other.txt");
    // A second client still showing c1 cannot approve c1b, even with the same active worker ID.
    let stale = call("answer_approval", json!({"worker": worker, "allow": true, "call_id":"c1"})).unwrap();
    assert_eq!(stale, false);
    assert_eq!(call("resume_session", json!({"id": id})).unwrap()["asking"]["call_id"], "c1b");
    call("answer_approval", json!({"worker": worker, "allow": false, "call_id":"c1b", "approval_id": second_approval}))
        .unwrap();
    let reused = until(&rx, "approval");
    assert_eq!(reused.last().unwrap()["call_id"], "c1");
    let reused_approval = reused.last().unwrap()["approval_id"].as_str().unwrap().to_string();
    assert_ne!(first_approval, reused_approval);
    let later = call("resume_session", json!({"id": id})).unwrap();
    assert_eq!(later["asking"]["approval_id"], reused_approval);
    assert!(later["doing"]["response_turn"].as_u64().unwrap() > first_response);
    // The provider has reused c1, but the approval request is different; the previous button cannot answer it.
    assert_eq!(
        call("answer_approval", json!({"worker": worker, "allow": true, "call_id":"c1", "approval_id":first_approval}))
            .unwrap(),
        false
    );
    assert_eq!(call("resume_session", json!({"id": id})).unwrap()["asking"]["approval_id"], reused_approval);
    assert_eq!(
        call(
            "answer_approval",
            json!({"worker": worker, "allow": false, "call_id":"c1", "approval_id":reused_approval})
        )
        .unwrap(),
        true
    );
    until(&rx, "turn_end");
    assert!(work.join("one.txt").is_file());
    assert!(!work.join("other.txt").exists());
    assert!(!work.join("reused.txt").exists());

    // Back to running tools without asking: the next call runs straight away.
    assert_eq!(call("set_permission", json!({"mode": "bypass"})).unwrap(), "bypass");
    call("send_message", json!({"text": "again"})).unwrap();
    let seen = until(&rx, "turn_end");
    assert!(!seen.iter().any(|e| e["kind"] == "approval"), "{seen:?}");
    assert!(seen.iter().any(|e| e["kind"] == "tool_end" && e["ok"] == true), "{seen:?}");

    call("send_message", json!({"text":"test failure"})).unwrap();
    let seen = until(&rx, "turn_end");
    let failed = seen.iter().find(|e| e["kind"] == "tool_end").unwrap();
    assert_eq!(failed["call_id"], "c3");
    assert_eq!(failed["outcome"], "failed");
    assert!(
        !seen
            .iter()
            .filter(|e| ["tool_start", "tool_end"].contains(&e["kind"].as_str().unwrap_or("")))
            .any(|e| e.to_string().contains("PASSWORD=short")),
        "{seen:?}"
    );
    assert!(provider.requests().last().unwrap().iter().any(|i| i.text().contains("PASSWORD=short")));
    call("set_permission", json!({"mode":"ask"})).unwrap();
    call("send_message", json!({"text":"ask again"})).unwrap();
    let seen = until(&rx, "approval");
    let worker = seen.last().unwrap()["worker"].as_u64().unwrap();
    call("answer_approval", json!({"worker":worker,"allow":false})).unwrap();
    let seen = until(&rx, "turn_end");
    assert!(seen.iter().any(|e| e["kind"] == "tool_end" && e["outcome"] == "declined"));
    assert!(!work.join("declined.txt").exists());

    // Another session starts from the setting again.
    let other = call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    assert_eq!(other["permission"], "bypass");
    let resumed = call("resume_session", json!({"id": id})).unwrap();
    let history = resumed["history"].as_array().unwrap();
    let reused_outcomes: Vec<&str> =
        history.iter().filter(|e| e["call_id"] == "c1").filter_map(|e| e["outcome"].as_str()).collect();
    assert_eq!(reused_outcomes, ["succeeded", "declined"]);
    assert!(history.iter().any(|e| e["call_id"] == "c3" && e["outcome"] == "failed"));
    assert!(history.iter().any(|e| e["call_id"] == "c4" && e["outcome"] == "declined"));
    assert!(!history.iter().filter(|e| e["kind"] == "tool").any(|e| e.to_string().contains("PASSWORD=short")));
}
