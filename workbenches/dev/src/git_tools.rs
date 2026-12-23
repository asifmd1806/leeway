//! The agent's git tools (`git_commit`, `git_create_branch`, `git_create_worktree`, `git_push`) and the hook that
//! turns away bash commands that change a repository, so every change goes through Leeway, which knows the session
//! and the worktree behind it. They use the same code as the Changes view.

use leeway_core::git::commit_hooks::CommitCall;
use leeway_core::git::{Local, Repo};
use leeway_core::hooks::{Hook, ToolEvent};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};

/// The git tools, in the order the model is told about them.
pub fn tools() -> Vec<std::sync::Arc<dyn Tool>> {
    vec![
        std::sync::Arc::new(Commit),
        std::sync::Arc::new(CreateBranch),
        std::sync::Arc::new(CreateWorktree),
        std::sync::Arc::new(Push),
    ]
}

fn repo<'a>(ctx: &ToolContext<'_>) -> Repo<'a> {
    Repo::new(&Local, ctx.workdir.display().to_string())
}

fn text(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn fail(tool: &str, e: anyhow::Error) -> String {
    format!("{tool}: {e:#}")
}

/// The branch checked out in the working folder, or "a detached HEAD".
fn branch_of(r: &Repo<'_>) -> String {
    r.status().ok().and_then(|s| s.branch).unwrap_or_else(|| "a detached HEAD".into())
}

pub struct Commit;

impl Tool for Commit {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "git_commit".into(),
            description: "Commit changes in the working folder's repository on the checked-out branch. With `files`, \
                          commits exactly those files (changes, new files and deletions); without, commits every \
                          change. Stages them itself. Optionally pushes the branch afterwards."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "message": {"type": "string", "description": "The commit message"},
                    "files": {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "Paths relative to the working folder; leave out to commit every change"
                    },
                    "push": {"type": "boolean", "description": "Push the branch after committing"}
                },
                "required": ["message"],
                "additionalProperties": false
            }),
        }
    }

    fn commits(&self, args: &Value) -> Option<CommitCall> {
        Some(CommitCall { dir: None, message: text(args, "message"), amend: false, push: flag(args, "push") })
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let message = text(args, "message").ok_or("git_commit: give a commit message")?;
        let files: Vec<String> = args
            .get("files")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let r = repo(ctx);
        let staged = if files.is_empty() { r.stage_all() } else { r.unstage_all().and_then(|()| r.stage(&files)) };
        staged.map_err(|e| fail("git_commit", e))?;
        let done = r.commit(&message, false, flag(args, "push")).map_err(|e| fail("git_commit", e))?;
        let mut out = format!("Committed {} on {}.", done.short, branch_of(&r));
        match (done.pushed, done.push_error) {
            (Some(true), _) => out.push_str(" Pushed."),
            (Some(false), Some(e)) => out.push_str(&format!(" The push failed: {e}")),
            _ => {}
        }
        Ok(out)
    }
}

pub struct CreateBranch;

impl Tool for CreateBranch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "git_create_branch".into(),
            description: "Make a new branch in the working folder's repository and check it out. Uncommitted changes \
                          come along."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "The new branch's name"},
                    "from": {"type": "string", "description": "Branch or commit to start from; the checked-out commit when left out"},
                    "scoped": {"type": "boolean", "description": "Check out only the project's folder (a sparse checkout), for a large monorepo; the whole repository when left out"}
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = text(args, "name").ok_or("git_create_branch: give the branch a name")?;
        let r = repo(ctx);
        r.create_branch(&name, text(args, "from").as_deref()).map_err(|e| fail("git_create_branch", e))?;
        Ok(format!("Made branch {name} and checked it out."))
    }
}

pub struct CreateWorktree;

