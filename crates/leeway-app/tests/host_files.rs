//! The Files view of a chat that runs on an SSH host: its folders are listed, read, saved and searched there, the
//! @ menu finds the host's files, and pictures and videos play from the host a range at a time.
//!
//! The host is this test program run again as a relay (`serve_as_files_host`), with its own Leeway folder, so
//! nothing needs SSH.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_app::{Backend, BaseRegistry, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::ScriptedProvider;
use serde_json::{json, Value};
use std::sync::Arc;

#[path = "common/relay.rs"]
mod relay;
use relay::{host_command, plugins, serve_host};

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

/// The host's side: a relay on standard input and output. Does nothing unless `a_host_chats_files_are_the_hosts`
/// started it.
#[test]
fn serve_as_files_host() {
    serve_host(registry);
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[test]
fn a_host_chats_files_are_the_hosts() {
    let tmp = tempfile::tempdir().unwrap();
    let (here, there, work) = (tmp.path().join("here"), tmp.path().join("there"), tmp.path().join("work"));
    for d in [&here, &there, &work.join("src")] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(work.join("src/main.rs"), "fn main() {}\n").unwrap();
    let clip: Vec<u8> = (0..=255u8).cycle().take(20_000).collect();
    std::fs::write(work.join("clip.mp4"), &clip).unwrap();
    std::env::set_var("LEEWAY_HOME", &here);
    std::fs::write(
        here.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
    let sink: Sink = Arc::new(|_: Value| {});
    let backend = Backend::new(registry(), plugins(), sink);

    let host = host_command("serve_as_files_host", &there);
    backend.remote_hosts().adopt("testbox", host).unwrap();
    let project = backend
        .call(
            "create_project",
            json!({"name": "Remote", "workdir": {"kind": "ssh", "host": "testbox", "path": work}, "sources": []}),
        )
        .unwrap();
    let pid = project["id"].as_str().unwrap().to_string();
    backend.call("new_session", json!({"workdir": "", "project": pid})).unwrap();
    let files = |action: &str, args: Value| backend.call("files", json!({"action": action, "args": args}));

    // The chat's folder is the host's, tagged with the host.
    let roots = files("roots", json!({})).unwrap();
    assert_eq!(roots[0]["host"], "ssh testbox", "{roots}");
    assert_eq!(roots[0]["role"], "working");
    let listed = files("list", json!({"root": 0, "path": ""})).unwrap();
    let names: Vec<&str> = listed["entries"].as_array().unwrap().iter().filter_map(|e| e["name"].as_str()).collect();
    assert_eq!(names, ["src", "clip.mp4"], "{listed}");

    // Read, save (refused over a newer version), find and the @ menu.
    let read = files("read", json!({"root": 0, "path": "src/main.rs"})).unwrap();
    assert_eq!(read["text"], "fn main() {}\n");
    let v = read["version"].as_str().unwrap().to_string();
    let saved = files(
        "save",
        json!({"root": 0, "path": "src/main.rs", "text": "fn main() { run() }\n", "crlf": false, "version": v}),
    )
    .unwrap();
    assert_eq!(saved["saved"], true);
    assert_eq!(std::fs::read_to_string(work.join("src/main.rs")).unwrap(), "fn main() { run() }\n");
    let stale =
        files("save", json!({"root": 0, "path": "src/main.rs", "text": "old", "crlf": false, "version": v})).unwrap();
    assert_eq!(stale["conflict"], true);
    let found = files("find", json!({"query": "main"})).unwrap();
    assert_eq!(found["found"][0]["path"], "src/main.rs", "{found}");
    let mention = files("mention", json!({"query": "main"})).unwrap();
    assert_eq!(mention["roots"][0]["host"], "ssh testbox");
    assert!(mention["found"].to_string().contains("src/main.rs"), "{mention}");
    assert!(files("read", json!({"root": 0, "path": "../there/config.json"})).is_err(), "nothing outside the folder");

    // Paste copies on the host.
    let pasted = files("copy", json!({"root": 0, "path": "src/main.rs", "to_root": 0, "to": "src"})).unwrap();
    assert_eq!(pasted["path"], "src/main copy.rs", "{pasted}");
    assert_eq!(std::fs::read_to_string(work.join("src/main copy.rs")).unwrap(), "fn main() { run() }\n");

    // A video plays from the host a range at a time, by its place in the folder or by its full path.
    let r = backend.serve_file("/0/clip.mp4", Some("bytes=100-199"));
    assert_eq!(r.status, 206);
    assert_eq!(r.body, clip[100..200].to_vec());
    let whole = backend.serve_file(&format!("/abs/{}", enc(&work.join("clip.mp4").to_string_lossy())), None);
    assert_eq!(whole.status, 200);
    assert_eq!(whole.body, clip);
    assert_eq!(backend.serve_file("/0/src/main.rs", None).status, 415, "only pictures, recordings and videos");
    assert_eq!(backend.serve_file("/0/gone.png", None).status, 404);
}
