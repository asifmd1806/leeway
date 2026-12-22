//! The working tree's changes and what changes them: which files are staged, staging and unstaging them, throwing
//! changes away, committing and pushing. The Dev workbench's Changes view runs these when the person clicks, through
//! `leeway-app`'s `review` command, on the computer the repository is on.
//!
//! Paths are the repository's own, as [`Repo::status`] and [`Repo::compare`] list them, and git reads them literally
//! (`--literal-pathspecs`), so a file named `*.rs` is that one file.

use super::{check_path, Repo};
use serde::Serialize;

/// How much of a file's change is staged.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Staged {
    /// All of it: the next commit takes the file as it is.
    All,
    /// Some of it: the file has staged and unstaged changes.
    Some,
    /// None of it, including an untracked file.
    None,
}

/// A changed file and how much of it is staged.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Entry {
    pub path: String,
    /// Its path in `HEAD`, when the staged change renames it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub staged: Staged,
    /// Not in git yet.
    pub untracked: bool,
    /// Both sides of a merge changed it and the conflict is not settled.
    pub conflicted: bool,
}

/// The checked-out branch and the working tree's changes.
#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct Status {
    /// The branch checked out; None when `HEAD` is detached.
    pub branch: Option<String>,
    /// `HEAD`'s commit; None in a repository with no commits yet.
    pub head: Option<String>,
    /// The branch it pushes to and pulls from, such as `origin/main`.
    pub upstream: Option<String>,
    /// Commits on the branch that its upstream doesn't have, and the other way round.
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<Entry>,
    /// A merge, rebase, cherry-pick or revert that stopped on a conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underway: Option<super::Underway>,
}

/// What a commit made.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Committed {
    pub commit: String,
    pub short: String,
    pub amend: bool,
    /// Whether the push after it went through; None when no push was asked for.
    pub pushed: Option<bool>,
    /// Why the push failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_error: Option<String>,
}