impl Tool for CreateWorktree {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "git_create_worktree".into(),
            description: "Make this session a git worktree of its own, on a new branch, and move into it: from the \
                          next step on, the working folder, commands and file tools are there, apart from other \
                          chats working in the project. Use it before changing files, and make worktrees no other \
                          way."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "branch": {"type": "string", "description": "The new branch, named for the work (fix/login-timeout)"},
                    "from": {"type": "string", "description": "Branch or commit to start from; the checked-out commit when left out"}
                },
                "required": ["branch"],
                "additionalProperties": false
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        const NAME: &str = "git_create_worktree";
        let branch = text(args, "branch").ok_or("git_create_worktree: give the new branch a name")?;
        if let Some(w) = &ctx.config.worktree {
            return Err(format!(
                "{NAME}: this session already works in its worktree {} on branch {}",
                w.checkout.display(),
                w.branch
            ));
        }
        let owner = ctx.session_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let root = leeway_core::worktree::root_of(ctx.config.worktrees_folder.as_deref());
        let scoped = args.get("scoped").and_then(Value::as_bool).unwrap_or(false);
        let from = text(args, "from");
        let made = leeway_core::worktree::make_scoped(ctx.workdir, &root, &owner, &branch, from.as_deref(), scoped)
            .map_err(|e| fail(NAME, e))?;
        let Some((w, workdir)) = made else {
            return Err(format!("{NAME}: the working folder isn't in a git repository with a commit"));
        };
        leeway_core::worktree::ask_move(ctx.session_dir, &w, &workdir).map_err(|e| fail(NAME, e))?;
        Ok(format!(
            "Made a worktree on branch {} in {}. This session works there from now on; the project's own checkout, {}, \
             is left as it is. Commit your work on {}; the person merges it.",
            w.branch,
            workdir.display(),
            w.repo.display(),
            w.branch
        ))
    }
}

pub struct Push;

impl Tool for Push {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "git_push".into(),
            description: "Push the checked-out branch of the working folder's repository to its remote (setting the \
                          upstream the first time). Never forces."
                .into(),
            parameters: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        }
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let r = repo(ctx);
        r.push().map_err(|e| fail("git_push", e))?;
        Ok(format!("Pushed {}.", branch_of(&r)))
    }
}

/// Turns away bash commands that change a repository and names the tool to use instead.
pub struct ShellGit;

const REFUSED: &str = "In Dev projects git changes go through Leeway's tools: git_commit, git_create_branch, \
                       git_create_worktree and git_push. Reading git in bash (status, diff, log, show, blame) is \
                       fine. For anything else, ask the person to do it in the Changes view.";

impl Hook for ShellGit {
    fn name(&self) -> String {
        "dev: git through tools".into()
    }

    fn handles(&self, event: &str) -> bool {
        event == "PreToolUse"
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        if ev.tool != "bash" {
            return None;
        }
        let command = ev.args.get("command").and_then(Value::as_str)?;
        changes_git(command).then(|| REFUSED.to_string())
    }
}

/// Whether a bash command line runs a git command that changes a repository (a commit, a branch, a checkout...).
/// Commands handed to `sh -c` and the like are looked at too.
pub fn changes_git(command: &str) -> bool {
    let Some(commands) = leeway_core::shell_check::commands(command) else { return false };
    commands.iter().any(|w| {
        let program = w.first().map(|p| p.rsplit('/').next().unwrap_or(p)).unwrap_or("");
        match program {
            "git" => git_writes(w),
            "sh" | "bash" | "zsh" | "dash" => w
                .iter()
                .position(|a| a == "-c" || a == "-lc")
                .and_then(|i| w.get(i + 1))
                .is_some_and(|c| changes_git(c)),
            _ => false,
        }
    })
}

