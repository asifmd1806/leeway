//! The Security workbench through the backend the windows share: the engagement is engagement.md in the project
//! folder, the panel reads it, and a call that names a target it lists as out of scope is stopped before it runs, with
//! no approval asked, even when every call is approved; a target it doesn't list is the agent's to judge.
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
fn out_of_scope_targets_are_a_hard_stop() {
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

    // The model tries an out-of-scope host, then one the engagement doesn't list, then answers.
    let model = ScriptedProvider::new(vec![
        tool_call(
            "c1",
            "bash",
            json!({"command": format!("touch {} && curl -sI https://payments.northwind.example/login", marker.display()), "description": "look"}),
        ),
        tool_call(
            "c2",
            "bash",
            json!({"command": format!("touch {} # www.northwind.example", other.display()), "description": "look"}),
        ),
        reply("Payments is out of scope, so I left it."),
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
    assert!(sec("get", json!({})).unwrap_err().contains("belongs to a project"));
    let got = sec("get", json!({"project": project})).unwrap();
    assert_eq!(got["text"], "");
    assert_eq!(got["file"], "engagement.md");
    let made = sec("create", json!({"project": project})).unwrap();
    assert!(made["text"].as_str().unwrap().contains("## Out of scope"));
    std::fs::write(
        work.join("engagement.md"),
        "# Northwind\n\n## Targets\n\n- app.northwind.example (web): portal\n- northwind/billing (repository)\n\n## Out of scope\n\n- payments.northwind.example\n",
    )
    .unwrap();
    let got = sec("get", json!({"project": project})).unwrap();
    assert_eq!(
        got["targets"],
        json!([
            {"value": "app.northwind.example", "kind": "web", "in_scope": true, "notes": "portal"},
            {"value": "northwind/billing", "kind": "repository", "in_scope": true},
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
    // No approval was asked for; the out-of-scope command never ran, and the other one did.
    assert!(!seen.iter().any(|e| e["kind"] == "approval"), "{seen:?}");
    assert!(!marker.exists());
    assert!(other.exists());
    let second = model.requests()[1].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(second.contains("bash: blocked by hook: Stopped: payments.northwind.example is out of scope"), "{second}");
}
