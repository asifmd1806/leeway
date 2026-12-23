//! The Changes view of a project that picks no workbench: its folder is one part of a git repository, and the view
//! finds the repository above it.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git").arg("-C").arg(dir).args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

fn backend() -> Backend {
    let sink: Sink = Arc::new(|_| {});
    let registry: leeway_app::BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink)
}

#[test]
fn a_project_with_no_workbench_finds_the_repository_above_its_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("mono");
    std::fs::create_dir_all(work.join("app")).unwrap();
    if !git(&work, &["init", "-q"]) {
        eprintln!("git is not here; skipping");
        return;
    }
    std::fs::write(work.join("app/a.txt"), "a\n").unwrap();
    // The person is on a branch of their own in the repository's checkout, not in a worktree.
    let c = |a: &[&str]| git(&work, &[&["-c", "user.email=a@b.c", "-c", "user.name=A"][..], a].concat());
    assert!(c(&["add", "."]) && c(&["commit", "-qm", "first"]) && git(&work, &["checkout", "-qb", "feature/x"]));
    std::fs::write(work.join("app/a.txt"), "b\n").unwrap();
    let work = work.canonicalize().unwrap();
    let app = work.join("app");

    let b = backend();
    let folder = json!({"kind": "local", "path": app});
    let p = b.call("create_project", json!({"name": "App", "workdir": folder})).unwrap();
    assert_eq!(p["workbench"], Value::Null);
    let opened = b.call("new_session", json!({"workdir": "", "project": p["id"]})).unwrap();
    assert_eq!(opened["workbenches"], json!([]));
    let rows = b.call("review", json!({"action": "folders"})).unwrap();
    assert_eq!(rows[0]["path"], json!(app));
    assert_eq!(rows[0]["root"], json!(work));
    let status = b.call("review", json!({"action": "status"})).unwrap();
    assert!(status["files"].as_array().unwrap().iter().any(|f| f["path"] == "app/a.txt"), "{status}");
    assert_eq!(status["branch"], "feature/x");
    let refs = b.call("review", json!({"action": "refs"})).unwrap();
    assert_eq!(refs["current"], "feature/x");
    assert!(refs["default_base"] == "main" || refs["default_base"] == "master", "{refs}");
}
