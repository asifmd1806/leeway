//! The actions on a reply in a chat that runs on an SSH host. Forking it: the fork is made on the host from the host's
//! transcript, opens there, and lists and opens again as the host's chat; nothing of it is kept on this computer.
//! Bookmarking it: the bookmark is kept here, lists with the chat's title from the host, opens the chat on the host,
//! and waits for the host while it isn't connected. Its artifacts: listed, shown and downloaded from the host. Its
//! activity panel's memory and instruction files and its replies' hook stats: read and saved on the host.
//!
//! The host is this test program run again as a relay (`serve_as_fork_host`), with its own Leeway folder, so nothing
//! needs SSH.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_app::{Backend, BaseRegistry, Sink};
use leeway_core::artifact::{self, How, MadeBy};
use leeway_core::hooks::reply_key;
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[path = "common/relay.rs"]
mod relay;
use relay::{host_command, plugins, serve_host};

fn registry() -> BaseRegistry {
    let m = ScriptedProvider::new(vec![reply("First."), reply("Second."), reply("Third, in the fork.")]);
    Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = m.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    })
}

/// The host's side: a relay on standard input and output. Does nothing unless `a_host_chat_forks_on_the_host`
/// started it.
#[test]
fn serve_as_fork_host() {
    serve_host(registry);
}

/// Wait for the turn to end; the id of the session it ran in.
fn wait_turn(rx: &mpsc::Receiver<Value>) -> Option<String> {
    let mut id = None;
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(30)).expect("events");
        if ev["kind"] == "session" {
            id = ev["id"].as_str().map(str::to_string);
        }
        if ev["kind"] == "turn_end" {
            return id;
        }
    }
}

fn said(opened: &Value) -> Vec<String> {
    opened["history"].as_array().unwrap().iter().filter_map(|e| e["text"].as_str().map(str::to_string)).collect()
}

