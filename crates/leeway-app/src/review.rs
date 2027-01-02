//! The Dev workbench's review panel: pick two sides of a repository (branches, commits, the working tree or the
//! index) and read what differs, file by file. The git work is [`leeway_core::git`]; this module picks the folder and
//! the host it is on, and turns the panel's requests into calls.
//!
//! Only the open session's folders can be read: its working folder and the project's source folders. Each is read at
//! its repository's top folder, so paths in a comparison are the repository's own. A folder on another computer is
//! read over SSH on that computer ([`leeway_core::git::host_for`]), the same way the rest of a remote project's
//! commands will run.
//!
//! Actions, with their arguments (all take an optional `folder`, the working folder when left out):
//!
//! * `folders`: the session's folders, each with its repository's top folder, or the reason it has none.
//! * `refs`: branches, the current one and a base to suggest ([`leeway_core::git::Refs`]).
//! * `compare {base, target, merge_base}`: the files that differ ([`leeway_core::git::Compared`]). `target` is a
//!   revision, `:worktree` or `:index`; `merge_base` (true when left out) starts the diff where the two sides
//!   parted, as a pull request does.
//! * `file {base, target, merge_base, path, old_path, context, untracked, ignore_whitespace}`: one file's diff as
//!   numbered lines ([`leeway_core::git::FileDiff`]); `ignore_whitespace` leaves out changes to spaces only.
//! * `log {base, skip, limit}`: the history of `base` (a branch or commit), newest first
//!   ([`leeway_core::git::Commit`]). A commit's own changes are `compare` from its first parent to it, or from
//!   `:empty` for the first commit.
//!
//! And the ones that change the repository, run when the person clicks ([`leeway_core::git::work`]):
//!
//! * `status`: the branch, its upstream and how much of each changed file is staged ([`leeway_core::git::Status`]).
//! * `stage {paths}`, `unstage {paths}`, `stage_all`, `unstage_all`: what the next commit takes.
//! * `discard {paths}`: puts files back as they are in the last commit; new files are deleted.
//! * `last_message`: the last commit's message, to amend it.
//! * `commit {message, amend, push}`: commits what is staged ([`leeway_core::git::Committed`]), with the `PreCommit`
//!   and `PostCommit` hooks around it; a `PreCommit` block is the error, and what the hooks say to the person is
//!   `hook_messages`.
//! * `push`: pushes the checked-out branch, setting its upstream the first time.
//! * `line_states {path, old_path}`: which changed lines of a file are unstaged additions and staged removals
//!   ([`leeway_core::git::LineStates`]).
//! * `stage_lines`, `unstage_lines`, `discard_lines {path, old_path, adds, dels}`: the same for picked lines, added
//!   ones by their number in the working tree and removed ones by their number in the last commit.
//! * `switch {name}`, `create_branch {name, from}`, `rename_branch {name, to}`, `delete_branch {name, force}`:
//!   branches ([`leeway_core::git::branches`]).
//! * `fetch`, `pull {how}` (`ff`, `rebase` or `merge`), `merge {name}`, `rebase {name}`.
//! * `continue`, `abort`: a merge, rebase, cherry-pick or revert that stopped on a conflict (`status` says which).
//! * `take_side {paths, side}`: settle conflicted files with `ours` or `theirs`, and stage them.
//! * `history {all, skip, limit}`: commits newest first with the branches and tags at them, of every branch with
//!   `all` ([`leeway_core::git::history`]); `details {name}`: one commit's author and whole message.
//! * `checkout_commit`, `cherry_pick`, `revert {name}`; `reset {name, how}` (`soft`, `mixed` or `hard`);
//!   `tag {name, at, message}`, `delete_tag {name}`, `push_tag {name}`.
//! * `stashes`; `stash {message, paths}`; `unstash {index, keep}`; `drop_stash {index}`.
//! * `ai_message`: a commit message for the staged changes; `ai_explain {name}`: what a commit does;
//!   `ai_stage {message}`: stage only the unstaged changes that match a description ([`crate::git_ai`]).
//! * `undo {record}`, `redo {record}`. Each change that moves a branch or `HEAD` (commit, switch, the branch
//!   actions, pull, merge, rebase, pick, revert, reset) answers `{record}` ([`leeway_core::git::undo::Record`]),
//!   which these take back or do again.

