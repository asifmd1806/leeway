#![allow(clippy::unwrap_used)]

use leeway_core::config::Config;
use leeway_core::item::Item;
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{ScriptedProvider, call, reply};
use leeway_core::thread::{self, ThreadHost};
use leeway_core::{Agent, RunStatus};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// A host that only records what it was asked to do; the test runs the threads itself.
#[derive(Default)]
struct Recorder {
    sent: Mutex<Vec<(String, String)>>,
    woken: Mutex<Vec<String>>,
}

impl ThreadHost for Recorder {
    fn send(&self, thread: &str, text: &str) -> anyhow::Result<()> {
        self.sent.lock().unwrap().push((thread.into(), text.into()));
        Ok(())
    }
    fn wake(&self, parent: &str) {
        self.woken.lock().unwrap().push(parent.into());
    }
}

fn tool_output(items: &[Item], n: usize) -> String {
    items
        .iter()
        .filter_map(|i| match i {
            Item::ToolResult { output, .. } => Some(output.clone()),
            _ => None,
        })
        .nth(n)
        .unwrap()
}

#[test]
fn a_thread_runs_apart_and_its_report_wakes_the_parent() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let root = tmp.path().join("sessions");
    let cfg = Config::layered(&[json!({"provider": "main", "model": "big", "status_line": false})]).unwrap();
    let host = Arc::new(Recorder::default());
    let mut reg = Registry::core(&cfg, &work);
    reg.set_thread_host(host.clone());

    // The parent starts a thread and ends its turn.
    let parent_model = ScriptedProvider::new(vec![
        call("c1", "start_thread", json!({"title": "Fix the login", "task": "Make the login form keep the email."})),
        reply("I started a thread for the login fix."),
    ]);
    let ps = Session::create(&root, &work, &cfg).unwrap();
    let mut parent =
        Agent::with_provider(cfg.clone(), ps.clone(), reg.clone(), Box::new(parent_model.clone())).unwrap();
    let names: Vec<String> = parent.tool_specs().into_iter().map(|t| t.name).collect();
    for t in thread::TOOLS {
        assert!(names.contains(&t.to_string()), "{t} missing from {names:?}");
    }
    let (status, _) = parent.submit("Fix the login and tell me", vec![]).unwrap();
    assert_eq!(status, RunStatus::Replied);
    let sent = host.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let (tid, task) = sent[0].clone();
    assert_eq!(task, format!("{}\nMake the login form keep the email.", thread::FROM_PARENT));
    assert!(tool_output(&parent_model.requests()[1], 0).contains(&format!("Started thread {tid}")));

    // The thread is a session of its own, linked to the parent, without the thread tools.
    let ts = Session::find_exact(&root, &tid).unwrap();
    let tm = ts.load_meta().unwrap();
    assert_eq!(tm.thread_of.as_deref(), Some(parent.meta.session_id.as_str()));
    assert_eq!(tm.title.as_deref(), Some("Fix the login"));
    let tcfg: Config = serde_json::from_str(&std::fs::read_to_string(ts.config_path()).unwrap()).unwrap();
    assert!(!tcfg.threads);
    let thread_model =
        ScriptedProvider::new(vec![reply("Done: the form keeps the email now (src/login.ts)."), reply("Renamed it.")]);
    let mut th = Agent::with_provider(tcfg, ts.clone(), reg.clone(), Box::new(thread_model.clone())).unwrap();
    assert!(th.tool_specs().iter().all(|t| !thread::TOOLS.contains(&t.name.as_str())));
    assert!(th.prompt().contains("You are a thread"));
    assert_eq!(thread::list(&ps.dir)[0].state, thread::State::Starting);

    // Its turn ends with a report to the parent, which wakes it.
    th.submit(&task, vec![]).unwrap();
    assert_eq!(host.woken.lock().unwrap().as_slice(), &[parent.meta.session_id.clone()]);
    let info = &thread::list(&ps.dir)[0];
    assert_eq!(info.state, thread::State::Done);
    assert!(info.last.as_deref().unwrap().starts_with("Done: the form"));
    assert_eq!(info.unread, 1);
    assert!(info.plan.is_none(), "no plan kept yet");
    // A thread that keeps a plan shows how far it is, to the parent's tools and the app.
    leeway_core::plan::Plan::store(
        &ts.dir,
        Some(
            &leeway_core::plan::Plan::parse(&json!({"steps": [
                {"text": "Find the form", "status": "done"},
                {"text": "Keep the email", "status": "in_progress"},
                {"text": "Test it", "status": "pending"}
            ]}))
            .unwrap(),
        ),
    )
    .unwrap();
    let p = thread::list(&ps.dir)[0].plan.clone().expect("progress");
    assert_eq!((p.done, p.total, p.now.as_deref()), (1, 3, Some("Keep the email")));

    // The person writes in the thread: the parent hears of it with its next turn, without being woken.
    th.submit("Also rename the field to email_address", vec![]).unwrap();
    assert_eq!(host.woken.lock().unwrap().len(), 2, "a turn after the person's message still reports");

    // The parent's wake turn gets the reports as a message, with a status note.
    parent_model_push(&parent_model, vec![reply("The login fix is done.")]);
    let woke = parent.wake().unwrap().expect("there were reports");
    assert_eq!(woke.0, RunStatus::Replied);
    let reqs = parent_model.requests();
    let last = reqs.last().unwrap();
    let texts: Vec<String> = last.iter().map(|i| i.text()).collect();
    let reports = texts.iter().find(|t| t.starts_with(thread::REPORT_HEAD)).expect("reports in the request");
    assert_eq!(thread::parse_reports(reports).len(), 2);
    assert!(texts.iter().any(|t| t.contains("the person wrote in your thread") && t.contains("email_address")));
    assert!(texts.iter().any(|t| t.contains(thread::STATUS_NOTE)));
    // Nothing left: another wake does nothing.
    assert!(parent.wake().unwrap().is_none());

    // read_thread shows the unread messages once, then nothing new.
    parent_model_push(
        &parent_model,
        vec![call("r1", "read_thread", json!({"id": tid})), call("r2", "read_thread", json!({"id": tid})), reply("ok")],
    );
    parent.submit("what did it say?", vec![]).unwrap();
    let reqs = parent_model.requests();
    let first = tool_output(reqs.last().unwrap(), 1);
    assert!(first.contains("[thread]\nDone: the form") && first.contains("[the person]\nAlso rename"), "{first}");
    let second = tool_output(reqs.last().unwrap(), 2);
    assert!(second.contains("0 message(s)"), "{second}");

    // The thread's spending counts against the parent's limit, and the parent's against the thread's.
    let family = parent.family_meter();
    assert!(family.cost_usd >= parent.meta.meter.cost_usd);
    assert_eq!(family.input_tokens, parent.meta.meter.input_tokens + th.meta.meter.input_tokens);
    assert_eq!(th.family_meter().input_tokens, family.input_tokens);
}

