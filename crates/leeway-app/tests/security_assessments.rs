//! The Security workbench's assessments and findings: Markdown files in the project folder, which the Assessments
//! panel reads back through the backend with the engagement's targets.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

fn no_plugins() -> Vec<Box<dyn Plugin>> {
    vec![]
}

#[test]
fn the_panel_reads_the_assessment_and_finding_files() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();

    let model = ScriptedProvider::new(vec![reply("Done.")]);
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
    let (tx, _rx) = mpsc::channel::<Value>();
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
    std::fs::write(
        work.join("engagement.md"),
        "# Northwind\n\n## Targets\n\n- api.northwind.example (api)\n- northwind/billing (repository)\n\n## Out of scope\n\n- payments.northwind.example\n",
    )
    .unwrap();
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

    // The files, as the skill says to write them.
    std::fs::create_dir_all(work.join("assessments/findings")).unwrap();
    std::fs::write(
        work.join("assessments/a-01-access-control-in-code.md"),
        "---\nid: A-01\ntarget: northwind/billing\nassessed: Access control in code\nstatus: done\n---\n\nRead the invoice handlers.\n",
    )
    .unwrap();
    std::fs::write(
        work.join("assessments/a-02-access-control.md"),
        "---\nid: A-02\ntarget: api.northwind.example\nassessed: Access control\nstatus: in progress\n---\n\n## What was done\n",
    )
    .unwrap();
    std::fs::write(
        work.join("assessments/findings/f-001-missing-ownership-check-on-invoices.md"),
        "---\nid: F-001\ntitle: Missing ownership check on invoices\nseverity: high\ntarget: api.northwind.example\nverified: confirmed\nfound_in: A-01\nconfirmed_in: A-02\n---\n\nFound in the handler, confirmed on the live API with two accounts.\n",
    )
    .unwrap();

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
