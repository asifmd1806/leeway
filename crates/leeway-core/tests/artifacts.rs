//! Artifacts through the agent loop: media a tool call makes is kept on its own and the display hears about it, the
//! model is told the ids, and `artifact_read` shows it images with the next call.
#![allow(clippy::unwrap_used)]

use leeway_core::agent::Event;
use leeway_core::artifact::{self, Entry, Index};
use leeway_core::item::{Item, Part};
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, Config, RunStatus};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const PNG: &str = r"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x02\x00\x00\x00\x03\x08\x06\x00\x00\x00";

fn setup(cfg: Value) -> (tempfile::TempDir, Agent, ScriptedProvider, Session, Arc<Mutex<Vec<Entry>>>) {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[cfg]).unwrap();
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let provider = ScriptedProvider::new(vec![]);
    let reg = Registry::core(&cfg, &work);
    let mut agent = Agent::with_provider(cfg, session.clone(), reg, Box::new(provider.clone())).unwrap();
    let seen: Arc<Mutex<Vec<Entry>>> = Arc::default();
    let s = seen.clone();
    agent.set_observer(move |ev| {
        if let Event::Artifacts { added } = ev {
            s.lock().unwrap().extend(added.iter().cloned());
        }
    });
    (tmp, agent, provider, session, seen)
}

fn bash(cmd: &str) -> Value {
    json!({"command": cmd, "description": "test"})
}