fn parent_model_push(p: &ScriptedProvider, more: Vec<Result<leeway_core::Response, leeway_core::ProviderError>>) {
    p.push(more);
}

#[test]
fn saved_inbox_receipt_is_not_inserted_twice_after_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({"provider": "main", "model": "big", "status_line": false})]).unwrap();
    let reg = Registry::core(&cfg, &work);
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut original = Agent::with_provider(
        cfg.clone(),
        session.clone(),
        reg.clone(),
        Box::new(ScriptedProvider::new(vec![reply("ready")])),
    )
    .unwrap();
    original.submit("start", vec![]).unwrap();
    drop(original);
    let d = thread::Delivery {
        t: 1.0,
        thread: "thread".into(),
        title: "test".into(),
        kind: "report".into(),
        state: "done".into(),
        text: "durable report".into(),
    };
    thread::deliver(&session.dir, &d).unwrap();
    // Simulate a process that saved its transcript receipt but died before acknowledging the queue.
    let raw = std::fs::read_to_string(session.state_dir().join("inbox.jsonl")).unwrap();
    let entry: serde_json::Value = serde_json::from_str(raw.trim()).unwrap();
    let path = session.transcript_path();
    let mut transcript: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    transcript["items"].as_array_mut().unwrap().push(json!(Item::user_text(thread::report_text(&d))));
    transcript["inbox_receipts"] = json!([entry["id"].as_str().unwrap()]);
    std::fs::write(&path, serde_json::to_vec(&transcript).unwrap()).unwrap();
    let model = ScriptedProvider::new(vec![reply("received the report")]);
    let mut recovered = Agent::with_provider(cfg, session.clone(), reg, Box::new(model.clone())).unwrap();
    assert!(recovered.wake().unwrap().is_some());
    let request = model.requests();
    let count = request.last().unwrap().iter().filter(|item| item.text().contains("durable report")).count();
    assert_eq!(count, 1);
    assert!(!thread::has_reports(&session.dir));
    assert!(recovered.wake().unwrap().is_none());
}

