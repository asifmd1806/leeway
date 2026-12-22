//! Branches and the remote: switching, making, renaming and deleting branches, fetching, pulling, merging and
//! rebasing, and finishing or stopping a merge, rebase, cherry-pick or revert that stopped on a conflict.

use super::{check_path, check_rev, Repo};
use serde::Serialize;

/// A merge, rebase, cherry-pick or revert that stopped part way, waiting for conflicts to be settled.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Underway {
    /// `merge`, `rebase`, `cherry-pick` or `revert`.
    pub kind: String,
    /// What is being merged in, rebased onto or picked, when git says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
}

/// How a pull brings in the upstream's commits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pull {
    /// Only when the branch has no commits of its own.
    FastForward,
    Rebase,
    Merge,
}

/// Which side of a conflict to keep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The checked-out branch's.
    Ours,
    /// The one coming in.
    Theirs,
}

impl Repo<'_> {
    /// A name git takes for a new branch.
    fn branch_name<'n>(&self, name: &'n str) -> anyhow::Result<&'n str> {
        let n = name.trim();
        if n.is_empty() || n.starts_with('-') || self.git_opt(&["check-ref-format", "--branch", n]).is_none() {
            anyhow::bail!("{n:?} can't be a branch name");
        }
        Ok(n)
    }

    fn local_branch(&self, name: &str) -> bool {
        let r = format!("refs/heads/{name}");
        self.git_out(&["show-ref", "--verify", "--quiet", &r]).is_ok_and(|o| o.status.success())
    }

    /// Check out a branch. A remote one (`origin/x`) checks out the local branch `x`, made to track it the first time.
    pub fn switch(&self, name: &str) -> anyhow::Result<()> {
        let name = check_rev(name)?;
        if self.local_branch(name) {
            return self.git(&["switch", "--quiet", "--end-of-options", name]).map(drop);
        }
        let remote_ref = format!("refs/remotes/{name}");
        if !self.git_out(&["show-ref", "--verify", "--quiet", &remote_ref]).is_ok_and(|o| o.status.success()) {
            anyhow::bail!("there is no branch {name}");
        }
        let Some((_, local)) = name.split_once('/') else { anyhow::bail!("there is no branch {name}") };
        if self.local_branch(local) {
            return self.git(&["switch", "--quiet", "--end-of-options", local]).map(drop);
        }
        self.git(&["switch", "--quiet", "--create", local, "--track", "--end-of-options", name]).map(drop)
    }

    /// Make a branch at `from` (the checked-out commit when None) and check it out.
    pub fn create_branch(&self, name: &str, from: Option<&str>) -> anyhow::Result<()> {
        let name = self.branch_name(name)?;
        let mut args = vec!["switch", "--quiet", "--create", name];
        let from = from.map(check_rev).transpose()?;
        if let Some(f) = from {
            args.extend(["--no-track", "--end-of-options", f]);
        }
        self.git(&args).map(drop)
    }

    /// Make a worktree in `path` (a folder that isn't there yet) on a new branch `name`, made at `from` (the
    /// checked-out commit when None).
    pub fn add_worktree(&self, path: &str, name: &str, from: Option<&str>) -> anyhow::Result<()> {
        let name = self.branch_name(name)?;
        if path.is_empty() || path.starts_with('-') {
            anyhow::bail!("{path:?} can't be a worktree folder");
        }
        let mut args = vec!["worktree", "add", "--quiet", "--no-track", "-b", name, path];
        let from = from.map(check_rev).transpose()?;
        if let Some(f) = from {
            args.push(f);
        }
        self.git(&args).map(drop)
    }

    pub fn rename_branch(&self, from: &str, to: &str) -> anyhow::Result<()> {
        let from = check_rev(from)?;
        let to = self.branch_name(to)?;
        self.git(&["branch", "--move", "--end-of-options", from, to]).map(drop)
    }

    /// Delete a local branch. Without `force`, git refuses one whose commits are nowhere else, and says so.
    pub fn delete_branch(&self, name: &str, force: bool) -> anyhow::Result<()> {
        let name = check_rev(name)?;
        let flag = if force { "-D" } else { "-d" };
        self.git(&["branch", flag, "--end-of-options", name]).map(drop)
    }

    /// Read every remote's branches, dropping ones the remote no longer has.
    pub fn fetch(&self) -> anyhow::Result<()> {
        self.git(&["fetch", "--all", "--prune", "--quiet"]).map(drop)
    }

    pub fn pull(&self, how: Pull) -> anyhow::Result<()> {
        let flag = match how {
            Pull::FastForward => "--ff-only",
            Pull::Rebase => "--rebase",
            Pull::Merge => "--no-rebase",
        };
        self.git(&["pull", "--quiet", "--no-edit", flag]).map(drop)
    }

    /// Merge a branch into the checked-out one. Conflicts leave the merge underway ([`Repo::underway`]).
    pub fn merge(&self, name: &str) -> anyhow::Result<()> {
        let name = check_rev(name)?;
        self.git(&["merge", "--no-edit", "--quiet", "--end-of-options", name]).map(drop)
    }

    /// Put the checked-out branch's own commits on top of `onto`. Conflicts leave the rebase underway.
    pub fn rebase(&self, onto: &str) -> anyhow::Result<()> {
        let onto = check_rev(onto)?;
        self.git(&["-c", "core.editor=true", "rebase", "--quiet", "--end-of-options", onto]).map(drop)
    }

    fn has_ref(&self, name: &str) -> bool {
        self.git_opt(&["rev-parse", "--quiet", "--verify", name]).is_some()
    }

    /// The merge, rebase, cherry-pick or revert that stopped on a conflict, if one did.
    pub fn underway(&self) -> Option<Underway> {
        // `git status` says when a rebase is underway, and onto which commit.
        let long = self.git_opt(&["status", "--untracked-files=no"]).unwrap_or_default();
        let rebasing = long.contains("rebase in progress") || long.contains("You are currently rebasing");
        let name = |rev: &str| {
            self.git_opt(&["name-rev", "--name-only", "--no-undefined", "--exclude=refs/tags/*", rev])
                .map(|n| n.trim_start_matches("remotes/").to_string())
        };
        let picked = |rev: &str| self.git_opt(&["log", "-1", "--format=%h %s", rev]);
        let (kind, what) = if rebasing {
            let onto = long.split("onto ").nth(1).or_else(|| long.split(" on '").nth(1)).and_then(|rest| {
                let c: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
                (!c.is_empty()).then_some(c)
            });
            ("rebase", onto.and_then(|c| name(&c)))
        } else if self.has_ref("MERGE_HEAD") {
            ("merge", name("MERGE_HEAD"))
        } else if self.has_ref("CHERRY_PICK_HEAD") {
            ("cherry-pick", picked("CHERRY_PICK_HEAD"))
        } else if self.has_ref("REVERT_HEAD") {
            ("revert", picked("REVERT_HEAD"))
        } else {
            return None;
        };
        Some(Underway { kind: kind.into(), what })
    }

    /// Go on with what stopped on a conflict, once every conflicted file is staged.
    pub fn continue_underway(&self) -> anyhow::Result<()> {
        let Some(u) = self.underway() else { anyhow::bail!("nothing is underway") };
        let args: &[&str] = match u.kind.as_str() {
            "merge" => &["-c", "core.editor=true", "commit", "--quiet", "--no-edit"],
            "rebase" => &["-c", "core.editor=true", "rebase", "--continue"],
            "cherry-pick" => &["-c", "core.editor=true", "cherry-pick", "--continue"],
            _ => &["-c", "core.editor=true", "revert", "--continue"],
        };
        self.git(args).map(drop)
    }

    /// Stop what stopped on a conflict and put everything back as it was before it started.
    pub fn abort_underway(&self) -> anyhow::Result<()> {
        let Some(u) = self.underway() else { anyhow::bail!("nothing is underway") };
        let cmd = match u.kind.as_str() {
            "merge" => "merge",
            "rebase" => "rebase",
            "cherry-pick" => "cherry-pick",
            _ => "revert",
        };
        self.git(&[cmd, "--abort"]).map(drop)
    }

    /// Settle conflicted files by taking one side whole, and stage them.
    pub fn take_side(&self, paths: &[String], side: Side) -> anyhow::Result<()> {
        if paths.is_empty() {
            anyhow::bail!("no files given");
        }
        let p: Vec<&str> = paths.iter().map(|p| check_path(p)).collect::<anyhow::Result<_>>()?;
        let flag = match side {
            Side::Ours => "--ours",
            Side::Theirs => "--theirs",
        };
        let mut a = vec!["--literal-pathspecs", "checkout", flag, "--"];
        a.extend_from_slice(&p);
        self.git(&a)?;
        let mut a = vec!["--literal-pathspecs", "add", "--"];
        a.extend_from_slice(&p);
        self.git(&a).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Local;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn repo() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        sh(d, &["init", "-q", "-b", "main"]);
        sh(d, &["config", "user.name", "t"]);
        sh(d, &["config", "user.email", "t@e"]);
        sh(d, &["config", "commit.gpgsign", "false"]);
        fs::write(d.join("f.txt"), "one\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "first"]);
        t
    }

    fn current(d: &Path) -> String {
        sh(d, &["branch", "--show-current"]).trim().to_string()
    }

    #[test]
    fn makes_switches_renames_and_deletes_branches() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        r.create_branch("topic", None).unwrap();
        assert_eq!(current(d), "topic");
        assert!(r.create_branch("bad name", None).is_err() && r.create_branch("-x", None).is_err());
        r.rename_branch("topic", "feature").unwrap();
        assert_eq!(current(d), "feature");
        r.switch("main").unwrap();
        assert_eq!(current(d), "main");
        // A branch with commits of its own needs force to go.
        r.switch("feature").unwrap();
        fs::write(d.join("f.txt"), "two\n").unwrap();
        sh(d, &["commit", "-qam", "two"]);
        r.switch("main").unwrap();
        assert!(r.delete_branch("feature", false).is_err());
        r.delete_branch("feature", true).unwrap();
        assert!(!sh(d, &["branch"]).contains("feature"));
    }

    #[test]
    fn checks_out_a_remote_branch_as_a_tracking_one_and_pulls() {
        let upstream = repo();
        let u = upstream.path();
        sh(u, &["branch", "side"]);
        let t = tempfile::tempdir().unwrap();
        sh(t.path(), &["clone", "-q", &u.display().to_string(), "c"]);
        let d = t.path().join("c");
        sh(&d, &["config", "user.name", "t"]);
        sh(&d, &["config", "user.email", "t@e"]);
        sh(&d, &["config", "commit.gpgsign", "false"]);
        let r = Repo::new(&Local, d.display().to_string());
        r.switch("origin/side").unwrap();
        assert_eq!(current(&d), "side");
        assert_eq!(r.status().unwrap().upstream.as_deref(), Some("origin/side"));
        r.switch("main").unwrap();
        // Upstream moves on; fetch sees it, a fast-forward pull takes it.
        fs::write(u.join("f.txt"), "upstream\n").unwrap();
        sh(u, &["commit", "-qam", "upstream"]);
        r.fetch().unwrap();
        assert_eq!(r.status().unwrap().behind, 1);
        r.pull(Pull::FastForward).unwrap();
        assert_eq!(fs::read_to_string(d.join("f.txt")).unwrap(), "upstream\n");
        // Both moved on: fast-forward refuses, a rebase pull puts ours on top.
        fs::write(u.join("g.txt"), "g\n").unwrap();
        sh(u, &["add", "."]);
        sh(u, &["commit", "-qm", "g"]);
        fs::write(d.join("h.txt"), "h\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "h"]);
        assert!(r.pull(Pull::FastForward).is_err());
        r.pull(Pull::Rebase).unwrap();
        let st = r.status().unwrap();
        assert_eq!((st.ahead, st.behind), (1, 0));
    }

    #[test]
    fn a_conflicting_merge_is_underway_until_settled_or_stopped() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        r.create_branch("other", None).unwrap();
        fs::write(d.join("f.txt"), "theirs\n").unwrap();
        sh(d, &["commit", "-qam", "theirs"]);
        r.switch("main").unwrap();
        fs::write(d.join("f.txt"), "ours\n").unwrap();
        sh(d, &["commit", "-qam", "ours"]);
        assert!(r.underway().is_none());
        assert!(r.merge("other").is_err());
        let u = r.underway().unwrap();
        assert_eq!((u.kind.as_str(), u.what.as_deref()), ("merge", Some("other")));
        assert!(r.status().unwrap().files.iter().any(|e| e.path == "f.txt" && e.conflicted));
        r.abort_underway().unwrap();
        assert!(r.underway().is_none());
        assert_eq!(fs::read_to_string(d.join("f.txt")).unwrap(), "ours\n");
        // Again, settled by taking their side, then finished.
        assert!(r.merge("other").is_err());
        r.take_side(&["f.txt".into()], Side::Theirs).unwrap();
        r.continue_underway().unwrap();
        assert!(r.underway().is_none());
        assert_eq!(fs::read_to_string(d.join("f.txt")).unwrap(), "theirs\n");
        assert_eq!(sh(d, &["log", "-1", "--format=%p"]).split_whitespace().count(), 2);
    }

    #[test]
    fn a_conflicting_rebase_names_what_it_is_onto() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        r.create_branch("topic", None).unwrap();
        fs::write(d.join("f.txt"), "topic\n").unwrap();
        sh(d, &["commit", "-qam", "topic"]);
        r.switch("main").unwrap();
        fs::write(d.join("f.txt"), "main\n").unwrap();
        sh(d, &["commit", "-qam", "main"]);
        r.switch("topic").unwrap();
        assert!(r.rebase("main").is_err());
        let u = r.underway().unwrap();
        assert_eq!((u.kind.as_str(), u.what.as_deref()), ("rebase", Some("main")));
        r.take_side(&["f.txt".into()], Side::Theirs).unwrap();
        r.continue_underway().unwrap();
        assert!(r.underway().is_none());
        assert_eq!(current(d), "topic");
    }
}
