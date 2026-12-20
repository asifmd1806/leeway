//! A project's own network for the sandbox, and the Security workbench keeping it to the engagement: the project
//! page shows the in-scope targets as the sites commands may reach (out-of-scope ones kept out, even inside an
//! in-scope range), the project adds a site of its own, the agent is told, and the proxy lets through only those.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::sandbox::sb;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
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

/// A site that answers "hello" on `addr`'s port.
fn site(addr: &str) -> u16 {
    let l = TcpListener::bind(addr).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut buf = [0u8; 1024];
            let _ = c.read(&mut buf);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello");
        }
    });
    port
}

/// A plain-HTTP GET through the proxy; the response's first line.
fn get(proxy: u16, url: &str) -> String {
    let mut c = TcpStream::connect(("127.0.0.1", proxy)).unwrap();
    write!(c, "GET {url} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out.lines().next().unwrap_or("").to_string()
}

#[test]
fn a_security_project_reaches_only_its_in_scope_targets() {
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
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let sec = |action: &str, args: Value| b.call("security", json!({"action": action, "args": args}));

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

    // A Security project: the in-scope targets, with the out-of-scope ones kept out.
    let e = json!({
        "name": "Northwind assessment",
        "targets": [
            {"value": "127.0.0.0/8", "kind": "network", "in_scope": true},
            {"value": "https://app.northwind.example", "kind": "web", "in_scope": true},
            {"value": "northwind/billing", "kind": "repository", "in_scope": true},
            {"value": "127.0.0.2", "kind": "host", "in_scope": false},
            {"value": "payments.northwind.example", "kind": "web", "in_scope": false}
        ]
    });
    sec("save", json!({"project": project, "engagement": e, "version": 0})).unwrap();
    let n = call("project_network", json!({"id": project})).unwrap();
    let sites = json!(["127.0.0.0/8", "app.northwind.example", "!127.0.0.2", "!payments.northwind.example"]);
    assert_eq!(n["limit"]["sites"], sites);
    assert_eq!(n["effective"], json!({"mode": "allowlist", "allow": sites}));

    // The project adds a site of its own, and can't let an out-of-scope target back in.
    call("update_project", json!({"id": project, "edit": {"network": {"mode": "allowlist", "allow": ["pypi.org", "payments.northwind.example"]}}})).unwrap();
    let n = call("project_network", json!({"id": project})).unwrap();
    let allow: Vec<String> = serde_json::from_value(n["effective"]["allow"].clone()).unwrap();
    assert_eq!(
        allow,
        [
            "pypi.org",
            "payments.northwind.example",
            "127.0.0.0/8",
            "app.northwind.example",
            "!127.0.0.2",
            "!payments.northwind.example"
        ]
    );
    assert_eq!(sb::net::allowed(&allow, "payments.northwind.example"), None);
    assert_eq!(sb::net::allowed(&allow, "pypi.org"), Some(true));
    // Off stays off.
    call("update_project", json!({"id": project, "edit": {"network": {"mode": "off", "allow": []}}})).unwrap();
    assert_eq!(call("project_network", json!({"id": project})).unwrap()["effective"]["mode"], "off");
    call("update_project", json!({"id": project, "edit": {"network": {"mode": "allowlist", "allow": ["pypi.org"]}}}))
        .unwrap();

    // The agent is told what its commands can reach.
    call("new_session", json!({"workdir": "", "project": project})).unwrap();
    call("send_message", json!({"text": "What can my commands reach?"})).unwrap();
    until(&rx, "turn_end");
    let first = model.requests()[0].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(
        first.contains("commands reach only these sites")
            && first.contains(
                "pypi.org, 127.0.0.0/8, app.northwind.example (never: 127.0.0.2, payments.northwind.example)"
            ),
        "{first}"
    );

    // The proxy the sandbox puts in front of commands: an in-scope address goes through, even on this computer;
    // the out-of-scope one inside the in-scope range doesn't, and nor does anything unlisted.
    let ok = site("127.0.0.1:0");
    let out = site("127.0.0.2:0");
    let proxy =
        sb::net::Proxy::start(allow.iter().filter(|s| *s != "payments.northwind.example").cloned().collect(), false)
            .unwrap();
    assert_eq!(get(proxy.port, &format!("http://127.0.0.1:{ok}/")), "HTTP/1.1 200 OK");
    assert_eq!(get(proxy.port, &format!("http://127.0.0.2:{out}/")), "HTTP/1.1 403 Forbidden");
    assert_eq!(get(proxy.port, "http://example.org/"), "HTTP/1.1 403 Forbidden");
    let refused: Vec<String> = proxy.refused().into_iter().map(|(h, _)| h).collect();
    assert_eq!(refused, ["127.0.0.2", "example.org"]);
}
