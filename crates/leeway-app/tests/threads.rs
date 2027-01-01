//! Threads in the app: a session starts one, it runs in the background, waits on the person for a tool call, shows in
//! the waiting list and its session's thread list, can be opened while it runs, and its report wakes the session
//! that started it, which runs in the background too once the person opened the thread instead.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::{Provider, ProviderError, Request, Response};
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Sends a thread's calls to one script and the other sessions' to another, as the two run at once.
#[derive(Clone)]
struct Router {
    parent: ScriptedProvider,
    thread: ScriptedProvider,
}

impl Provider for Router {
    fn name(&self) -> &str {
        "scripted"
    }
    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        if req.system.contains("You are a thread") {
            self.thread.complete(req)
        } else {
            self.parent.complete(req)
        }
    }
}

/// Events until `done` says stop, or a timeout.
fn until(rx: &mpsc::Receiver<Value>, what: &str, mut done: impl FnMut(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let ev = rx.recv_timeout(left).unwrap_or_else(|_| panic!("timed out waiting for {what}"));
        if done(&ev) {
            return ev;
        }
    }
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_thread_runs_in_the_background_waits_on_the_person_and_reports_back() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let parent = ScriptedProvider::new(vec![
        call(
            "p1",
            "start_thread",
            json!({"title": "Count the files", "task": "Count the files in the folder for my review."}),
        ),
        reply("I started a thread to count the files."),
        reply("The thread counted the files."),
        reply("Noted."),
    ]);
    let thread = ScriptedProvider::new(vec![
        call("t1", "bash", json!({"command": "touch seen.txt && echo 3"})),
        call(
            "review-count",
            "task_outcome",
            json!({"kind": "review", "reason": "Review the file count.", "requires_action": false}),
        ),
        reply("There are 3 files."),
        reply("Yes, all three are text files."),
    ]);
    let router = Router { parent: parent.clone(), thread: thread.clone() };
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = router.clone();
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

    call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}))
        .unwrap();
    let opened = call("new_session", json!({"workdir": work})).unwrap();
    let parent_worker = opened["worker"].as_u64().unwrap();
    // Every change asks first; the thread takes the session's pick. Starting the thread is the session's own
    // bookkeeping, so it runs without asking.
    call("set_permission", json!({"mode": "ask"})).unwrap();
    call("send_message", json!({"text": "Count the files for my review."})).unwrap();

    // The parent's turn ends; the thread asks to run its command: it waits on the person, in the background.
    let (mut pid, mut ended, mut asked) = (None, false, None);
    until(&rx, "the parent's first turn and the thread's approval", |e| {
        if e["kind"] == "session" && pid.is_none() {
            pid = e["id"].as_str().map(str::to_string);
        }
        assert!(!(e["kind"] == "approval" && e["worker"] == parent_worker), "starting a thread asked: {e:?}");
        ended |= e["kind"] == "turn_end" && e["worker"] == parent_worker;
        if e["kind"] == "approval" && e["worker"] != parent_worker {
            asked = Some(e.clone());
        }
        ended && asked.is_some()
    });
    let pid = pid.expect("the parent's id");
    let ev = asked.unwrap();
    assert_eq!(ev["tool"], "bash");
    let thread_worker = ev["worker"].as_u64().unwrap();

    let waiting = call("waiting_on_you", json!({})).unwrap();
    let waiting = waiting.as_array().unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0]["tool"], "bash");
    assert_eq!(waiting[0]["what"], "touch seen.txt && echo 3");
    assert_eq!(waiting[0]["title"], "Count the files");
    assert_eq!(waiting[0]["thread_of"]["id"], pid.as_str());
    let tid = waiting[0]["session"].as_str().unwrap().to_string();

    let listed = call("session_threads", json!({"id": pid})).unwrap();
    let threads = listed["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0]["id"], tid.as_str());
    assert_eq!(threads[0]["state"], "waiting");
    assert!(listed["parent"].is_null());
    assert_eq!(call("session_threads", json!({"id": tid})).unwrap()["parent"]["id"], pid.as_str());

    // The sidebar lists the session, not its thread, and says something under it waits.
    let rows = call("list_sessions", json!({})).unwrap();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["id"], pid.as_str());
    assert_eq!(rows[0]["threads"], 1);
    assert_eq!(rows[0]["waiting"], true);
    assert_eq!(call("list_sessions", json!({"include_threads": true})).unwrap().as_array().unwrap().len(), 2);

    // The side panel reads the thread without opening it.
    let side = call("read_session", json!({"id": tid})).unwrap();
    assert_eq!(side["busy"], true);
    assert_eq!(side["waiting"], true);
    assert_eq!(side["title"], "Count the files");
    assert_eq!(side["thread_of"]["id"], pid.as_str());
    assert_eq!(
        side["history"][0],
        json!({"kind": "from_parent", "text": "Count the files in the folder for my review."})
    );

    // Opening the thread shows the running worker, with its question.
    let shown = call("resume_session", json!({"id": tid})).unwrap();
    assert_eq!(shown["worker"], thread_worker);
    assert_eq!(shown["busy"], true);
    assert_eq!(shown["asking"]["tool"], "bash");
    assert_eq!(shown["thread_of"]["id"], pid.as_str());
    assert_eq!(shown["permission"], "ask");
    assert_eq!(
        shown["history"][0],
        json!({"kind": "from_parent", "text": "Count the files in the folder for my review."})
    );
    assert!(call("answer_approval", json!({"worker": thread_worker, "allow": true})).unwrap().as_bool().unwrap());
    until(&rx, "the thread's turn", |e| e["kind"] == "turn_end" && e["worker"] == thread_worker);

    // Its report wakes the parent, which runs in the background and takes the report in.
    eventually("the parent's reply to the report", || parent.requests().len() == 3);
    let seen = parent.requests()[2].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(seen.contains("There are 3 files."), "{seen}");
    let ps = Session::find_exact(&Session::root(), &pid).unwrap();
    eventually("the parent to go idle", || !ps.is_running() && ps.load_meta().unwrap().status == "idle");
    // The thread explicitly requested review. Merely reading it does not accept the deliverable.
    let review = |w: &Value| w["kind"] == "review" && w["session"] == tid.as_str();
    eventually("the thread to review", || {
        call("waiting_on_you", json!({})).unwrap().as_array().unwrap().iter().any(review)
    });
    let waiting = call("waiting_on_you", json!({})).unwrap();
    let waiting = waiting.as_array().unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0]["session"], tid.as_str());
    assert_eq!(waiting[0]["what"], "Review the file count.");
    assert_eq!(waiting[0]["thread_of"]["id"], pid.as_str());
    let listed = call("session_threads", json!({"id": pid})).unwrap();
    let row = &listed["threads"][0];
    assert_eq!(row["state"], "done");
    assert_eq!(row["last"], "There are 3 files.");
    assert_eq!(row["complete"], false);
    assert_eq!(row["outcome"]["outcome"]["kind"], "review");
    assert_eq!(row["outcome"]["outcome"]["requires_action"], false);
    let attempt = row["outcome"]["attempt_id"].as_str().unwrap().to_string();
    call("mark_seen", json!({"id": tid})).unwrap();
    assert!(call("waiting_on_you", json!({})).unwrap().as_array().unwrap().iter().any(review));
    assert!(call("complete_task", json!({"id": tid, "complete": true, "attempt_id": "old"})).is_err());
    call("complete_task", json!({"id": tid, "complete": true, "attempt_id": attempt})).unwrap();
    eventually("the exact review was accepted", || {
        call("waiting_on_you", json!({})).unwrap().as_array().unwrap().is_empty()
    });
    let listed = call("session_threads", json!({"id": pid})).unwrap();
    assert_eq!(listed["threads"][0]["complete"], true);
    assert!(listed["threads"][0]["outcome"]["accepted_at"].is_number());

    // The parent's chat shows the report as a report.
    let back = call("resume_session", json!({"id": pid})).unwrap();
    let report =
        back["history"].as_array().unwrap().iter().find(|e| e["kind"] == "report").cloned().expect("a report entry");
    assert_eq!(
        report,
        json!({"kind": "report", "thread": tid, "state": "done", "title": "Count the files", "text": "There are 3 files."})
    );

    // Stopping a session with no turn running does nothing.
    assert_eq!(call("stop_session", json!({"id": pid})).unwrap(), false);

    // The side panel writes to the thread without opening it: the thread answers in the background.
    call("send_to_session", json!({"id": tid, "text": "Are they text files?"})).unwrap();
    eventually("the thread's answer", || {
        let side = call("read_session", json!({"id": tid})).unwrap();
        !side["busy"].as_bool().unwrap()
            && side["history"].as_array().unwrap().iter().any(|e| e["text"] == "Yes, all three are text files.")
    });
    assert!(call("send_to_session", json!({"id": tid, "text": "  "})).is_err());

    // Its message box: the model and permission mode it has, and a pick of a mode for its next turn.
    let side = call("read_session", json!({"id": tid})).unwrap();
    assert!(["auto", "bypass", "ask"].contains(&side["permission"].as_str().unwrap()));
    assert!(!side["model"].as_str().unwrap().is_empty());
    assert_eq!(side["models"][0]["model"], side["model"]);
    assert_eq!(call("set_session_permission", json!({"id": tid, "mode": "bypass"})).unwrap(), "bypass");
    assert_eq!(call("read_session", json!({"id": tid})).unwrap()["permission"], "bypass");
    assert!(call("set_session_permission", json!({"id": tid, "mode": "nope"})).is_err());
    assert!(call("edit_session_message", json!({"id": tid, "message": 0, "text": "x", "new_text": " "})).is_err());

    // A synthetic pre-contract on-disk thread retains the old unread/dismiss behavior. No receipt is invented
    // for a historical reply and no success is inferred from opening it.
    let legacy = Session::create_with(&Session::root(), &work, &leeway_core::Config::default(), true).unwrap();
    leeway_core::thread::adopt(
        &ps.dir,
        &ps.load_meta().unwrap(),
        &legacy,
        "Legacy unresolved",
        leeway_core::title::TitleSource::Person,
    )
    .unwrap();
    let mut meta = legacy.load_meta().unwrap();
    meta.status = "idle".into();
    meta.replied = Some(leeway_core::util::now());
    meta.last_reply = Some("An older reply with no recorded outcome.".into());
    std::fs::write(
        legacy.transcript_path(),
        json!({"items": [
            leeway_core::item::Item::user_text("An older task"),
            leeway_core::item::Item::Assistant { text: meta.last_reply.clone().unwrap() }
        ]})
        .to_string(),
    )
    .unwrap();
    legacy.save_meta(&meta).unwrap();
    let legacy_id = meta.session_id;
    let legacy_row = || {
        let listed = call("session_threads", json!({"id": pid})).unwrap();
        listed["threads"].as_array().unwrap().iter().find(|t| t["id"] == legacy_id.as_str()).unwrap().clone()
    };
    let row = legacy_row();
    assert!(!row["lifecycle_known"].as_bool().unwrap_or(false));
    assert!(row["outcome"].is_null());
    assert_eq!(row["complete"], false);
    let legacy_review = |w: &Value| w["session"] == legacy_id.as_str() && w["kind"] == "review";
    assert!(call("waiting_on_you", json!({})).unwrap().as_array().unwrap().iter().any(legacy_review));
    call("mark_seen", json!({"id": legacy_id})).unwrap();
    assert!(!call("waiting_on_you", json!({})).unwrap().as_array().unwrap().iter().any(legacy_review));
    assert_eq!(legacy_row()["complete"], false);
    assert!(!legacy.state_dir().join("task-outcome.json").exists());
}