impl Repo<'_> {
    /// Git with paths read as they are written.
    fn git_paths(&self, args: &[&str], paths: &[&str]) -> anyhow::Result<String> {
        let mut a = vec!["--literal-pathspecs"];
        a.extend_from_slice(args);
        a.push("--");
        a.extend_from_slice(paths);
        self.git(&a)
    }

    fn checked(paths: &[String]) -> anyhow::Result<Vec<&str>> {
        if paths.is_empty() {
            anyhow::bail!("no files given");
        }
        paths.iter().map(|p| check_path(p)).collect()
    }

    fn has_head(&self) -> bool {
        self.git_opt(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).is_some()
    }

    /// The branch, its upstream and every changed file with how much of it is staged.
    pub fn status(&self) -> anyhow::Result<Status> {
        let out = self.git(&["status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all"])?;
        let mut st = parse_status(&out);
        st.underway = self.underway();
        Ok(st)
    }

    /// Stage these files whole: changes, new files and deletions.
    pub fn stage(&self, paths: &[String]) -> anyhow::Result<()> {
        let p = Self::checked(paths)?;
        self.git_paths(&["add", "-A"], &p).map(drop)
    }

    /// Take these files out of the next commit, keeping their changes in the working tree.
    pub fn unstage(&self, paths: &[String]) -> anyhow::Result<()> {
        let p = Self::checked(paths)?;
        if self.has_head() {
            self.git_paths(&["restore", "--staged"], &p).map(drop)
        } else {
            self.git_paths(&["rm", "--cached", "-r", "-q", "--ignore-unmatch"], &p).map(drop)
        }
    }

    /// Stage every change in the working tree.
    pub fn stage_all(&self) -> anyhow::Result<()> {
        self.git(&["add", "-A"]).map(drop)
    }

    /// Unstage everything.
    pub fn unstage_all(&self) -> anyhow::Result<()> {
        if self.has_head() {
            self.git(&["reset", "-q"]).map(drop)
        } else {
            self.git(&["rm", "--cached", "-r", "-q", "--ignore-unmatch", "."]).map(drop)
        }
    }

    /// Put these files back as they are in `HEAD`, staged and unstaged changes alike. A file `HEAD` doesn't have
    /// (a new or untracked file, a rename's new path) is deleted. Give both paths of a rename to undo it.
    pub fn discard(&self, paths: &[String]) -> anyhow::Result<()> {
        let p = Self::checked(paths)?;
        let in_head: Vec<String> = if self.has_head() {
            let mut a = vec!["--literal-pathspecs", "ls-tree", "-r", "--name-only", "-z", "HEAD", "--"];
            a.extend_from_slice(&p);
            self.git(&a)?.split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect()
        } else {
            vec![]
        };
        let (kept, gone): (Vec<&str>, Vec<&str>) = p.iter().partition(|x| in_head.iter().any(|h| h == *x));
        if !kept.is_empty() {
            self.git_paths(&["restore", "--source=HEAD", "--staged", "--worktree"], &kept)?;
        }
        if !gone.is_empty() {
            self.git_paths(&["rm", "--cached", "-q", "--ignore-unmatch"], &gone)?;
            self.git_paths(&["clean", "-f", "-q"], &gone)?;
        }
        Ok(())
    }

    /// The last commit's message, to start an amend from.
    pub fn last_message(&self) -> anyhow::Result<String> {
        if !self.has_head() {
            return Ok(String::new());
        }
        Ok(self.git(&["log", "-1", "--format=%B"])?.trim_end().to_string())
    }

    /// Commit what is staged. `amend` replaces the last commit (an empty message keeps its message); `push` pushes
    /// the branch afterwards. A failed push leaves the commit made and says why.
    pub fn commit(&self, message: &str, amend: bool, push: bool) -> anyhow::Result<Committed> {
        self.can_commit(message, amend)?;
        let message = message.trim();
        let mut args = vec!["commit", "-q"];
        if amend {
            args.push("--amend");
        }
        if message.is_empty() {
            args.push("--no-edit");
        } else {
            args.extend(["-m", message]);
        }
        self.git(&args)?;
        let commit = self.git(&["rev-parse", "HEAD"])?.trim().to_string();
        let short = commit.chars().take(7).collect();
        let (pushed, push_error) = if push {
            match self.push() {
                Ok(()) => (Some(true), None),
                Err(e) => (Some(false), Some(format!("{e:#}"))),
            }
        } else {
            (None, None)
        };
        Ok(Committed { commit, short, amend, pushed, push_error })
    }

    /// Why [`Repo::commit`] would refuse to commit, before it runs anything: no message for a new commit, or nothing
    /// staged.
    pub fn can_commit(&self, message: &str, amend: bool) -> anyhow::Result<()> {
        if amend {
            return Ok(());
        }
        if message.trim().is_empty() {
            anyhow::bail!("write a commit message first");
        }
        if !self.has_staged()? {
            anyhow::bail!("nothing is staged to commit");
        }
        Ok(())
    }

    fn has_staged(&self) -> anyhow::Result<bool> {
        let out = if self.has_head() {
            self.git(&["diff", "--cached", "--name-only", "-z"])?
        } else {
            self.git(&["ls-files", "-z"])?
        };
        Ok(!out.is_empty())
    }

    /// Push the checked-out branch to its upstream, or, with none yet, to the repository's remote (`origin`, or its
    /// only one) under the same name, and make that its upstream.
    pub fn push(&self) -> anyhow::Result<()> {
        let st = self.status()?;
        let Some(branch) = st.branch else { anyhow::bail!("check out a branch to push it") };
        if st.upstream.is_some() {
            return self.git(&["push", "--quiet"]).map(drop);
        }
        let remotes: Vec<String> = self.git(&["remote"])?.lines().map(str::to_string).collect();
        let remote = if remotes.iter().any(|r| r == "origin") {
            "origin".to_string()
        } else if remotes.len() == 1 {
            remotes[0].clone()
        } else if remotes.is_empty() {
            anyhow::bail!("this repository has no remote to push to")
        } else {
            anyhow::bail!("this repository has several remotes and none is named origin")
        };
        let spec = format!("HEAD:refs/heads/{branch}");
        self.git(&["push", "--quiet", "--set-upstream", "--end-of-options", &remote, &spec]).map(drop)
    }
}

