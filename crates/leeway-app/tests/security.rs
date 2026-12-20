//! The Security workbench through the backend the windows share: the engagement is kept per project and changed only
//! by the person, the agent reads it with the workbench's tools, and a call that names an out-of-scope target is
//! stopped before it runs, with no approval asked, even when every call is approved.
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
fn scope_is_a_hard_stop_and_the_engagement_is_the_persons() {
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

    // The model reads the engagement, then tries an out-of-scope host, then answers.
    let model = ScriptedProvider::new(vec![
        tool_call("c1", "engagement_get", json!({})),
        tool_call(
            "c2",
            "bash",
            json!({"command": format!("touch {} && curl -sI https://payments.northwind.example/login", marker.display()), "description": "look"}),
        ),
        reply("It's out of scope, so I left it."),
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

    // The person fills in the engagement; an empty one comes back before that.
    assert!(sec("get", json!({})).unwrap_err().contains("belongs to a project"));
    let got = sec("get", json!({"project": project})).unwrap();
    assert_eq!(got["engagement"]["version"], 0);
    assert!(got["kinds"].as_array().unwrap().iter().any(|k| k == "repository"));
    let e = json!({
        "name": "Northwind assessment", "client": "Northwind Ltd", "window": "Mon to Fri, 09:00 to 18:00 UTC",
        "targets": [
            {"value": "app.northwind.example", "kind": "web", "in_scope": true},
            {"value": "northwind/billing", "kind": "repository", "in_scope": true},
            {"value": "payments.northwind.example", "kind": "web", "in_scope": false}
        ],
        "not_allowed": ["Load testing"]
    });
    let saved = sec("save", json!({"project": project, "engagement": e, "version": 0})).unwrap();
    assert_eq!(saved["engagement"]["version"], 1);
    assert!(sec("save", json!({"project": project, "engagement": e, "version": 0}))
        .unwrap_err()
        .contains("changed since"));
    assert!(sec(
        "save",
        json!({"project": project, "engagement": {"targets": [{"value": "x.example", "kind": "moon"}]}})
    )
    .is_err());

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
    // No approval was asked for, and the command never ran.
    assert!(!seen.iter().any(|e| e["kind"] == "approval"), "{seen:?}");
    assert!(!marker.exists());
    let second = model.requests()[1].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(second.contains("payments.northwind.example · web · OUT OF SCOPE"), "{second}");
    let third = model.requests()[2].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(third.contains("bash: blocked by hook: Stopped: payments.northwind.example is out of scope"), "{third}");
}
