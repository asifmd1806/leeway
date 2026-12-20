//! The plan tool: the plan is kept in the session's folder, shown to the model again when it may have lost it,
//! reminded about when it goes stale, reported to the display, and taken back by undo.
#![allow(clippy::unwrap_used)]

use leeway_core::agent::Event;
use leeway_core::item::Item;
use leeway_core::plan::{self, Plan, Status};
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, Config, RunStatus};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

fn steps(list: &[(&str, &str)]) -> Value {
    json!({"steps": list.iter().map(|(t, s)| json!({"text": t, "status": s})).collect::<Vec<_>>()})
}

fn bash(cmd: &str) -> Value {
    json!({"command": cmd, "description": "test"})
}

/// The notes that start with the plan note, in the items of one request.
fn plan_notes(items: &[Item]) -> Vec<String> {
    items.iter().map(|i| i.text()).filter(|t| t.contains(plan::NOTE)).collect()
}

/// The plans the agent reported, in order.
type Plans = Arc<Mutex<Vec<Option<Plan>>>>;

fn setup(cfg: Value) -> (tempfile::TempDir, Agent, ScriptedProvider, Session, Plans) {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[cfg]).unwrap();
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let provider = ScriptedProvider::new(vec![]);
    let reg = Registry::core(&cfg, &work);
    let mut agent = Agent::with_provider(cfg, session.clone(), reg, Box::new(provider.clone())).unwrap();
    let seen: Plans = Arc::default();
    let s = seen.clone();
    agent.set_observer(move |ev| {
        if let Event::Plan { plan } = ev {
            s.lock().unwrap().push(plan.clone());
        }
    });
    (tmp, agent, provider, session, seen)
}

#[test]
fn the_plan_is_saved_shown_with_the_next_message_and_undone() {
    let (_tmp, mut agent, provider, session, seen) = setup(json!({"undo_files": false}));
    assert!(agent.tool_specs().iter().any(|t| t.name == plan::TOOL));

    provider.push(vec![
        call(
            "c1",
            plan::TOOL,
            steps(&[("Read the code", "done"), ("Change it", "in_progress"), ("Test it", "pending")]),
        ),
        reply("Working on it."),
    ]);
    let (status, _) = agent.submit("Fix the bug.", vec![]).unwrap();
    assert_eq!(status, RunStatus::Replied);
    let saved = Plan::load(&session.dir).expect("the plan is saved");
    assert_eq!(saved.steps.len(), 3);
    assert_eq!(saved.steps[1].status, Status::InProgress);
    assert_eq!(saved.progress().now.as_deref(), Some("Change it"));
    // The display heard about it.
    assert_eq!(seen.lock().unwrap().last().cloned().flatten().map(|p| p.steps.len()), Some(3));
    // The tool's result shows the model what it saved.
    let result = provider.requests()[1].iter().rev().find_map(|i| match i {
        Item::ToolResult { output, .. } => Some(output.clone()),
        _ => None,
    });
    assert!(result.unwrap().contains("[>] Change it"));

    // The next message comes with the plan, since steps are open.
    provider.push(vec![reply("Still on it.")]);
    agent.submit("How is it going?", vec![]).unwrap();
    let last = provider.requests().last().unwrap().clone();
    let notes = plan_notes(&last);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("1 of 3 done") && notes[0].contains("[x] Read the code"), "{}", notes[0]);

    // Undo takes the plan back to how it was before that message: the same plan here.
    agent.undo().unwrap().expect("something to undo");
    assert_eq!(Plan::load(&session.dir).map(|p| p.steps.len()), Some(3));
    // Undoing the first message takes the plan away with it.
    agent.undo().unwrap().expect("something to undo");
    assert!(Plan::load(&session.dir).is_none());
    assert_eq!(seen.lock().unwrap().last().cloned(), Some(None));
}

#[test]
fn a_plan_that_stays_open_through_many_calls_gets_a_reminder() {
    let (_tmp, mut agent, provider, _session, _seen) = setup(json!({"undo_files": false}));
    let mut script = vec![call("c0", plan::TOOL, steps(&[("Step one", "in_progress"), ("Step two", "pending")]))];
    for k in 0..plan::STALE_CALLS {
        script.push(call(&format!("c{}", k + 1), "bash", bash("true")));
    }
    script.push(reply("Done."));
    provider.push(script);
    agent.submit("Do the two steps.", vec![]).unwrap();
    let reqs = provider.requests();
    // No reminder until the calls add up...
    let before = &reqs[plan::STALE_CALLS as usize];
    assert!(!before.iter().any(|i| i.text().contains("hasn't changed")));
    // ...then one, with the plan.
    let after = reqs.last().unwrap();
    let reminders: Vec<String> = after.iter().map(|i| i.text()).filter(|t| t.contains("hasn't changed")).collect();
    assert_eq!(reminders.len(), 1);
    assert!(reminders[0].contains("[>] Step one"), "{}", reminders[0]);
}

#[test]
fn an_edited_transcript_brings_the_plan_back_and_a_finished_plan_is_not_repeated() {
    let (_tmp, mut agent, provider, session, _seen) = setup(json!({"undo_files": false}));
    provider.push(vec![call("c1", plan::TOOL, steps(&[("A", "in_progress"), ("B", "pending")])), reply("Started.")]);
    agent.submit("Go.", vec![]).unwrap();

    // The model (or the person) rewrote the transcript: the plan note may be gone with it.
    let raw = std::fs::read_to_string(session.transcript_path()).unwrap();
    let mut v: Value = serde_json::from_str(&raw).unwrap();
    v["items"].as_array_mut().unwrap().truncate(1);
    std::fs::write(session.transcript_path(), serde_json::to_string(&v).unwrap()).unwrap();
    provider.push(vec![call("c2", "bash", bash("true")), reply("Ok.")]);
    agent.submit("Next.", vec![]).unwrap();
    let reqs = provider.requests();
    // The message's own plan note is there once; an edit during the turn would bring it back too.
    assert_eq!(plan_notes(&reqs[reqs.len() - 2]).len(), 1);

    // Once every step is done, the plan isn't shown with new messages.
    provider.push(vec![call("c3", plan::TOOL, steps(&[("A", "done"), ("B", "done")])), reply("All done.")]);
    agent.submit("Finish.", vec![]).unwrap();
    let before = plan_notes(provider.requests().last().unwrap()).len();
    provider.push(vec![reply("Hi.")]);
    agent.submit("Thanks.", vec![]).unwrap();
    assert_eq!(plan_notes(provider.requests().last().unwrap()).len(), before);
    assert_eq!(Plan::load(&session.dir).unwrap().open(), 0);
}

#[test]
fn the_plan_tool_can_be_turned_off_and_is_kept_by_a_fork() {
    let (_tmp, agent, _provider, _session, _seen) = setup(json!({"plan": false}));
    assert!(!agent.tool_specs().iter().any(|t| t.name == plan::TOOL));

    let (tmp, mut agent, provider, session, _seen) = setup(json!({"undo_files": false}));
    provider.push(vec![call("c1", plan::TOOL, steps(&[("A", "pending")])), reply("Ok.")]);
    agent.submit("Go.", vec![]).unwrap();
    let root = tmp.path().join("sessions");
    let fork = session.fork(&root).unwrap();
    assert_eq!(Plan::load(&fork.dir).map(|p| p.steps.len()), Some(1));
    let at = session.fork_at(&root, 1).unwrap();
    assert!(Plan::load(&at.dir).is_none());
}