fn git_writes(w: &[String]) -> bool {
    // Skip git's own options before the subcommand (`git -C dir commit`).
    let mut i = 1;
    while let Some(x) = w.get(i) {
        if matches!(x.as_str(), "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace") {
            i += 2;
        } else if x.starts_with('-') {
            i += 1;
        } else {
            break;
        }
    }
    let Some(sub) = w.get(i) else { return false };
    let rest = &w[i + 1..];
    let any = |flags: &[&str]| rest.iter().any(|a| flags.contains(&a.as_str()));
    let named = rest.iter().any(|a| !a.starts_with('-'));
    match sub.as_str() {
        "commit" | "add" | "rm" | "mv" | "restore" | "reset" | "checkout" | "switch" | "merge" | "rebase"
        | "cherry-pick" | "revert" | "pull" | "push" | "am" | "clean" | "update-ref" | "filter-branch"
        | "filter-repo" | "replace" => true,
        "branch" => {
            let lists = any(&["--list", "-l", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at"]);
            any(&[
                "-d",
                "-D",
                "--delete",
                "-m",
                "-M",
                "--move",
                "-c",
                "-C",
                "--copy",
                "-f",
                "--force",
                "-u",
                "--unset-upstream",
            ]) || rest.iter().any(|a| a.starts_with("--set-upstream-to") || a.starts_with("--edit-description"))
                || (named && !lists)
        }
        "tag" => {
            let lists = any(&[
                "-l",
                "--list",
                "--contains",
                "--no-contains",
                "--merged",
                "--no-merged",
                "--points-at",
                "-v",
                "--verify",
            ]);
            any(&["-d", "--delete"]) || (named && !lists)
        }
        "stash" => !matches!(rest.first().map(String::as_str), Some("list" | "show")),
        "worktree" => !matches!(rest.first().map(String::as_str), Some("list") | None),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::tool::ToolEnv;
    use leeway_core::Config;
    use std::path::Path;
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    #[test]
    fn refuses_git_that_changes_and_lets_reading_through() {
        for c in [
            "git commit -m x",
            "git -C sub add .",
            "cd x && git checkout main",
            "git branch feature",
            "git branch -D old",
            "git tag v1",
            "git stash",
            "git worktree add ../w",
            "git push --force",
            "/usr/bin/git reset --hard",
            "sh -c 'git commit -am fix'",
            "echo $(git rebase main)",
        ] {
            assert!(changes_git(c), "{c}");
        }
        for c in [
            "git status",
            "git diff HEAD~1 | head",
            "git log --oneline -5",
            "git show HEAD:src/lib.rs",
            "git blame src/lib.rs",
            "git branch",
            "git branch -a --list 'feat*'",
            "git tag -l",
            "git stash list",
            "git worktree list",
            "git rev-parse HEAD",
            "echo git commit",
            "cargo test",
        ] {
            assert!(!changes_git(c), "{c}");
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").current_dir(dir).args(args).output().unwrap().status.success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn tools_commit_branch_and_make_a_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("proj");
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        git(&work, &["config", "user.email", "a@b.c"]);
        git(&work, &["config", "user.name", "A"]);
        std::fs::write(work.join("a.txt"), "a").unwrap();
        std::fs::write(work.join("b.txt"), "b").unwrap();
        let session = tmp.path().join("session");
        std::fs::create_dir_all(&session).unwrap();
        let config = Config::default();
        let ctx = ToolContext {
            workdir: &work,
            session_dir: &session,
            output_path: session.join("out.txt"),
            config: &config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: ToolEnv::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let out = Commit.call(&json!({"message": "Add a", "files": ["a.txt"]}), &ctx).unwrap();
        assert!(out.contains("on main"), "{out}");
        let r = Repo::new(&Local, work.display().to_string());
        let st = r.status().unwrap();
        assert_eq!(st.files.len(), 1, "b.txt is left out");
        Commit.call(&json!({"message": "Add b"}), &ctx).unwrap();
        assert!(r.status().unwrap().files.is_empty());
        assert!(Commit.call(&json!({"message": "Nothing"}), &ctx).unwrap_err().contains("nothing is staged"));

        CreateBranch.call(&json!({"name": "feature"}), &ctx).unwrap();
        assert_eq!(r.status().unwrap().branch.as_deref(), Some("feature"));

        std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
        let out = CreateWorktree.call(&json!({"branch": "side/one", "from": "main"}), &ctx).unwrap();
        let folder = tmp.path().join("home/worktrees/proj/side-one");
        assert!(out.contains(&folder.display().to_string()), "{out}");
        assert!(folder.join("a.txt").is_file());
        // The session moves there before its next step.
        let m = leeway_core::worktree::take_move(&session).unwrap();
        assert_eq!((m.workdir, m.worktree.branch.as_str()), (folder, "side/one"));
        assert!(CreateWorktree.call(&json!({"branch": "side/one"}), &ctx).is_err());
        // A session already in its worktree makes no second one.
        let inside = Config { worktree: Some(m.worktree), ..Config::default() };
        let ctx = ToolContext { config: &inside, ..ctx };
        assert!(CreateWorktree.call(&json!({"branch": "side/two"}), &ctx).unwrap_err().contains("already works"));
    }
}
