//! The repository's history for the Changes view's History: commits with the branches and tags that point at them,
//! one commit's full message, and what can be done from a commit: check it out, pick it onto the checked-out branch,
//! revert it, move the branch to it, or tag it.

use super::{check_rev, Repo, MAX_LOG};
use serde::Serialize;

/// A commit in the history, with what points at it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Logged {
    pub commit: String,
    pub short: String,
    pub parents: Vec<String>,
    pub author: String,
    /// Seconds since 1970, when it was committed.
    pub date: i64,
    pub subject: String,
    /// Branches (`main`, `origin/main`) and tags (`tag: v1.0`) at this commit; `HEAD` first when it is checked out.
    pub refs: Vec<String>,
}

/// One commit's details.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Details {
    pub commit: String,
    pub author: String,
    pub email: String,
    /// Seconds since 1970, when it was written.
    pub date: i64,
    /// The whole message.
    pub message: String,
}

/// How far a reset goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    /// Moves the branch; the changes since stay staged.
    Soft,
    /// Moves the branch; the changes since stay in the working tree, unstaged.
    Mixed,
    /// Moves the branch and throws away every change since, committed or not.
    Hard,
}

fn refs_of(decoration: &str) -> Vec<String> {
    decoration
        .split(", ")
        .filter(|r| !r.is_empty() && !r.ends_with("/HEAD"))
        .map(|r| if let Some(b) = r.strip_prefix("HEAD -> ") { format!("HEAD:{b}") } else { r.to_string() })
        .collect()
}

