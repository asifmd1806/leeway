//! The workbench views of a chat that runs on an SSH host: its workbenches, the Changes view and its review comments
//! come from the host, a Security view of a project on the host reads the host's copy, and the paper library is the
//! host's while a chat there is open.
//!
//! The host is this test program run again as a relay (`serve_as_workbench_host`), with its own Leeway folder, so
//! nothing needs SSH.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::ScriptedProvider;
use serde_json::{json, Value};
use std::process::Command;
use std::sync::Arc;

fn registry() -> BaseRegistry {
    Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = ScriptedProvider::new(vec![]);
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    })
}

fn plugins() -> Vec<PluginInfo> {
    vec![PluginInfo { name: "none".into(), description: String::new() }]
}

/// The host's side: a relay on standard input and output. Does nothing unless `a_host_chats_workbench_is_the_hosts`
/// started it.
#[test]
fn serve_as_workbench_host() {
    let Ok(home) = std::env::var("LEEWAY_TEST_HOST_HOME") else {
        return;
    };
    std::env::set_var("LEEWAY_HOME", &home);
    println!();
    let hub = leeway_app::hostd::Hub::new();
    let backend = Arc::new(Backend::new(registry(), plugins(), hub.sink()));
    let socket = std::path::PathBuf::from(&home).join("hostd.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    std::thread::spawn(move || leeway_app::hostd::accept(listener, hub, backend, me));
    let no_start = || Err(std::io::Error::other("the daemon runs already"));
    leeway_app::hostd::bridge(std::io::stdin(), std::io::stdout(), &socket, &no_start).unwrap();
}

fn git(dir: &std::path::Path, args: &[&str]) -> bool {
    Command::new("git")
        .args(["-c", "user.email=t@example.com", "-c", "user.name=T"])
        .args(args)
        .current_dir(dir)
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn a_host_chats_workbench_is_the_hosts() {
    let tmp = tempfile::tempdir().unwrap();
    let (here, there, work, audit) =
        (tmp.path().join("here"), tmp.path().join("there"), tmp.path().join("work"), tmp.path().join("audit"));
    for d in [&here, &there, &work, &audit] {
        std::fs::create_dir_all(d).unwrap();
    }
    if !git(&work, &["init", "-q", "-b", "main"]) {
        eprintln!("git is not here; skipping");
        return;
    }
    std::fs::write(work.join("app.rs"), "fn main() {\n    run();\n}\n").unwrap();
    assert!(git(&work, &["add", "."]) && git(&work, &["commit", "-qm", "start"]));
    assert!(git(&work, &["checkout", "-qb", "feature"]));
    std::fs::write(work.join("app.rs"), "fn main() {\n    setup();\n    run();\n}\n").unwrap();
    assert!(git(&work, &["commit", "-qam", "setup first"]));
    std::fs::write(work.join("notes.md"), "draft\n").unwrap();

    std::env::set_var("LEEWAY_HOME", &here);
    std::fs::write(
        here.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
    let sink: Sink = Arc::new(|_: Value| {});
    let backend = Backend::new(registry(), plugins(), sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);

    let mut host = Command::new(std::env::current_exe().unwrap());
    host.args(["serve_as_workbench_host", "--exact", "--nocapture", "--test-threads=1"])
        .env("LEEWAY_TEST_HOST_HOME", &there)
        .env("LEEWAY_HOME", &there);
    backend.remote_hosts().adopt("testbox", host).unwrap();
    let shop = call("create_project", json!({"name": "Shop", "workdir": {"kind": "ssh", "host": "testbox", "path": work}, "sources": [], "workbench": "dev"})).unwrap();
    let audit = call("create_project", json!({"name": "Audit", "workdir": {"kind": "ssh", "host": "testbox", "path": audit}, "sources": [], "workbench": "security"})).unwrap();
    call("new_session", json!({"workdir": "", "project": shop["id"]})).unwrap();

    // A host folder has one project: this computer's is found, and so is one that only the host has.
    let at = |path: &std::path::Path| {
        call("project_at", json!({"workdir": {"kind": "ssh", "host": "testbox", "path": path}})).unwrap()
    };
    assert_eq!(at(&work)["here"]["id"], shop["id"]);
    let twice = call(
        "create_project",
        json!({"name": "Shop two", "workdir": {"kind": "ssh", "host": "testbox", "path": work}}),
    )
    .unwrap_err();
    assert!(twice.contains("already has a project, Shop"), "{twice}");
    call("remove_project", json!({"id": shop["id"]})).unwrap();
    let theirs = at(&work);
    assert_eq!(
        (theirs["there"]["name"].as_str(), theirs["there"]["workbench"].as_str()),
        (Some("Shop"), Some("dev")),
        "{theirs}"
    );
    let shop = call("create_project", json!({"name": "Shop", "workdir": {"kind": "ssh", "host": "testbox", "path": work}, "sources": [], "workbench": "dev"})).unwrap();
    assert!(at(&tmp.path().join("elsewhere")).is_null());
    call("new_session", json!({"workdir": "", "project": shop["id"]})).unwrap();

    // The chat's workbench, as the host has it.
    let benches = call("session_workbenches", json!({})).unwrap();
    assert_eq!(benches[0]["name"], "dev", "{benches}");

    // The Changes view reads the host's repository.
    let review = |action: &str, args: Value| call("review", json!({"action": action, "args": args}));
    let refs = review("refs", json!({})).unwrap();
    assert_eq!((refs["current"].as_str(), refs["default_base"].as_str()), (Some("feature"), Some("main")), "{refs}");
    let w = review("compare", json!({"base": "main", "target": ":worktree"})).unwrap();
    let paths: Vec<&str> = w["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert_eq!(paths, ["app.rs", "notes.md"]);
    let d = review("file", json!({"base": "main", "target": "feature", "path": "app.rs"})).unwrap();
    assert!(
        d["hunks"][0]["lines"].as_array().unwrap().iter().any(|l| l["kind"] == "add" && l["text"] == "    setup();"),
        "{d}"
    );

    // Review comments are kept with the host's repository.
    let anchor = json!({"path": "app.rs", "side": "new", "start": 2, "end": 2, "lines": ["    setup();"], "diff": {"base": "main", "head": "feature"}});
    let t = call("review_add", json!({"anchor": anchor, "body": "Why first?"})).unwrap();
    let id = t["id"].as_str().unwrap().to_string();
    call("review_reply", json!({"thread": id, "body": "It reads the config."})).unwrap();
    let listed = call("review_threads", json!({"diff": {"base": "main", "head": "feature"}})).unwrap();
    assert_eq!(listed["threads"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["threads"][0]["thread"]["comments"][1]["body"], "It reads the config.");
    call("review_resolve", json!({"thread": id, "resolved": true})).unwrap();
    assert_eq!(call("review_threads", json!({})).unwrap()["threads"].as_array().unwrap().len(), 0);

    // A Security view of the project on the host reads and writes the host's copy, under the host's id for it.
    let sec = |action: &str, args: Value| call("security", json!({"action": action, "args": args}));
    let got = sec("get", json!({"project": audit["id"]})).unwrap();
    let mut e = got["engagement"].clone();
    e["name"] = json!("Northwind web");
    sec("save", json!({"project": audit["id"], "engagement": e})).unwrap();
    assert_eq!(sec("get", json!({"project": audit["id"]})).unwrap()["engagement"]["name"], "Northwind web");
    assert!(!here.join("projects").exists(), "nothing kept on this computer");
    let saved: Vec<_> =
        walk(&there.join("projects")).into_iter().filter(|p| p.ends_with("security/engagement.json")).collect();
    assert_eq!(saved.len(), 1, "{saved:?}");

    // The paper library is the host's while the host's chat is open.
    let lib = |action: &str, args: Value| call("library", json!({"action": action, "args": args}));
    lib("add", json!({"title": "Attention", "authors": ["A. Writer"], "year": 2017, "project": shop["id"]})).unwrap();
    let papers = lib("list", json!({"project": shop["id"]})).unwrap();
    assert_eq!(papers["papers"][0]["title"], "Attention", "{papers}");
    assert!(there.join("library/library.json").is_file());
    assert!(!here.join("library").exists());
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}