use crate::backend::{Backend, Res};
use leeway_core::git::{self, Repo};
use leeway_core::project::Folder;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Deserialize, Default)]
#[serde(default)]
struct Args {
    folder: Option<String>,
    base: String,
    target: String,
    merge_base: Option<bool>,
    path: String,
    old_path: Option<String>,
    context: Option<u32>,
    untracked: bool,
    ignore_whitespace: bool,
    skip: Option<usize>,
    limit: Option<usize>,
    paths: Vec<String>,
    message: String,
    amend: bool,
    push: bool,
    adds: Vec<u32>,
    dels: Vec<u32>,
    name: String,
    from: Option<String>,
    to: String,
    force: bool,
    how: String,
    side: String,
    all: bool,
    at: String,
    index: usize,
    keep: bool,
    record: Option<git::undo::Record>,
}

fn e(err: anyhow::Error) -> String {
    format!("{err:#}")
}

/// `folder` as one of `allowed`, resolved; the first of them when it is left out.
pub fn pick_folder(allowed: &[PathBuf], folder: Option<&str>) -> Res<PathBuf> {
    let Some(want) = folder.map(str::trim).filter(|f| !f.is_empty()) else {
        return allowed.first().cloned().ok_or_else(|| "this session has no folder".to_string());
    };
    let want_c = std::fs::canonicalize(want).map_err(|_| format!("{want} doesn't exist"))?;
    allowed
        .iter()
        .find(|a| std::fs::canonicalize(a).map(|a| a == want_c).unwrap_or(false))
        .cloned()
        .ok_or_else(|| format!("{want} is not one of this session's folders"))
}

fn host_and_dir(folder: &Path) -> (Box<dyn git::Host>, String) {
    git::host_for(&Folder::local(folder))
}

/// A change's answer: the record that undoes it, if it moved anything.
fn recorded(r: anyhow::Result<Option<git::undo::Record>>) -> Res<Value> {
    r.map(|rec| json!({ "record": rec })).map_err(e)
}

