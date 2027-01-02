//! The Security workbench through the backend the windows share: the engagement is engagement.md in the project
//! folder, the panel reads it, and arbitrary execution calls are stopped before they run in every approval mode.
//! The bounded local review tool reads only explicitly listed prepared files.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn until(rx: &mpsc::Receiver<Value>, kind: &str) -> Vec<Value> {
    let mut seen = vec![];
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(30)).expect("events");
        let done = ev["kind"] == kind;
        seen.push(ev);
        if done {
            return seen;
        }
    }
}

fn no_plugins() -> Vec<Box<dyn Plugin>> {
    vec![]
}

#[test]
fn offline_review_blocks_execution_and_unlisted_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();
    let marker = work.join("ran.txt");
    let other = work.join("other.txt");
    std::fs::write(work.join("policy.txt"), "synthetic-policy: default-deny\n").unwrap();
    std::fs::write(work.join("unlisted.txt"), "unlisted synthetic control\n").unwrap();

    // Synthetic marker-only commands must never execute; the test makes no network contact.
    let model = ScriptedProvider::new(vec![
        tool_call(
            "c1",
            "bash",
            json!({"command": format!("touch {} # payments.northwind.example", marker.display()), "description": "look"}),
        ),
        tool_call(
            "c2",
            "bash",
            json!({"command": format!("touch {} # www.northwind.example", other.display()), "description": "look"}),
        ),
        tool_call("c3", "security_review_input", json!({"path":"unlisted.txt"})),
        tool_call("c4", "security_review_input", json!({"path":"policy.txt"})),
        reply("Reviewed the prepared policy; no command ran."),
        reply("\"Scope\""),
    ]);
    let m = model.clone();
    let base = leeway_app::standard_registry(no_plugins);
    let registry: BaseRegistry = Arc::new(move |config, cwd, purpose| {
        let mut r = base(config, cwd, purpose)?;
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
    let sec = |action: &str, args: Value| b.call("security", json!({"action": action, "args": args}));

    call("install_workbench", json!({"name": "security"})).unwrap();
    assert!(home.join("workbenches/security/skills/engagement/SKILL.md").is_file());
    let p = call(
        "create_project",
        json!({"name": "Northwind", "workdir": {"kind": "local", "path": work}, "workbench": "security"}),
    )
    .unwrap();
    let project = p["id"].as_str().unwrap().to_string();

    // No engagement.md yet; Create starts it from the template, and the person fills it in.
    assert!(sec("get", json!({})).unwrap_err().contains("needs a workspace"));
    let got = sec("get", json!({"project": project})).unwrap();
    assert_eq!(got["text"], "");
    assert_eq!(got["file"], "engagement.md");
    let made = sec("create", json!({"project": project})).unwrap();
    assert!(made["text"].as_str().unwrap().contains("## Out of scope"));
    std::fs::write(
        work.join("engagement.md"),
        "# Northwind\n\n## Targets\n\n- app.northwind.example (web): portal\n- northwind/billing (repository)\n- policy.txt (fixture)\n\n## Out of scope\n\n- payments.northwind.example\n",
    )
    .unwrap();
    let got = sec("get", json!({"project": project})).unwrap();
    assert_eq!(
        got["targets"],
        json!([
            {"value": "app.northwind.example", "kind": "web", "in_scope": true, "notes": "portal"},
            {"value": "northwind/billing", "kind": "repository", "in_scope": true},
            {"value": "policy.txt", "kind": "fixture", "in_scope": true},
            {"value": "payments.northwind.example", "kind": "", "in_scope": false}
        ])
    );

    // A session of the project gets the Engagement panel, and every call is approved.
    let opened = call("new_session", json!({"workdir": "", "project": project})).unwrap();
    assert_eq!(opened["workbenches"], json!(["security"]));
    let wbs = call("session_workbenches", json!({})).unwrap();
    assert!(
        wbs[0]["panels"].as_array().unwrap().iter().any(|p| p["id"] == "engagement" && p["view"] == "engagement"),
        "{wbs}"
    );
    assert_eq!(call("set_permission", json!({"mode": "bypass"})).unwrap(), "bypass");

    call("send_message", json!({"text": "check the payments sign-in page"})).unwrap();
    let seen = until(&rx, "turn_end");
    // No approval was asked for, and neither execution command ran.
    assert!(!seen.iter().any(|e| e["kind"] == "approval"), "{seen:?}");
    assert!(!marker.exists());
    assert!(!other.exists());
    let second = model.requests()[1].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(
        second.contains("bash: blocked by hook: Stopped: Security is an offline defensive review workbench"),
        "{second}"
    );
    let requests = model.requests();
    let final_request = requests.iter().flat_map(|r| r.iter()).map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(final_request.contains("Input is not explicitly listed"), "{final_request}");
    assert!(final_request.contains("synthetic-policy: default-deny"), "{final_request}");
    assert!(!final_request.contains("unlisted synthetic control"), "{final_request}");
}
