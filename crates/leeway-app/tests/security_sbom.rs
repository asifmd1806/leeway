//! The Security workbench's SBOM import: the person imports a CycloneDX file on the Vulnerabilities panel, the
//! agent imports the XML form of the same file from the project folder and reads it, and the file's vulnerabilities
//! join the vulnerability database.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const JSON: &str = include_str!("../../../workbenches/security/tests/fixtures/billing.cdx.json");
const XML: &str = include_str!("../../../workbenches/security/tests/fixtures/billing.cdx.xml");

fn no_plugins() -> Vec<Box<dyn Plugin>> {
    vec![]
}

fn until(rx: &mpsc::Receiver<Value>, kind: &str) {
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(30)).expect("events");
        if ev["kind"] == kind {
            return;
        }
    }
}

#[test]
fn the_person_and_the_agent_import_a_cyclonedx_sbom() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();
    std::fs::write(work.join("billing-api.cdx.xml"), XML).unwrap();

    let model = ScriptedProvider::new(vec![
        tool_call("c1", "sbom_import", json!({"path": "billing-api.cdx.xml"})),
        tool_call("c2", "sbom_list", json!({})),
        tool_call("c3", "sbom_get", json!({"id": "billing-api", "only_vulnerable": true})),
        reply("Done."),
        reply("\"SBOM\""),
    ]);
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
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let sec = |action: &str, args: Value| b.call("security", json!({"action": action, "args": args}));

    call("install_workbench", json!({"name": "security"})).unwrap();
    let p = call(
        "create_project",
        json!({"name": "Northwind", "workdir": {"kind": "local", "path": work}, "workbench": "security"}),
    )
    .unwrap();
    let project = p["id"].as_str().unwrap().to_string();

    // The person imports the JSON file on the panel.
    assert_eq!(sec("sboms", json!({"project": project})).unwrap()["sboms"], json!([]));
    let r = sec("sbom_import", json!({"project": project, "name": "billing.cdx.json", "text": JSON})).unwrap();
    assert_eq!(r["sbom"]["id"], "billing");
    assert_eq!(r["sbom"]["name"], "billing-api 2.3.0");
    assert_eq!(r["sbom"]["components"], 7);
    assert_eq!(r["sbom"]["vulnerable"], 2);
    assert_eq!(r["added"], 3);
    let s = sec("sbom", json!({"project": project, "id": "billing"})).unwrap();
    let rows = s["rows"].as_array().unwrap();
    assert_eq!(rows[0]["name"], "log4j-core");
    assert_eq!(rows[0]["known"][0]["id"], "CVE-2021-44228");
    assert_eq!(rows[0]["known"][0]["fixed"], json!(["2.15.0"]));
    assert_eq!(rows[0]["used_by"], json!(["billing-api 2.3.0"]));
    let express = rows.iter().find(|r| r["name"] == "express").unwrap();
    assert_eq!(express["known"][0]["state"], "not_affected");
    assert!(
        express["depends_on"].as_array().unwrap().iter().any(|d| d.as_str().unwrap().starts_with("body-parser")),
        "{express}"
    );
    // Its vulnerabilities are in the database now, saying where they came from.
    let f = sec("vulns_search", json!({"query": "CVE-2021-44228"})).unwrap();
    assert_eq!(f["entries"][0]["source"], "cyclonedx:billing.cdx.json", "{f}");
    // Something that isn't CycloneDX is turned away.
    let e =
        sec("sbom_import", json!({"project": project, "name": "x.spdx.json", "text": r#"{"spdxVersion":"SPDX-2.3"}"#}))
            .unwrap_err();
    assert!(e.contains("only CycloneDX"), "{e}");

    // The agent imports the XML form from the project folder and reads it.
    call("new_session", json!({"workdir": "", "project": project})).unwrap();
    call("set_permission", json!({"mode": "bypass"})).unwrap();
    call("send_message", json!({"text": "Import billing-api.cdx.xml and tell me what's vulnerable."})).unwrap();
    until(&rx, "turn_end");
    let results = model.requests().last().unwrap().iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(
        results.contains("Imported billing-api 2.3.0 as \"billing-api\": 7 components, 2 with known vulnerabilities"),
        "{results}"
    );
    assert!(results.contains("billing-api · billing-api 2.3.0 · billing-api.cdx.xml · 7 components"), "{results}");
    assert!(
        results.contains("CVE-2021-44228 critical known exploited fixed in 2.15.0")
            || results.contains("CVE-2021-44228 critical fixed in 2.15.0"),
        "{results}"
    );
    assert!(!results.contains("express"), "only vulnerable components: {results}");
    let list = sec("sboms", json!({"project": project})).unwrap();
    assert_eq!(list["sboms"].as_array().unwrap().len(), 2);
    assert_eq!(list["sboms"][1]["by"], "you");

    // Removing an import keeps what it added to the database.
    sec("sbom_remove", json!({"project": project, "id": "billing"})).unwrap();
    assert_eq!(sec("sboms", json!({"project": project})).unwrap()["sboms"].as_array().unwrap().len(), 1);
    assert_eq!(sec("vulns_search", json!({"query": "CVE-2021-44228"})).unwrap()["total"], 1);
}
