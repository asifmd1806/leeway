//! The commit hooks around a tool that commits (`PreCommit`, `PostCommit`), and the task hooks of a thread
//! (`TaskCreated`, `TaskReadyForReview`). Each hook here is a small shell script that keeps what it was sent and prints
//! its answer or exits with the code it is given.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_core::git::commit_hooks::CommitCall;
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::title::TitleSource;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use leeway_core::{Agent, Config, RunStatus};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

fn sent(dir: &Path, name: &str) -> Vec<Value> {
    std::fs::read_to_string(dir.join(format!("{name}.in")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// A hook script that keeps its input in `<name>.in`, then runs `body` (its answer).
fn hook(dir: &Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(format!("{name}.sh"));
    let keep = dir.join(format!("{name}.in"));
    let script = format!("#!/bin/sh\ntr -d '\\n' >> '{}'\necho >> '{}'\n{body}\n", keep.display(), keep.display());
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

fn on(event: &str, matcher: Option<&str>, command: &str) -> (String, Value) {
    (event.to_string(), json!([{"matcher": matcher, "hooks": [{"type": "command", "command": command}]}]))
}

fn config(hooks: Vec<(String, Value)>) -> Config {
    let hooks = Value::Object(hooks.into_iter().collect());
    Config::layered(&[json!({"hooks": hooks, "status_line": false})]).unwrap()
}

fn registry(cfg: &Config, work: &Path, extra: impl FnOnce(&mut Registry)) -> Registry {
    let mut reg = Registry::core(cfg, work);
    extra(&mut reg);
    if let Some(h) = leeway_market::hooks::config_hooks(cfg.hooks.as_ref()) {
        reg.add_hook(Arc::new(h));
    }
    reg
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A tool that commits what is staged with the message it is given, as the Dev workbench's git tools do.
struct CommitTool;

impl Tool for CommitTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "git_commit".into(),
            description: "Commit what is staged.".into(),
            parameters: json!({"type": "object", "properties": {"message": {"type": "string"}}, "required": ["message"]}),
        }
    }
    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let message = args["message"].as_str().unwrap_or("");
        Ok(git(ctx.workdir, &["commit", "-q", "-m", message]))
    }
    fn commits(&self, args: &Value) -> Option<CommitCall> {
        Some(CommitCall { message: args["message"].as_str().map(str::to_string), ..CommitCall::default() })
    }
}

/// A repository in `dir/work` with one commit and one staged change.
fn repo(dir: &Path) -> PathBuf {
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    std::fs::write(work.join("a.txt"), "one\n").unwrap();
    git(&work, &["add", "a.txt"]);
    git(&work, &["commit", "-q", "-m", "First"]);
    std::fs::write(work.join("a.txt"), "two\n").unwrap();
    git(&work, &["add", "a.txt"]);
    work
}

fn commit_run(dir: &Path, hooks: Vec<(String, Value)>) -> (Agent, ScriptedProvider, PathBuf) {
    std::env::set_var("LEEWAY_HOME", dir.join("home"));
    let work = repo(dir);
    let cfg = config(hooks);
    let session = Session::create(&dir.join("sessions"), &work, &cfg).unwrap();
    let reg = registry(&cfg, &work, |r| {
        r.add_tool(Arc::new(CommitTool));
    });
    let model =
        ScriptedProvider::new(vec![call("c1", "git_commit", json!({"message": "Second"})), reply("Committed.")]);
    let agent = Agent::with_provider(cfg, session, reg, Box::new(model.clone())).unwrap();
    (agent, model, work)
}

#[test]
fn pre_commit_can_stop_a_tools_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let stop = hook(tmp.path(), "pre", "echo 'run the tests first' >&2; exit 2");
    let (mut agent, model, work) = commit_run(tmp.path(), vec![on("PreCommit", Some("agent"), &stop)]);
    agent.submit("commit it", vec![]).unwrap();
    assert_eq!(git(&work, &["log", "--format=%s"]), "First", "no commit was made");
    let last = format!("{:?}", model.requests().last().unwrap());
    assert!(last.contains("a PreCommit hook stopped the commit: run the tests first"), "{last}");
    let input = &sent(tmp.path(), "pre")[0];
    assert_eq!(input["hook_event_name"], "PreCommit");
    assert_eq!(input["source"], "agent");
    assert_eq!(input["message"], "Second");
    assert_eq!(input["branch"], "main");
    assert_eq!(input["staged_files"], json!(["a.txt"]));
}

