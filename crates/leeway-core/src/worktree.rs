//! Worktrees: a checkout of its own for a session that asks for one.
//!
//! Many chats can run at once in one project. A session works in the project's folder until it makes a git worktree
//! (`git worktree add`) with the Dev workbench's `git_create_worktree`: a second checkout of the same repository, on
//! a branch of its own, sharing its history, objects and remotes. The session then works there for the rest of the
//! chat ([`ask_move`], which the agent takes in before its next model call), so two chats never write over each
//! other, and each one's changes show apart.
//!
//! A worktree is kept in `<worktrees folder>/<repository name>/<branch>` (the folder is a setting, `~/.leeway/
//! worktrees` by default; each SSH host has its own). A project folder below the repository's top works in the same
//! folder below the worktree's.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where worktrees are kept when the setting is left empty.
pub const DEFAULT_ROOT: &str = "~/.leeway/worktrees";

/// The prefix of the branches worktrees are made on.
pub const BRANCH_PREFIX: &str = "leeway/";

/// A session's worktree, kept in its config.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    /// The repository's own checkout: the top folder of the project's folder.
    pub repo: PathBuf,
    /// The worktree's top folder.
    pub checkout: PathBuf,
    /// The branch it is on, `leeway/<session id>`.
    pub branch: String,
    /// The commit it was made from.
    pub base: String,
    /// The branch the repository's checkout was on when it was made, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The session that made it (its threads work in it too, but don't own it).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    /// A scoped worktree's one folder below the repository's top: only it (and the files at the top) is checked out.
    /// None: the whole repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<PathBuf>,
}

impl Worktree {
    /// `path`, a folder in the repository's checkout, as the same folder in the worktree; any other path as it is.
    pub fn map(&self, path: &Path) -> PathBuf {
        let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        match real.strip_prefix(&self.repo) {
            Ok(rel) if rel.as_os_str().is_empty() => self.checkout.clone(),
            Ok(rel) => self.checkout.join(rel),
            Err(_) => path.to_path_buf(),
        }
    }

    /// What the model is told about it, in the environment block of a session's first message.
    pub fn note(&self) -> String {
        let short = &self.base[..self.base.len().min(7)];
        let from = match &self.from {
            Some(b) => format!("{b} at {short}"),
            None => short.to_string(),
        };
        let scope = match &self.scope {
            Some(s) => format!(" Only {} (and the files at the top) is checked out.", s.display()),
            None => String::new(),
        };
        format!(
            "git worktree: this session works in its own checkout, {}, on the branch {}, made from {from}.{scope} The \
             project's own checkout is {}: don't change it or other sessions' worktrees. Commit your work on this \
             branch; the person merges it. Files git ignores (dependencies, .env) aren't in a new worktree.",
            self.checkout.display(),
            self.branch,
            self.repo.display()
        )
    }
}

/// The worktrees folder a setting names: `~` is the home folder; empty is `worktrees` in Leeway's own folder
/// ([`DEFAULT_ROOT`] unless `LEEWAY_HOME` moves it).
pub fn root_of(setting: Option<&str>) -> PathBuf {
    match setting.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => crate::bot::expand_home(s),
        None => crate::config::home().join("worktrees"),
    }
}

