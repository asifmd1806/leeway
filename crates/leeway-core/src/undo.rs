//! Undo: before every message of the person, the session saves a checkpoint of the transcript and, when `git` is
//! available, a snapshot of the working directory. Undo goes back to the checkpoint before the last message: the
//! transcript as it was, and the files as they were.
//!
//! ```text
//! .state/checkpoints/0001.json   {"text": the message, "items": transcript before it, "snapshot": commit or null,
//!                                "plan": the plan before it, or null}
//! .state/snapshots.git           a private git store of the working directory (it never touches the project's own
//!                                .git; files the project ignores are neither saved nor restored)
//! ```

use crate::item::Item;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Checkpoint {
    pub text: String,
    pub items: Vec<Item>,
    pub snapshot: Option<String>,
    pub time: f64,
    /// The session's plan before the message (see [`crate::plan`]); None: it had none.
    #[serde(default)]
    pub plan: Option<crate::plan::Plan>,
}

/// Saved checkpoints of one session.
pub struct Checkpoints {
    dir: PathBuf,
}

impl Checkpoints {
    pub fn new(state_dir: &Path) -> Checkpoints {
        Checkpoints { dir: state_dir.join("checkpoints") }
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        v.sort();
        v
    }

    pub fn len(&self) -> usize {
        self.files().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn push(&self, cp: &Checkpoint) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let next = self.files().last().and_then(|p| p.file_stem()?.to_str()?.parse::<u64>().ok()).map_or(1, |n| n + 1);
        std::fs::write(self.dir.join(format!("{next:04}.json")), serde_json::to_vec(cp)?)?;
        Ok(())
    }

    /// The checkpoint `back` places from the newest (0: the newest), without removing it.
    pub fn get(&self, back: usize) -> anyhow::Result<Option<Checkpoint>> {
        let files = self.files();
        let Some(i) = files.len().checked_sub(back + 1) else { return Ok(None) };
        Ok(Some(serde_json::from_slice(&std::fs::read(&files[i])?)?))
    }

    /// Remove the newest checkpoint and return it.
    pub fn pop(&self) -> anyhow::Result<Option<Checkpoint>> {
        let Some(last) = self.files().pop() else { return Ok(None) };
        let cp: Checkpoint = serde_json::from_slice(&std::fs::read(&last)?)?;
        std::fs::remove_file(&last)?;
        Ok(Some(cp))
    }
}

/// Snapshots of a working directory in a private git store.
pub struct Snapshots {
    git_dir: PathBuf,
    workdir: PathBuf,
}

/// Why snapshots are off for a directory, or None when they can be taken.
pub fn unsuitable(workdir: &Path) -> Option<String> {
    let w = workdir.canonicalize().unwrap_or_else(|_| workdir.to_path_buf());
    if w.parent().is_none() {
        return Some("the working directory is the filesystem root".into());
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if home.canonicalize().unwrap_or(home) == w {
            return Some("the working directory is the home directory".into());
        }
    }
    if Command::new("git").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        return Some("git is not installed".into());
    }
    None
}

impl Snapshots {
    pub fn new(state_dir: &Path, workdir: &Path) -> Snapshots {
        Snapshots { git_dir: state_dir.join("snapshots.git"), workdir: workdir.to_path_buf() }
    }

