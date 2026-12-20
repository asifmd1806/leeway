//! The Security workbench's assessments and findings: the agent keeps them as Markdown files in the project folder,
//! only on in-scope targets, and the Assessments panel reads them back through the backend.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn until(rx: &mpsc::Receiver<Value>, kind: &str) {
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(30)).expect("events");
        if ev["kind"] == kind {
            return;
        }
    }
}

fn no_plugins() -> Vec<Box<dyn Plugin>> {
    vec![]
}

#[test]
fn the_agent_keeps_assessments_and_findings_on_in_scope_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();

    let model = ScriptedProvider::new(vec![
        tool_call(
            "c1",
            "assessment_write",
            json!({"target": "northwind/billing", "assessed": "Access control in code", "status": "done", "text": "Read the invoice handlers."}),
        ),
        tool_call(
            "c2",
            "assessment_write",
            json!({"target": "api.northwind.example", "assessed": "Access control", "text": "Two test accounts."}),
        ),
        tool_call("c3", "assessment_write", json!({"target": "payments.northwind.example", "assessed": "Sign-in"})),
        tool_call(
            "c4",
            "finding_add",
            json!({"title": "Missing ownership check on invoices", "severity": "high", "target": "api.northwind.example", "verified": "confirmed",
                   "found_in": "A-01", "confirmed_in": "A-02", "text": "Found in the handler, confirmed on the live API with two accounts."}),
        ),
        tool_call("c5", "finding_list", json!({})),
        reply("Done."),
        reply("\"Assessments\""),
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
    assert!(home.join("workbenches/security/skills/assessment/SKILL.md").is_file());
    let p = call(
        "create_project",
        json!({"name": "Northwind", "workdir": {"kind": "local", "path": work}, "workbench": "security"}),
    )
    .unwrap();
    let project = p["id"].as_str().unwrap().to_string();
    let e = json!({"targets": [
        {"value": "api.northwind.example", "kind": "api", "in_scope": true},
        {"value": "northwind/billing", "kind": "repository", "in_scope": true},
        {"value": "payments.northwind.example", "kind": "web", "in_scope": false}
    ]});
    sec("save", json!({"project": project, "engagement": e, "version": 0})).unwrap();
    // Before any work, the panel lists nothing.
    let empty = sec("assessments", json!({"project": project})).unwrap();
    assert_eq!(empty["assessments"], json!([]));
    assert_eq!(empty["targets"].as_array().unwrap().len(), 3);

    let opened = call("new_session", json!({"workdir": "", "project": project})).unwrap();
    let wbs = call("session_workbenches", json!({})).unwrap();
    assert!(
        wbs[0]["panels"].as_array().unwrap().iter().any(|p| p["id"] == "assessments" && p["view"] == "assessments"),
        "{wbs}"
    );
    assert!(opened.is_object());
    call("set_permission", json!({"mode": "bypass"})).unwrap();
    call("send_message", json!({"text": "Write up today's work."})).unwrap();
    until(&rx, "turn_end");

    // The out-of-scope assessment was refused; the others are files in the project.
    let results = model.requests().last().unwrap().iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(results.contains("assessment_write: payments.northwind.example is out of scope"), "{results}");
    assert!(results.contains("F-001 · high · confirmed · api.northwind.example · Missing ownership check on invoices (found in A-01, confirmed in A-02)"), "{results}");
    assert!(work.join("assessments/a-01-access-control-in-code.md").is_file());
    let f = std::fs::read_to_string(work.join("assessments/findings/f-001-missing-ownership-check-on-invoices.md"))
        .unwrap();
    assert!(f.starts_with("---\nid: F-001\n") && f.contains("found_in: A-01\nconfirmed_in: A-02\n"), "{f}");

    let got = sec("assessments", json!({"project": project})).unwrap();
    let ids: Vec<&str> = got["assessments"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["A-01", "A-02"]);
    assert_eq!(got["assessments"][0]["status"], "done");
    assert_eq!(got["assessments"][1]["status"], "in progress");
    assert_eq!(got["findings"][0]["severity"], "high");
    assert_eq!(got["findings"][0]["file"], "assessments/findings/f-001-missing-ownership-check-on-invoices.md");
    assert_eq!(got["assessments"][0]["text"], "Read the invoice handlers.\n");
    assert!(got["findings"][0]["text"].as_str().unwrap().contains("confirmed on the live API"));
}