fn git(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("git {}: {}", args.join(" "), err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Make session `id` a worktree of the repository `dir` is in, under `root`, on the branch `leeway/<id>` from `from`
/// (a branch or commit; None: the commit the checkout is on). See [`make_on`].
pub fn make(dir: &Path, root: &Path, id: &str, from: Option<&str>) -> anyhow::Result<Option<(Worktree, PathBuf)>> {
    make_on(dir, root, id, &format!("{BRANCH_PREFIX}{id}"), from)
}

/// Make session `owner` a worktree of the repository `dir` is in, on the new branch `branch`, in
/// `root/<repository>/<branch, with - for />`, from `from` (a branch or commit; None: the commit the checkout is on).
/// Returns it with the folder the session works in (`dir`'s place in it), or None when `dir` isn't in a git
/// repository or the repository has no commit yet. The whole repository is checked out; see [`make_scoped`].
pub fn make_on(
    dir: &Path,
    root: &Path,
    owner: &str,
    branch: &str,
    from: Option<&str>,
) -> anyhow::Result<Option<(Worktree, PathBuf)>> {
    make_scoped(dir, root, owner, branch, from, false)
}

/// [`make_on`], checking out only `dir` (with the files at the repository's top) when `scoped` and `dir` is below the
/// top: a sparse checkout, for a large monorepo.
pub fn make_scoped(
    dir: &Path,
    root: &Path,
    owner: &str,
    branch: &str,
    from: Option<&str>,
    scoped: bool,
) -> anyhow::Result<Option<(Worktree, PathBuf)>> {
    let Ok(top) = git(dir, &["rev-parse", "--show-toplevel"]) else {
        return Ok(None);
    };
    // A worktree's top folder names the repository's own checkout as its common directory's parent.
    let common = git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let repo = match Path::new(&common).file_name() {
        Some(n) if n == ".git" => {
            Path::new(&common).parent().map(Path::to_path_buf).unwrap_or_else(|| top.clone().into())
        }
        _ => PathBuf::from(&top),
    };
    let start = from.unwrap_or("HEAD");
    let Ok(base) = git(dir, &["rev-parse", "--verify", "--quiet", &format!("{start}^{{commit}}")]) else {
        return Ok(None);
    };
    let branch_from = match from {
        Some(b) => Some(b.to_string()),
        None => git(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).ok().filter(|b| !b.is_empty()),
    };
    let top = PathBuf::from(top);
    let name = repo.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "repository".into());
    let checkout = root.join(name).join(branch.replace('/', "-"));
    if checkout.exists() {
        anyhow::bail!("{} is already there", checkout.display());
    }
    std::fs::create_dir_all(checkout.parent().unwrap_or(root))?;
    let branch = branch.to_string();
    let place = checkout.display().to_string();
    let real = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let rel = real.strip_prefix(&top).ok().filter(|r| !r.as_os_str().is_empty()).map(Path::to_path_buf);
    let scope = rel.clone().filter(|_| scoped);
    let w = Worktree { repo, checkout, branch, base, from: branch_from, owner: owner.to_string(), scope };
    w.add(&top, &["-b", &w.branch, &place, &w.base])?;
    let workdir = rel.map(|r| w.checkout.join(r)).unwrap_or_else(|| w.checkout.clone());
    Ok(Some((w, workdir)))
}

/// What a session's `git_create_worktree` left for its agent: the worktree it made and the folder to work in there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub worktree: Worktree,
    pub workdir: PathBuf,
}

fn move_path(session_dir: &Path) -> PathBuf {
    session_dir.join(".state").join("worktree-move.json")
}

/// Have the session in `session_dir` move into worktree `w`, working in `workdir` there, before its next model call
/// (see [`take_move`]).
pub fn ask_move(session_dir: &Path, w: &Worktree, workdir: &Path) -> anyhow::Result<()> {
    let m = Move { worktree: w.clone(), workdir: workdir.to_path_buf() };
    std::fs::create_dir_all(session_dir.join(".state"))?;
    std::fs::write(move_path(session_dir), serde_json::to_string_pretty(&m)?)?;
    Ok(())
}

/// The move [`ask_move`] asked for, if any, taken away so it happens once.
pub fn take_move(session_dir: &Path) -> Option<Move> {
    let path = move_path(session_dir);
    let m = serde_json::from_slice(&std::fs::read(&path).ok()?).ok();
    let _ = std::fs::remove_file(&path);
    m
}

/// What would be lost with a worktree: files changed in it and not committed, and commits on its branch that the
/// branch it was made from doesn't have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Unsaved {
    pub changes: usize,
    pub commits: usize,
}

impl Unsaved {
    pub fn is_empty(&self) -> bool {
        self.changes == 0 && self.commits == 0
    }
}

impl Worktree {
    /// The session `id` made this worktree (rather than sharing its session's, as a thread does).
    pub fn made_by(&self, id: &str) -> bool {
        self.owner == id || (self.owner.is_empty() && self.branch == format!("{BRANCH_PREFIX}{id}"))
    }

    /// What would be lost if it were taken away now. A worktree that is gone has no changes; a branch that is gone
    /// has no commits.
    pub fn unsaved(&self) -> anyhow::Result<Unsaved> {
        let changes =
            if self.checkout.is_dir() { git(&self.checkout, &["status", "--porcelain"])?.lines().count() } else { 0 };
        let into = self.from.as_deref().unwrap_or("HEAD");
        let commits = match git(&self.repo, &["rev-list", "--count", &format!("{into}..{}", self.branch)]) {
            Ok(n) => n.parse().unwrap_or(0),
            Err(_) if git(&self.repo, &["rev-parse", "--verify", "--quiet", &self.branch]).is_err() => 0,
            Err(e) => return Err(e),
        };
        Ok(Unsaved { changes, commits })
    }

    /// Make the worktree again where it was, after it was taken away: on its branch, or, when that is gone too, on a
    /// new one of the same name from the repository's checkout. Nothing when it is there.
    pub fn restore(&self) -> anyhow::Result<()> {
        if self.checkout.is_dir() {
            return Ok(());
        }
        let _ = git(&self.repo, &["worktree", "prune"]);
        if let Some(parent) = self.checkout.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let place = self.checkout.display().to_string();
        if git(&self.repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{}", self.branch)]).is_ok() {
            self.add(&self.repo, &[&place, &self.branch])
        } else {
            self.add(&self.repo, &["-b", &self.branch, &place, "HEAD"])
        }
    }

