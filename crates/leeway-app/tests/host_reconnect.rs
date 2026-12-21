//! A host's chats and terminals keep running when the app's connection drops: a turn goes on with its command, a turn
//! that waits for a yes keeps waiting, a terminal's shell goes on, and when the app connects again it gets what it
//! missed and can answer and type. An app that starts later finds the host's terminals. A scheduled run goes on
//! through a drop and ends well; one the host loses when it restarts fails, saying so.
//!
//! The host is this test program run again: once as the host daemon (`daemon_for_test`), with its own Leeway folder,
//! and once per connection as the relay's bridge to it (`bridge_for_test`), so a dropped connection is a bridge that
//! is killed while the daemon runs on.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use base64::Engine as _;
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

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn registry(script: ScriptedProvider) -> BaseRegistry {
    Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = script.clone();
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
        call(
            "c1",
            "bash",
            json!({"command": format!("sleep 2 && echo finished > {}", work.join("long.txt").display())}),
        ),
        reply("The long job finished."),
        call("c2", "bash", json!({"command": format!("echo ran > {}", work.join("asked.txt").display())})),
        reply("Ran after the yes."),
        // A scheduled run that goes on through a dropped connection.
        call(
            "c3",
            "bash",
            json!({"command": format!("sleep 2 && echo done > {}", work.join("scheduled.txt").display())}),
        ),
        reply("The scheduled job finished."),
        // A scheduled run the host loses when it restarts.
        call("c4", "bash", json!({"command": "sleep 60"})),
        reply("Never seen."),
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
fn a_hosts_work_runs_on_through_a_dropped_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let (here, there, work) = (tmp.path().join("here"), tmp.path().join("there"), tmp.path().join("work"));
    for d in [&here, &there, &work] {
        std::fs::create_dir_all(d).unwrap();
    }
    let socket = tmp.path().join("hostd.sock");
    std::env::set_var("LEEWAY_HOME", &here);
    std::fs::write(
        here.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();

    let start_daemon = || {
        let _ = std::fs::remove_file(&socket);
        let d = Daemon(
            test_program("daemon_for_test")
                .env("LEEWAY_HOME", &there)
                .env("LEEWAY_TEST_DAEMON_SOCKET", &socket)
                .env("LEEWAY_TEST_WORK", &work)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        eventually("the daemon's socket", || socket.exists());
        d
    };
    let mut daemon = start_daemon();
    let bridge = || {
        let mut c = test_program("bridge_for_test");
        c.env("LEEWAY_HOME", &there).env("LEEWAY_TEST_BRIDGE_SOCKET", &socket);
        c
    };

    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let s = seen.clone();
    let sink: Sink = Arc::new(move |v: Value| s.lock().unwrap().push(v));
    let backend = Backend::new(registry(ScriptedProvider::new(vec![])), plugins(), sink);
    backend
        .call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}))
        .unwrap();
    let hosts = backend.remote_hosts();
    hosts.adopt("testbox", bridge()).unwrap();
    let project = backend
        .call(
            "create_project",
            json!({"name": "Remote", "workdir": {"kind": "ssh", "host": "testbox", "path": work}, "sources": []}),
        )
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

    // A terminal in the project runs on the host.
    let term = backend.terminal_open(Some(project["id"].as_str().unwrap()), None, 80, 24, None, Some("utf-8")).unwrap();
    assert!(term.remote && term.project.as_deref() == project["id"].as_str());
    let printed = |seen: &Arc<Mutex<Vec<Value>>>, id: u64| -> String {
        let bytes: Vec<u8> = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "terminal_output" && e["terminal"] == id)
            .flat_map(|e| B64.decode(e["data"].as_str().unwrap()).unwrap())
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    backend.terminal_write(term.id, "echo one-$((40+2))\n", None).unwrap();
    eventually("the terminal's output", || printed(&seen, term.id).contains("one-42"));

    // The connection drops while a command runs in it: the shell goes on, and what it printed comes after.
    let done = work.join("term.txt");
    backend
        .terminal_write(term.id, &format!("sleep 1 && echo two-$((40+3)) && touch {}\n", done.display()), None)
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    hosts.relay("testbox").unwrap().stop();
    eventually("the connection to close", || hosts.relay("testbox").is_none());
    eventually("the shell to go on with no app", || done.exists());
    hosts.adopt("testbox", bridge()).unwrap();
    eventually("what the terminal printed meanwhile", || printed(&seen, term.id).contains("two-43"));
    let listed = backend.terminal_list().unwrap();
    assert_eq!(listed.iter().filter(|t| t.id == term.id && t.remote).count(), 1, "{listed:?}");
    let buf = backend.terminal_buffer(term.id).unwrap();
    assert!(String::from_utf8_lossy(&B64.decode(buf.data).unwrap()).contains("two-43"));
    backend.terminal_write(term.id, "echo three-$((40+4))\n", None).unwrap();
    eventually("typing after the drop", || printed(&seen, term.id).contains("three-44"));

    // Another app (this computer after a restart) finds the terminal and can type in it.
    let seen2 = Arc::new(Mutex::new(Vec::<Value>::new()));
    let s2 = seen2.clone();
    let other = Backend::new(
        registry(ScriptedProvider::new(vec![])),
        plugins(),
        Arc::new(move |v: Value| s2.lock().unwrap().push(v)),
    );
    other.remote_hosts().adopt("testbox", bridge()).unwrap();
    let found = other.terminal_list().unwrap();
    let mine = found.iter().find(|t| t.remote).expect("the host's terminal is listed");
    assert_eq!(mine.project.as_deref(), project["id"].as_str());
    other.terminal_write(mine.id, "echo four-$((40+5))\n", None).unwrap();
    eventually("output in the other app", || printed(&seen2, mine.id).contains("four-45"));
    other.remote_hosts().stop("testbox");

    // Closing it ends the shell there.
    backend.terminal_close(term.id).unwrap();
    assert!(!backend.terminal_list().unwrap().iter().any(|t| t.id == term.id));

    // A scheduled run in the project goes on while the connection is down, and ends well once it is back.
    let sched = |action: &str, args: Value| backend.call("schedules", json!({"action": action, "args": args}));
    let draft = json!({"name": "Nightly", "instructions": "Run it there.", "project": project["id"],
        "when": {"every": "daily", "times": ["3:00"]}, "permissions": {"mode": "bypass"}});
    let sid = sched("create", json!({"draft": draft})).unwrap()["id"].as_str().unwrap().to_string();
    let last_run = || {
        let list = sched("list", json!({})).unwrap();
        let s = list["schedules"].as_array().unwrap().iter().find(|x| x["id"] == sid.as_str()).unwrap().clone();
        s["runs"].as_array().unwrap().last().cloned().unwrap_or(Value::Null)
    };
    sched("run_now", json!({"key": sid})).unwrap();
    eventually("the run's session on the host", || last_run()["session"].is_string());
    hosts.relay("testbox").unwrap().stop();
    eventually("the connection to close", || hosts.relay("testbox").is_none());
    eventually("the scheduled command to finish with no app", || work.join("scheduled.txt").exists());
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(last_run()["status"], "running", "a dropped connection doesn't fail the run: {}", last_run());
    hosts.adopt("testbox", bridge()).unwrap();
    eventually("the run to end", || last_run()["status"] != "running");
    let run = last_run();
    assert_eq!(
        (run["status"].as_str(), run["summary"].as_str()),
        (Some("done"), Some("The scheduled job finished.")),
        "{run}"
    );

    // A run the host loses when it restarts fails, saying so.
    sched("run_now", json!({"key": sid})).unwrap();
    eventually("the second run's session", || last_run()["session"].is_string() && last_run()["status"] == "running");
    std::thread::sleep(Duration::from_millis(500));
    hosts.relay("testbox").unwrap().stop();
    eventually("the connection to close", || hosts.relay("testbox").is_none());
    drop(daemon);
    daemon = start_daemon();
    hosts.adopt("testbox", bridge()).unwrap();
    eventually("the lost run to end", || last_run()["status"] != "running");
    let run = last_run();
    assert_eq!(
        (run["status"].as_str(), run["summary"].as_str()),
        (Some("failed"), Some("testbox restarted during the run.")),
        "{run}"
    );
    drop(daemon);
}
