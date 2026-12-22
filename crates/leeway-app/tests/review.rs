//! Review comments on diffs, through the backend the windows share: threads placed in a diff, the person's
//! comments, sending them to the agent, and the agent answering with its `review_comments` tool.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::review::{Anchor, DiffRef, Reviews, Side};
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn wait_turn(rx: &mpsc::Receiver<Value>) {
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "turn_end" {
            return;
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git").arg("-C").arg(dir).args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

#[test]
fn comments_are_placed_sent_and_answered_by_the_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    if !git(&work, &["init", "-q"]) {
        eprintln!("git is not here; skipping");
        return;
    }
    assert!(git(&work, &["config", "user.email", "t@example.com"]) && git(&work, &["config", "user.name", "T"]));
    std::fs::write(work.join("a.txt"), "one\ntwo\n").unwrap();
    assert!(git(&work, &["add", "."]) && git(&work, &["commit", "-qm", "first"]));

    let anchor = |start: u32, line: &str| -> Value {
        json!({"path": "a.txt", "side": "new", "start": start, "end": start, "lines": [line], "diff": {"base": "HEAD", "head": null}})
    };

    let model = ScriptedProvider::new(vec![reply("Ready.")]);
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
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    // Without a session there is no folder to review.
    assert!(call("review_threads", json!({})).is_err());
    assert!(call("review_threads", json!({"workdir": work})).is_err());

    call(
        "save_settings",
        json!({"settings": {"permissions": "bypass", "session": {"titles": false, "suggestions": false}}, "keys": {}}),
    )
    .unwrap();
    call("new_session", json!({"workdir": work})).unwrap();
    // The session's first message puts it in a worktree of its own, where the changes to review are made.
    call("send_message", json!({"text": "Start."})).unwrap();
    wait_turn(&rx);
    let made: Vec<_> = std::fs::read_dir(home.join("worktrees").join("work")).unwrap().flatten().collect();
    assert_eq!(made.len(), 1);
    let wt = made[0].path();
    assert!(git(
        &wt,
        &["rev-parse", "--verify", "-q", &format!("refs/heads/leeway/{}", made[0].file_name().to_string_lossy())]
    ));
    let work = wt;
    std::fs::write(work.join("a.txt"), "zero\none\ntwo\n").unwrap();

    // A thread on the line "one" (line 2 of the working tree).
    let first: Anchor = serde_json::from_value(anchor(2, "one")).unwrap();
    let t1 = Reviews::for_folder(&work).add(first, "Why one?", None, None).unwrap();
    model.push(vec![
        tool_call("c1", "review_comments", json!({"action": "reply", "thread": t1.id, "body": "It counts from one."})),
        tool_call("c2", "review_comments", json!({"action": "resolve", "thread": t1.id})),
        reply("Answered the review."),
    ]);

    // The session's own folder (or one inside it) can be named; any other folder is refused.
    let listed = call("review_threads", json!({"workdir": work})).unwrap();
    assert_eq!(listed["threads"].as_array().unwrap().len(), 1);
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    assert!(call("review_threads", json!({"workdir": other})).is_err());

    // Placed in the working tree's diff: still on line 2. In HEAD's own file, "one" moved up to line 1.
    let wt = json!({"base": "HEAD", "head": null});
    let listed = call("review_threads", json!({"diff": wt})).unwrap();
    assert_eq!(Path::new(listed["repo"].as_str().unwrap()).canonicalize().unwrap(), work.canonicalize().unwrap());
    assert_eq!(listed["threads"][0]["place"], json!({"state": "current", "start": 2, "end": 2}));
    let head = call("review_threads", json!({"diff": {"base": "HEAD", "head": "HEAD"}})).unwrap();
    assert_eq!(head["threads"][0]["place"], json!({"state": "moved", "start": 1, "end": 1}));
    // The review page's sides: the working tree as ":worktree", the staged changes as ":index" (nothing staged).
    let page = call("review_threads", json!({"workdir": work, "diff": {"base": "HEAD", "head": ":worktree"}})).unwrap();
    assert_eq!(page["threads"][0]["place"], json!({"state": "current", "start": 2, "end": 2}));
    let staged = call("review_threads", json!({"diff": {"base": "HEAD", "head": ":index"}})).unwrap();
    assert_eq!(staged["threads"][0]["place"], json!({"state": "moved", "start": 1, "end": 1}));

    // A second thread from the window; a bad anchor is refused.
    let t2 = call("review_add", json!({"anchor": anchor(1, "zero"), "body": "New line?"})).unwrap();
    let t2id = t2["id"].as_str().unwrap().to_string();
    assert_eq!(t2["anchor"]["diff"]["base_commit"].as_str().map(str::len), Some(40), "{t2}");
    assert!(call("review_add", json!({"anchor": anchor(0, "zero"), "body": "x"})).is_err());

    // Send to agent: both threads go as one message, and the agent answers the first.
    assert_eq!(call("review_send", json!({"diff": wt})).unwrap(), json!(2));
    wait_turn(&rx);
    let first_request = model.requests()[1].iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    assert!(
        first_request.contains("Review comments on the diff HEAD → working tree: 2 open threads."),
        "{first_request}"
    );
    assert!(
        first_request.contains(&format!("Thread {} · a.txt, line 2 (new)\n```\none\n```\nReviewer: Why one?", t1.id)),
        "{first_request}"
    );

    let all = call("review_threads", json!({"diff": wt, "include_resolved": true})).unwrap();
    let rows = all["threads"].as_array().unwrap();
    let one = rows.iter().find(|r| r["thread"]["id"] == t1.id.as_str()).unwrap();
    assert_eq!(one["thread"]["status"], "resolved");
    assert_eq!(one["thread"]["resolved"]["by"], "agent");
    assert_eq!(one["thread"]["comments"][1]["author"], "agent");
    assert_eq!(one["thread"]["comments"][1]["body"], "It counts from one.");
    assert!(one["thread"]["comments"][1]["session_id"].is_string());
    // Open threads only, by default.
    assert_eq!(call("review_threads", json!({"diff": wt})).unwrap()["threads"].as_array().unwrap().len(), 1);

    // Nothing new to send until the person writes again.
    assert!(call("review_send", json!({})).is_err());
    let t = call("review_reply", json!({"thread": t2id, "body": "Please explain."})).unwrap();
    let cid = t["comments"][1]["id"].as_str().unwrap().to_string();
    let t = call("review_edit", json!({"thread": t2id, "comment": cid, "body": "Please explain it."})).unwrap();
    assert_eq!(t["comments"][1]["body"], "Please explain it.");
    assert!(t["comments"][1]["edited"].is_number());
    let t = call("review_delete", json!({"thread": t2id, "comment": cid})).unwrap();
    assert_eq!(t["comments"].as_array().unwrap().len(), 1);
    let t = call("review_resolve", json!({"thread": t2id, "resolved": true})).unwrap();
    assert_eq!(t["resolved"]["by"], "user");
    let first_comment = t["comments"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(call("review_delete", json!({"thread": t2id, "comment": first_comment})).unwrap(), Value::Null);

    // The agent's tool is there in a repository, and lists what is left.
    let reviews = Reviews::for_folder(&work);
    let left = reviews.placed(Some(&DiffRef::working_tree("HEAD")), true).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].0.anchor.side, Side::New);
}