#[test]
fn a_host_chat_forks_on_the_host() {
    let tmp = tempfile::tempdir().unwrap();
    let (here, there, work) = (tmp.path().join("here"), tmp.path().join("there"), tmp.path().join("work"));
    for d in [&here, &there, &work] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::env::set_var("LEEWAY_HOME", &here);
    std::fs::write(
        here.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
    // The project's instruction file, which the activity panel shows and edits.
    std::fs::write(work.join("AGENTS.md"), "Be brief.\n").unwrap();
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let backend = Backend::new(registry(), plugins(), sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);
    // No model-written titles, so the scripted replies all go to the turns.
    call("save_settings", json!({"settings": {"session": {"titles": false}}, "keys": {}})).unwrap();

    let host = host_command("serve_as_fork_host", &there);
    backend.remote_hosts().adopt("testbox", host).unwrap();
    let shop = call(
        "create_project",
        json!({"name": "Shop", "workdir": {"kind": "ssh", "host": "testbox", "path": work}, "sources": []}),
    )
    .unwrap();
    let opened = call("new_session", json!({"workdir": "", "project": shop["id"]})).unwrap();
    let choices = call("session_model_choices", json!({})).unwrap();
    assert_eq!(choices["worker"], opened["worker"], "the host's worker ID is translated");
    assert!(choices["models"].is_array());
    assert_eq!(opened["permission"], "auto");
    assert_eq!(call("set_permission", json!({"mode":"bypass"})).unwrap(), "bypass");
    call("send_message", json!({"text": "one"})).unwrap();
    let sid = wait_turn(&rx).expect("the session's id");
    call("send_message", json!({"text": "two"})).unwrap();
    wait_turn(&rx);

    // Fork at the first reply: made on the host, holding the first turn only, and opened.
    let opened = call("fork_session", json!({"session_id": sid, "turn": 0, "reply_key": reply_key("First.")})).unwrap();
    let fork = opened["session_id"].as_str().unwrap().to_string();
    assert_ne!(fork, sid);
    assert_eq!(opened["permission"], "auto", "a fork does not inherit its parent's selection");
    let s = said(&opened);
    assert!(s.contains(&"First.".into()) && !s.contains(&"Second.".into()) && !s.contains(&"two".into()), "{s:?}");
    assert!(!here.join("sessions").exists(), "nothing kept on this computer");

    // The fork goes on on the host.
    call("send_message", json!({"text": "three"})).unwrap();
    wait_turn(&rx);
    let again = call("resume_session", json!({"id": fork})).unwrap();
    assert!(said(&again).contains(&"Third, in the fork.".into()), "{:?}", said(&again));
    assert_eq!(again["forked_from"]["id"], sid.as_str());

    // The original is as it was, and the sidebar lists the fork as the project's.
    let back = call("resume_session", json!({"id": sid})).unwrap();
    assert_eq!(back["permission"], "bypass", "the originating host restores the chat's choice");
    assert_eq!(back["permission_own"], true);
    assert_eq!(call("read_session", json!({"id":sid})).unwrap()["permission"], "bypass");
    assert!(said(&back).contains(&"Second.".into()) && !said(&back).contains(&"three".into()));
    let rows = call("list_sessions", json!({"project":shop["id"]})).unwrap();
    let row =
        rows.as_array().unwrap().iter().find(|r| r["id"] == fork.as_str()).cloned().unwrap_or_else(|| panic!("{rows}"));
    assert_eq!(row["project"], shop["id"]);

    // Fork before the second message, and /fork, on the host too.
    let before = call("fork_before_message", json!({"session_id": sid, "message": 1, "text": "two"})).unwrap();
    let s = said(&before);
    assert!(s.starts_with(&["one".into(), "First.".into()]) && !s.contains(&"two".into()), "{s:?}");
    let copy = call("fork_copy", json!({"session_id": sid})).unwrap();
    assert!(said(&copy).contains(&"Second.".into()));
    assert_eq!(copy["forked_from"]["id"], sid.as_str());
    assert!(!here.join("sessions").exists(), "nothing kept on this computer");

    // The chat's artifacts are the host's: listed, shown and downloaded from there.
    let sdir =
        leeway_core::session::Session::find_exact(&there.join("sessions"), &sid).expect("the host's session").dir;
    let (svg_src, md_src) = (work.join("chart.svg"), work.join("notes.md"));
    std::fs::write(&svg_src, "<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
    std::fs::write(&md_src, "# Notes\nOrders come a page at a time.").unwrap();
    let keep = |src: &std::path::Path| {
        let opts = artifact::Add {
            title: None,
            kind: None,
            how: How::Saved,
            made_by: MadeBy { session: sid.clone(), thread_of: None },
            turn: 0,
            copy_max: 1 << 20,
        };
        artifact::add(&sdir, src, &opts).unwrap().0
    };
    let (svg, md) = (keep(&svg_src), keep(&md_src));
    call("resume_session", json!({"id": sid})).unwrap();
    let list = call("artifacts", json!({"action": "list", "args": {"session": sid}})).unwrap();
    assert_eq!(list["artifacts"].as_array().map(Vec::len), Some(2), "{list}");
    let text = call("artifacts", json!({"action": "text", "args": {"session": sid, "id": md.id}})).unwrap();
    assert!(text["text"].as_str().unwrap().contains("a page at a time"), "{text}");
    let shown = backend.serve_artifact(&format!("/{sid}/{}", svg.id), None);
    assert_eq!((shown.status, shown.body.as_slice()), (200, std::fs::read(&svg_src).unwrap().as_slice()));
    assert!(
        shown.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-security-policy") && v.contains("sandbox")),
        "{:?}",
        shown.headers
    );
    std::env::set_var("HOME", tmp.path().join("me"));
    let saved = call("artifacts", json!({"action": "download", "args": {"session": sid, "id": md.id}})).unwrap();
    let to = tmp.path().join("me/Downloads/notes.md");
    assert_eq!(saved["saved"], to.to_string_lossy().as_ref());
    assert_eq!(std::fs::read(&to).unwrap(), std::fs::read(&md_src).unwrap());
    assert!(backend.open_artifact(&sid, &md.id, false).unwrap_err().contains("testbox"));
    assert!(!here.join("sessions").exists(), "nothing kept on this computer");

    // The activity panel's files and a reply's hook stats are the host's too.
    // The project's memory folder is on the host.
    let report = call("session_activity", json!({})).unwrap();
    let mem = std::path::PathBuf::from(report["memory"]["dir"].as_str().expect("memory is on"));
    assert!(mem.starts_with(&there), "{}", mem.display());
    std::fs::create_dir_all(&mem).unwrap();
    std::fs::write(mem.join("MEMORY.md"), "- old note\n").unwrap();
    let memory = call("memory_file", json!({"path": "MEMORY.md"})).unwrap();
    assert_eq!(memory, "- old note\n");
    call("save_activity_file", json!({"memory": "MEMORY.md", "text": "- a longer note, saved on the host\n"})).unwrap();
    assert_eq!(std::fs::read_to_string(mem.join("MEMORY.md")).unwrap(), "- a longer note, saved on the host\n");
    let report = call("session_activity", json!({})).unwrap();
    assert_eq!(
        report["memory"]["files"][0]["text"], "- a longer note, saved on the host\n",
        "the host's report has the new text"
    );
    let agents = report["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|f| f["path"].as_str().filter(|p| p.ends_with("AGENTS.md")))
        .expect("AGENTS.md was sent")
        .to_string();
    call("save_activity_file", json!({"path": agents, "text": "Be very brief.\n"})).unwrap();
    assert_eq!(std::fs::read_to_string(work.join("AGENTS.md")).unwrap(), "Be very brief.\n");
    assert!(call("save_activity_file", json!({"memory": "new.md", "text": "x"})).is_err());
    let on_host = leeway_core::session::Session::find_exact(&there.join("sessions"), &sid)
        .unwrap()
        .hook_stats(&reply_key("Second."));
    let stats = call("hook_stats", json!({"session_id": sid, "reply_key": reply_key("Second.")})).unwrap();
    assert_eq!(stats["found"].as_bool(), Some(on_host.is_some()), "{stats}");
    let none = call("hook_stats", json!({"session_id": sid, "reply_key": reply_key("never said")})).unwrap();
    assert_eq!(none["found"], false);
    assert!(!here.join("sessions").exists() && !here.join("projects").exists(), "nothing kept on this computer");

    // A bookmark of a reply in the host's chat is kept here, and lists with the chat's title and project from the host.
    call("add_bookmark", json!({"session_id": sid, "turn": 1, "text": "Second.", "message": "two"})).unwrap();
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(here.join("bookmarks.json")).unwrap()).unwrap();
    assert_eq!(kept["bookmarks"][0]["host"], "testbox", "{kept}");
    let list = call("list_bookmarks", json!({})).unwrap();
    assert_eq!(list[0]["exists"], true, "{list}");
    assert_eq!(list[0]["title"], "one");
    assert_eq!(list[0]["project"], shop["id"]);
    // Opening it opens the chat on the host.
    let opened = call("resume_session", json!({"id": sid})).unwrap();
    assert!(said(&opened).contains(&"Second.".into()));

    // Stopping the child and observing the reader's EOF are separate operations.
    // Wait for the fixture to actually report the host disconnected before checking
    // the host-specific error; a first broken-pipe error is not the state under test.
    let stop_host = || {
        backend.remote_hosts().stop("testbox");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while backend.remote_hosts().relay("testbox").is_some() {
            assert!(std::time::Instant::now() < deadline, "synthetic relay never disconnected");
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    // While the host is away, the bookmark waits for it rather than reading as a removed chat.
    stop_host();
    // An open remote chat cannot fall back to the local model catalog while away.
    assert!(call("session_model_choices", json!({})).unwrap_err().contains("testbox"));
    let list = call("list_bookmarks", json!({})).unwrap();
    assert_eq!(
        (list[0]["exists"].as_bool(), list[0]["waiting_for"].as_str()),
        (Some(false), Some("testbox")),
        "{list}"
    );

    // Keep the original desktop/offline case above independent of direct relay calls.
    // The fixture's socket belongs to its disposable home and its stopped child is gone.
    let restart_host = || {
        match std::fs::remove_file(there.join("hostd.sock")) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => panic!("{e}"),
        }
        backend.remote_hosts().adopt("testbox", host_command("serve_as_fork_host", &there)).unwrap();
        backend.remote_hosts().relay("testbox").unwrap()
    };

    // Two connecting desktops may send different policy revisions. The relay must keep its own
    // durable epoch, rather than letting an older desktop revision resurrect a revoked choice.
    // Call the actual relay directly so the desktop's usual pre-open settings push does not mask this sequence.
    let relay = restart_host();
    let sync =
        |revision: &str, mode: &str| {
            relay.call("use_settings", json!({
            "settings": {"permissions": mode, "permission_revision": revision, "session": {"titles": false}},
            "config": {"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}},
            "keys": {},
        }), Duration::from_secs(30)).unwrap()
        };
    let open = || relay.call("resume_session", json!({"id":sid}), Duration::from_secs(30)).unwrap();
    sync("desktop-revision-A", "auto");
    assert_eq!(open()["permission"], "auto");
    relay.call("set_permission", json!({"mode":"bypass"}), Duration::from_secs(30)).unwrap();
    sync("desktop-revision-A", "auto");
    assert_eq!(open()["permission"], "bypass", "an identical sync preserves the chat choice");
    sync("desktop-revision-B", "ask");
    assert_eq!(open()["permission"], "ask");
    sync("desktop-revision-A", "auto");
    assert_eq!(open()["permission"], "auto", "an older desktop must not restore a revoked bypass");
    drop(relay);
    let epoch = std::fs::read(there.join("relay-permission-policy.json")).unwrap();

    // Restart the synthetic daemon; its local epoch mapping survives, but the revoked choice does not.
    stop_host();
    let relay = restart_host();
    relay.call("use_settings", json!({
        "settings": {"permissions": "auto", "permission_revision": "desktop-revision-A", "session":{"titles":false}},
        "config": {"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}},
        "keys": {},
    }), Duration::from_secs(30)).unwrap();
    assert_eq!(relay.call("resume_session", json!({"id":sid}), Duration::from_secs(30)).unwrap()["permission"], "auto");
    assert_eq!(std::fs::read(there.join("relay-permission-policy.json")).unwrap(), epoch);
}
