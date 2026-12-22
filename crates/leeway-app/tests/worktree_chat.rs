//! A chat in a git project that makes a worktree of its own moves into it, and its panels show that worktree and the
//! project's own folder, also once the app has restarted and the chat is opened again.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git").arg("-C").arg(dir).args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

/// The Dev workbench's git_create_worktree, as far as this test needs: a worktree on `branch`, which the session
/// moves into.
struct MakeWorktree;

impl Tool for MakeWorktree {
    fn spec(&self) -> ToolSpec {
        ToolSpec { name: "make_worktree".into(), description: String::new(), parameters: json!({"type": "object"}) }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = ctx.session_dir.file_name().unwrap().to_string_lossy().into_owned();
        let root = leeway_core::worktree::root_of(ctx.config.worktrees_folder.as_deref());
        let branch = args["branch"].as_str().unwrap();
        let (w, dir) = leeway_core::worktree::make_on(ctx.workdir, &root, &owner, branch, None)
            .map_err(|e| e.to_string())?
            .unwrap();
        leeway_core::worktree::ask_move(ctx.session_dir, &w, &dir).map_err(|e| e.to_string())?;
        Ok("moved".into())
    }
}

fn backend(model: &ScriptedProvider) -> (Backend, mpsc::Receiver<Value>) {
    let m = model.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        r.add_tool(Arc::new(MakeWorktree));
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
    (Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink), rx)
}

fn folders(b: &Backend) -> Vec<PathBuf> {
    let v = b.call("review", json!({"action": "folders"})).unwrap();
    v.as_array().unwrap().iter().map(|r| PathBuf::from(r["path"].as_str().unwrap())).collect()
}

#[test]
fn a_reopened_chat_shows_its_worktree_and_the_project_folder() {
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
    std::fs::write(work.join("a.txt"), "a\n").unwrap();
    assert!(git(&work, &["add", "."]) && git(&work, &["commit", "-qm", "first"]));
    let work = work.canonicalize().unwrap();

    let model = ScriptedProvider::new(vec![
        tool_call("c1", "make_worktree", json!({"branch": "fix/one"})),
        tool_call("c2", "bash", json!({"command": "pwd"})),
        reply("Ready."),
    ]);
    let (b, rx) = backend(&model);
    b.call(
        "save_settings",
        json!({"settings": {"permissions": "bypass", "session": {"titles": false, "suggestions": false}}, "keys": {}}),
    )
    .unwrap();
    b.call("new_session", json!({"workdir": work})).unwrap();
    b.call("send_message", json!({"text": "Start."})).unwrap();
    let id = loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "worktree" {
            assert_eq!(ev["branch"], "fix/one", "{ev}");
        }
        if ev["kind"] == "turn_end" {
            break b.call("list_sessions", json!({})).unwrap()[0]["id"].as_str().unwrap().to_string();
        }
    };
    let wt = home.join("worktrees").join("work").join("fix-one");
    assert_eq!(folders(&b), vec![wt.clone(), work.clone()]);
    // The command after the move ran in the worktree.
    let pwd = model.requests()[2].iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    assert!(pwd.contains(&wt.canonicalize().unwrap().display().to_string()), "{pwd}");

    // The app restarts: a new backend opens the chat from its folder.
    drop(b);
    let (b, _rx) = backend(&model);
    let opened = b.call("resume_session", json!({"id": id})).unwrap();
    assert_eq!(opened["branch"], "fix/one");
    assert_eq!(folders(&b), vec![wt, work]);
}
