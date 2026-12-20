//! The Dev workbench's review panel through the backend the windows share: it reads the open session's working folder
//! and the project's source folders, compares branches, the working tree and the index, gives one file's diff with
//! line numbers on each side, and refuses folders and revisions it shouldn't touch.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::ScriptedProvider;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@e")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@e")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn review_reads_the_sessions_repositories() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    let api = tmp.path().join("api");
    let elsewhere = tmp.path().join("elsewhere");
    for d in [&work, &api, &elsewhere] {
        std::fs::create_dir_all(d).unwrap();
    }
    let (work, api) = (work.canonicalize().unwrap(), api.canonicalize().unwrap());

    // The working folder is a repository with a feature branch and uncommitted work; the source folder is another.
    git(&work, &["init", "-q", "-b", "main"]);
    std::fs::write(work.join("app.rs"), "fn main() {\n    run();\n}\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "start"]);
    git(&work, &["checkout", "-qb", "feature"]);
    std::fs::write(work.join("app.rs"), "fn main() {\n    setup();\n    run();\n}\n").unwrap();
    git(&work, &["commit", "-qam", "setup first"]);
    std::fs::write(work.join("notes.md"), "draft\n").unwrap();
    git(&api, &["init", "-q", "-b", "trunk"]);
    std::fs::write(api.join("lib.rs"), "pub fn f() {}\n").unwrap();
    git(&api, &["add", "."]);
    git(&api, &["commit", "-qm", "api"]);

    let model = ScriptedProvider::new(vec![]);
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let tx = Mutex::new(std::sync::mpsc::channel::<Value>().0);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let review = |action: &str, args: Value| b.call("review", json!({"action": action, "args": args}));

    // Nothing is open yet.
    assert!(review("refs", json!({})).unwrap_err().contains("no session is open"));

    let folder = |p: &Path| json!({"kind": "local", "path": p});
    b.call("create_project", json!({"name": "Shop", "workdir": folder(&work), "sources": [folder(&api)]})).unwrap();
    let opened = b.call("new_session", json!({"workdir": "", "project": "shop"})).unwrap();
    assert_eq!(opened["source_dirs"], json!([api.display().to_string()]));

    // Both folders are offered, each with its repository.
    let folders = review("folders", json!({})).unwrap();
    assert_eq!(folders.as_array().unwrap().len(), 2);
    assert_eq!(folders[0]["root"], work.display().to_string());
    assert_eq!(folders[1]["root"], api.display().to_string());

    // Branches of the working folder, with main suggested as the base.
    let refs = review("refs", json!({})).unwrap();
    assert_eq!(refs["current"], "feature");
    assert_eq!(refs["default_base"], "main");
    assert_eq!(refs["changed"], 1);
    let api_refs = review("refs", json!({"folder": api.display().to_string()})).unwrap();
    assert_eq!(api_refs["default_base"], "trunk");

    // The branch against main, then with the untracked note added from the working tree.
    let c = review("compare", json!({"base": "main", "target": "feature"})).unwrap();
    assert_eq!(c["files"].as_array().unwrap().len(), 1);
    assert_eq!((c["additions"].as_u64(), c["deletions"].as_u64()), (Some(1), Some(0)));
    assert_eq!(c["target"]["commit"].as_str().map(str::len), Some(40));
    let w = review("compare", json!({"base": "main", "target": ":worktree"})).unwrap();
    let paths: Vec<&str> = w["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["app.rs", "notes.md"]);
    assert_eq!(w["files"][1]["status"], "untracked");
    assert_eq!(review("compare", json!({"base": "main", "target": ":index"})).unwrap()["files"][0]["path"], "app.rs");

    // One file's diff: line 2 is new on the target side.
    let d = review("file", json!({"base": "main", "target": "feature", "path": "app.rs"})).unwrap();
    let lines = d["hunks"][0]["lines"].as_array().unwrap();
    let added: Vec<&Value> = lines.iter().filter(|l| l["kind"] == "add").collect();
    assert_eq!(added.len(), 1);
    assert_eq!((added[0]["new"].as_u64(), added[0]["text"].as_str()), (Some(2), Some("    setup();")));
    assert!(added[0].get("old").is_none());

    // Folders outside the session, and revisions git could read as options, are refused.
    let out = review("refs", json!({"folder": elsewhere.display().to_string()})).unwrap_err();
    assert!(out.contains("not one of this session's folders"), "{out}");
    assert!(review("compare", json!({"base": "--output=/tmp/x", "target": "feature"})).is_err());
    assert!(review("file", json!({"base": "main", "target": "feature", "path": "../../etc/passwd"})).is_err());
    assert!(review("nonsense", json!({})).unwrap_err().contains("unknown review action"));
}