impl Repo<'_> {
    /// The history newest first, in an order that keeps a commit's children above it: of every branch and tag with
    /// `all`, else of the checked-out commit. `limit` (at most [`MAX_LOG`]) after `skip`.
    pub fn history(&self, all: bool, skip: usize, limit: usize) -> anyhow::Result<Vec<Logged>> {
        if self.git_opt(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).is_none() && !all {
            return Ok(vec![]);
        }
        let n = format!("--max-count={}", limit.clamp(1, MAX_LOG));
        let skip = format!("--skip={skip}");
        let mut args = vec![
            "log",
            "--topo-order",
            "--decorate=short",
            "--format=%H%x00%h%x00%P%x00%an%x00%ct%x00%s%x00%D",
            &n,
            &skip,
        ];
        if all {
            args.extend(["--branches", "--remotes", "--tags", "HEAD"]);
        }
        let out = self.git(&args)?;
        Ok(out
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(7, '\0').collect();
                let [commit, short, parents, author, date, subject, deco] = f[..] else { return None };
                Some(Logged {
                    commit: commit.to_string(),
                    short: short.to_string(),
                    parents: parents.split_whitespace().map(str::to_string).collect(),
                    author: author.to_string(),
                    date: date.parse().unwrap_or(0),
                    subject: subject.to_string(),
                    refs: refs_of(deco),
                })
            })
            .collect())
    }

    pub fn details(&self, rev: &str) -> anyhow::Result<Details> {
        let commit = self.commit_of(rev)?;
        let out = self.git(&["show", "-s", "--format=%an%x00%ae%x00%at%x00%B", "--end-of-options", &commit])?;
        let f: Vec<&str> = out.splitn(4, '\0').collect();
        let [author, email, date, message] = f[..] else { anyhow::bail!("git show printed something unexpected") };
        Ok(Details {
            commit,
            author: author.into(),
            email: email.into(),
            date: date.parse().unwrap_or(0),
            message: message.trim_end().into(),
        })
    }

    /// Check out a commit (or tag) by itself, with no branch.
    pub fn checkout_detached(&self, rev: &str) -> anyhow::Result<()> {
        let commit = self.commit_of(rev)?;
        self.git(&["switch", "--quiet", "--detach", "--end-of-options", &commit]).map(drop)
    }

    /// Apply a commit's changes on top of the checked-out branch as a new commit. A conflict leaves it underway.
    pub fn cherry_pick(&self, rev: &str) -> anyhow::Result<()> {
        let commit = self.commit_of(rev)?;
        self.git(&["-c", "core.editor=true", "cherry-pick", "--end-of-options", &commit]).map(drop)
    }

    /// Make a commit that undoes a commit's changes. A conflict leaves it underway.
    pub fn revert(&self, rev: &str) -> anyhow::Result<()> {
        let commit = self.commit_of(rev)?;
        self.git(&["revert", "--no-edit", "--end-of-options", &commit]).map(drop)
    }

    /// Move the checked-out branch to a commit.
    pub fn reset(&self, rev: &str, how: Reset) -> anyhow::Result<()> {
        let commit = self.commit_of(rev)?;
        let flag = match how {
            Reset::Soft => "--soft",
            Reset::Mixed => "--mixed",
            Reset::Hard => "--hard",
        };
        // `commit` is a resolved commit id, which git can only read as one.
        self.git(&["reset", "--quiet", flag, &commit, "--"]).map(drop)
    }

    pub fn delete_tag(&self, name: &str) -> anyhow::Result<()> {
        let name = check_rev(name)?;
        self.git(&["tag", "--delete", "--end-of-options", name]).map(drop)
    }

    /// Push a tag to the remote (`origin`, or the only one).
    pub fn push_tag(&self, name: &str) -> anyhow::Result<()> {
        let name = check_rev(name)?;
        let remotes: Vec<String> = self.git(&["remote"])?.lines().map(str::to_string).collect();
        let remote = if remotes.iter().any(|r| r == "origin") {
            "origin".to_string()
        } else if remotes.len() == 1 {
            remotes[0].clone()
        } else {
            anyhow::bail!("there is no remote to push to")
        };
        let spec = format!("refs/tags/{name}");
        self.git(&["push", "--quiet", "--end-of-options", &remote, &spec]).map(drop)
    }

    /// Tag a commit: an annotated tag when there is a message.
    pub fn tag(&self, name: &str, rev: &str, message: Option<&str>) -> anyhow::Result<()> {
        let name = name.trim();
        let full = format!("refs/tags/{name}");
        let valid = self.git_out(&["check-ref-format", &full]).is_ok_and(|o| o.status.success());
        if name.is_empty() || name.starts_with('-') || !valid {
            anyhow::bail!("{name:?} can't be a tag name");
        }
        let commit = self.commit_of(check_rev(rev)?)?;
        match message.map(str::trim).filter(|m| !m.is_empty()) {
            Some(m) => self.git(&["tag", "--annotate", "--message", m, "--end-of-options", name, &commit]),
            None => self.git(&["tag", "--end-of-options", name, &commit]),
        }
        .map(drop)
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

    fn commit(d: &Path, file: &str, text: &str, msg: &str) {
        fs::write(d.join(file), text).unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", msg]);
    }

    fn repo() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        sh(d, &["init", "-q", "-b", "main"]);
        sh(d, &["config", "user.name", "Ana"]);
        sh(d, &["config", "user.email", "ana@e"]);
        sh(d, &["config", "commit.gpgsign", "false"]);
        sh(d, &["config", "tag.gpgsign", "false"]);
        commit(d, "f.txt", "1\n", "one");
        commit(d, "f.txt", "2\n", "two\n\nWith a body.");
        sh(d, &["branch", "side", "HEAD~1"]);
        sh(d, &["switch", "-q", "side"]);
        commit(d, "g.txt", "g\n", "side work");
        sh(d, &["switch", "-q", "main"]);
        t
    }

    #[test]
    fn lists_history_with_its_branches_and_reads_a_commit() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        let mine = r.history(false, 0, 50).unwrap();
        assert_eq!(mine.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["two", "one"]);
        assert_eq!(mine[0].refs, ["HEAD:main"]);
        let all = r.history(true, 0, 50).unwrap();
        assert_eq!(all.len(), 3);
        let side = all.iter().find(|c| c.subject == "side work").unwrap();
        assert_eq!(side.refs, ["side"]);
        let dt = r.details(&mine[0].commit).unwrap();
        assert_eq!((dt.author.as_str(), dt.email.as_str()), ("Ana", "ana@e"));
        assert_eq!(dt.message, "two\n\nWith a body.");
        assert_eq!(r.history(true, 2, 50).unwrap().len(), 1);
    }

    #[test]
    fn picks_reverts_resets_tags_and_checks_out_a_commit() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        let side = sh(d, &["rev-parse", "side"]).trim().to_string();
        r.cherry_pick(&side).unwrap();
        assert!(d.join("g.txt").exists());
        let picked = sh(d, &["rev-parse", "HEAD"]).trim().to_string();
        r.revert(&picked).unwrap();
        assert!(!d.join("g.txt").exists());
        assert_eq!(sh(d, &["log", "-1", "--format=%s"]).trim(), "Revert \"side work\"");
        r.tag("v1", "HEAD", None).unwrap();
        r.tag("v2", "HEAD~1", Some("Second")).unwrap();
        assert_eq!(sh(d, &["tag"]).lines().collect::<Vec<_>>(), ["v1", "v2"]);
        let remote = tempfile::tempdir().unwrap();
        sh(remote.path(), &["init", "-q", "--bare"]);
        assert!(r.push_tag("v1").is_err());
        sh(d, &["remote", "add", "origin", &remote.path().display().to_string()]);
        r.push_tag("v1").unwrap();
        assert_eq!(sh(remote.path(), &["tag"]).trim(), "v1");
        r.delete_tag("v1").unwrap();
        r.tag("v1", "HEAD", None).unwrap();
        assert!(r.tag("bad tag", "HEAD", None).is_err());
        let all = r.history(true, 0, 50).unwrap();
        assert!(all[0].refs.contains(&"tag: v1".to_string()), "{:?}", all[0].refs);
        r.reset("HEAD~2", Reset::Soft).unwrap();
        assert_eq!(sh(d, &["log", "-1", "--format=%s"]).trim(), "two");
        assert!(sh(d, &["diff", "--cached", "--name-only"]).is_empty());
        r.reset("HEAD~1", Reset::Hard).unwrap();
        assert_eq!(fs::read_to_string(d.join("f.txt")).unwrap(), "1\n");
        r.checkout_detached("side").unwrap();
        assert!(sh(d, &["branch", "--show-current"]).trim().is_empty());
        assert!(r.cherry_pick("-x").is_err());
    }
}