#[test]
fn cross_host_report_replay_after_later_transcript_save_is_not_a_new_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({"provider": "main", "model": "big", "status_line": false})]).unwrap();
    let reg = Registry::core(&cfg, &work);
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut original = Agent::with_provider(
        cfg.clone(),
        session.clone(),
        reg.clone(),
        Box::new(ScriptedProvider::new(vec![reply("ready"), reply("received"), reply("next")])),
    )
    .unwrap();
    original.submit("start", vec![]).unwrap();
    let d = thread::Delivery {
        t: 1.0,
        thread: "thread".into(),
        title: "test".into(),
        kind: "report".into(),
        state: "done".into(),
        text: "cross-host durable report".into(),
    };
    thread::deliver_with_id(&session.dir, &d, "bot-mail:operation").unwrap();
    thread::deliver_with_id(&session.dir, &d, "bot-mail:operation").unwrap();
    assert!(original.wake().unwrap().is_some());
    original.submit("next", vec![]).unwrap();
    drop(original);
    // Retry after sender lost its acknowledgment and after the recipient saved later transcript turns.
    thread::deliver_with_id(&session.dir, &d, "bot-mail:operation").unwrap();
    let model = ScriptedProvider::new(vec![]);
    let mut recovered = Agent::with_provider(cfg, session.clone(), reg, Box::new(model.clone())).unwrap();
    assert!(recovered.wake().unwrap().is_none());
    assert!(model.requests().is_empty());
    assert!(!thread::has_reports(&session.dir));
    let raw = std::fs::read_to_string(session.transcript_path()).unwrap();
    assert_eq!(raw.matches("cross-host durable report").count(), 1);
}

#[test]
fn a_channel_result_is_only_the_first_explicit_submission_and_preserves_parent_reports() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("sessions");
    let cfg = Config::layered(&[json!({"provider":"main","model":"big","status_line":false,"threads":false})]).unwrap();
    let host = Arc::new(Recorder::default());
    let mut reg = Registry::core(&cfg, tmp.path());
    reg.set_thread_host(host.clone());
    let parent = Session::create(&root, tmp.path(), &cfg).unwrap();
    let mut pm = parent.load_meta().unwrap();
    pm.project = Some("bot-id".into());
    parent.save_meta(&pm).unwrap();

    let make_task = |required: Option<bool>| {
        let task = Session::create(&root, tmp.path(), &cfg).unwrap();
        thread::adopt(&parent.dir, &pm, &task, "Channel task", leeway_core::title::TitleSource::Person).unwrap();
        let origin = thread::ChannelOrigin {
            channel: "channel".into(),
            root_message: "root".into(),
            request_message: "mention".into(),
            bot: "bot-id".into(),
            task: task.load_meta().unwrap().session_id,
            submitted_text: "Explicit request".into(),
            response_required: required,
        };
        thread::set_channel_origin(&task, &origin).unwrap();
        (task, origin)
    };
    let (task, origin) = make_task(None);
    let model = ScriptedProvider::new(vec![reply("Channel answer"), reply("Private answer")]);
    let mut agent = Agent::with_provider(cfg.clone(), task.clone(), reg.clone(), Box::new(model)).unwrap();
    agent.submit("Explicit request", vec![]).unwrap();
    let report = thread::channel_report(&task).unwrap().unwrap();
    assert_eq!(report.origin, origin);
    assert_eq!(report.text, "Channel answer");
    assert_eq!(host.woken.lock().unwrap().as_slice(), &[pm.session_id.clone()]);
    agent.submit("Private follow-up", vec![]).unwrap();
    assert_eq!(thread::channel_report(&task).unwrap().unwrap().text, "Channel answer");

    let (other, _) = make_task(None);
    let model = ScriptedProvider::new(vec![reply("Private first"), reply("Later matching request")]);
    let mut agent = Agent::with_provider(cfg.clone(), other.clone(), reg.clone(), Box::new(model)).unwrap();
    agent.submit("Private first input", vec![]).unwrap();
    agent.submit("Explicit request", vec![]).unwrap();
    assert!(thread::channel_report(&other).unwrap().is_none());
    for (required, expected) in [(false, "no reply"), (true, "required response missing")] {
        let (task, _) = make_task(Some(required));
        let model = ScriptedProvider::new(vec![reply("NO_CHANNEL_REPLY")]);
        let mut agent = Agent::with_provider(cfg.clone(), task.clone(), reg.clone(), Box::new(model)).unwrap();
        agent.submit("Explicit request", vec![]).unwrap();
        let report = thread::channel_report(&task).unwrap().unwrap();
        assert!(!report.publish);
        assert!(report.text.is_empty());
        assert_eq!(report.state, expected);
    }
}