#[test]
fn media_made_by_a_tool_call_is_kept_and_shown_on_request() {
    let (_tmp, mut agent, provider, session, seen) = setup(json!({"undo_files": false}));
    let names: Vec<String> = agent.tool_specs().iter().map(|t| t.name.clone()).collect();
    for t in artifact::TOOLS {
        assert!(names.iter().any(|n| n == t), "{t} missing from {names:?}");
    }
    let scratch = artifact::scratch_dir(&session.dir);
    let shot = scratch.join("login.png");
    provider.push(vec![
        call("c1", "bash", bash(&format!("printf '{PNG}' > '{}' && echo made", shot.display()))),
        reply("Took a screenshot."),
    ]);
    let (status, _) = agent.submit("Take a screenshot of the login page.", vec![]).unwrap();
    assert_eq!(status, RunStatus::Replied);
    let index = Index::load(&session.dir);
    assert_eq!(index.artifacts.len(), 1, "{index:?}");
    let a = index.artifacts[0].clone();
    assert_eq!((a.title.as_str(), a.kind, a.how), ("login.png", artifact::Kind::Image, artifact::How::Auto));
    assert_eq!((a.width, a.height), (Some(2), Some(3)));
    assert_eq!(seen.lock().unwrap().len(), 1);
    // The model is told what was kept, with the id.
    let second = provider.requests()[1].clone();
    assert!(second.iter().any(|i| i.text().starts_with(artifact::KEPT_NOTE) && i.text().contains(&a.id)));

    // Saving it gives it a title; reading it shows the model the image with the next call.
    provider.push(vec![
        call("c2", artifact::SAVE, json!({"path": shot.display().to_string(), "title": "Login page"})),
        call("c3", artifact::READ, json!({"ids": [a.id]})),
        reply("It shows the login form."),
    ]);
    agent.submit("Keep it and look at it.", vec![]).unwrap();
    assert_eq!(Index::load(&session.dir).artifacts[0].title, "Login page");
    let reqs = provider.requests();
    let last = reqs.last().unwrap();
    let images = last.iter().find_map(|i| match i {
        Item::User { content } if !i.is_message() => Some(content.clone()),
        _ => None,
    });
    let images = images.expect("an images message");
    assert!(matches!(&images[1], Part::Image { data: Some(_), .. }), "{images:?}");
    // Nothing new was made, so nothing more is reported.
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn nothing_is_kept_when_artifacts_are_off() {
    let (_tmp, mut agent, provider, session, _) = setup(json!({"undo_files": false, "artifacts_auto": false}));
    let shot = agent.workdir().join("x.png");
    provider.push(vec![call("c1", "bash", bash(&format!("printf '{PNG}' > '{}'", shot.display()))), reply("ok")]);
    agent.submit("go", vec![]).unwrap();
    assert!(Index::load(&session.dir).artifacts.is_empty());
}

#[test]
fn a_document_the_agent_writes_is_kept_but_an_edit_to_one_is_not() {
    let (_tmp, mut agent, provider, session, seen) = setup(json!({"undo_files": false}));
    let work = agent.workdir().to_path_buf();
    std::fs::write(work.join("README.md"), "# Project\n").unwrap();
    provider.push(vec![
        call(
            "c1",
            "bash",
            bash("printf '# Findings\\n' > report.md && printf 'more\\n' >> README.md && printf 'x' > main.rs"),
        ),
        reply("Wrote the report."),
    ]);
    agent.submit("Write up what you found.", vec![]).unwrap();
    let index = Index::load(&session.dir);
    let titles: Vec<&str> = index.artifacts.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(titles, vec!["report.md"], "{index:?}");
    assert_eq!(index.artifacts[0].mime, "text/markdown; charset=utf-8");
    assert_eq!(seen.lock().unwrap().len(), 1);

    // In a later turn, editing the report it made doesn't keep it again, and a new one is kept.
    provider.push(vec![
        call("c2", "bash", bash("printf 'more\\n' >> report.md && printf 'a,b\\n' > table.csv")),
        reply("ok"),
    ]);
    agent.submit("Add to it and make a table.", vec![]).unwrap();
    let titles: Vec<String> = Index::load(&session.dir).artifacts.iter().map(|a| a.title.clone()).collect();
    assert_eq!(titles, vec!["report.md", "table.csv"]);
}

#[test]
fn a_canvas_is_shown_when_written_and_again_when_it_changes() {
    use leeway_core::canvas;
    let (_tmp, mut agent, provider, session, seen) = setup(json!({"undo_files": false}));
    let names: Vec<String> = agent.tool_specs().iter().map(|t| t.name.clone()).collect();
    for t in canvas::TOOLS {
        assert!(names.iter().any(|n| n == t), "{t} missing from {names:?}");
    }
    provider.push(vec![
        call(
            "c1",
            canvas::WRITE,
            json!({"title": "Plan", "kind": "plan", "blocks": [{"type": "markdown", "text": "Steps"}]}),
        ),
        reply("Wrote the plan."),
    ]);
    agent.submit("Plan it on a canvas.", vec![]).unwrap();
    let index = Index::load(&session.dir);
    assert_eq!(index.artifacts.len(), 1, "{index:?}");
    let id = index.artifacts[0].id.clone();
    assert_eq!(index.artifacts[0].kind, artifact::Kind::Canvas);
    assert_eq!(seen.lock().unwrap().len(), 1);

    provider.push(vec![
        call(
            "c2",
            canvas::EDIT,
            json!({"canvas": id, "ops": [{"op": "update", "id": "b1", "block": {"text": "Steps, done"}}]}),
        ),
        call("c3", canvas::READ, json!({"canvas": id})),
        reply("Updated."),
    ]);
    agent.submit("Tick it.", vec![]).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "the change is shown as the same artifact with a new hash");
    assert_eq!(seen[1].id, id);
    assert_ne!(seen[1].hash, seen[0].hash);
    assert_eq!(Index::load(&session.dir).artifacts.len(), 1);
}

#[test]
fn no_canvas_tools_when_canvas_is_off() {
    let (_tmp, agent, _provider, _session, _) = setup(json!({"undo_files": false, "canvas": false}));
    let names: Vec<String> = agent.tool_specs().iter().map(|t| t.name.clone()).collect();
    assert!(!names.iter().any(|n| n.starts_with("canvas_")), "{names:?}");
}
