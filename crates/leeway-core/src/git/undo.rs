//! Undo and redo for what the Changes view does to the repository's branches: each change that moves `HEAD` or a
//! branch returns a [`Record`] with enough to take it back ([`Repo::undo`]) and to do it again ([`Repo::redo`]).
//!
//! | change | record | undo | redo |
//! |---|---|---|---|
//! | commit, amend | `Head` soft | `reset --soft` to before | `reset --soft` to after |
//! | merge, pull, rebase, pick, revert | `Head` hard | `reset --hard` to before | `reset --hard` to after |
//! | moving the branch | `Head` with its mode | reset to before | reset to after |
//! | switching branch or commit | `Checkout` | switch back | switch again |
//! | new branch | `BranchCreate` | switch back, delete it if it hasn't moved | make it again |
//! | deleting a branch | `BranchDelete` | make it again at its commit, tracking as before | delete it again |
//! | renaming a branch | `BranchRename` | rename it back | rename it again |
//!
//! Nothing is undone over changes it would lose: a hard reset waits until the working tree has no changes to
//! tracked files, and a record whose branch has moved since is refused.

use super::Repo;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Record {
    Head { before: String, after: String, mode: String, label: String },
    Checkout { previous: String, target: String },
    BranchCreate { branch: String, target: String, previous: String },
    BranchDelete { branch: String, target: String, remote: Option<String>, merge: Option<String> },
    BranchRename { from: String, to: String },
}

impl Record {
    /// What the record did, for "Undid …" and "Redid …".
    pub fn label(&self) -> String {
        match self {
            Record::Head { label, .. } => label.clone(),
            Record::Checkout { target, .. } => format!("checkout of {}", short(target)),
            Record::BranchCreate { branch, .. } => format!("new branch {branch}"),
            Record::BranchDelete { branch, .. } => format!("deleting {branch}"),
            Record::BranchRename { from, to } => format!("renaming {from} to {to}"),
        }
    }
}

fn short(s: &str) -> String {
    if s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        s[..7].to_string()
    } else {
        s.to_string()
    }
}

/// Where `HEAD` is: its commit, and the branch checked out or the commit when detached.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub commit: Option<String>,
    pub at: String,
}