/// `git status --porcelain=v2 -z --branch` into a [`Status`].
pub fn parse_status(z: &str) -> Status {
    let mut st = Status::default();
    let mut it = z.split('\0');
    while let Some(rec) = it.next() {
        if let Some(h) = rec.strip_prefix("# ") {
            let (k, v) = h.split_once(' ').unwrap_or((h, ""));
            match k {
                "branch.oid" if v != "(initial)" => st.head = Some(v.to_string()),
                "branch.head" if v != "(detached)" => st.branch = Some(v.to_string()),
                "branch.upstream" => st.upstream = Some(v.to_string()),
                "branch.ab" => {
                    for n in v.split_whitespace() {
                        if let Some(a) = n.strip_prefix('+') {
                            st.ahead = a.parse().unwrap_or(0);
                        } else if let Some(b) = n.strip_prefix('-') {
                            st.behind = b.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let kind = rec.as_bytes().first().copied();
        let entry = match kind {
            Some(b'1') | Some(b'2') => {
                // 1 XY sub mH mI mW hH hI path / 2 XY sub mH mI mW hH hI Xscore path, then the old path.
                let n = if kind == Some(b'1') { 9 } else { 10 };
                let f: Vec<&str> = rec.splitn(n, ' ').collect();
                if f.len() < n {
                    continue;
                }
                let xy = f[1].as_bytes();
                let old_path = (kind == Some(b'2')).then(|| it.next().unwrap_or("").to_string());
                let (x, y) = (xy.first() != Some(&b'.'), xy.get(1) != Some(&b'.'));
                Entry {
                    path: f[n - 1].to_string(),
                    old_path,
                    staged: match (x, y) {
                        (true, false) => Staged::All,
                        (true, true) => Staged::Some,
                        _ => Staged::None,
                    },
                    untracked: false,
                    conflicted: false,
                }
            }
            Some(b'u') => {
                let f: Vec<&str> = rec.splitn(11, ' ').collect();
                let Some(path) = f.get(10) else { continue };
                Entry {
                    path: path.to_string(),
                    old_path: None,
                    staged: Staged::None,
                    untracked: false,
                    conflicted: true,
                }
            }
            Some(b'?') => Entry {
                path: rec[2.min(rec.len())..].to_string(),
                old_path: None,
                staged: Staged::None,
                untracked: true,
                conflicted: false,
            },
            _ => continue,
        };
        st.files.push(entry);
    }
    st.files.sort_by(|a, b| a.path.cmp(&b.path));
    st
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
        fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(d.join("b.txt"), "bee\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "first"]);
        t
    }

    fn of<'a>(st: &'a Status, p: &str) -> &'a Entry {
        st.files.iter().find(|e| e.path == p).unwrap_or_else(|| panic!("{p} not in {:?}", st.files))
    }

    #[test]
    fn reads_how_much_of_each_file_is_staged() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        fs::write(d.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        sh(d, &["add", "a.txt"]);
        fs::write(d.join("a.txt"), "ONE\ntwo\nthree\n").unwrap();
        fs::write(d.join("b.txt"), "buzz\n").unwrap();
        fs::write(d.join("new file*.txt"), "x\n").unwrap();
        let st = r.status().unwrap();
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert!(st.head.is_some() && st.upstream.is_none());
        assert_eq!(of(&st, "a.txt").staged, Staged::Some);
        assert_eq!(of(&st, "b.txt").staged, Staged::None);
        let n = of(&st, "new file*.txt");
        assert!(n.untracked && n.staged == Staged::None);
        // A literal path: the star doesn't match other files.
        r.stage(&["new file*.txt".into(), "b.txt".into()]).unwrap();
        let st = r.status().unwrap();
        assert_eq!(of(&st, "new file*.txt").staged, Staged::All);
        assert_eq!(of(&st, "b.txt").staged, Staged::All);
        r.unstage(&["b.txt".into()]).unwrap();
        assert_eq!(of(&r.status().unwrap(), "b.txt").staged, Staged::None);
        r.stage_all().unwrap();
        assert!(r.status().unwrap().files.iter().all(|e| e.staged == Staged::All));
        r.unstage_all().unwrap();
        assert!(r.status().unwrap().files.iter().all(|e| e.staged == Staged::None));
        assert!(r.stage(&["../x".into()]).is_err() && r.stage(&[]).is_err());
    }

    #[test]
    fn discards_back_to_head_and_deletes_what_head_lacks() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        fs::write(d.join("a.txt"), "changed\n").unwrap();
        sh(d, &["add", "a.txt"]);
        fs::write(d.join("a.txt"), "changed again\n").unwrap();
        fs::write(d.join("staged-new.txt"), "n\n").unwrap();
        sh(d, &["add", "staged-new.txt"]);
        fs::write(d.join("loose.txt"), "l\n").unwrap();
        fs::remove_file(d.join("b.txt")).unwrap();
        r.discard(&["a.txt".into(), "staged-new.txt".into(), "loose.txt".into(), "b.txt".into()]).unwrap();
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "one\ntwo\n");
        assert_eq!(fs::read_to_string(d.join("b.txt")).unwrap(), "bee\n");
        assert!(!d.join("staged-new.txt").exists() && !d.join("loose.txt").exists());
        assert!(r.status().unwrap().files.is_empty());
    }

    #[test]
    fn commits_amends_and_pushes_to_a_new_upstream() {
        let t = repo();
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        assert!(r.commit("nothing", false, false).unwrap_err().to_string().contains("nothing is staged"));
        fs::write(d.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        r.stage(&["a.txt".into()]).unwrap();
        assert!(r.commit("  ", false, false).is_err());
        let c = r.commit("Add three\n\nA body.", false, false).unwrap();
        assert_eq!((c.amend, c.pushed), (false, None));
        assert_eq!(r.last_message().unwrap(), "Add three\n\nA body.");
        let again = r.commit("", true, false).unwrap();
        assert!(again.amend);
        assert_eq!(r.last_message().unwrap(), "Add three\n\nA body.");
        r.commit("Add three, reworded", true, false).unwrap();
        assert_eq!(sh(d, &["log", "--format=%s"]).lines().collect::<Vec<_>>(), ["Add three, reworded", "first"]);
        // No remote: the commit is made and the push says why it failed.
        fs::write(d.join("b.txt"), "buzz\n").unwrap();
        r.stage_all().unwrap();
        let failed = r.commit("Buzz", false, true).unwrap();
        assert_eq!(failed.pushed, Some(false));
        assert!(failed.push_error.unwrap().contains("no remote"));
        let remote = tempfile::tempdir().unwrap();
        sh(remote.path(), &["init", "-q", "--bare"]);
        sh(d, &["remote", "add", "origin", &remote.path().display().to_string()]);
        r.push().unwrap();
        let st = r.status().unwrap();
        assert_eq!((st.upstream.as_deref(), st.ahead, st.behind), (Some("origin/main"), 0, 0));
        fs::write(d.join("b.txt"), "buzz buzz\n").unwrap();
        r.stage_all().unwrap();
        let pushed = r.commit("More buzz", false, true).unwrap();
        assert_eq!(pushed.pushed, Some(true));
        assert_eq!(sh(remote.path(), &["log", "-1", "--format=%s", "main"]).trim(), "More buzz");
    }

    #[test]
    fn a_new_repository_stages_and_makes_its_first_commit() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        sh(d, &["init", "-q", "-b", "main"]);
        sh(d, &["config", "user.name", "t"]);
        sh(d, &["config", "user.email", "t@e"]);
        sh(d, &["config", "commit.gpgsign", "false"]);
        fs::write(d.join("x.txt"), "x\n").unwrap();
        let r = Repo::new(&Local, d.display().to_string());
        let st = r.status().unwrap();
        assert!(st.head.is_none() && st.branch.as_deref() == Some("main"));
        r.stage_all().unwrap();
        r.unstage(&["x.txt".into()]).unwrap();
        assert_eq!(of(&r.status().unwrap(), "x.txt").staged, Staged::None);
        r.stage_all().unwrap();
        r.unstage_all().unwrap();
        r.stage_all().unwrap();
        r.commit("First", false, false).unwrap();
        assert!(r.status().unwrap().files.is_empty());
    }

    #[test]
    fn parses_renames_conflicts_and_the_branch_line() {
        let z = "# branch.oid abc\0# branch.head topic\0# branch.upstream origin/topic\0# branch.ab +2 -1\0\
                 2 R. N... 100644 100644 100644 h1 h2 R100 new name.txt\0old name.txt\0\
                 u UU N... 100644 100644 100644 100644 h1 h2 h3 clash.txt\0? fresh.txt\0";
        let st = parse_status(z);
        assert_eq!((st.branch.as_deref(), st.upstream.as_deref()), (Some("topic"), Some("origin/topic")));
        assert_eq!((st.ahead, st.behind), (2, 1));
        let r = of(&st, "new name.txt");
        assert_eq!((r.old_path.as_deref(), r.staged), (Some("old name.txt"), Staged::All));
        assert!(of(&st, "clash.txt").conflicted);
        assert!(of(&st, "fresh.txt").untracked);
    }
}
