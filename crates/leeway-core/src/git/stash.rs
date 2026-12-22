//! Stashes: changes put aside to take up again later, newest first.

use super::{check_path, Repo};
use serde::Serialize;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Stash {
    /// Its place in the list, 0 for the newest: what `apply`, `pop` and `drop` take.
    pub index: usize,
    /// What git wrote for it: "On main: message" or "WIP on main: abc123 subject".
    pub message: String,
    /// Seconds since 1970, when it was made.
    pub date: i64,
}

impl Repo<'_> {
    pub fn stashes(&self) -> anyhow::Result<Vec<Stash>> {
        let out = self.git(&["stash", "list", "--format=%gd%x00%gs%x00%ct"])?;
        Ok(out
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(3, '\0').collect();
                let [name, message, date] = f[..] else { return None };
                let index = name.strip_prefix("stash@{")?.strip_suffix('}')?.parse().ok()?;
                Some(Stash { index, message: message.to_string(), date: date.parse().unwrap_or(0) })
            })
            .collect())
    }

    /// Put the working tree's changes aside, new files included (only `paths`, when given), and leave it clean.
    pub fn stash(&self, message: &str, paths: &[String]) -> anyhow::Result<()> {
        let mut a = vec!["--literal-pathspecs", "stash", "push", "--quiet", "--include-untracked"];
        let message = message.trim();
        if !message.is_empty() {
            a.extend(["--message", message]);
        }
        let p: Vec<&str> = paths.iter().map(|p| check_path(p)).collect::<anyhow::Result<_>>()?;
        if !p.is_empty() {
            a.push("--");
            a.extend_from_slice(&p);
        }
        self.git(&a).map(drop)
    }

    fn stash_ref(&self, index: usize) -> anyhow::Result<String> {
        let r = format!("stash@{{{index}}}");
        if self.git_opt(&["rev-parse", "--verify", "--quiet", &r]).is_none() {
            anyhow::bail!("there is no such stash");
        }
        Ok(r)
    }

    /// Bring a stash's changes back; `keep` leaves it in the list.
    pub fn unstash(&self, index: usize, keep: bool) -> anyhow::Result<()> {
        let r = self.stash_ref(index)?;
        self.git(&["stash", if keep { "apply" } else { "pop" }, "--quiet", &r]).map(drop)
    }

    pub fn drop_stash(&self, index: usize) -> anyhow::Result<()> {
        let r = self.stash_ref(index)?;
        self.git(&["stash", "drop", "--quiet", &r]).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Local;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) {
        let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn stashes_brings_back_and_drops() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        sh(d, &["init", "-q", "-b", "main"]);
        sh(d, &["config", "user.name", "t"]);
        sh(d, &["config", "user.email", "t@e"]);
        sh(d, &["config", "commit.gpgsign", "false"]);
        fs::write(d.join("a.txt"), "a\n").unwrap();
        fs::write(d.join("b.txt"), "b\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "first"]);
        let r = Repo::new(&Local, d.display().to_string());
        assert!(r.stashes().unwrap().is_empty());
        fs::write(d.join("a.txt"), "A\n").unwrap();
        fs::write(d.join("new.txt"), "n\n").unwrap();
        fs::write(d.join("b.txt"), "B\n").unwrap();
        // Only a.txt and the new file.
        r.stash("half done", &["a.txt".into(), "new.txt".into()]).unwrap();
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "a\n");
        assert!(!d.join("new.txt").exists());
        assert_eq!(fs::read_to_string(d.join("b.txt")).unwrap(), "B\n");
        r.stash("", &[]).unwrap();
        let list = r.stashes().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].message, "On main: half done");
        r.unstash(1, true).unwrap();
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "A\n");
        assert_eq!(r.stashes().unwrap().len(), 2);
        r.drop_stash(1).unwrap();
        r.unstash(0, false).unwrap();
        assert!(r.stashes().unwrap().is_empty());
        assert_eq!(fs::read_to_string(d.join("b.txt")).unwrap(), "B\n");
        assert!(r.unstash(5, false).is_err());
    }
}