    fn git(&self, args: &[&str]) -> anyhow::Result<String> {
        let out = Command::new("git")
            .arg("--git-dir")
            .arg(&self.git_dir)
            .arg("--work-tree")
            .arg(&self.workdir)
            .args([
                "-c",
                "core.autocrlf=false",
                "-c",
                "core.safecrlf=false",
                "-c",
                "user.name=leeway",
                "-c",
                "user.email=leeway@localhost",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.quotepath=false",
            ])
            .args(args)
            .current_dir(&self.workdir)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .output()?;
        if !out.status.success() {
            anyhow::bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn ensure(&self) -> anyhow::Result<()> {
        if !self.git_dir.join("HEAD").is_file() {
            std::fs::create_dir_all(&self.git_dir)?;
            let out = Command::new("git").arg("init").arg("-q").arg("--bare").arg(&self.git_dir).output()?;
            if !out.status.success() {
                anyhow::bail!("git init: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            // The project's own ignore files apply; leeway's own state never goes in.
            std::fs::create_dir_all(self.git_dir.join("info"))?;
            std::fs::write(self.git_dir.join("info").join("exclude"), ".git\n")?;
            self.seed_from_project();
        }
        Ok(())
    }

    /// When the working directory is in a git repository, start the store from it: the repository's objects are
    /// borrowed (read through `objects/info/alternates`, never copied or changed), and when the working directory is
    /// the repository's top its index is copied too, so the first snapshot only reads files changed since the
    /// project's last `git add` instead of compressing the whole folder. Files the project's git never saw are stored
    /// here as before. Git keeps every object its commits and index use, so the borrowed ones stay. On anything
    /// unexpected the store starts empty and the first snapshot just takes longer.
    fn seed_from_project(&self) {
        let project = |args: &[&str]| -> Option<String> {
            let out = Command::new("git")
                .arg("-C")
                .arg(&self.workdir)
                .args(args)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .env_remove("GIT_OBJECT_DIRECTORY")
                .output()
                .ok()?;
            out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        };
        let Some(out) = project(&["rev-parse", "--show-toplevel", "--git-path", "objects", "--git-path", "index"])
        else {
            return;
        };
        let lines: Vec<&str> = out.lines().collect();
        let [top, objects, index] = lines[..] else { return };
        let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let abs = |p: &str| {
            let p = Path::new(p);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                self.workdir.join(p)
            }
        };
        let objects = canon(&abs(objects));
        if !objects.is_dir() {
            return;
        }
        let alternates = self.git_dir.join("objects").join("info").join("alternates");
        if std::fs::create_dir_all(alternates.parent().expect("alternates is inside objects/info"))
            .and_then(|_| std::fs::write(&alternates, format!("{}\n", objects.display())))
            .is_err()
        {
            return;
        }
        if canon(Path::new(top)) != canon(&self.workdir) {
            return; // the index's paths start from another folder
        }
        // A split or sparse index can't be read on its own, or would hide files that aren't on disk.
        let index = abs(index);
        let split = index.parent().is_some_and(|d| {
            std::fs::read_dir(d)
                .into_iter()
                .flatten()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("sharedindex."))
        });
        let sparse = project(&["config", "--bool", "core.sparseCheckout"]).as_deref() == Some("true");
        if index.is_file() && !split && !sparse {
            let copy = self.git_dir.join("index");
            if std::fs::copy(&index, &copy).is_err()
                || self.git(&["ls-files", "--stage", "--", ":(top)/.leeway-no-such-path"]).is_err()
            {
                let _ = std::fs::remove_file(&copy);
            }
        }
    }

    /// Stage the whole working directory. An index the store can't use is dropped and staging starts over.
    fn add_all(&self) -> anyhow::Result<()> {
        match self.git(&["add", "-A", "--ignore-errors", "."]) {
            Err(_) if self.git_dir.join("index").is_file() => {
                std::fs::remove_file(self.git_dir.join("index"))?;
                self.git(&["add", "-A", "--ignore-errors", "."]).map(drop)
            }
            r => r.map(drop),
        }
    }

    /// Save the working directory; returns the snapshot's commit id.
    pub fn take(&self, message: &str) -> anyhow::Result<String> {
        self.ensure()?;
        self.add_all()?;
        let tree = self.git(&["write-tree"])?;
        let parent = self.git(&["rev-parse", "-q", "--verify", "refs/leeway/snapshots"]).ok();
        let mut args = vec!["commit-tree", tree.as_str(), "-m", message];
        if let Some(p) = parent.as_deref().filter(|p| !p.is_empty()) {
            args.extend(["-p", p]);
        }
        let commit = self.git(&args)?;
        self.git(&["update-ref", "refs/leeway/snapshots", &commit])?;
        Ok(commit)
    }

    /// Put the working directory back as it was in `commit`: changed and deleted files come back, files created
    /// since are removed. Ignored files are left alone. The state before the restore is saved first, and its id is
    /// returned, so the restore itself can be undone by hand.
    pub fn restore(&self, commit: &str) -> anyhow::Result<String> {
        let before = self.take("before undo")?;
        // The index now matches the working directory, so a reset read-tree removes what the target lacks.
        self.git(&["read-tree", "-u", "--reset", commit])?;
        Ok(before)
    }

    /// Paths that differ between `commit` and the working directory now.
    pub fn changed_since(&self, commit: &str) -> anyhow::Result<Vec<String>> {
        self.ensure()?;
        self.add_all()?;
        let out = self.git(&["diff", "--cached", "--name-only", commit])?;
        Ok(out.lines().map(str::to_string).filter(|l| !l.is_empty()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoints_stack() {
        let d = tempfile::tempdir().unwrap();
        let c = Checkpoints::new(d.path());
        assert!(c.pop().unwrap().is_none());
        for t in ["one", "two"] {
            c.push(&Checkpoint {
                text: t.into(),
                items: vec![Item::user_text(t)],
                snapshot: None,
                time: 0.0,
                plan: None,
            })
            .unwrap();
        }
        assert_eq!(c.len(), 2);
        assert_eq!(c.pop().unwrap().unwrap().text, "two");
        assert_eq!(c.pop().unwrap().unwrap().text, "one");
        assert!(c.is_empty());
    }

    #[test]
    fn snapshots_restore_files() {
        if unsuitable(Path::new("/tmp")).as_deref() == Some("git is not installed") {
            return;
        }
        let state = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let w = work.path();
        std::fs::write(w.join("keep.txt"), "v1").unwrap();
        std::fs::write(w.join(".gitignore"), "ignored.txt\n").unwrap();
        std::fs::write(w.join("ignored.txt"), "a").unwrap();
        let s = Snapshots::new(state.path(), w);
        let snap = s.take("before message 1").unwrap();
        std::fs::write(w.join("keep.txt"), "v2").unwrap();
        std::fs::write(w.join("new.txt"), "new").unwrap();
        std::fs::create_dir_all(w.join("sub")).unwrap();
        std::fs::write(w.join("sub/deep.txt"), "deep").unwrap();
        std::fs::write(w.join("ignored.txt"), "b").unwrap();
        let mut changed = s.changed_since(&snap).unwrap();
        changed.sort();
        assert_eq!(changed, vec!["keep.txt", "new.txt", "sub/deep.txt"]);
        s.restore(&snap).unwrap();
        assert_eq!(std::fs::read_to_string(w.join("keep.txt")).unwrap(), "v1");
        assert!(!w.join("new.txt").exists());
        assert!(!w.join("sub/deep.txt").exists());
        assert_eq!(std::fs::read_to_string(w.join("ignored.txt")).unwrap(), "b", "ignored files are left alone");
    }

    #[test]
    fn snapshots_borrow_the_projects_git() {
        if unsuitable(Path::new("/tmp")).as_deref() == Some("git is not installed") {
            return;
        }
        let state = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let w = work.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .arg("-C")
                .arg(w)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
                .args(args)
                .env_remove("GIT_DIR")
                .env_remove("GIT_INDEX_FILE")
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(w.join("a.txt"), "committed").unwrap();
        std::fs::create_dir_all(w.join("sub")).unwrap();
        std::fs::write(w.join("sub/b.txt"), "also committed").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        std::fs::write(w.join("a.txt"), "changed").unwrap();
        std::fs::write(w.join("new.txt"), "new").unwrap();

        let s = Snapshots::new(state.path(), w);
        let snap = s.take("before message 1").unwrap();
        let store = state.path().join("snapshots.git");
        assert!(store.join("objects/info/alternates").is_file());
        assert!(store.join("index").is_file());
        std::fs::write(w.join("a.txt"), "later").unwrap();
        std::fs::remove_file(w.join("sub/b.txt")).unwrap();
        std::fs::remove_file(w.join("new.txt")).unwrap();
        s.restore(&snap).unwrap();
        assert_eq!(std::fs::read_to_string(w.join("a.txt")).unwrap(), "changed");
        assert_eq!(std::fs::read_to_string(w.join("sub/b.txt")).unwrap(), "also committed");
        assert_eq!(std::fs::read_to_string(w.join("new.txt")).unwrap(), "new");

        // A folder inside the repository borrows the objects but not the index, whose paths start higher up.
        let state2 = tempfile::tempdir().unwrap();
        let s2 = Snapshots::new(state2.path(), &w.join("sub"));
        let snap2 = s2.take("before message 1").unwrap();
        let store2 = state2.path().join("snapshots.git");
        assert!(store2.join("objects/info/alternates").is_file());
        std::fs::write(w.join("sub/b.txt"), "edited").unwrap();
        s2.restore(&snap2).unwrap();
        assert_eq!(std::fs::read_to_string(w.join("sub/b.txt")).unwrap(), "also committed");
    }
}
