//! Scheduled sessions through the backend: make a schedule, run it now, and see its run, its session and its
//! permission mode at work.

use leeway_app::backend::{Backend, PluginInfo};
use leeway_app::{BaseRegistry, Sink};
use leeway_core::item::Item;
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[test]
fn a_schedule_runs_in_a_session_that_follows_its_permission_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work").canonicalize().unwrap_or_else(|_| {
        std::fs::create_dir_all(tmp.path().join("work")).unwrap();
        tmp.path().join("work").canonicalize().unwrap()
    });
    std::fs::write(work.join("keep.txt"), "keep").unwrap();

    // First run, in the Auto mode: a command the check finds safe runs; one it finds risky stops the run.
    // Second run, in the Ask mode: its first tool call stops it.
    let model = ScriptedProvider::new(vec![
        call("c1", "bash", json!({"command": "echo checked", "description": "Say checked"})),
        reply("SAFE: prints text"),
        call("c2", "bash", json!({"command": "rm keep.txt", "description": "Remove keep.txt"})),
        reply("ASK: deletes a file the instructions didn't ask to remove"),
        call("c3", "bash", json!({"command": "ls", "description": "List files"})),
    ]);
    let m = model.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = m.clone();
        r.add_provider("scripted", Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)));
        Ok(r)
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let s = |action: &str, args: Value| b.call("schedules", json!({"action": action, "args": args}));

    // Make one: weekdays at 09:00 on this computer's clock, in the Auto mode, with a cost limit.
    let draft = json!({
        "name": " Morning  check ",
        "description": "Looks over the folder",
        "instructions": "Check the folder.",
        "workdir": work.display().to_string(),
        "when": {"every": "weekly", "days": ["fri", "mon", "tue", "wed", "thu"], "times": ["9:00"]},
        "permissions": {"mode": "auto", "max_cost_usd": 2.0},
    });
    let made = s("create", json!({"draft": draft})).unwrap();
    assert_eq!(made["name"], "Morning check");
    assert_eq!(made["describe"], "weekdays at 09:00");
    assert_eq!(made["allows"], "Auto: risky tool calls stop the run, stops at $2.00", "{made}");
    assert!(s("create", json!({"draft": {"name": "Odd", "instructions": "x", "workdir": work, "when": {"every": "daily", "times": ["9:00"]}, "permissions": {"mode": "allow"}}})).is_err());
    assert!(made["next_label"].as_str().unwrap().ends_with("09:00"), "{made}");
    let id = made["id"].as_str().unwrap().to_string();
    // Names are unique, and a schedule needs instructions.
    assert!(s("create", json!({"draft": {"name": "morning check", "instructions": "x", "workdir": work}})).is_err());
    assert!(s("create", json!({"draft": {"name": "Empty", "workdir": work}})).is_err());
    // The editor's preview.
    let p = s("preview", json!({"when": {"every": "daily", "times": ["18:30"]}})).unwrap();
    assert_eq!(p["describe"], "every day at 18:30");
    assert_eq!(p["next"].as_array().unwrap().len(), 3);

    // Pause and resume.
    assert!(s("pause", json!({"key": id})).unwrap()["next_run"].is_null());
    assert!(s("resume", json!({"key": id})).unwrap()["next_run"].is_number());

    // Run now: the run gets a session, in the schedule's folder, marked as the schedule's.
    let finished = |rx: &mpsc::Receiver<Value>| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
        let list = s("list", json!({})).unwrap();
        let sch = list["schedules"].as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).unwrap().clone();
        let last = sch["runs"].as_array().unwrap().last().unwrap().clone();
        if last["status"] != "running" {
            break last;
        }
        assert!(Instant::now() < deadline, "the run didn't end");
        let _ = rx.recv_timeout(Duration::from_millis(200));
        }
    };
    s("run_now", json!({"key": id})).unwrap();
    assert!(s("run_now", json!({"key": id})).unwrap_err().contains("already running"));
    let run = finished(&rx);
    assert_eq!(run["status"], "needs_you", "{run}");
    assert_eq!(run["trigger"], "manual");
    assert_eq!(
        run["summary"],
        "It stopped before bash (Remove keep.txt): deletes a file the instructions didn't ask to remove. Open the session to carry on."
    );
    let session = run["session"].as_str().unwrap().to_string();

    // The safe command ran; the risky one didn't.
    assert!(work.join("keep.txt").exists());
    let echoed = model.requests()[2].iter().any(|i| matches!(i, Item::ToolResult { output, .. } if output.starts_with("checked")));
    assert!(echoed);
    // The run started with a line on what it is, then the instructions.
    let first = model.requests()[0].iter().find_map(|i| match i {
        Item::User { .. } if i.text().contains("[Scheduled run") => Some(i.text()),
        _ => None,
    });
    let first = first.expect("the run's first message");
    assert!(first.contains("[Scheduled run of \"Morning check\""), "{first}");
    assert!(first.ends_with("Check the folder."), "{first}");

    // The session list says which schedule it belongs to, with its title.
    let rows = b.call("list_sessions", json!({"limit": 50})).unwrap();
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == session.as_str()).unwrap().clone();
    assert_eq!(row["schedule"], id.as_str());
    assert!(row["title"].as_str().unwrap().starts_with("Morning check · "), "{row}");
    assert_eq!(row["cwd"], work.display().to_string());
    // It opens like any other session once it's done.
    b.call("resume_session", json!({"id": session})).unwrap();

    // Edit: the Ask mode stops at the first tool call.
    let edited = s("edit", json!({"key": id, "draft": {"when": {"every": "monthly", "day": 31, "times": ["07:00"]}, "permissions": {"mode": "ask"}}})).unwrap();
    assert_eq!(edited["describe"], "monthly on the 31st (or the month's last day) at 07:00");
    assert_eq!(edited["allows"], "Ask: stops at the first tool call");
    s("run_now", json!({"key": id})).unwrap();
    let run = finished(&rx);
    assert_eq!(run["status"], "needs_you", "{run}");
    assert!(run["summary"].as_str().unwrap().starts_with("It stopped before bash (List files): its permission mode asks"), "{run}");

    // Delete: its sessions stay.
    s("remove", json!({"key": id})).unwrap();
    assert!(s("list", json!({})).unwrap()["schedules"].as_array().unwrap().is_empty());
    assert!(b.call("list_sessions", json!({"limit": 50})).unwrap().as_array().unwrap().iter().any(|r| r["id"] == session.as_str()));
}
