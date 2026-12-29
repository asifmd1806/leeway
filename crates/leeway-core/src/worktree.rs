//! Worktrees: independent checkouts for code-changing project sessions and tasks.
//!
//! Many chats can run at once in one project. A session works in the project's folder until it makes a git worktree
//! (`git worktree add`) with the Dev workbench's `git_create_worktree`: a second checkout of the same repository, on
//! a branch of its own, sharing its history, objects and remotes. The session then works there for the rest of the
//! chat ([`ask_move`], which the agent takes in before its next model call), so two chats never write over each
//! other, and each one's changes show apart. The default base is fetched from the remote default branch.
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
    /// The branch or commit it was made from, usually the remote default branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The session that made it (an independent child must make its own before editing).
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
        leeway_prompts::render(
            "session/worktree.md",
            leeway_prompts::context! {
                checkout => self.checkout.display().to_string(),
                branch => &self.branch,
                from,
                scope => self.scope.as_ref().map(|s| s.display().to_string()),
                repo => self.repo.display().to_string(),
            },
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
    let out = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_TERMINAL_PROMPT", "0").output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("git {}: {}", args.join(" "), err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Pick a remote for independent work. Prefer origin; an ambiguous set is never resolved by guessing.
fn default_remote(dir: &Path) -> anyhow::Result<Option<String>> {
    let remotes = git(dir, &["remote"])?;
    let names: Vec<&str> = remotes.lines().collect();
    match names.as_slice() {
        [] => Ok(None),
        [only] => Ok(Some((*only).into())),
        _ if names.contains(&"origin") => Ok(Some("origin".into())),
        _ => anyhow::bail!("several remotes and no origin; choose an explicit branch or commit to start from"),
    }
}

/// Resolve the independent task's default base against the remote's actual HEAD, not a cached origin/HEAD
/// or the user's checked-out branch. Fetch only that branch into its tracking ref, never a local branch.
/// With no remote a local repository can still be used. A configured but unreachable or ambiguous remote
/// is an error, not a reason to silently use HEAD.
fn default_base(dir: &Path) -> anyhow::Result<(String, Option<String>)> {
    let Some(remote) = default_remote(dir)? else {
        let reference = git(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).ok().filter(|b| !b.is_empty());
        return Ok(("HEAD".into(), reference));
    };
    let fail = |e: anyhow::Error| {
        anyhow::anyhow!(
            "could not refresh {remote}'s default branch: {e:#}. Retry when the remote is available, or choose an explicit branch/commit (which may be stale)"
        )
    };
    let head = git(dir, &["ls-remote", "--symref", "--", &remote, "HEAD"]).map_err(&fail)?;
    if head.is_empty() && git(dir, &["ls-remote", "--refs", "--", &remote]).map_err(&fail)?.is_empty() {
        anyhow::bail!("remote {remote} is empty; initialize and push its first branch before making independent remote-based worktrees, or choose an explicit existing local base");
    }
    let branch = head
        .lines()
        .find_map(|line| {
            let (reference, name) = line.strip_prefix("ref: ")?.split_once('\t')?;
            (name == "HEAD").then_some(reference.strip_prefix("refs/heads/")?)
        })
        .ok_or_else(|| {
            anyhow::anyhow!("remote {remote} does not advertise a default branch; choose an explicit branch or commit")
        })?;
    let reference = format!("refs/remotes/{remote}/{branch}");
    git(dir, &["check-ref-format", &reference])?;
    let spec = format!("+refs/heads/{branch}:{reference}");
    let args = ["fetch", "--no-tags", "--no-recurse-submodules", "--no-write-fetch-head", "--", &remote, &spec];
    // Concurrent tasks can race on the same tracking ref. Retry only a ref lock failure; never use stale data
    // after a failed fetch. That retry still fetches the advertised default branch.
    if let Err(e) = git(dir, &args) {
        if !e.to_string().contains("cannot lock ref") {
            return Err(fail(e));
        }
        git(dir, &args).map_err(fail)?;
    }
    Ok((reference.clone(), Some(reference)))
}

/// Make session `id` a worktree of the repository `dir` is in, under `root`, on the branch `leeway/<id>` from `from`
/// (a branch or commit; None: fetched remote default, or HEAD if there is no remote). See [`make_on`].
pub fn make(dir: &Path, root: &Path, id: &str, from: Option<&str>) -> anyhow::Result<Option<(Worktree, PathBuf)>> {
    make_on(dir, root, id, &format!("{BRANCH_PREFIX}{id}"), from)
}

/// Make session `owner` a worktree of the repository `dir` is in, on the new branch `branch`, in
/// `root/<repository>/<branch, with - for />`, from `from` (a branch or commit; None: fetched remote default, or HEAD if there is no remote).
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
    let (start, branch_from) = match from {
        Some(b) => (b.to_string(), Some(b.to_string())),
        None => default_base(dir)?,
    };
    let base = match git(dir, &["rev-parse", "--verify", "--quiet", "--end-of-options", &format!("{start}^{{commit}}")])
    {
        Ok(base) => base,
        Err(_) if from.is_none() && start == "HEAD" => return Ok(None),
        Err(e) => anyhow::bail!("cannot resolve the chosen worktree base {start}: {e:#}"),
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
    let valid = workdir.is_dir()
        && workdir
            .canonicalize()
            .ok()
            .zip(w.checkout.canonicalize().ok())
            .is_some_and(|(dir, checkout)| dir.starts_with(checkout));
    if !valid {
        // add() succeeded and neither the caller nor the model has received this checkout, so only our
        // new unused branch/worktree is removed. Never record a move into a nonexistent project folder.
        let cleanup = discard(&w).err().map(|e| format!("; cleanup failed: {e:#}")).unwrap_or_default();
        anyhow::bail!(
            "the project folder {} does not exist inside worktree base {}; choose a branch or commit containing the project folder, or use the repository root{cleanup}",
            workdir.display(), w.base
        );
    }
    Ok(Some((w, workdir)))
}

/// The tracked worktree policy for the current model request. All wording and branching live in the
/// template; Rust provides the facts, without inferring the person's intent from shell commands.
pub fn policy_note(
    git_repository: bool,
    tool_available: bool,
    independent_session: bool,
    current: Option<&Worktree>,
    session_id: &str,
    parent_id: Option<&str>,
) -> String {
    let owns_worktree = current.is_some_and(|w| w.made_by(session_id));
    let parent_owns_worktree = parent_id.is_some_and(|id| current.is_some_and(|w| w.made_by(id)));
    leeway_prompts::render(
        "session/worktree-policy.md",
        leeway_prompts::context! {
            git_repository,
            tool_available,
            independent_session,
            helper => parent_id.is_some(),
            has_worktree => current.is_some(),
            owns_worktree,
            parent_owns_worktree,
            branch => current.map(|w| w.branch.as_str()),
            checkout => current.map(|w| w.checkout.display().to_string()),
            tool => CREATE_TOOL,
        },
    )
}

/// Shared tool used by Dev and new project/bot sessions, even without Dev installed.
pub const CREATE_TOOL: &str = "git_create_worktree";

pub struct CreateWorktree;

impl crate::tool::Tool for CreateWorktree {
    fn spec(&self) -> crate::tool::ToolSpec {
        crate::tool::ToolSpec {
            name: CREATE_TOOL.into(),
            description: leeway_prompts::render("workbenches/dev/tools/git_create_worktree.md", ()),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "branch": {"type": "string", "description": "Optional new branch name; leave out for this session's unique leeway/<id> branch."},
                    "from": {"type": "string", "description": "Explicit branch or commit requested by the person. Leave out to fetch the remote default branch."},
                    "scoped": {"type": "boolean", "description": "Check out only the project folder in a large monorepo."}
                },
                "additionalProperties": false
            }),
        }
    }

    fn call(&self, args: &serde_json::Value, ctx: &crate::tool::ToolContext<'_>) -> Result<String, String> {
        let text =
            |key: &str| args.get(key).and_then(serde_json::Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let owner = ctx.session_dir.file_name().and_then(|n| n.to_str()).ok_or("cannot identify this session")?;
        if let Some(w) = ctx.config.worktree.as_ref().filter(|w| w.made_by(owner)) {
            return Err(format!(
                "{CREATE_TOOL}: this session already works in its worktree {} on branch {}",
                w.checkout.display(),
                w.branch
            ));
        }
        if move_path(ctx.session_dir).is_file() {
            return Err(format!("{CREATE_TOOL}: a worktree is already pending; wait for the next model step"));
        }
        let branch = text("branch").map(str::to_string).unwrap_or_else(|| format!("{BRANCH_PREFIX}{owner}"));
        let from = text("from");
        let root = root_of(ctx.config.worktrees_folder.as_deref());
        let scoped = args.get("scoped").and_then(serde_json::Value::as_bool).unwrap_or(false);
        let (w, workdir) = make_scoped(ctx.workdir, &root, owner, &branch, from, scoped)
            .map_err(|e| format!("{CREATE_TOOL}: {e:#}"))?
            .ok_or_else(|| format!("{CREATE_TOOL}: the working folder isn't in a git repository with a commit"))?;
        if let Err(e) = ask_move(ctx.session_dir, &w, &workdir) {
            let _ = discard(&w);
            return Err(format!("{CREATE_TOOL}: could not move the session: {e:#}"));
        }
        let source = w.from.as_deref().unwrap_or("HEAD");
        let origin = if from.is_some() {
            "explicit base"
        } else if source.starts_with("refs/remotes/") {
            "freshly fetched remote default"
        } else {
            "local checkout (no remote configured)"
        };
        Ok(format!(
            "Made a worktree on branch {} in {} from {source} at {} ({origin}). This session now moves into the recorded checkout; the project's own checkout, {}, is unchanged. Inspect the new checkout before editing.",
            w.branch, workdir.display(), &w.base[..w.base.len().min(7)], w.repo.display(),
        ))
    }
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
        let into = self.from.as_deref().unwrap_or(&self.base);
        let commits = match git(&self.repo, &["rev-list", "--count", &format!("{into}..{}", self.branch)]) {
            Ok(n) => n.parse().unwrap_or(0),
            Err(_) if git(&self.repo, &["rev-parse", "--verify", "--quiet", &self.branch]).is_err() => 0,
            Err(e) => return Err(e),
        };
        Ok(Unsaved { changes, commits })
    }

    /// Make the worktree again where it was, after it was taken away: on its branch, or, when that is gone too, on a
    /// new one of the same name from the recorded base branch or commit. Nothing when it is there.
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
            let from = self.from.as_deref().unwrap_or(&self.base);
            let start = if git(
                &self.repo,
                &["rev-parse", "--verify", "--quiet", "--end-of-options", &format!("{from}^{{commit}}")],
            )
            .is_ok()
            {
                from
            } else {
                &self.base
            };
            self.add(&self.repo, &["-b", &self.branch, &place, start])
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
    fn independent_worktrees_fetch_the_actual_remote_default_and_leave_local_work_alone() {
        let upstream = repo();
        git(upstream.path(), &["branch", "-m", "trunk"]).unwrap();
        let storage = tempfile::tempdir().unwrap();
        let bare = storage.path().join("remote.git");
        git(upstream.path(), &["clone", "--quiet", "--bare", ".", bare.to_str().unwrap()]).unwrap();
        let local = storage.path().join("local");
        git(storage.path(), &["clone", "--quiet", bare.to_str().unwrap(), local.to_str().unwrap()]).unwrap();
        git(&local, &["config", "user.email", "a@b.c"]).unwrap();
        git(&local, &["config", "user.name", "A"]).unwrap();
        git(&local, &["checkout", "-qb", "personal"]).unwrap();
        std::fs::write(local.join("local.txt"), "local branch").unwrap();
        git(&local, &["add", "."]).unwrap();
        git(&local, &["commit", "-qm", "local only"]).unwrap();
        let personal = git(&local, &["rev-parse", "HEAD"]).unwrap();
        std::fs::write(local.join("app/a.txt"), "uncommitted").unwrap();
        // The cached remote default and local tracking branch are deliberately stale.
        git(&local, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/obsolete"]).unwrap();
        std::fs::write(upstream.path().join("remote.txt"), "new remote").unwrap();
        git(upstream.path(), &["add", "."]).unwrap();
        git(upstream.path(), &["commit", "-qm", "new default"]).unwrap();
        git(upstream.path(), &["push", "--quiet", bare.to_str().unwrap(), "trunk"]).unwrap();
        let tip = git(upstream.path(), &["rev-parse", "HEAD"]).unwrap();
        assert_ne!(git(&local, &["rev-parse", "refs/remotes/origin/trunk"]).unwrap(), tip);

        let root = tempfile::tempdir().unwrap();
        let (one, two) = std::thread::scope(|scope| {
            let a = scope.spawn(|| make(&local.join("app"), root.path(), "task-one", None).unwrap().unwrap());
            let b = scope.spawn(|| make(&local.join("app"), root.path(), "task-two", None).unwrap().unwrap());
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_ne!(one.0.checkout, two.0.checkout);
        for (w, dir) in [&one, &two] {
            assert_eq!(w.base, tip);
            assert_eq!(w.from.as_deref(), Some("refs/remotes/origin/trunk"));
            assert!(w.checkout.join("remote.txt").is_file());
            assert!(!w.checkout.join("local.txt").exists());
            assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a");
        }
        std::fs::write(one.1.join("a.txt"), "first task").unwrap();
        assert_eq!(std::fs::read_to_string(two.1.join("a.txt")).unwrap(), "a");
        // An independent task started from the first task's checkout still starts at the remote default,
        // rather than sharing the parent's files or branching from its incidental local work.
        let (nested, nested_dir) = make(&one.1, root.path(), "nested", None).unwrap().unwrap();
        assert_eq!(nested.repo, one.0.repo);
        assert_eq!(nested.base, tip);
        assert_eq!(std::fs::read_to_string(nested_dir.join("a.txt")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(one.1.join("a.txt")).unwrap(), "first task");
        assert_eq!(std::fs::read_to_string(local.join("app/a.txt")).unwrap(), "uncommitted");
        assert_eq!(git(&local, &["rev-parse", "HEAD"]).unwrap(), personal);
        assert_eq!(git(&local, &["symbolic-ref", "--short", "HEAD"]).unwrap(), "personal");

        // A local feature-only project folder cannot be used as a working directory on the remote base;
        // fail recoverably and leave neither a broken checkout nor a new branch.
        let only = local.join("feature-only");
        std::fs::create_dir_all(&only).unwrap();
        std::fs::write(only.join("a.txt"), "local project").unwrap();
        git(&local, &["add", "feature-only"]).unwrap();
        git(&local, &["commit", "-qm", "feature project"]).unwrap();
        let err = make(&only, root.path(), "missing-project", None).unwrap_err().to_string();
        assert!(err.contains("does not exist inside worktree base"), "{err}");
        assert!(git(&local, &["rev-parse", "--verify", "--quiet", "leeway/missing-project"]).is_err());
        assert!(!root.path().join("local/leeway-missing-project").exists());

        // A specifically requested base is honored without reaching the remote, even offline.
        let missing = storage.path().join("missing.git");
        git(&local, &["remote", "set-url", "origin", missing.to_str().unwrap()]).unwrap();
        let err = make(&local, root.path(), "offline", None).unwrap_err().to_string();
        assert!(err.contains("could not refresh origin's default branch"), "{err}");
        assert!(git(&local, &["rev-parse", "--verify", "--quiet", "leeway/offline"]).is_err());
        let (explicit, _) = make(&local, root.path(), "explicit", Some(&personal)).unwrap().unwrap();
        assert_eq!(explicit.base, personal);
        assert!(explicit.checkout.join("local.txt").is_file());
        assert!(!explicit.checkout.join("remote.txt").exists());
    }

    #[test]
    fn an_empty_remote_can_be_bootstrapped_before_worktree_isolation() {
        let root = tempfile::tempdir().unwrap();
        let bare = root.path().join("empty.git");
        git(root.path(), &["init", "--bare", "-q", "-b", "main", bare.to_str().unwrap()]).unwrap();
        let local = root.path().join("local");
        git(root.path(), &["clone", "--quiet", bare.to_str().unwrap(), local.to_str().unwrap()]).unwrap();
        let worktrees = root.path().join("worktrees");
        let err = make(&local, &worktrees, "first-task", None).unwrap_err().to_string();
        assert!(err.contains("remote origin is empty"), "{err}");
        std::fs::write(local.join("a.txt"), "first").unwrap();
        git(&local, &["add", "."]).unwrap();
        git(&local, &["-c", "user.email=a@b.c", "-c", "user.name=A", "commit", "-qm", "first"]).unwrap();
        // An unpushed local commit does not silently become a remote default. Initialize the remote first.
        let err = make(&local, &worktrees, "unpublished", None).unwrap_err().to_string();
        assert!(err.contains("remote origin is empty"), "{err}");
        git(&local, &["push", "--quiet", "-u", "origin", "HEAD:refs/heads/main"]).unwrap();
        let (w, dir) = make(&local, &worktrees, "next-task", None).unwrap().unwrap();
        assert_eq!(w.from.as_deref(), Some("refs/remotes/origin/main"));
        assert!(dir.join("a.txt").is_file());
    }

    #[test]
    fn worktree_policy_is_rendered_from_current_session_context() {
        let r = repo();
        let root = tempfile::tempdir().unwrap();
        let (w, _) = make(r.path(), root.path(), "owner", None).unwrap().unwrap();
        let initial = policy_note(true, true, true, None, "task", None);
        assert!(initial.contains("Before independent code-changing work"), "{initial}");
        assert!(
            initial.contains("git_create_worktree")
                && initial.contains("never create or switch to a worktree with bash")
        );
        assert!(initial.contains("Read-only inspection and test-only tasks may stay"));
        let owned = policy_note(true, true, true, Some(&w), "owner", None);
        assert!(owned.contains("Continue in that checkout for follow-ups"), "{owned}");
        assert!(!owned.contains("Before independent code-changing work"));
        assert!(owned.contains(&w.branch));
        let inherited = policy_note(true, true, true, Some(&w), "task", None);
        assert!(inherited.contains("belongs to another session"), "{inherited}");
        assert!(inherited.contains("Before independent code-changing work"));
        let helper = policy_note(true, true, true, Some(&w), "helper", Some("owner"));
        assert!(helper.contains("parent's tracked worktree"), "{helper}");
        assert!(!helper.contains("Before independent code-changing work"));
        assert!(policy_note(false, true, true, None, "task", None).trim().is_empty());
        assert!(policy_note(true, false, true, None, "task", None).trim().is_empty());
        assert!(policy_note(true, true, false, None, "old-chat", None).trim().is_empty());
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
