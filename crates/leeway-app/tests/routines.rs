//! A bot's routines through the backend: make one for a bot, run it, and see the run as a thread of the bot's chat
//! whose report wakes the chat; a routine that keeps failing pauses and the chat is told; a dismissed suggestion is
//! kept; removing the bot takes its routines with it.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::item::Item;
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::session::Session;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::Arc;

#[path = "common/scripted_backend.rs"]
mod fixture;
#[path = "common/poll.rs"]
mod poll;
use poll::wait;

#[test]
fn routines_run_as_threads_of_the_bot_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();

    let model = ScriptedProvider::new(vec![
        reply("Hello."),
        reply("Nothing changed on the pricing pages."),
        reply("Nightly check: nothing new."),
        reply("Your release check paused after failing three times."),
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
    let sink: Sink = Arc::new(|_: Value| {});
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let s = |action: &str, args: Value| b.call("schedules", json!({"action": action, "args": args}));
    let transcript = |sid: &str| {
        std::fs::read_to_string(home.join("sessions").join(sid).join("transcript.json")).unwrap_or_default()
    };

    let scout = call("create_bot", json!({"name": "Scout", "purpose": "Watches pricing pages."})).unwrap();
    let bot = scout["id"].as_str().unwrap().to_string();
    let chat = scout["chat"].as_str().unwrap().to_string();
    wait("the greeting", || transcript(&chat).contains("Hello."));

    // A routine is a schedule with the bot's id: it runs in the bot's project. Names are unique within the bot only.
    let draft = json!({"name": "Nightly check", "instructions": "Look over the pricing pages.", "bot": "Scout",
                       "when": {"every": "daily", "times": ["02:00"]}});
    let made = s("create", json!({"draft": draft})).unwrap();
    assert_eq!(made["bot"], bot.as_str());
    assert_eq!(made["project"], bot.as_str());
    assert!(s("create", json!({"draft": draft})).unwrap_err().contains("already a routine"));
    let plain = json!({"name": "Nightly check", "instructions": "x", "when": {"every": "daily", "times": ["03:00"]}});
    let plain = s("create", json!({"draft": plain})).unwrap();
    assert!(plain["bot"].is_null());
    assert!(s("edit", json!({"key": plain["id"], "draft": {"bot": "Scout"}})).unwrap_err().contains("when it is made"));
    s("remove", json!({"key": plain["id"]})).unwrap();
    // One for a while only: it carries its end.
    let temp = json!({"name": "Launch week", "instructions": "x", "bot": "Scout", "when": {"every": "daily", "times": ["09:00"]},
                      "ends": "2099-01-01T09:00"});
    let temp = s("create", json!({"draft": temp})).unwrap();
    assert!(temp["ends_at"].as_f64().is_some() && temp["ended"] == false);
    s("remove", json!({"key": temp["id"]})).unwrap();
    let id = made["id"].as_str().unwrap().to_string();

    // Run it now: the run is a thread of the bot's chat, and its report wakes the chat, which passes it on.
    let run = || -> Value {
        let list = s("list", json!({})).unwrap();
        let sch = list["schedules"].as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).cloned().unwrap();
        sch["runs"].as_array().unwrap().last().cloned().unwrap_or(Value::Null)
    };
    s("run_now", json!({"key": id})).unwrap();
    wait("the run", || run()["status"] == "done");
    let session = run()["session"].as_str().unwrap().to_string();
    let meta = Session::open(&home.join("sessions").join(&session)).unwrap().load_meta().unwrap();
    assert_eq!(meta.thread_of.as_deref(), Some(chat.as_str()));
    assert_eq!(meta.project.as_deref(), Some(bot.as_str()));
    assert_eq!(meta.schedule.as_deref(), Some(id.as_str()));
    let links = leeway_core::thread::Links::load(&home.join("sessions").join(&chat));
    assert!(links.threads.iter().any(|l| l.id == session), "{links:?}");
    let first = model.requests()[1].iter().find_map(|i| match i {
        Item::User { .. } if i.text().contains("[Routine") => Some(i.text()),
        _ => None,
    });
    assert!(first.expect("the run's message").ends_with("Look over the pricing pages."));
    wait("the chat to take the report", || transcript(&chat).contains("Nightly check: nothing new."));
    let shown = call("resume_session", json!({"id": chat})).unwrap();
    assert!(
        shown["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "report" && e["title"].as_str().unwrap_or("").starts_with("Nightly check · ")),
        "{shown}"
    );
    // The chat's thread list holds it; the chats list doesn't.
    let chats = call("list_sessions", json!({})).unwrap();
    assert!(!chats.to_string().contains(&session));

    // A routine whose runs fail three times in a row pauses, and the bot's chat is told.
    let broken = json!({"name": "Release check", "instructions": "x", "bot": bot, "model": "nope/x",
                        "when": {"every": "daily", "times": ["04:00"]}});
    let broken = s("create", json!({"draft": broken})).unwrap();
    let key = broken["id"].as_str().unwrap().to_string();
    let get = |key: &str| -> Value {
        let list = s("list", json!({})).unwrap();
        list["schedules"].as_array().unwrap().iter().find(|x| x["id"] == key).cloned().unwrap()
    };
    for n in 1..=3 {
        s("run_now", json!({"key": key})).unwrap();
        wait("a failed run", || {
            let runs = get(&key)["runs"].as_array().unwrap().clone();
            runs.len() == n && runs[n - 1]["status"] == "failed"
        });
    }
    let after = get(&key);
    assert_eq!(after["paused"], true, "{after}");
    assert!(after["next_run"].is_null());
    wait("the chat to hear of the pause", || transcript(&chat).contains("paused after failing three times"));
    assert!(transcript(&chat).contains("failed 3 times in a row"));

    // A dismissed suggestion is kept on the bot.
    let row = call("bot_dismiss", json!({"id": bot, "key": "abc123"})).unwrap();
    assert_eq!(row["dismissed"], json!(["abc123"]));
    call("bot_dismiss", json!({"id": bot, "key": "abc123"})).unwrap();
    assert_eq!(call("list_bots", json!({})).unwrap()[0]["dismissed"], json!(["abc123"]));

    // Removing the bot takes its routines with it.
    call("remove_bot", json!({"id": bot})).unwrap();
    assert!(s("list", json!({})).unwrap()["schedules"].as_array().unwrap().is_empty());
}

/// Routine history is a bounded execution log, not the source of a task's resolution. Exercise the real
/// task outcome tool and backend read paths, without starting another 100 model runs just to trim that log.
#[test]
fn a_verified_routine_task_survives_history_rollover_and_backend_restart() {
    use fixture::{enter, scripted_backend, scripted_home};
    use leeway_app::schedules::{Run, Schedules, KEEP_RUNS};
    use leeway_core::testing::call as tool_call;

    if !enter("a_verified_routine_task_survives_history_rollover_and_backend_restart", true) {
        return;
    }
    scripted_home();
    // The requested work is entirely synthetic and local: check twelve rows and keep an actual CSV
    // as an artifact. The result references the real operation outputs, not model-only claims.
    let csv = format!("source,status\n{}", (1..=12).map(|i| format!("fixture-{i},unchanged\n")).collect::<String>());
    let finished = "Verified all 12 sources: unchanged. Saved comparison.csv.";
    let model = ScriptedProvider::new(vec![
        reply("Hello."),
        tool_call(
            "check-fixture",
            "bash",
            json!({"command": "cat comparison.csv && wc -l < comparison.csv", "description": "Check all source rows"}),
        ),
        tool_call("keep-csv", "artifact_save", json!({"path": "comparison.csv", "title": "Comparison CSV"})),
        tool_call(
            "resolve-check",
            "task_outcome",
            json!({"kind": "verified", "summary": finished, "evidence": ["t001_c1.txt", "t002_c1.txt", "reply"]}),
        ),
        reply(finished),
        reply("Noted the nightly check."),
    ]);
    let b = scripted_backend(&model, Arc::new(|_: Value| {}));
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let s = |action: &str, args: Value| call("schedules", json!({"action": action, "args": args}));
    call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}))
        .unwrap();

    let bot = call("create_bot", json!({"name": "Fixture Scout", "purpose": "Check local test data."})).unwrap();
    let bot_id = bot["id"].as_str().unwrap().to_string();
    let chat = bot["chat"].as_str().unwrap().to_string();
    let work = std::path::PathBuf::from(bot["workdir"]["path"].as_str().unwrap());
    std::fs::write(work.join("comparison.csv"), &csv).unwrap();
    let parent = Session::find_exact(&Session::root(), &chat).unwrap();
    wait("the bot's initial greeting", || {
        !parent.is_running() && parent.load_meta().unwrap().last_reply.as_deref() == Some("Hello.")
    });
    call("update_bot", json!({"id": bot_id, "permissions": "always_allow"})).unwrap();
    let made = s(
        "create",
        json!({"draft": {
            "name": "Fixture check",
            "instructions": "Check all 12 rows of comparison.csv and save it as an artifact.",
            "bot": bot_id,
            "when": {"every": "daily", "times": ["02:00"]}
        }}),
    )
    .unwrap();
    let schedule = made["id"].as_str().unwrap().to_string();
    let next_due = made["next_run"].clone();
    let schedule_row = || {
        let list = s("list", json!({})).unwrap();
        list["schedules"].as_array().unwrap().iter().find(|row| row["id"] == schedule.as_str()).unwrap().clone()
    };
    s("run_now", json!({"key": schedule})).unwrap();
    wait("the first routine run to finish", || {
        schedule_row()["runs"].as_array().unwrap().last().is_some_and(|run| run["status"] != "running")
    });
    let first = schedule_row()["runs"][0].clone();
    assert_eq!(first["status"], "done", "{first}");
    assert!(first["waiting"].is_null());
    // Completing a manual run leaves the ordinary cadence alone.
    assert_eq!(schedule_row()["next_run"], next_due);
    let run_id = first["id"].as_str().unwrap().to_string();
    let sid = first["session"].as_str().unwrap().to_string();
    let task = Session::find_exact(&Session::root(), &sid).unwrap();
    let task_row = |backend: &leeway_app::Backend| {
        let listed = backend.call("session_threads", json!({"id": chat})).unwrap();
        listed["threads"].as_array().unwrap().iter().find(|t| t["id"] == sid.as_str()).unwrap().clone()
    };
    wait("runtime verification to resolve the task", || task_row(&b)["complete"] == true);
    let before = task_row(&b);
    assert_eq!(before["state"], "done", "{before}");
    let receipt = before["outcome"].clone();
    assert_eq!(receipt["task_id"], sid.as_str());
    assert_eq!(receipt["run_id"], run_id.as_str());
    assert!(receipt["at"].as_f64().unwrap() > 0.0);
    assert!(!receipt["attempt_id"].as_str().unwrap().is_empty());
    assert!(task.state_dir().join("task-outcome.json").is_file(), "the verified receipt must be on disk");
    assert_eq!(receipt["outcome"]["kind"], "verified");
    assert_eq!(receipt["outcome"]["summary"], finished);
    let evidence = receipt["outcome"]["evidence"].as_array().unwrap();
    let reply_reference = format!("transcript.json#attempt={}", receipt["attempt_id"].as_str().unwrap());
    assert!(evidence.iter().any(|e| e["kind"] == "reply" && e["reference"] == reply_reference.as_str()));
    for file in ["t001_c1.txt", "t002_c1.txt"] {
        let reference = format!("log/outputs/{file}");
        assert!(
            evidence.iter().any(|e| e["kind"] == "tool_output" && e["reference"] == reference.as_str()),
            "{evidence:?}"
        );
        assert!(task.outputs_dir().join(file).is_file(), "{file}");
    }
    assert!(std::fs::read_to_string(task.outputs_dir().join("t001_c1.txt")).unwrap().contains("fixture-12,unchanged"));
    assert!(task.unseen(&task.load_meta().unwrap()), "the task must still be unread");
    let waiting_for_task = |backend: &leeway_app::Backend| {
        backend.call("waiting_on_you", json!({})).unwrap().as_array().unwrap().iter().any(|item| item["session"] == sid)
    };
    assert!(!waiting_for_task(&b), "reading the completed task must be optional");

    let artifacts = b.call("artifacts", json!({"action": "list", "args": {"session": sid}})).unwrap();
    let artifact_id = artifacts["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["title"] == "Comparison CSV")
        .expect("the verified routine saved its actual CSV")["id"]
        .as_str()
        .unwrap()
        .to_string();
    let read_csv = |backend: &leeway_app::Backend| {
        backend.call("artifacts", json!({"action": "text", "args": {"session": sid, "id": artifact_id}})).unwrap()
            ["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(read_csv(&b), csv);
    // This small artifact is a Leeway copy, not just a linked working file. Remove only the isolated fixture source.
    std::fs::remove_file(work.join("comparison.csv")).unwrap();
    // Once the report reached the bot, there should be no live thread/parent turn to carry on after restart.
    wait("the bot to receive its completed report", || {
        !parent.is_running() && parent.load_meta().unwrap().last_reply.as_deref() == Some("Noted the nightly check.")
    });

    // Populate only synthetic skipped history, using the real bounded writer. No additional routine is run
    // and no task is invented. Pausing this isolated test schedule prevents an incidental due time.
    s("pause", json!({"key": schedule})).unwrap();
    let path = leeway_app::schedules::default_path();
    Schedules::update(&path, |all| {
        let row = all.find_mut(&schedule)?;
        for n in 1..=KEEP_RUNS {
            let at = leeway_core::util::now();
            row.push_run(Run {
                id: format!("fixture-skip-{n}"),
                status: "skipped".into(),
                trigger: "schedule".into(),
                due: at,
                started: at,
                finished: Some(at),
                count: 1,
                ..Run::default()
            });
        }
        Ok(())
    })
    .unwrap();
    let saved = Schedules::load(&path).unwrap();
    let runs = &saved.find(&schedule).unwrap().runs;
    assert_eq!(runs.len(), 100);
    assert_eq!(runs[0].id, "fixture-skip-1");
    assert!(runs.iter().all(|run| run.id != run_id && run.session.is_none()));

    // Throw away the first backend. A new backend, with an empty model script and the same isolated
    // persisted home, must load the old task's verification without retrying it or showing a review badge.
    drop(b);
    let no_replay = ScriptedProvider::default();
    let next = scripted_backend(&no_replay, Arc::new(|_: Value| {}));
    let after = task_row(&next);
    assert_eq!(after["complete"], true, "{after}");
    assert_eq!(after["state"], "done");
    assert_eq!(after["outcome"], receipt, "resolution must be independent of the trimmed run rows");
    assert!(task.unseen(&task.load_meta().unwrap()), "the resolved task remains unread after reload");
    assert!(!waiting_for_task(&next), "an unread verified task must not reappear in Waiting on you");
    let history = next.call("read_session", json!({"id": sid})).unwrap();
    assert!(
        history["history"].as_array().unwrap().iter().any(|entry| entry["text"] == finished),
        "the completed conversation stays inspectable: {history}"
    );
    assert_eq!(read_csv(&next), csv, "the completed artifact stays accessible");
    assert!(std::fs::read_to_string(task.outputs_dir().join("t001_c1.txt")).unwrap().contains("fixture-12,unchanged"));
    assert!(task.outputs_dir().join("t002_c1.txt").is_file());
    assert!(!waiting_for_task(&next));
    // Explicitly acknowledging the optional result also leaves the verified resolution untouched.
    next.call("mark_seen", json!({"id": sid})).unwrap();
    assert!(!task.unseen(&task.load_meta().unwrap()));
    let viewed = task_row(&next);
    assert_eq!(viewed["complete"], true);
    assert_eq!(viewed["outcome"], receipt);
    assert!(!waiting_for_task(&next));
    assert!(no_replay.requests().is_empty(), "inspection must not replay completed work");

    // A *new* request is a different attempt. A bare reply without explicit outcome/evidence cannot
    // inherit old verification or manufacture an implicit review request from its unread result.
    no_replay.push(vec![reply("I did not verify the renewed check."), reply("Noted the unresolved follow-up.")]);
    next.call("send_to_session", json!({"id": sid, "text": "Run a fresh check and verify the result."})).unwrap();
    wait("the unverified new attempt to settle", || {
        let row = task_row(&next);
        !task.is_running() && row["outcome"]["outcome"]["kind"] == "blocked"
    });
    let unverified = task_row(&next);
    assert_eq!(unverified["complete"], false, "{unverified}");
    assert_ne!(unverified["outcome"]["attempt_id"], receipt["attempt_id"]);
    assert!(task.unseen(&task.load_meta().unwrap()));
    assert!(!waiting_for_task(&next), "a blocked task is not an implicit review request");
    let receipts = leeway_core::thread::task_receipts(&task).unwrap();
    assert_eq!(receipts.len(), 2);
    assert_eq!(serde_json::to_value(&receipts[0]).unwrap(), receipt, "the original verified evidence remains");
    wait("the parent to receive the unresolved follow-up", || {
        !parent.is_running()
            && parent.load_meta().unwrap().last_reply.as_deref() == Some("Noted the unresolved follow-up.")
    });
}

#[test]
fn a_suggested_routine_is_checked() {
    let ok = leeway_app::routines::checked(&json!({
        "name": " Monday  summary ", "instructions": "Summarise.",
        "when": {"every": "weekly", "days": ["mon"], "times": ["9:00"]}
    }))
    .unwrap();
    assert_eq!(ok.0, "Monday summary");
    assert_eq!(ok.2.describe(), "every Mon at 09:00");
    assert!(leeway_app::routines::checked(
        &json!({"name": "x", "instructions": "y", "when": {"every": "interval", "minutes": 1}})
    )
    .is_err());
    assert!(leeway_app::routines::checked(
        &json!({"name": "x", "instructions": " ", "when": {"every": "hourly", "minute": 0}})
    )
    .is_err());
    assert!(leeway_app::routines::checked(
        &json!({"name": "x", "instructions": "y", "when": {"every": "fortnightly"}})
    )
    .is_err());

    // A routine for a while only: it ends at a time on this computer's clock.
    let daily = json!({"every": "daily", "times": ["09:00"]});
    let ends = leeway_app::routines::checked(
        &json!({"name": "x", "instructions": "y", "when": daily, "ends": "2027-01-15T18:00"}),
    )
    .unwrap()
    .3;
    let tz = jiff::tz::TimeZone::system();
    assert_eq!(ends, Some(leeway_app::schedules::parse_end("2027-01-15T18:00", &tz).unwrap()));
    assert_eq!(
        leeway_app::routines::checked(&json!({"name": "x", "instructions": "y", "when": daily})).unwrap().3,
        None
    );
    assert!(leeway_app::routines::checked(&json!({"name": "x", "instructions": "y", "when": daily, "ends": "soon"}))
        .is_err());
}
