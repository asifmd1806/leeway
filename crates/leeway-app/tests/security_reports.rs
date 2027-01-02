//! The Security workbench's reports: the agent writes a report with live parts drawn from the assessment files, and
//! the Reports panel lists it, shows which live parts are out of date after a finding changes, and updates them.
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
fn the_agent_writes_a_report_whose_live_parts_follow_the_findings() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();

    // Prepared fixture notes maintained by the person.
    std::fs::write(
        work.join("engagement.md"),
        "# Northwind Q4 test\n\nClient: Northwind\n\n## Targets\n\n- api.northwind.example (api)\n\n## Out of scope\n\n- payments.northwind.example\n",
    )
    .unwrap();
    std::fs::create_dir_all(work.join("assessments/findings")).unwrap();
    std::fs::write(
        work.join("assessments/a-01-access-control.md"),
        "---\nid: A-01\ntarget: api.northwind.example\nassessed: Access control\nstatus: done\n---\n\nTwo test accounts.\n",
    )
    .unwrap();
    let finding = work.join("assessments/findings/f-001-missing-ownership-check-on-invoices.md");
    std::fs::write(
        &finding,
        "---\nid: F-001\ntitle: Missing ownership check on invoices\nseverity: high\ntarget: api.northwind.example\nverified: confirmed\nfound_in: A-01\n---\n\n## Impact\n\nAny signed-in user can read any invoice.\n\n## Fix\n\nCheck the invoice's owner.\n",
    )
    .unwrap();

    let model = ScriptedProvider::new(vec![
        tool_call(
            "c1",
            "report_write",
            json!({"title": "Northwind final report", "blocks": [
                {"type": "markdown", "text": "## Summary\n\nOne serious issue in the billing API."},
                {"type": "live", "part": "engagement"},
                {"type": "live", "part": "counts"},
                {"type": "live", "part": "finding", "finding": "F-001"}
            ]}),
        ),
        tool_call("c2", "report_get", json!({"report": "northwind-final-report"})),
        reply("Report written."),
        reply("\"Report\""),
        tool_call("c3", "report_get", json!({"report": "northwind-final-report"})),
        reply("The report has stale live parts after the person's edit."),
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
    assert!(home.join("workbenches/security/skills/report/SKILL.md").is_file());
    let p = call(
        "create_project",
        json!({"name": "Northwind", "workdir": {"kind": "local", "path": work}, "workbench": "security"}),
    )
    .unwrap();
    let project = p["id"].as_str().unwrap().to_string();
    assert_eq!(sec("reports", json!({"project": project})).unwrap()["reports"], json!([]));

    call("new_session", json!({"workdir": "", "project": project})).unwrap();
    let wbs = call("session_workbenches", json!({})).unwrap();
    assert!(
        wbs[0]["panels"].as_array().unwrap().iter().any(|p| p["id"] == "reports" && p["view"] == "reports"),
        "{wbs}"
    );
    call("set_permission", json!({"mode": "bypass"})).unwrap();
    call("send_message", json!({"text": "Write the final report."})).unwrap();
    // The Security model cannot shell-edit notes. Simulate the person's
    // explicit edit in the temporary fixture, then ask the model to read it.
    let (mut ended, mut titled) = (false, false);
    while !ended || !titled {
        let ev = rx.recv_timeout(Duration::from_secs(30)).expect("first turn and title");
        ended |= ev["kind"] == "turn_end";
        titled |= ev["kind"] == "title";
    }
    let previous = std::fs::read_to_string(&finding).unwrap();
    std::fs::write(&finding, previous.replace("severity: high", "severity: critical")).unwrap();
    call("send_message", json!({"text": "I updated the finding; check the report live parts."})).unwrap();
    until(&rx, "turn_end");

    let results = model.requests().last().unwrap().iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(results.contains("Made report northwind-final-report"), "{results}");
    assert!(results.contains("[live: finding F-001]"), "{results}");
    assert!(results.contains("[live: counts, out of date]"), "{results}");
    assert!(work.join("reports/northwind-final-report.canvas").is_file());

    // The panel lists the report with its out-of-date parts, and Update brings them in line.
    let list = sec("reports", json!({"project": project})).unwrap();
    assert_eq!(list["reports"][0]["title"], "Northwind final report");
    assert_eq!(list["reports"][0]["file"], "reports/northwind-final-report.canvas");
    assert!(list["reports"][0].get("blocks").is_none());
    assert_eq!(list["reports"][0]["stale"], json!(["b3", "b4"]));
    let r = sec("report", json!({"project": project, "id": "northwind-final-report"})).unwrap();
    assert!(r["blocks"][1]["text"].as_str().unwrap().starts_with("### Northwind Q4 test"), "{}", r["blocks"][1]);
    assert!(r["blocks"][1]["text"].as_str().unwrap().contains("#### Out of scope\n\n- payments.northwind.example"));
    let u = sec("report_update", json!({"project": project, "id": "northwind-final-report"})).unwrap();
    assert_eq!(u["changed"], json!(["b3", "b4"]));
    assert_eq!(u["stale"], json!([]));
    assert_eq!(u["blocks"][2]["items"][0], json!({"label": "Critical", "value": "1"}));
    assert!(u["blocks"][3]["text"].as_str().unwrap().contains("**Severity:** Critical"));
    assert_eq!(u["blocks"][0]["v"], 1);
    assert_eq!(u["by"], "you");
}