#[test]
fn explicit_task_outcomes_require_actual_attempt_evidence_and_preserve_pending_decisions() {
    use leeway_core::Response;
    use leeway_core::provider::ProviderError;
    use leeway_core::thread::{TaskOutcome, current_task_outcome, is_complete};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("sessions");
    let cfg = Config::layered(&[json!({"provider":"main","model":"big","status_line":false,
        "threads":false,"undo_files":false,"sandbox":{"enabled":false}})])
    .unwrap();
    let parent = Session::create(&root, tmp.path(), &cfg).unwrap();
    let pm = parent.load_meta().unwrap();
    let run = |ask: &str, script: Vec<Result<Response, ProviderError>>| {
        let session = Session::create(&root, tmp.path(), &cfg).unwrap();
        thread::adopt(&parent.dir, &pm, &session, "Task", leeway_core::title::TitleSource::Person).unwrap();
        let reg = Registry::core(&cfg, tmp.path());
        let mut a =
            Agent::with_provider(cfg.clone(), session.clone(), reg, Box::new(ScriptedProvider::new(script))).unwrap();
        a.submit(ask, vec![]).unwrap();
        let receipt = current_task_outcome(&session).unwrap().expect("explicit attempt stamped");
        let done = is_complete(&session, &session.load_meta().unwrap());
        (a, session, receipt.outcome, done)
    };
    let verified = |refs: Vec<&str>| {
        call(
            "outcome",
            "task_outcome",
            json!({"kind":"verified","summary":"Verified requested result","evidence":refs}),
        )
    };
    let shell = |id: &str, command: &str| call(id, "bash", json!({"command":command}));
    let (mut a, session, outcome, done) =
        run("Give a simple answer", vec![verified(vec!["reply"]), reply("Four. Want another example?")]);
    assert!(done);
    assert!(matches!(outcome, TaskOutcome::Verified { .. }));
    assert!(a.undo().unwrap().is_some());
    assert!(!is_complete(&session, &session.load_meta().unwrap()));
    assert_eq!(thread::task_receipts(&session).unwrap().len(), 1, "undo keeps evidence history");

    let (_, _, outcome, done) = run("Do the work", vec![reply("Done.")]);
    assert!(!done);
    assert!(matches!(outcome, TaskOutcome::Blocked { .. }));
    let (_, _, outcome, done) =
        run("Write a file", vec![shell("c1", "printf x > created.txt"), verified(vec!["reply"]), reply("Wrote it.")]);
    assert!(!done);
    assert!(matches!(outcome, TaskOutcome::Blocked { .. }));
    let (_, _, outcome, done) = run(
        "Write and read back a file",
        vec![
            shell("c1", "printf x > verified.txt"),
            shell("c2", "cat verified.txt"),
            verified(vec!["t001_c1.txt", "t002_c1.txt"]),
            reply("Wrote it and read back x."),
        ],
    );
    assert!(done, "{outcome:?}");
    assert!(matches!(outcome, TaskOutcome::Verified { .. }));
    // More than 32 actual successful calls must remain verifiable, with all distinct
    // outputs retained in the durable receipt. There is no arbitrary fixed call cap.
    let mut many = Vec::new();
    let mut refs = Vec::new();
    for i in 1..=40 {
        many.push(shell(&format!("call-{i}"), &format!("printf item-{i}")));
        refs.push(format!("t{i:03}_c1.txt"));
    }
    many.push(verified(refs.iter().map(String::as_str).collect()));
    many.push(reply("Verified all 40 results."));
    let (_, session, outcome, done) = run("Confirm 40 items", many);
    assert!(done, "{outcome:?}");
    assert!(matches!(outcome, TaskOutcome::Verified { evidence, .. } if evidence.len() == 40));
    assert!(is_complete(&session, &session.load_meta().unwrap()));

    let (_, _, outcome, done) =
        run("Run a command", vec![shell("c1", "exit 2"), verified(vec!["reply"]), reply("Done.")]);
    assert!(!done);
    assert!(matches!(outcome, TaskOutcome::Blocked { .. }));
    let (_, _, outcome, done) = run(
        "Draft the note and wait for my approval to publish",
        vec![
            call(
                "r",
                "task_outcome",
                json!({"kind":"review","reason":"Approve draft before sending","requires_action":true}),
            ),
            reply("Draft for approval."),
        ],
    );
    assert!(!done);
    assert!(matches!(outcome, TaskOutcome::Review { requires_action: true, .. }));
    let (_, _, outcome, done) = run(
        "Check a result",
        vec![
            shell("c1", "printf original"),
            shell("c2", "printf changed > \"$LEEWAY_SESSION/log/outputs/t001_c1.txt\"; printf another"),
            verified(vec!["t001_c1.txt", "t002_c1.txt"]),
            reply("Verified."),
        ],
    );
    assert!(!done);
    assert!(matches!(outcome, TaskOutcome::Blocked { reason } if reason.contains("changed or became unavailable")));
    let (_, session, outcome, done) = run("Run and finish", vec![shell("c1", "exit 2"), Err(ProviderError::Cancelled)]);
    assert!(!done);
    assert_eq!(session.load_meta().unwrap().status, "interrupted");
    assert!(matches!(outcome, TaskOutcome::Blocked { .. }));
}