#[test]
fn post_commit_gets_the_commit_a_tool_made() {
    let tmp = tempfile::tempdir().unwrap();
    let pre = hook(tmp.path(), "pre", "exit 0");
    let post = hook(tmp.path(), "post", "exit 0");
    let (mut agent, _, work) =
        commit_run(tmp.path(), vec![on("PreCommit", None, &pre), on("PostCommit", Some("agent"), &post)]);
    agent.submit("commit it", vec![]).unwrap();
    let head = git(&work, &["rev-parse", "HEAD"]);
    let input = &sent(tmp.path(), "post")[0];
    assert_eq!(input["hook_event_name"], "PostCommit");
    assert_eq!(input["commit"], head);
    assert_eq!(input["message"], "Second");
    assert_eq!(input["files"], json!(["a.txt"]));
    assert_eq!(input["pushed"], Value::Null);
}

/// A thread of a chat in `dir`, added by the person, with `hooks` and the model's `script`. Returns its agent, the
/// model and the chat's folder.
fn task_run(
    dir: &Path,
    hooks: Vec<(String, Value)>,
    script: Vec<Result<leeway_core::Response, leeway_core::provider::ProviderError>>,
) -> (Agent, ScriptedProvider, PathBuf) {
    std::env::set_var("LEEWAY_HOME", dir.join("home"));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = config(hooks);
    let root = dir.join("sessions");
    let chat = Session::create(&root, &work, &cfg).unwrap();
    let task = Session::create(&root, &work, &cfg).unwrap();
    leeway_core::thread::adopt(&chat.dir, &chat.load_meta().unwrap(), &task, "Check the notes", TitleSource::Task)
        .unwrap();
    let reg = registry(&cfg, &work, |_| {});
    let model = ScriptedProvider::new(script);
    let agent = Agent::with_provider(cfg, task, reg, Box::new(model.clone())).unwrap();
    (agent, model, chat.dir)
}

#[test]
fn task_created_can_stop_a_task_before_it_works() {
    let tmp = tempfile::tempdir().unwrap();
    let stop = hook(tmp.path(), "created", "echo 'no tasks on Fridays' >&2; exit 2");
    let (mut agent, model, chat) =
        task_run(tmp.path(), vec![on("TaskCreated", Some("person"), &stop)], vec![reply("never")]);
    let (status, why) = agent.submit("Check the release notes", vec![]).unwrap();
    assert_eq!(status, RunStatus::StoppedByHook);
    assert!(why.contains("no tasks on Fridays"), "{why}");
    assert!(model.requests().is_empty(), "the model was never called");
    assert_eq!(agent.meta.status, "stopped_by_hook");
    let input = &sent(tmp.path(), "created")[0];
    assert_eq!(input["task_subject"], "Check the notes");
    assert_eq!(input["task_description"], "Check the release notes");
    assert_eq!(input["source"], "person");
    let inbox = std::fs::read_to_string(chat.join(".state/inbox.jsonl")).unwrap();
    assert!(inbox.contains("no tasks on Fridays") && inbox.contains("stopped"), "{inbox}");
}

#[test]
fn task_created_context_reaches_the_tasks_model() {
    let tmp = tempfile::tempdir().unwrap();
    let say = hook(tmp.path(), "created", "echo 'The notes live in docs/'");
    let (mut agent, model, _) = task_run(tmp.path(), vec![on("TaskCreated", None, &say)], vec![reply("Done.")]);
    agent.submit("Check the release notes", vec![]).unwrap();
    let first = format!("{:?}", model.requests()[0]);
    assert!(first.contains("The notes live in docs/"), "{first}");
}

