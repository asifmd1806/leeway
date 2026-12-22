//! A project's own network for the sandbox: Settings' network until the project sets its own, which a Security
//! project does like any other (its engagement doesn't narrow the network; Leeway stops out-of-scope targets by name).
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
fn a_project_sets_its_own_network() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":true,"preset":"workspace"}}"#,
    )
    .unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();

    let model = ScriptedProvider::new(vec![reply("Noted."), reply("\"Scope\"")]);
    let m = model.clone();
    let base_reg = leeway_app::standard_registry(no_plugins);
    let registry: BaseRegistry = Arc::new(move |config, cwd, purpose| {
        let mut r = base_reg(config, cwd, purpose)?;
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

    call("install_workbench", json!({"name": "security"})).unwrap();
    // A folder has one project: Plain has its own.
    std::fs::create_dir_all(work.join("plain")).unwrap();
    let plain =
        call("create_project", json!({"name": "Plain", "workdir": {"kind": "local", "path": work.join("plain")}}))
            .unwrap();
    let p = call(
        "create_project",
        json!({"name": "Northwind", "workdir": {"kind": "local", "path": work}, "workbench": "security"}),
    )
    .unwrap();
    let project = p["id"].as_str().unwrap().to_string();

    // A project without a workbench that limits it: Settings' network until it has its own.
    let n = call("project_network", json!({"id": plain["id"]})).unwrap();
    assert_eq!(n["sandbox"], true);
    assert_eq!(n["app"]["mode"], "all");
    assert_eq!(n["project"], Value::Null);
    assert_eq!(n["limit"], Value::Null);
    assert_eq!(n["effective"]["mode"], "all");
    call("update_project", json!({"id": plain["id"], "edit": {"network": {"mode": "allowlist", "allow": [" pypi.org ", "", "pypi.org", "crates.io"]}}})).unwrap();
    let n = call("project_network", json!({"id": plain["id"]})).unwrap();
    assert_eq!(n["effective"], json!({"mode": "allowlist", "allow": ["pypi.org", "crates.io"]}));
    assert!(call(
        "update_project",
        json!({"id": plain["id"], "edit": {"network": {"mode": "allowlist", "allow": ["a b"]}}})
    )
    .is_err());
    call("update_project", json!({"id": plain["id"], "edit": {"network": null}})).unwrap();
    assert_eq!(call("project_network", json!({"id": plain["id"]})).unwrap()["project"], Value::Null);

    // A Security project: no narrower network of its own.
    std::fs::write(work.join("engagement.md"), "# N\n\n## Out of scope\n\n- payments.northwind.example\n").unwrap();
    let n = call("project_network", json!({"id": project})).unwrap();
    assert_eq!(n["limit"], Value::Null);
    assert_eq!(n["effective"]["mode"], "all");
}