impl Repo<'_> {
    pub fn place(&self) -> Place {
        let commit = self.git_opt(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]);
        let branch = self.git_opt(&["symbolic-ref", "--quiet", "--short", "HEAD"]);
        Place { at: branch.or_else(|| commit.clone()).unwrap_or_default(), commit }
    }

    /// Run a change that moves `HEAD`'s commit and record it: None when nothing moved, or when it stopped on a
    /// conflict (a stopped change is taken back with Stop instead).
    pub fn record_head(
        &self,
        label: &str,
        mode: &str,
        run: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<Option<Record>> {
        let before = self.place();
        run()?;
        Ok(self.head_moved(&before, label, mode))
    }

    /// The record of `HEAD` moving since `before`, if it did and nothing stopped part way.
    pub fn head_moved(&self, before: &Place, label: &str, mode: &str) -> Option<Record> {
        if self.underway().is_some() {
            return None;
        }
        match (&before.commit, self.place().commit) {
            (Some(b), Some(a)) if a != *b => {
                Some(Record::Head { before: b.clone(), after: a, mode: mode.into(), label: label.into() })
            }
            _ => None,
        }
    }

    /// Run a switch of branch or commit and record it.
    pub fn record_checkout(&self, run: impl FnOnce() -> anyhow::Result<()>) -> anyhow::Result<Option<Record>> {
        let before = self.place();
        run()?;
        let after = self.place();
        Ok((before.at != after.at && !before.at.is_empty())
            .then_some(Record::Checkout { previous: before.at, target: after.at }))
    }

    /// Make a branch (at `from`, or the checked-out commit) and check it out, recorded.
    pub fn create_branch_recorded(&self, name: &str, from: Option<&str>) -> anyhow::Result<Option<Record>> {
        let before = self.place();
        self.create_branch(name, from)?;
        let after = self.place();
        Ok(after.commit.map(|target| Record::BranchCreate { branch: after.at, target, previous: before.at }))
    }

    pub fn delete_branch_recorded(&self, name: &str, force: bool) -> anyhow::Result<Option<Record>> {
        let r = format!("refs/heads/{}", super::check_rev(name)?);
        let target = self.git(&["rev-parse", "--verify", "--quiet", &r])?.trim().to_string();
        let remote = self.git_opt(&["config", "--get", &format!("branch.{name}.remote")]);
        let merge = self.git_opt(&["config", "--get", &format!("branch.{name}.merge")]);
        self.delete_branch(name, force)?;
        Ok(Some(Record::BranchDelete { branch: name.into(), target, remote, merge }))
    }

    pub fn rename_branch_recorded(&self, from: &str, to: &str) -> anyhow::Result<Option<Record>> {
        self.rename_branch(from, to)?;
        Ok(Some(Record::BranchRename { from: from.into(), to: to.trim().into() }))
    }

    fn reset_to(&self, mode: &str, to: &str, expect: &str) -> anyhow::Result<()> {
        let now = self.place().commit.unwrap_or_default();
        if now != expect {
            anyhow::bail!("the branch has moved since, so this can't be undone or redone");
        }
        if mode == "hard" {
            let st = self.status()?;
            if st.files.iter().any(|e| !e.untracked) {
                anyhow::bail!("commit or stash your changes first: they would be lost");
            }
        }
        let flag = format!("--{mode}");
        self.git(&["reset", "--quiet", &flag, to, "--"]).map(drop)
    }

    fn switch_to(&self, at: &str) -> anyhow::Result<()> {
        let is_commit = at.len() == 40 && at.chars().all(|c| c.is_ascii_hexdigit());
        if is_commit {
            self.git(&["switch", "--quiet", "--detach", at]).map(drop)
        } else {
            self.git(&["switch", "--quiet", "--end-of-options", super::check_rev(at)?]).map(drop)
        }
    }

    pub fn undo(&self, r: &Record) -> anyhow::Result<()> {
        match r {
            Record::Head { before, after, mode, .. } => self.reset_to(mode, before, after),
            Record::Checkout { previous, .. } => self.switch_to(previous),
            Record::BranchCreate { branch, target, previous } => {
                if self.place().at == *branch {
                    self.switch_to(previous)?;
                }
                let tip = self.git_opt(&["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]);
                match tip {
                    None => Ok(()),
                    Some(t) if t == *target => self.delete_branch(branch, true),
                    Some(_) => anyhow::bail!("{branch} has new commits since, so it stays"),
                }
            }
            Record::BranchDelete { branch, target, remote, merge } => {
                self.git(&["branch", "--end-of-options", branch, target])?;
                if let (Some(rm), Some(m)) = (remote, merge) {
                    self.git(&["config", &format!("branch.{branch}.remote"), rm])?;
                    self.git(&["config", &format!("branch.{branch}.merge"), m])?;
                }
                Ok(())
            }
            Record::BranchRename { from, to } => self.rename_branch(to, from),
        }
    }

    pub fn redo(&self, r: &Record) -> anyhow::Result<()> {
        match r {
            Record::Head { before, after, mode, .. } => self.reset_to(mode, after, before),
            Record::Checkout { target, .. } => self.switch_to(target),
            Record::BranchCreate { branch, target, .. } => {
                self.git(&["switch", "--quiet", "--create", branch, target]).map(drop)
            }
            Record::BranchDelete { branch, .. } => self.delete_branch(branch, true),
            Record::BranchRename { from, to } => self.rename_branch(from, to),
        }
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
        fs::write(d.join("f.txt"), "1\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "first"]);
        t
    }

    fn subject(d: &Path) -> String {
        sh(d, &["log", "-1", "--format=%s"]).trim().to_string()
    }

    #[test]
    fn undoes_and_redoes_a_commit_keeping_its_changes_staged() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        fs::write(d.join("f.txt"), "2\n").unwrap();
        r.stage_all().unwrap();
        let rec = r.record_head("commit", "soft", || r.commit("second", false, false).map(drop)).unwrap().unwrap();
        assert_eq!(rec.label(), "commit");
        r.undo(&rec).unwrap();
        assert_eq!(subject(d), "first");
        assert_eq!(sh(d, &["diff", "--cached", "--name-only"]).trim(), "f.txt");
        r.redo(&rec).unwrap();
        assert_eq!(subject(d), "second");
        // Undone again after the branch moved on: refused.
        fs::write(d.join("f.txt"), "3\n").unwrap();
        r.stage_all().unwrap();
        r.commit("third", false, false).unwrap();
        assert!(r.undo(&rec).unwrap_err().to_string().contains("moved"));
    }

    #[test]
    fn a_hard_undo_waits_for_uncommitted_changes() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        sh(d, &["branch", "other"]);
        sh(d, &["switch", "-q", "other"]);
        fs::write(d.join("g.txt"), "g\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "g"]);
        sh(d, &["switch", "-q", "main"]);
        let rec = r.record_head("merge", "hard", || r.merge("other")).unwrap().unwrap();
        fs::write(d.join("f.txt"), "dirty\n").unwrap();
        assert!(r.undo(&rec).unwrap_err().to_string().contains("commit or stash"));
        sh(d, &["checkout", "--", "f.txt"]);
        r.undo(&rec).unwrap();
        assert!(!d.join("g.txt").exists());
    }

    #[test]
    fn undoes_branch_changes_and_checkouts() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        let made = r.create_branch_recorded("topic", None).unwrap().unwrap();
        r.undo(&made).unwrap();
        assert_eq!(r.place().at, "main");
        assert!(!sh(d, &["branch"]).contains("topic"));
        r.redo(&made).unwrap();
        assert_eq!(r.place().at, "topic");
        let back = r.record_checkout(|| r.switch("main")).unwrap().unwrap();
        r.undo(&back).unwrap();
        assert_eq!(r.place().at, "topic");
        r.redo(&back).unwrap();
        let renamed = r.rename_branch_recorded("topic", "feature").unwrap().unwrap();
        r.undo(&renamed).unwrap();
        assert!(sh(d, &["branch"]).contains("topic"));
        sh(d, &["config", "branch.topic.remote", "origin"]);
        sh(d, &["config", "branch.topic.merge", "refs/heads/topic"]);
        let gone = r.delete_branch_recorded("topic", true).unwrap().unwrap();
        r.undo(&gone).unwrap();
        assert_eq!(sh(d, &["config", "branch.topic.remote"]).trim(), "origin");
        // Records go to the window and come back as JSON.
        let json = serde_json::to_string(&gone).unwrap();
        assert_eq!(serde_json::from_str::<Record>(&json).unwrap(), gone);
    }
}
