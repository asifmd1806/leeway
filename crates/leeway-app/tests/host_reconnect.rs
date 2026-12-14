//! A host's chats keep running when the app's connection drops: a turn goes on with its command, a turn that waits
//! for a yes keeps waiting, and when the app connects again it gets what it missed and can answer.
//!
//! The host is this test program run again: once as the host daemon (`daemon_for_test`), with its own Leeway folder,
//! and once per connection as the relay's bridge to it (`bridge_for_test`), so a dropped connection is a bridge that
//! is killed while the daemon runs on.
#![cfg(unix)]

use leeway_app::hostd::{self, Hub};
use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn registry(script: ScriptedProvider) -> BaseRegistry {
    Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = script.clone();
        r.add_provider("scripted", Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)));
        Ok(r)
    })
}

fn plugins() -> Vec<PluginInfo> {
    vec![PluginInfo { name: "none".into(), description: String::new() }]
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The host daemon, serving on the socket `LEEWAY_TEST_DAEMON_SOCKET` until it is killed. Its model runs a long
/// command, then a command that needs a yes. Does nothing unless `a_hosts_chat_runs_on_through_a_dropped_connection`
/// started it.
#[test]
fn daemon_for_test() {
    let Ok(socket) = std::env::var("LEEWAY_TEST_DAEMON_SOCKET") else { return };
    let work = PathBuf::from(std::env::var("LEEWAY_TEST_WORK").unwrap());
    let script = ScriptedProvider::new(vec![
        call("c1", "bash", json!({"command": format!("sleep 2 && echo finished > {}", work.join("long.txt").display())})),
        reply("The long job finished."),
        call("c2", "bash", json!({"command": format!("echo ran > {}", work.join("asked.txt").display())})),
        reply("Ran after the yes."),
    ]);
    let hub = Hub::new();
    let backend = Arc::new(Backend::new(registry(script), plugins(), hub.sink()));
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    hostd::accept(listener, hub, backend, me);
}

/// One connection's bridge to the daemon on `LEEWAY_TEST_BRIDGE_SOCKET`, on standard input and output.
#[test]
fn bridge_for_test() {
    let Ok(socket) = std::env::var("LEEWAY_TEST_BRIDGE_SOCKET") else { return };
    // The test runner has written "test bridge_for_test ... " on the line: the bridge's own lines start after it.
    println!();
    let no_start = || Err(std::io::Error::other("the daemon runs already"));
    hostd::bridge(std::io::stdin(), std::io::stdout(), Path::new(&socket), &no_start).unwrap();
}

fn test_program(name: &str) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args([name, "--exact", "--nocapture", "--test-threads=1"]);
    c
}

/// Kills the daemon when the test ends, passed or not.
struct Daemon(std::process::Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_hosts_chat_runs_on_through_a_dropped_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let (here, there, work) = (tmp.path().join("here"), tmp.path().join("there"), tmp.path().join("work"));
    for d in [&here, &there, &work] {
        std::fs::create_dir_all(d).unwrap();
    }
    let socket = tmp.path().join("hostd.sock");
    std::env::set_var("LEEWAY_HOME", &here);
    std::fs::write(here.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#).unwrap();

    let _daemon = Daemon(
        test_program("daemon_for_test")
            .env("LEEWAY_HOME", &there)
            .env("LEEWAY_TEST_DAEMON_SOCKET", &socket)
            .env("LEEWAY_TEST_WORK", &work)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    eventually("the daemon's socket", || socket.exists());
    let bridge = || {
        let mut c = test_program("bridge_for_test");
        c.env("LEEWAY_HOME", &there).env("LEEWAY_TEST_BRIDGE_SOCKET", &socket);
        c
    };

    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let s = seen.clone();
    let sink: Sink = Arc::new(move |v: Value| s.lock().unwrap().push(v));
    let backend = Backend::new(registry(ScriptedProvider::new(vec![])), plugins(), sink);
    backend.call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}})).unwrap();
    let hosts = backend.remote_hosts();
    hosts.adopt("testbox", bridge()).unwrap();
    let project = backend
        .call("create_project", json!({"name": "Remote", "workdir": {"kind": "ssh", "host": "testbox", "path": work}, "sources": []}))
        .unwrap();
    let opened = backend.call("new_session", json!({"workdir": "", "project": project["id"]})).unwrap();
    let worker = opened["worker"].as_u64().unwrap();
    let count = |kind: &str| seen.lock().unwrap().iter().filter(|e| e["kind"] == kind && e["worker"] == worker).count();
    let said = |text: &str| seen.lock().unwrap().iter().any(|e| e["kind"] == "assistant" && e["text"] == text);

    // A long command starts, and the connection drops.
    backend.call("set_permission", json!({"mode": "bypass"})).unwrap();
    backend.call("send_message", json!({"text": "Run the long job."})).unwrap();
    eventually("the command to start", || count("tool_start") == 1);
    hosts.relay("testbox").unwrap().stop();
    eventually("the connection to close", || hosts.relay("testbox").is_none());

    // With no app connected, the turn goes on to its end on the host.
    eventually("the command to finish with no app", || work.join("long.txt").exists());
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(count("turn_end"), 0, "nothing reaches the app while it is away");

    // The app connects again: it gets what it missed, once, and the open chat goes on.
    hosts.adopt("testbox", bridge()).unwrap();
    eventually("the missed end of the turn", || count("turn_end") == 1);
    assert!(said("The long job finished."), "the reply given while the app was away came");
    assert_eq!(count("tool_start"), 1, "what the app had already got isn't sent again");
    assert!(!seen.lock().unwrap().iter().any(|e| e["kind"] == "reload_session"), "nothing had to be read again");

    // A command that needs a yes asks, the connection drops, and the question still waits when the app is back.
    backend.call("set_permission", json!({"mode": "ask"})).unwrap();
    backend.call("send_message", json!({"text": "Run it."})).unwrap();
    eventually("the question", || count("approval") == 1);
    hosts.relay("testbox").unwrap().stop();
    eventually("the connection to close", || hosts.relay("testbox").is_none());
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!work.join("asked.txt").exists(), "nothing ran without the yes");
    hosts.adopt("testbox", bridge()).unwrap();
    backend.call("answer_approval", json!({"worker": worker, "allow": true})).unwrap();
    eventually("the command after the yes", || work.join("asked.txt").exists());
    eventually("the second turn's end", || count("turn_end") == 2);
    assert!(said("Ran after the yes."));
}