#[test]
fn task_ready_for_review_can_send_a_task_back() {
    let tmp = tempfile::tempdir().unwrap();
    let flag = tmp.path().join("sent-back");
    let back = hook(
        tmp.path(),
        "review",
        &format!("if [ -e '{0}' ]; then exit 0; fi; touch '{0}'; echo 'the build fails' >&2; exit 2", flag.display()),
    );
    let (mut agent, model, _) = task_run(
        tmp.path(),
        vec![on("TaskReadyForReview", None, &back)],
        vec![
            call(
                "review-1",
                "task_outcome",
                json!({"kind":"review","reason":"Review the release notes","requires_action":false}),
            ),
            reply("All done."),
            call(
                "review-2",
                "task_outcome",
                json!({"kind":"review","reason":"Review the fixed build","requires_action":false}),
            ),
            reply("Fixed the build."),
        ],
    );
    let (_, summary) = agent.submit("Check the release notes and ask me to review", vec![]).unwrap();
    assert_eq!(summary, "Fixed the build.");
    assert_eq!(model.requests().len(), 4);
    let after_veto = format!("{:?}", model.requests()[2]);
    assert!(after_veto.contains("TaskReadyForReview hook feedback:\\nthe build fails"), "{after_veto}");
    let runs = sent(tmp.path(), "review");
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0]["last_assistant_message"], "All done.");
    assert_eq!(runs[1]["stop_hook_active"], true);
}

#[test]
fn repeated_outcome_declarations_cannot_reset_review_veto_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let stop = hook(tmp.path(), "review", "echo 'still needs changes' >&2; exit 2");
    let mut script = Vec::new();
    for n in 0..=leeway_core::agent::STOP_CONTINUATIONS_MAX {
        script.push(call(
            &format!("review-{n}"),
            "task_outcome",
            json!({"kind":"review","reason":"Review the notes","requires_action":false}),
        ));
        script.push(reply("Please review."));
    }
    let (mut agent, _, _) = task_run(tmp.path(), vec![on("TaskReadyForReview", None, &stop)], script);
    agent.submit("Draft notes and ask for my review", vec![]).unwrap();
    let hooks = sent(tmp.path(), "review");
    assert_eq!(hooks.len(), leeway_core::agent::STOP_CONTINUATIONS_MAX as usize + 1);
    assert_eq!(hooks[0]["stop_hook_active"], false);
    assert!(hooks[1..].iter().all(|h| h["stop_hook_active"] == true));
    assert!(!leeway_core::thread::is_complete(&agent.session, &agent.meta));
    let receipt = leeway_core::thread::current_task_outcome(&agent.session).unwrap().unwrap();
    assert!(matches!(receipt.outcome, leeway_core::thread::TaskOutcome::Blocked { .. }));
}

#[test]
fn a_verified_task_does_not_require_a_review_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let stop = hook(tmp.path(), "review", "echo 'not needed' >&2; exit 2");
    let (mut agent, _, _) = task_run(
        tmp.path(),
        vec![on("TaskReadyForReview", None, &stop)],
        vec![
            call("done", "task_outcome", json!({"kind":"verified","summary":"Delivered notes","evidence":["reply"]})),
            reply("The notes are ready."),
        ],
    );
    let (_, summary) = agent.submit("Check the release notes", vec![]).unwrap();
    assert_eq!(summary, "The notes are ready.");
    assert!(sent(tmp.path(), "review").is_empty());
    assert!(leeway_core::thread::is_complete(&agent.session, &agent.meta));
}

#[test]
fn a_chat_that_is_not_a_task_runs_no_task_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let created = hook(tmp.path(), "created", "exit 0");
    let review = hook(tmp.path(), "review", "exit 0");
    let cfg = config(vec![on("TaskCreated", None, &created), on("TaskReadyForReview", None, &review)]);
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let reg = registry(&cfg, &work, |_| {});
    let model = ScriptedProvider::new(vec![reply("Hi.")]);
    let mut agent = Agent::with_provider(cfg, session, reg, Box::new(model)).unwrap();
    agent.submit("hello", vec![]).unwrap();
    assert!(sent(tmp.path(), "created").is_empty() && sent(tmp.path(), "review").is_empty());
}