    /// `git worktree add` in `repo` with `args`, checking out only its scope when it has one.
    fn add(&self, repo: &Path, args: &[&str]) -> anyhow::Result<()> {
        let Some(scope) = &self.scope else {
            git(repo, &[&["worktree", "add", "--quiet"][..], args].concat())?;
            return Ok(());
        };
        git(repo, &[&["worktree", "add", "--quiet", "--no-checkout"][..], args].concat())?;
        let scope = scope.to_string_lossy();
        git(&self.checkout, &["sparse-checkout", "set", "--cone", &scope])?;
        git(&self.checkout, &["checkout", "--quiet"])?;
        Ok(())
    }
}

/// Take worktree `w` away with its branch, whatever is in it: for a session that never started.
pub fn discard(w: &Worktree) -> anyhow::Result<()> {
    if w.checkout.is_dir() {
        git(&w.repo, &["worktree", "remove", "--force", &w.checkout.display().to_string()])?;
    } else {
        let _ = git(&w.repo, &["worktree", "prune"]);
    }
    if git(&w.repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{}", w.branch)]).is_ok() {
        git(&w.repo, &["branch", "-D", &w.branch])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let run =
            |args: &[&str]| assert!(Command::new("git").arg("-C").arg(t.path()).args(args).status().unwrap().success());
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.email", "a@b.c"]);
        run(&["config", "user.name", "A"]);
        std::fs::create_dir_all(t.path().join("app")).unwrap();
        std::fs::write(t.path().join("app/a.txt"), "a").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "first"]);
        t
    }

    #[test]
    fn a_folder_in_a_repository_gets_a_worktree_and_its_place_in_it() {
        let r = repo();
        let root = tempfile::tempdir().unwrap();
        let (w, dir) = make(&r.path().join("app"), root.path(), "s1", None).unwrap().unwrap();
        assert_eq!(w.branch, "leeway/s1");
        assert_eq!(w.from.as_deref(), Some("main"));
        assert_eq!(w.repo, r.path().canonicalize().unwrap());
        assert!(w.checkout.starts_with(root.path()) && w.checkout.ends_with("leeway-s1"));
        assert_eq!(w.owner, "s1");
        assert_eq!(dir, w.checkout.join("app"));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a");
        assert_eq!(w.map(&r.path().join("app")), w.checkout.join("app"));
        assert_eq!(w.map(Path::new("/elsewhere")), PathBuf::from("/elsewhere"));
        assert!(w.note().contains("leeway/s1"));

        // A worktree of a worktree belongs to the same repository, on a branch made from the first one's.
        let (w2, _) = make(&dir, root.path(), "s2", Some(&w.branch)).unwrap().unwrap();
        assert_eq!(w2.repo, w.repo);
        assert_eq!(w2.from.as_deref(), Some("leeway/s1"));

        discard(&w2).unwrap();
        assert!(!w2.checkout.exists());
        assert!(git(&w.repo, &["rev-parse", "--verify", "--quiet", "leeway/s2"]).is_err());
    }

    #[test]
    fn a_checkout_on_a_branch_gives_a_worktree_made_from_that_branch() {
        let r = repo();
        git(r.path(), &["checkout", "-qb", "feature/x"]).unwrap();
        std::fs::write(r.path().join("app/b.txt"), "b").unwrap();
        git(r.path(), &["add", "."]).unwrap();
        git(r.path(), &["-c", "user.email=a@b.c", "-c", "user.name=A", "commit", "-q", "-m", "b"]).unwrap();
        let root = tempfile::tempdir().unwrap();
        let (w, dir) = make(&r.path().join("app"), root.path(), "s1", None).unwrap().unwrap();
        assert_eq!(w.from.as_deref(), Some("feature/x"));
        assert_eq!(w.base, git(r.path(), &["rev-parse", "feature/x"]).unwrap());
        assert!(dir.join("b.txt").is_file());
        assert!(w.note().contains("made from feature/x"));
        // Its commits count against feature/x, not main.
        assert!(w.unsaved().unwrap().is_empty());
        // The checkout stays on feature/x.
        assert_eq!(git(r.path(), &["symbolic-ref", "--short", "HEAD"]).unwrap(), "feature/x");
    }

    #[test]
    fn a_scoped_worktree_checks_out_only_the_project_folder() {
        let r = repo();
        std::fs::create_dir_all(r.path().join("lib")).unwrap();
        std::fs::write(r.path().join("lib/l.txt"), "l").unwrap();
        std::fs::write(r.path().join("README"), "r").unwrap();
        git(r.path(), &["add", "."]).unwrap();
        git(r.path(), &["-c", "user.email=a@b.c", "-c", "user.name=A", "commit", "-q", "-m", "lib"]).unwrap();
        let root = tempfile::tempdir().unwrap();

        // Full by default.
        let (full, _) = make(&r.path().join("app"), root.path(), "s1", None).unwrap().unwrap();
        assert_eq!(full.scope, None);
        assert!(full.checkout.join("lib/l.txt").is_file());

        let (w, dir) = make_scoped(&r.path().join("app"), root.path(), "s2", "leeway/s2", None, true).unwrap().unwrap();
        assert_eq!(w.scope.as_deref(), Some(Path::new("app")));
        assert_eq!(dir, w.checkout.join("app"));
        assert!(dir.join("a.txt").is_file() && w.checkout.join("README").is_file());
        assert!(!w.checkout.join("lib").exists());
        assert!(git(&w.checkout, &["status", "--porcelain"]).unwrap().is_empty());
        assert!(w.note().contains("Only app"));
        // The repository's own checkout stays whole.
        assert!(r.path().join("lib/l.txt").is_file());

        // Made again the same way.
        git(&w.repo, &["worktree", "remove", &w.checkout.display().to_string()]).unwrap();
        w.restore().unwrap();
        assert!(dir.join("a.txt").is_file() && !w.checkout.join("lib").exists());

        // At the repository's top there is nothing to scope to: the whole repository.
        let (top, _) = make_scoped(r.path(), root.path(), "s3", "leeway/s3", None, true).unwrap().unwrap();
        assert_eq!(top.scope, None);
        assert!(top.checkout.join("lib/l.txt").is_file());
    }

    #[test]
    fn what_a_worktree_would_lose_and_bringing_it_back() {
        let r = repo();
        let root = tempfile::tempdir().unwrap();
        let (w, dir) = make(r.path(), root.path(), "s1", None).unwrap().unwrap();
        assert!(w.made_by("s1") && !w.made_by("s2"));
        assert!(w.unsaved().unwrap().is_empty());
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        assert_eq!(w.unsaved().unwrap(), Unsaved { changes: 1, commits: 0 });
        git(&dir, &["add", "."]).unwrap();
        git(&dir, &["-c", "user.email=a@b.c", "-c", "user.name=A", "commit", "-q", "-m", "b"]).unwrap();
        assert_eq!(w.unsaved().unwrap(), Unsaved { changes: 0, commits: 1 });
        // Merged into main: nothing to lose.
        git(&w.repo, &["merge", "-q", "--ff-only", &w.branch]).unwrap();
        assert!(w.unsaved().unwrap().is_empty());

        // Taken away, then made again on its branch.
        git(&w.repo, &["worktree", "remove", &w.checkout.display().to_string()]).unwrap();
        w.restore().unwrap();
        assert!(dir.join("b.txt").is_file());
        // With its branch gone too, on a new one from the checkout.
        discard(&w).unwrap();
        assert!(!w.checkout.exists());
        w.restore().unwrap();
        assert!(dir.join("b.txt").is_file());
        discard(&w).unwrap();
        discard(&w).unwrap();
    }

    #[test]
    fn a_named_worktree_and_the_move_it_asks_for() {
        let r = repo();
        let root = tempfile::tempdir().unwrap();
        let (w, dir) = make_on(&r.path().join("app"), root.path(), "s9", "fix/login", Some("main")).unwrap().unwrap();
        assert_eq!(w.branch, "fix/login");
        assert!(w.checkout.ends_with("fix-login") && w.made_by("s9") && !w.made_by("s1"));
        let session = tempfile::tempdir().unwrap();
        assert!(take_move(session.path()).is_none());
        ask_move(session.path(), &w, &dir).unwrap();
        assert_eq!(take_move(session.path()), Some(Move { worktree: w, workdir: dir }));
        assert!(take_move(session.path()).is_none());
    }

    #[test]
    fn a_folder_outside_git_or_without_commits_is_used_in_place() {
        let plain = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        assert!(make(plain.path(), root.path(), "s1", None).unwrap().is_none());
        assert!(Command::new("git").arg("-C").arg(plain.path()).args(["init", "-q"]).status().unwrap().success());
        assert!(make(plain.path(), root.path(), "s1", None).unwrap().is_none());
    }

    #[test]
    fn the_setting_names_the_folder() {
        assert_eq!(root_of(None), crate::config::home().join("worktrees"));
        assert_eq!(root_of(Some("  ")), crate::config::home().join("worktrees"));
        assert!(root_of(Some("~/wt")).is_absolute());
        assert_eq!(root_of(Some("/srv/wt")), PathBuf::from("/srv/wt"));
    }
}