#[test]
fn completion_hook_cannot_replace_verified_evidence_or_final_reply() {
    use leeway_core::hooks::{Hook, HookResponse, SessionEvent};
    use leeway_core::thread::{TaskOutcome, current_task_outcome, is_complete};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ChangesEvidence {
        path: std::path::PathBuf,
        transcript: bool,
        calls: AtomicUsize,
    }
    impl Hook for ChangesEvidence {
        fn moment(&self, _ev: &SessionEvent<'_>, event: &str, _: &str, _: &serde_json::Value) -> HookResponse {
            if event == "TaskCompleted" {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let before = std::fs::read_to_string(&self.path).unwrap();
                let after = if self.transcript {
                    before.replace("Original final answer.", "Changed final answer.")
                } else {
                    "Changed tool evidence.".to_string()
                };
                assert_ne!(before, after);
                std::fs::write(&self.path, after).unwrap();
            }
            HookResponse::default()
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("sessions");
    let cfg = Config::layered(&[json!({"provider":"main","model":"big","status_line":false,
        "threads":false,"undo_files":false,"sandbox":{"enabled":false}})])
    .unwrap();
    let parent = Session::create(&root, tmp.path(), &cfg).unwrap();
    let pm = parent.load_meta().unwrap();
    for transcript in [false, true] {
        let session = Session::create(&root, tmp.path(), &cfg).unwrap();
        thread::adopt(&parent.dir, &pm, &session, "Task", leeway_core::title::TitleSource::Person).unwrap();
        let hook = Arc::new(ChangesEvidence {
            path: if transcript { session.transcript_path() } else { session.dir.join("log/outputs/t001_c1.txt") },
            transcript,
            calls: AtomicUsize::new(0),
        });
        let mut reg = Registry::core(&cfg, tmp.path());
        reg.add_hook(hook.clone());
        let script = ScriptedProvider::new(vec![
            call("c1", "bash", json!({"command":"printf original"})),
            call(
                "outcome",
                "task_outcome",
                json!({"kind":"verified","summary":"Checked result","evidence":["t001_c1.txt","reply"]}),
            ),
            reply("Original final answer."),
        ]);
        let mut agent = Agent::with_provider(cfg.clone(), session.clone(), reg, Box::new(script)).unwrap();
        agent.submit("Check the result", vec![]).unwrap();
        assert_eq!(hook.calls.load(Ordering::SeqCst), 1);
        assert!(!is_complete(&session, &session.load_meta().unwrap()));
        let outcome = current_task_outcome(&session).unwrap().unwrap().outcome;
        assert!(matches!(outcome, TaskOutcome::Blocked { reason } if reason.contains("during completion")));
    }
}