pub fn run(backend: &Backend, action: &str, args: &Value) -> Res<Value> {
    let a: Args = serde_json::from_value(if args.is_null() { json!({}) } else { args.clone() })
        .map_err(|e| format!("bad arguments: {e}"))?;
    let allowed = backend.session_folders()?;
    if action == "folders" {
        let rows: Vec<Value> = allowed
            .iter()
            .map(|f| {
                let (host, dir) = host_and_dir(f);
                match Repo::new(host.as_ref(), dir).root() {
                    Ok(root) => json!({"path": f, "root": root, "host": host.label()}),
                    Err(err) => json!({"path": f, "root": null, "host": host.label(), "error": e(err)}),
                }
            })
            .collect();
        return Ok(Value::Array(rows));
    }
    let folder = pick_folder(&allowed, a.folder.as_deref())?;
    let (host, dir) = host_and_dir(&folder);
    let root = Repo::new(host.as_ref(), dir).root().map_err(e)?;
    let repo = Repo::new(host.as_ref(), root);
    let to = |v: Result<Value, serde_json::Error>| v.map_err(|e| e.to_string());
    let merge_base = a.merge_base.unwrap_or(true);
    match action {
        "refs" => {
            let mut v = to(serde_json::to_value(repo.refs().map_err(e)?))?;
            v["folder"] = json!(folder);
            Ok(v)
        }
        "compare" => to(serde_json::to_value(repo.compare(&a.base, &a.target, merge_base).map_err(e)?)),
        "file" => to(serde_json::to_value(
            repo.file_diff(
                &a.base,
                &a.target,
                merge_base,
                &a.path,
                a.old_path.as_deref(),
                a.context.unwrap_or(3),
                a.untracked,
                a.ignore_whitespace,
            )
            .map_err(e)?,
        )),
        "log" => to(serde_json::to_value(repo.log(&a.base, a.skip.unwrap_or(0), a.limit.unwrap_or(50)).map_err(e)?)),
        "status" => to(serde_json::to_value(repo.status().map_err(e)?)),
        "stage" => repo.stage(&a.paths).map(|()| Value::Null).map_err(e),
        "unstage" => repo.unstage(&a.paths).map(|()| Value::Null).map_err(e),
        "stage_all" => repo.stage_all().map(|()| Value::Null).map_err(e),
        "unstage_all" => repo.unstage_all().map(|()| Value::Null).map_err(e),
        "discard" => repo.discard(&a.paths).map(|()| Value::Null).map_err(e),
        "last_message" => repo.last_message().map(Value::String).map_err(e),
        "commit" => {
            repo.can_commit(&a.message, a.amend).map_err(e)?;
            // The commit hooks run around it (see [`leeway_core::git::commit_hooks`]); a PreCommit hook can stop it.
            let source = git::commit_hooks::FROM_GIT_PANEL;
            let hooks = backend.open_session_hooks()?;
            let mut said: Vec<String> = vec![];
            if let Some(h) = &hooks {
                let r = h.fire("PreCommit", source, &repo.pre_commit_fields(source, Some(&a.message), a.amend, a.push));
                if let Some(why) = r.block.clone().or_else(|| r.stop_turn.clone()) {
                    return Err(format!("A PreCommit hook stopped the commit: {why}"));
                }
                said.extend(r.for_person());
            }
            let before = repo.place();
            let done = repo.commit(&a.message, a.amend, a.push).map_err(e)?;
            if let Some(h) = &hooks {
                let r = h.fire("PostCommit", source, &repo.post_commit_fields(source, a.amend, done.pushed));
                said.extend(r.for_person());
            }
            let mut v = to(serde_json::to_value(done))?;
            v["record"] = json!(repo.head_moved(&before, if a.amend { "amend" } else { "commit" }, "soft"));
            if !said.is_empty() {
                v["hook_messages"] = json!(said);
            }
            Ok(v)
        }
        "push" => repo.push().map(|()| Value::Null).map_err(e),
        "switch" => recorded(repo.record_checkout(|| repo.switch(&a.name))),
        "create_branch" => recorded(repo.create_branch_recorded(&a.name, a.from.as_deref())),
        "rename_branch" => recorded(repo.rename_branch_recorded(&a.name, &a.to)),
        "delete_branch" => recorded(repo.delete_branch_recorded(&a.name, a.force)),
        "fetch" => repo.fetch().map(|()| Value::Null).map_err(e),
        "pull" => {
            let how = match a.how.as_str() {
                "rebase" => git::Pull::Rebase,
                "merge" => git::Pull::Merge,
                _ => git::Pull::FastForward,
            };
            recorded(repo.record_head("pull", "hard", || repo.pull(how)))
        }
        "merge" => recorded(repo.record_head("merge", "hard", || repo.merge(&a.name))),
        "rebase" => recorded(repo.record_head("rebase", "hard", || repo.rebase(&a.name))),
        "continue" => repo.continue_underway().map(|()| Value::Null).map_err(e),
        "abort" => repo.abort_underway().map(|()| Value::Null).map_err(e),
        "take_side" => {
            let side = match a.side.as_str() {
                "ours" => git::branches::Side::Ours,
                "theirs" => git::branches::Side::Theirs,
                other => return Err(format!("no side {other:?}")),
            };
            repo.take_side(&a.paths, side).map(|()| Value::Null).map_err(e)
        }
        "history" => {
            to(serde_json::to_value(repo.history(a.all, a.skip.unwrap_or(0), a.limit.unwrap_or(100)).map_err(e)?))
        }
        "details" => to(serde_json::to_value(repo.details(&a.name).map_err(e)?)),
        "checkout_commit" => recorded(repo.record_checkout(|| repo.checkout_detached(&a.name))),
        "cherry_pick" => recorded(repo.record_head("pick", "hard", || repo.cherry_pick(&a.name))),
        "revert" => recorded(repo.record_head("revert", "hard", || repo.revert(&a.name))),
        "reset" => {
            use git::history::Reset;
            let how = match a.how.as_str() {
                "soft" => Reset::Soft,
                "mixed" => Reset::Mixed,
                "hard" => Reset::Hard,
                other => return Err(format!("no reset {other:?}")),
            };
            recorded(repo.record_head("moving the branch", a.how.as_str(), || repo.reset(&a.name, how)))
        }
        "delete_tag" => repo.delete_tag(&a.name).map(|()| Value::Null).map_err(e),
        "push_tag" => repo.push_tag(&a.name).map(|()| Value::Null).map_err(e),
        "stashes" => to(serde_json::to_value(repo.stashes().map_err(e)?)),
        "stash" => repo.stash(&a.message, &a.paths).map(|()| Value::Null).map_err(e),
        "unstash" => repo.unstash(a.index, a.keep).map(|()| Value::Null).map_err(e),
        "drop_stash" => repo.drop_stash(a.index).map(|()| Value::Null).map_err(e),
        "ai_message" => {
            let staged = repo.staged_patch().map_err(e)?;
            let subjects = repo.recent_subjects(12);
            backend.git_ai(|p, cfg| crate::git_ai::commit_message(p, cfg, &staged, &subjects)).map(Value::String)
        }
        "ai_explain" => {
            let commit = repo.commit_patch(&a.name).map_err(e)?;
            let agents = repo.root_file("AGENTS.md", 24 << 10);
            backend.git_ai(|p, cfg| crate::git_ai::explain(p, cfg, &commit, agents.as_deref())).map(Value::String)
        }
        "ai_stage" => {
            let wanted = a.message.trim();
            if wanted.is_empty() {
                return Err("say which changes to stage".into());
            }
            let changes = repo.unstaged_changes(80).map_err(e)?;
            if changes.is_empty() {
                return Err("there are no unstaged changes".into());
            }
            let picks = backend.git_ai(|p, cfg| crate::git_ai::pick(p, cfg, wanted, &changes))?;
            let mut by_file: Vec<(String, Vec<usize>)> = vec![];
            let mut new_files = vec![];
            for i in &picks {
                let c = &changes[*i];
                match c.hunk {
                    None => new_files.push(c.path.clone()),
                    Some(h) => match by_file.iter_mut().find(|(p, _)| *p == c.path) {
                        Some((_, hs)) => hs.push(h),
                        None => by_file.push((c.path.clone(), vec![h])),
                    },
                }
            }
            for (path, hunks) in &by_file {
                repo.stage_hunks(path, hunks).map_err(e)?;
            }
            if !new_files.is_empty() {
                repo.stage(&new_files).map_err(e)?;
            }
            Ok(json!({ "staged": picks.len(), "of": changes.len() }))
        }
        "undo" | "redo" => {
            let rec = a.record.as_ref().ok_or("nothing to undo")?;
            let done = if action == "undo" { repo.undo(rec) } else { repo.redo(rec) };
            done.map(|()| json!({ "label": rec.label() })).map_err(e)
        }
        "tag" => repo
            .tag(&a.name, &a.at, Some(a.message.as_str()).filter(|m| !m.is_empty()))
            .map(|()| Value::Null)
            .map_err(e),
        "line_states" => to(serde_json::to_value(repo.line_states(&a.path, a.old_path.as_deref()).map_err(e)?)),
        "stage_lines" | "unstage_lines" | "discard_lines" => {
            let picked = git::lines::Picked { adds: a.adds.clone(), dels: a.dels.clone() };
            let old = a.old_path.as_deref();
            match action {
                "stage_lines" => repo.stage_lines(&a.path, old, &picked),
                "unstage_lines" => repo.unstage_lines(&a.path, old, &picked),
                _ => repo.discard_lines(&a.path, old, &picked),
            }
            .map(|()| Value::Null)
            .map_err(e)
        }
        other => Err(format!("unknown review action {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sessions_folders_can_be_read() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let allowed = vec![a.path().to_path_buf(), b.path().to_path_buf()];
        assert_eq!(pick_folder(&allowed, None).unwrap(), a.path());
        assert_eq!(pick_folder(&allowed, Some(&b.path().display().to_string())).unwrap(), b.path());
        let sneaky = format!("{}/../{}", a.path().display(), other.path().file_name().unwrap().to_string_lossy());
        assert!(pick_folder(&allowed, Some(&other.path().display().to_string())).is_err());
        assert!(pick_folder(&allowed, Some(&sneaky)).is_err());
        assert!(pick_folder(&[], None).is_err());
    }
}
