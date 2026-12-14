//! A project whose folder is on an SSH host runs its sessions there: the session, its transcript and its commands are
//! the host's, and the window here sees them as its own. Its sessions are listed only while the host is connected.
//!
//! The host is this test program run again as a relay (`serve_as_host`), with its own Leeway folder, so nothing needs
//! SSH.

#[cfg(not(unix))]
use leeway_app::relay;
use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
#[cfg(not(unix))]
use std::io::{BufReader, Write};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    vec![PluginInfo {
        name: "none".into(),
        description: String::new(),
    }]
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The host's side: a relay on standard input and output, whose model runs one command and replies. Does nothing
/// unless `a_projects_sessions_run_on_its_host` started it.
#[test]
fn serve_as_host() {
    let Ok(home) = std::env::var("LEEWAY_TEST_HOST_HOME") else {
        return;
    };
    std::env::set_var("LEEWAY_HOME", &home);
    let marker = std::env::var("LEEWAY_TEST_MARKER").unwrap();
    let script = ScriptedProvider::new(vec![
        call(
            "c1",
            "bash",
            json!({"command": format!("echo on-the-host > {marker}")}),
        ),
        reply("Done on the host."),
        // A scheduled run of the project, started from the other computer.
        call(
            "c2",
            "bash",
            json!({"command": format!("echo on-the-host > {marker}")}),
        ),
        reply("Scheduled run done on the host."),
    ]);
    // The test runner has written "test serve_as_host ... " on the line: the relay's own lines start after it.
    println!();
    // On Unix the app's connection reaches a host daemon through the relay's bridge, as `leeway relay` does.
    #[cfg(unix)]
    {
        let hub = leeway_app::hostd::Hub::new();
        let backend = Arc::new(Backend::new(registry(script), plugins(), hub.sink()));
        let socket = std::path::PathBuf::from(std::env::var_os("LEEWAY_HOME").unwrap()).join("hostd.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        // SAFETY: geteuid has no preconditions.
        let me = unsafe { libc::geteuid() };
        std::thread::spawn(move || leeway_app::hostd::accept(listener, hub, backend, me, || {}));
        let no_start = || Err(std::io::Error::other("the daemon runs already"));
        leeway_app::hostd::bridge(std::io::stdin(), std::io::stdout(), &socket, &no_start).unwrap();
    }
    #[cfg(not(unix))]
    {
        let out = relay::output(Box::new(std::io::stdout()));
        let events = out.clone();
        let sink: Sink = Arc::new(move |v: Value| {
            if let Ok(mut w) = events.lock() {
                let _ = writeln!(w, "{}", json!({ "event": v }));
                let _ = w.flush();
            }
        });
        let backend = Arc::new(Backend::new(registry(script), plugins(), sink));
        relay::serve_with(backend, Box::new(BufReader::new(std::io::stdin())), out);
    }
}

fn sessions_in(home: &Path) -> usize {
    std::fs::read_dir(home.join("sessions"))
        .map(|d| d.count())
        .unwrap_or(0)
}

#[test]
fn a_projects_sessions_run_on_its_host() {
    let tmp = tempfile::tempdir().unwrap();
    let here = tmp.path().join("here");
    let there = tmp.path().join("there");
    let work = tmp.path().join("work");
    for d in [&here, &there, &work] {
        std::fs::create_dir_all(d).unwrap();
    }
    // This computer's settings name the model; the host has none of its own and gets them from here.
    std::env::set_var("LEEWAY_HOME", &here);
    std::fs::write(
        here.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let s = seen.clone();
    let sink: Sink = Arc::new(move |v: Value| s.lock().unwrap().push(v));
    let backend = Backend::new(registry(ScriptedProvider::new(vec![])), plugins(), sink);
    backend
        .call(
            "save_settings",
            json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}),
        )
        .unwrap();

    let marker = work.join("marker.txt");
    let mut host = Command::new(std::env::current_exe().unwrap());
    host.args([
        "serve_as_host",
        "--exact",
        "--nocapture",
        "--test-threads=1",
    ])
    .env("LEEWAY_TEST_HOST_HOME", &there)
    .env("LEEWAY_HOME", &there)
    .env("LEEWAY_TEST_MARKER", &marker);
    backend.remote_hosts().adopt("testbox", host).unwrap();

    let project = backend
        .call(
            "create_project",
            json!({"name": "Remote", "workdir": {"kind": "ssh", "host": "testbox", "path": work}, "sources": []}),
        )
        .unwrap();
    let pid = project["id"].as_str().unwrap().to_string();

    // A new chat in the project starts on the host; the window's numbers and the project are this computer's.
    let opened = backend
        .call("new_session", json!({"workdir": "", "project": pid}))
        .unwrap();
    let worker = opened["worker"].as_u64().unwrap();
    assert!(
        worker >= 1 << 40,
        "a host's worker gets a number of its own: {worker}"
    );
    assert_eq!(opened["project"], pid);
    backend
        .call("set_permission", json!({"mode": "bypass"}))
        .unwrap();
    backend
        .call("send_message", json!({"text": "Run it there."}))
        .unwrap();
    eventually("the turn on the host to end", || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "turn_end" && e["worker"] == worker)
    });
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap(),
        "on-the-host\n",
        "the command ran on the host"
    );
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "assistant" && e["text"] == "Done on the host."),
        "the host's reply came to the window"
    );
    assert_eq!(sessions_in(&there), 1, "the session is kept on the host");
    assert_eq!(sessions_in(&here), 0, "and not here");

    // The host's sessions are listed in this computer's project, and changes to them go to the host.
    let rows = backend.call("list_sessions", json!({})).unwrap();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["project"], pid);
    let id = rows[0]["id"].as_str().unwrap().to_string();
    backend
        .call("rename_session", json!({"id": id, "title": "Renamed"}))
        .unwrap();
    let rows = backend
        .call("list_sessions", json!({"project": pid}))
        .unwrap();
    assert_eq!(rows[0]["title"], "Renamed");
    let projects = backend.call("list_projects", json!({})).unwrap();
    assert_eq!(projects[0]["chats"], 1);
    assert_eq!(projects[0]["offline"], false);

    // Settings saved here reach the host's chat while it is open, spend limits included.
    let spend = || backend.call("session_spend", json!({})).unwrap();
    assert_eq!(spend()["session_cap"], Value::Null);
    backend
        .call(
            "save_settings",
            json!({"settings": {"session": {"titles": false, "suggestions": false}, "spend": {"enabled": true, "session_usd": 2.5}}, "keys": {}}),
        )
        .unwrap();
    eventually("the host to keep to the new limit", || {
        spend()["session_cap"] == json!(2.5)
    });
    assert!(
        !there.join("spend").exists(),
        "the host keeps the limits in memory"
    );

    // A project's MCP servers are kept in step on the host's copy of the project.
    let relay = backend.remote_hosts().relay("testbox").unwrap();
    let their_servers = || {
        let rows = relay
            .call("list_projects", json!({}), Duration::from_secs(10))
            .unwrap();
        rows[0]["mcp_servers"].clone()
    };
    let entry = json!({"url": "https://mcp.example.invalid/mcp", "enabled": false});
    backend
        .call(
            "project_mcp",
            json!({"action": "add", "args": {"project": pid, "name": "docs", "entry": entry}}),
        )
        .unwrap();
    eventually("the server to reach the host", || {
        their_servers() == json!({ "docs": entry })
    });
    backend
        .call(
            "project_mcp",
            json!({"action": "remove", "args": {"project": pid, "name": "docs"}}),
        )
        .unwrap();
    eventually("the server to go from the host", || {
        their_servers().is_null()
    });

    // A schedule in the project: this computer keeps it and starts its runs, which happen on the host.
    std::fs::remove_file(&marker).unwrap();
    let sched = |action: &str, args: Value| {
        backend.call("schedules", json!({"action": action, "args": args}))
    };
    let draft = json!({"name": "Nightly", "instructions": "Run it there.", "project": pid,
        "when": {"every": "daily", "times": ["3:00"]}, "permissions": {"mode": "bypass"}});
    let made = sched("create", json!({ "draft": draft })).unwrap();
    let sid = made["id"].as_str().unwrap().to_string();
    let last_run = || {
        let list = sched("list", json!({})).unwrap();
        let s = list["schedules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == sid.as_str())
            .unwrap()
            .clone();
        s["runs"]
            .as_array()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or(Value::Null)
    };
    sched("run_now", json!({ "key": sid })).unwrap();
    eventually("the scheduled run to end", || {
        last_run()["status"]
            .as_str()
            .is_some_and(|s| s != "running")
    });
    let run = last_run();
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(run["summary"], "Scheduled run done on the host.");
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap(),
        "on-the-host\n",
        "the scheduled run's command ran on the host"
    );
    assert_eq!(sessions_in(&there), 2, "its session is the host's");
    assert_eq!(sessions_in(&here), 0, "and not this computer's");
    let session = run["session"].as_str().unwrap();
    let rows = backend.call("list_sessions", json!({})).unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == session)
        .unwrap_or_else(|| panic!("the run's session is listed: {rows}"))
        .clone();
    assert_eq!(row["project"], pid);
    assert!(
        !there.join("schedules.json").exists(),
        "the host keeps no schedule of its own"
    );

    // The host goes away: its project stays, offline, and nothing of its chats shows.
    backend.remote_hosts().stop("testbox");
    eventually("the host to go", || {
        backend.remote_hosts().relay("testbox").is_none()
    });
    let projects = backend.call("list_projects", json!({})).unwrap();
    assert_eq!(projects[0]["offline"], true);
    assert_eq!(projects[0]["chats"], 0);
    assert_eq!(backend.call("list_sessions", json!({})).unwrap(), json!([]));
    let e = backend
        .call("new_session", json!({"workdir": "", "project": pid}))
        .unwrap_err();
    assert!(e.contains("isn't connected"), "{e}");
    let e = backend
        .call("send_message", json!({"text": "Still there?"}))
        .unwrap_err();
    assert!(e.contains("isn't connected"), "{e}");

    // A run while the host is away doesn't happen.
    sched("run_now", json!({ "key": sid })).unwrap();
    eventually("the run to give up", || {
        last_run()["status"]
            .as_str()
            .is_some_and(|s| s != "running")
    });
    let run = last_run();
    assert_eq!(run["status"], "failed", "{run}");
    assert_eq!(run["summary"], "testbox isn't connected.");
}
