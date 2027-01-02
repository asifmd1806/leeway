//! Actual Space creation, Primary/ordinary chat sends, opt-in tracked worktree and reopen through the backend.
#![allow(clippy::unwrap_used)]
use leeway_app::{standard_registry, Backend, BaseRegistry, Sink};
use leeway_core::{
    provider::Provider,
    session::Session,
    testing::{call as tool_call, reply, ScriptedProvider},
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

#[path = "common/git.rs"]
mod git_fixture;
use git_fixture::git;

fn backend(model: &ScriptedProvider) -> (Backend, mpsc::Receiver<Value>) {
    let m = model.clone();
    let base = standard_registry(Vec::new);
    let registry: BaseRegistry = Arc::new(move |config, cwd, purpose| {
        let mut r = base(config, cwd, purpose)?;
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
    (Backend::new(registry, vec![], sink), rx)
}

fn turn(b: &Backend, rx: &mpsc::Receiver<Value>, message: &str) -> usize {
    b.call("send_message", json!({"text":message})).unwrap();
    let mut moves = 0;
    loop {
        let event = rx.recv_timeout(Duration::from_secs(30)).expect("turn events");
        assert_ne!(event["kind"], "error", "{event}");
        if event["kind"] == "worktree" {
            moves += 1;
        }
        if event["kind"] == "turn_end" {
            assert_eq!(event["ok"], true, "{event}");
            return moves;
        }
    }
}

fn worktree_count(repo: &Path) -> usize {
    let out = Command::new("git").arg("-C").arg(repo).args(["worktree", "list", "--porcelain"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).lines().filter(|line| line.starts_with("worktree ")).count()
}

fn assert_direct_prompt(model: &ScriptedProvider) {
    let text = model.last_system.lock().unwrap().clone();
    assert!(text.contains("Use the selected working folder and its existing checkout directly"), "{text}");
    assert!(text.contains("Only when the person explicitly requests an isolated checkout"), "{text}");
    assert!(!text.contains("Before independent code-changing work"), "{text}");
    assert_eq!(text.matches("<worktree_policy>").count(), 1);
}

#[test]
fn space_chats_edit_the_selected_folder_and_only_move_on_explicit_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    let work = repo.join("selected");
    let unrelated = tmp.path().join("unrelated");
    for dir in [&home, &work, &unrelated] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let work = work.canonicalize().unwrap();
    let unrelated = unrelated.canonicalize().unwrap();
    std::env::set_var("LEEWAY_HOME", &home);
    // A machine-wide working folder must not leak into a Space. Disable the OS sandbox only for
    // this synthetic fixture; the runtime directory used by its tools remains the selected folder.
    std::fs::write(
        home.join("config.json"),
        json!({"provider":"scripted","model":"m","workdir":unrelated,
        "tool_search_model":"off","undo_files":false,"sandbox":{"enabled":false}})
        .to_string(),
    )
    .unwrap();
    if !git(&repo, &["init", "-q"]) {
        eprintln!("git unavailable; skipping");
        return;
    }
    assert!(git(&repo, &["config", "user.email", "test@example.com"]));
    assert!(git(&repo, &["config", "user.name", "Fixture"]));
    std::fs::write(work.join("a.txt"), "initial\n").unwrap();
    let selected_skill = work.join(".leeway/skills/selected-skill/SKILL.md");
    let hidden_skill = work.join(".leeway/skills/unselected-skill/SKILL.md");
    for (path, name) in [(&selected_skill, "selected-skill"), (&hidden_skill, "unselected-skill")] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("---\nname: {name}\ndescription: Fixture\n---\nScope {name}.\n")).unwrap();
    }
    assert!(git(&repo, &["add", "."]) && git(&repo, &["commit", "-qm", "fixture"]));
    assert_eq!(worktree_count(&repo), 1);
    let model = ScriptedProvider::new(vec![
        tool_call(
            "primary",
            "bash",
            json!({"command":"printf 'primary\\n' > a.txt && pwd","description":"Edit selected folder"}),
        ),
        reply("Primary edited."),
        tool_call(
            "ordinary",
            "bash",
            json!({"command":"printf 'ordinary\\n' > a.txt && pwd","description":"Edit selected folder"}),
        ),
        reply("Ordinary edited."),
    ]);
    let (b, rx) = backend(&model);
    b.call(
        "save_settings",
        json!({"settings":{"permissions":"bypass","session":{"titles":false,"suggestions":false}},"keys":{}}),
    )
    .unwrap();
    b.call("install_workbench", json!({"name":"dev"})).unwrap();
    let folder = json!({"kind":"local","path":work});
    let inventory = b.call("space_creation_resources", json!({"workdir":folder})).unwrap();
    let skill = inventory["skills"].as_array().unwrap().iter().find(|r| r["name"] == "selected-skill").unwrap()
        ["selection"]
        .clone();
    let s = b
        .call(
            "create_space_with_resources",
            json!({"draft":{"name":"Direct Space","workdir":folder,"workbench":"dev"},"skills":[skill],"plugins":[]}),
        )
        .unwrap();
    let id = s["id"].as_str().unwrap();
    let primary_id = s["primary_session_id"].as_str().unwrap();
    let opened = b.call("open_space_primary", json!({"id":id})).unwrap();
    assert_eq!(opened["workdir"], json!(work));
    assert!(opened["branch"].is_null());
    assert_eq!(turn(&b, &rx, "Edit the file in this Space's selected folder."), 0);
    assert_direct_prompt(&model);
    assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap(), "primary\n");
    assert_eq!(worktree_count(&repo), 1);
    let opened = b.call("new_session", json!({"space":id,"workdir":unrelated})).unwrap();
    assert_eq!(opened["workdir"], json!(work));
    let preview = b.call("session_activity", json!({})).unwrap();
    assert_eq!(preview["workdir"], json!(work));
    assert!(preview.to_string().contains("git_create_worktree"));
    assert_eq!(turn(&b, &rx, "Edit it again without isolation."), 0);
    assert_direct_prompt(&model);
    assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap(), "ordinary\n");
    assert!(!unrelated.join("a.txt").exists());
    assert_eq!(worktree_count(&repo), 1);
    let rows = b.call("list_sessions", json!({"space":id})).unwrap();
    let ordinary_id =
        rows.as_array().unwrap().iter().find(|r| r["id"] != primary_id).unwrap()["id"].as_str().unwrap().to_string();
    let ordinary = Session::find_exact(&Session::root(), &ordinary_id).unwrap();
    let direct_meta = ordinary.load_meta().unwrap();
    assert!(!direct_meta.requires_worktree);
    assert_eq!(direct_meta.cwd, work);
    let configs = model.configs.lock().unwrap();
    assert!(configs.iter().all(|c| c.workdir.as_deref() == Some(work.as_path())
        && c.space_skill_root.as_deref() == Some(work.as_path())
        && c.worktree.is_none()));
    drop(configs);
    drop(b);

    // Previously persisted mandatory guidance on an untracked normal Space chat must not force a move on resume.
    ordinary.save_meta(&leeway_core::session::Meta { requires_worktree: true, ..direct_meta }).unwrap();
    let (b, rx) = backend(&model);
    let opened = b.call("resume_session", json!({"id":ordinary_id})).unwrap();
    assert_eq!(opened["workdir"], json!(work));
    model.push(vec![reply("Same checkout.")]);
    assert_eq!(turn(&b, &rx, "Continue this existing chat."), 0);
    assert_direct_prompt(&model);
    assert_eq!(worktree_count(&repo), 1);

    // The existing tracked tool remains callable explicitly and keeps all uncommitted selected-folder changes.
    let mut batch = tool_call("isolate", "git_create_worktree", json!({})).unwrap();
    batch.items.extend(
        tool_call(
            "write",
            "bash",
            json!({"command":"printf 'isolated\\n' > a.txt && pwd","description":"Edit isolated checkout"}),
        )
        .unwrap()
        .items,
    );
    model.push(vec![
        Ok(batch),
        tool_call("scope", "load_skill", json!({"name":"selected-skill"})),
        reply("Isolated edit and scoped skill."),
    ]);
    assert_eq!(turn(&b, &rx, "Create an isolated worktree explicitly and edit there."), 1);
    let meta = ordinary.load_meta().unwrap();
    let cfg: leeway_core::Config = serde_json::from_slice(&std::fs::read(ordinary.config_path()).unwrap()).unwrap();
    let wt = cfg.worktree.clone().expect("recorded worktree");
    let isolated: PathBuf = wt.checkout.join("selected");
    assert_eq!(meta.cwd, isolated);
    assert_eq!(meta.worktree_of, Some(work.clone()));
    assert!(cfg.space_skill_root.is_none(), "Space resources remain runtime-only");
    assert_eq!(model.configs.lock().unwrap().last().unwrap().space_skill_root, Some(work.clone()));
    assert!(wt.made_by(&ordinary_id));
    assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap(), "ordinary\n");
    assert_eq!(std::fs::read_to_string(isolated.join("a.txt")).unwrap(), "isolated\n");
    assert_eq!(worktree_count(&repo), 2);
    let prompt = model.last_system.lock().unwrap().clone();
    assert!(prompt.contains("Continue in that checkout for follow-ups"), "{prompt}");
    assert!(!prompt.contains("Before independent code-changing work"));
    let transcript = model.requests().last().unwrap().iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(transcript.contains("Scope selected-skill."), "{transcript}");
    let slash = b.call("slash_commands", json!({})).unwrap();
    assert!(!slash.as_array().unwrap().iter().any(|r| r["name"] == "unselected-skill"));
    drop(b);
    let (b, rx) = backend(&model);
    let opened = b.call("resume_session", json!({"id":ordinary_id})).unwrap();
    assert_eq!(opened["workdir"], json!(isolated));
    assert_eq!(opened["branch"], wt.branch);
    model.push(vec![reply("Continue isolated checkout.")]);
    assert_eq!(turn(&b, &rx, "Continue the isolated work."), 0);
    assert_eq!(worktree_count(&repo), 2);
    assert!(model.last_system.lock().unwrap().contains("Continue in that checkout for follow-ups"));
    assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap(), "ordinary\n");
    assert_eq!(std::fs::read_to_string(isolated.join("a.txt")).unwrap(), "isolated\n");
    assert_eq!(model.configs.lock().unwrap().last().unwrap().space_skill_root, Some(work.clone()));

    // With no Dev workbench, the tracked tool is still deliberately offered by the normal Space policy.
    let plain = repo.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let plain = plain.canonicalize().unwrap();
    let other = b
        .call(
            "create_space_with_resources",
            json!({"draft":{"name":"Plain Space","workdir":{"kind":"local","path":plain}},"plugins":[],"skills":[]}),
        )
        .unwrap();
    let opened = b.call("new_session", json!({"space":other["id"],"workdir":""})).unwrap();
    assert_eq!(opened["workdir"], json!(plain));
    assert!(opened["workbenches"].as_array().unwrap().is_empty());
    let preview = b.call("session_activity", json!({})).unwrap();
    assert!(preview["context"]["system_tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "git_create_worktree"));
    model.push(vec![
        tool_call(
            "plain",
            "bash",
            json!({"command":"printf 'plain\\n' > plain.txt","description":"Edit ordinary Space"}),
        ),
        reply("Direct plain Space."),
    ]);
    assert_eq!(turn(&b, &rx, "Write directly here."), 0);
    assert_direct_prompt(&model);
    assert_eq!(std::fs::read_to_string(plain.join("plain.txt")).unwrap(), "plain\n");
    assert_eq!(worktree_count(&repo), 2);
}
