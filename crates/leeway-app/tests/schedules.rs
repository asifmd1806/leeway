//! Scheduled sessions through the backend: make a schedule, run it now, and see its run, its session and its
//! permission mode at work.
#![allow(clippy::unwrap_used)]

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
    // A schedule without a project runs in the home folder: here, the test's folder.
    std::env::set_var("HOME", &work);
    std::env::set_var("USERPROFILE", &work);

    // First run, Auto-approve: a command that only reads runs; a destructive one waits for the person, who declines
    // it; one the check finds destructive waits and is allowed. Second run, Approve all: nothing is checked.
    let model = ScriptedProvider::new(vec![
        call("c1", "bash", json!({"command": "echo checked", "description": "Say checked"})),
        call("c2", "bash", json!({"command": "rm keep.txt", "description": "Remove keep.txt"})),
        call("c3", "bash", json!({"command": "touch made.txt", "description": "Make made.txt"})),
        reply("ASK: writes a new file"),
        reply("Checked the folder."),
        call("c4", "bash", json!({"command": "rm keep.txt", "description": "Remove keep.txt"})),
        reply("Removed it."),
        reply("Space run complete."),
    ]);
    let m = model.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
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
    let s = |action: &str, args: Value| b.call("schedules", json!({"action": action, "args": args}));

    // Make one: weekdays at 09:00 on this computer's clock, Auto-approve, in no project.
    let draft = json!({
        "name": " Morning  check ",
        "description": "Looks over the folder",
        "instructions": "Check the folder.",
        "when": {"every": "weekly", "days": ["fri", "mon", "tue", "wed", "thu"], "times": ["9:00"]},
        "permissions": {"mode": "auto"},
    });
    let made = s("create", json!({"draft": draft})).unwrap();
    assert_eq!(made["name"], "Morning check");
    assert_eq!(made["describe"], "weekdays at 09:00");
    assert_eq!(made["allows"], "Auto-approve", "{made}");
    assert!(made["next_run"].is_number(), "{made}");
    for mode in ["allow", "ask"] {
        let odd = json!({"name": "Odd", "instructions": "x", "when": {"every": "daily", "times": ["9:00"]}, "permissions": {"mode": mode}});
        assert!(s("create", json!({"draft": odd})).is_err(), "{mode}");
    }
    let id = made["id"].as_str().unwrap().to_string();
    // Names are unique, and a schedule needs instructions.
    assert!(s("create", json!({"draft": {"name": "morning check", "instructions": "x"}})).is_err());
    assert!(s("create", json!({"draft": {"name": "Empty"}})).is_err());
    // The editor's preview: the next three runs.
    let p = s("preview", json!({"when": {"every": "daily", "times": ["18:30"]}})).unwrap();
    assert_eq!(p["describe"], "every day at 18:30");
    assert!(p["next"].as_array().unwrap().iter().all(Value::is_number) && p["next"].as_array().unwrap().len() == 3);

    // Upcoming calendar projection uses the same persisted cadence without modifying the cursor.
    let week = s("upcoming_week", json!({"offset": 1})).unwrap();
    assert_eq!(week["days"].as_array().unwrap().len(), 7);
    let occurrences =
        week["days"].as_array().unwrap().iter().flat_map(|d| d["occurrences"].as_array().unwrap()).collect::<Vec<_>>();
    assert_eq!(occurrences.len(), 5);
    assert!(occurrences.iter().all(|r| r["schedule"] == id && r["due"].is_number()));
    assert_eq!(s("list", json!({})).unwrap()["schedules"][0]["next_run"], made["next_run"]);
    assert!(s("upcoming_week", json!({"offset": 53})).is_err());

    // Pause and resume.
    assert!(s("pause", json!({"key": id})).unwrap()["next_run"].is_null());
    let paused_week = s("upcoming_week", json!({"offset": 1})).unwrap();
    assert!(paused_week["days"].as_array().unwrap().iter().all(|d| d["occurrences"].as_array().unwrap().is_empty()));
    assert!(s("resume", json!({"key": id})).unwrap()["next_run"].is_number());

    let last_run = || {
        let list = s("list", json!({})).unwrap();
        let sch = list["schedules"].as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).unwrap().clone();
        sch["runs"].as_array().unwrap().last().unwrap().clone()
    };
    let wait_for = |rx: &mpsc::Receiver<Value>, what: &str, done: &dyn Fn(&Value) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let last = last_run();
            if done(&last) {
                break last;
            }
            assert!(Instant::now() < deadline, "{what}: {last}");
            let _ = rx.recv_timeout(Duration::from_millis(200));
        }
    };

    // Run now. The reading command runs; the destructive one waits for the person.
    s("run_now", json!({"key": id})).unwrap();
    assert!(s("run_now", json!({"key": id})).unwrap_err().contains("already running"));
    let run = wait_for(&rx, "the first question", &|r| !r["waiting"].is_null());
    assert_eq!(run["status"], "running");
    assert_eq!(run["trigger"], "manual");
    assert_eq!(run["waiting"]["what"], "Remove keep.txt", "{run}");
    assert_eq!(run["waiting"]["reason"], "It deletes keep.txt.");
    let rid = run["id"].as_str().unwrap().to_string();
    s("answer", json!({"key": id, "run": rid, "allow": false})).unwrap();
    // It carries on to the next call the check asks about, which the person allows.
    let run = wait_for(&rx, "the second question", &|r| r["waiting"]["what"] == "Make made.txt");
    assert_eq!(run["waiting"]["reason"], "writes a new file");
    s("answer", json!({"key": id, "run": rid, "allow": true})).unwrap();
    let run = wait_for(&rx, "the end of the first run", &|r| r["status"] != "running");
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(run["summary"], "Checked the folder.");
    assert!(run["waiting"].is_null());
    assert!(s("answer", json!({"key": id, "run": rid, "allow": true})).unwrap_err().contains("isn't waiting"));
    let session = run["session"].as_str().unwrap().to_string();

    // The declined command didn't run; the allowed one did; the model was told about the one it declined.
    assert!(work.join("keep.txt").exists());
    assert!(work.join("made.txt").exists());
    let told = model
        .requests()
        .iter()
        .flatten()
        .any(|i| matches!(i, Item::ToolResult { output, .. } if output.contains("the person declined")));
    assert!(told);
    // The run started with a line on what it is, then the instructions.
    let first = model.requests()[0].iter().find_map(|i| match i {
        Item::User { .. } if i.text().contains("[Scheduled run") => Some(i.text()),
        _ => None,
    });
    let first = first.expect("the run's first message");
    assert!(first.contains("[Scheduled run of \"Morning check\""), "{first}");
    assert!(first.ends_with("Check the folder."), "{first}");

    // The session list says which schedule it belongs to, with its title; it ran in the home folder.
    let rows = b.call("list_sessions", json!({"limit": 50})).unwrap();
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == session.as_str()).unwrap().clone();
    assert_eq!(row["schedule"], id.as_str());
    assert!(row["title"].as_str().unwrap().starts_with("Morning check · "), "{row}");
    assert_eq!(row["cwd"], work.display().to_string());
    // It opens like any other session once it's done.
    b.call("resume_session", json!({"id": session})).unwrap();

    // Edit to Approve all: the same destructive command runs without a question.
    let edited = s("edit", json!({"key": id, "draft": {"when": {"every": "monthly", "day": 31, "times": ["07:00"]}, "permissions": {"mode": "bypass"}}})).unwrap();
    assert_eq!(edited["describe"], "monthly on the 31st (or the month's last day) at 07:00");
    assert_eq!(edited["allows"], "Approve all");
    s("run_now", json!({"key": id})).unwrap();
    let run = wait_for(&rx, "the bypass run", &|r| r["status"] != "running" && r["id"] != rid.as_str());
    assert_eq!(run["status"], "done", "{run}");
    assert!(!work.join("keep.txt").exists());

    // Delete: its sessions stay.
    s("remove", json!({"key": id})).unwrap();
    assert!(s("list", json!({})).unwrap()["schedules"].as_array().unwrap().is_empty());
    assert!(b
        .call("list_sessions", json!({"limit": 50}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == session.as_str()));

    let mut spaces = leeway_core::space::Spaces::default();
    let space_work = tmp.path().join("space-work");
    std::fs::create_dir_all(&space_work).unwrap();
    let space = spaces
        .create(leeway_core::space::Draft {
            name: "Fresh Space".into(),
            workdir: Some(leeway_core::project::Folder::local(&space_work)),
            ..Default::default()
        })
        .unwrap();
    spaces.save(&home.join("spaces.json")).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false,"plugins":["unselected"],"mcp_servers":{"unselected":{"command":"not-started"}},"hooks":{"pre_tool":[]}}"#).unwrap();
    let make = |owner: &str| json!({"name":"Space run","instructions":"Work here","space":owner,"when":{"every":"daily","times":["09:00"]},"permissions":{"mode":"bypass"}});
    assert!(s("create", json!({"draft":make("space-missing")})).is_err());
    let made = s("create", json!({"draft":make(&space.id)})).unwrap();
    assert_eq!(made["space"], space.id.as_str());
    assert!(made["project"].is_null());
    let id = made["id"].as_str().unwrap();
    s("run_now", json!({"key":id})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let run = loop {
        let r = s("list", json!({})).unwrap()["schedules"][0]["runs"].as_array().unwrap().last().unwrap().clone();
        if r["status"] != "running" {
            break r;
        }
        assert!(Instant::now() < deadline, "{r}");
        let _ = rx.recv_timeout(Duration::from_millis(200));
    };
    assert_eq!(run["status"], "done", "{run}");
    let session = leeway_core::session::Session::find_exact(
        &leeway_core::session::Session::root(),
        run["session"].as_str().unwrap(),
    )
    .unwrap();
    let meta = session.load_meta().unwrap();
    assert_eq!(meta.space.as_deref(), Some(space.id.as_str()));
    assert!(meta.project.is_none());
    assert_eq!(meta.cwd, space_work.canonicalize().unwrap());
    let saved = leeway_core::Config::layered(&[leeway_core::Config::read_layer(&session.config_path()).unwrap()]).unwrap();
    assert!(saved.plugins.is_empty() && saved.mcp_servers.is_empty() && saved.hooks.is_none());
}
