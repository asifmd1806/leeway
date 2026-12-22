//! Reading a git repository for review: its branches, the files that differ between two sides, and one file's diff
//! as numbered lines. The Dev workbench's review panel is built on this (through `leeway-app`'s `review` command).
//!
//! Every git command runs through a [`Host`], the computer the folder is on, so the same code reads a repository on
//! this computer ([`Local`]) or on another one over SSH ([`Ssh`]). Reading never writes to the repository: git is run
//! with `GIT_OPTIONAL_LOCKS=0`, so even `git status` leaves the index alone while the agent works. What changes the
//! repository (staging, committing, pushing) is in [`work`].
//!
//! The two sides of a comparison are a `base` (a branch, tag or commit) and a `target`: another revision, the
//! working tree ([`WORKTREE`]: committed, staged, unstaged and untracked changes) or the index ([`INDEX`]: staged
//! changes only). By default the base is first moved to the merge base of the two, so a branch shows only its own
//! changes, as a pull request does.
//!
//! A diff line carries its line number on each side ([`Line::old`] and [`Line::new`]). With the file's path, a side
//! and a number, that is the anchor a comment on the diff can hang on: `(path, "old", 12)` is line 12 of the base's
//! copy, `(path, "new", 14)` line 14 of the target's. [`Compared`] carries the commits both sides resolved to, so
//! an anchor can be kept with the exact pair of revisions it was made on.

use serde::Serialize;
use std::process::{Command, Output, Stdio};

pub mod ai_input;
pub mod branches;
pub mod commit_hooks;
pub mod history;
pub mod lines;
pub mod stash;
pub mod undo;
pub mod work;

pub use branches::{Pull, Underway};
pub use lines::LineStates;
pub use work::{Committed, Entry, Staged, Status};

/// The working tree as a side: committed, staged, unstaged and untracked changes.
pub const WORKTREE: &str = ":worktree";
/// The index as a side: staged changes only.
pub const INDEX: &str = ":index";
/// As a base: nothing, so a repository's first commit can be compared against it and shows every file as added.
pub const EMPTY: &str = ":empty";
/// Git's empty tree, the object [`EMPTY`] stands for.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// The most commits [`Repo::log`] returns at once.
pub const MAX_LOG: usize = 200;

/// Most files a comparison lists.
pub const MAX_FILES: usize = 3000;
/// Most untracked files whose lines are counted (each takes a git call).
const MAX_COUNTED_UNTRACKED: usize = 200;
/// Most diff lines one file's view holds; the rest is cut and the view says so.
pub const MAX_LINES: usize = 20_000;
/// Most bytes of diff text read for one file.
const MAX_DIFF_BYTES: usize = 4 << 20;

/// The computer a folder is on. Runs one program with arguments in a folder there and returns what it printed.
///
/// The terminal and any other feature that runs commands where a project lives can share this: `run` is all a
/// remote backend has to provide.
pub trait Host: Send + Sync {
    fn run(&self, dir: &str, program: &str, args: &[&str]) -> anyhow::Result<Output>;
    /// The same, with `input` on the program's standard input (a patch for `git apply`).
    fn run_input(&self, dir: &str, program: &str, args: &[&str], input: &[u8]) -> anyhow::Result<Output>;
    /// How the host reads to a person, such as `this computer` or `me@build-box`.
    fn label(&self) -> String;
}

/// This computer.
pub struct Local;

impl Host for Local {
    fn run(&self, dir: &str, program: &str, args: &[&str]) -> anyhow::Result<Output> {
        let mut c = Command::new(program);
        c.args(args).current_dir(dir).stdin(Stdio::null());
        quiet_git(&mut c);
        c.output().map_err(|e| anyhow::anyhow!("could not run {program}: {e}"))
    }

    fn run_input(&self, dir: &str, program: &str, args: &[&str], input: &[u8]) -> anyhow::Result<Output> {
        let mut c = Command::new(program);
        c.args(args).current_dir(dir);
        quiet_git(&mut c);
        with_input(c, input).map_err(|e| anyhow::anyhow!("could not run {program}: {e}"))
    }

    fn label(&self) -> String {
        "this computer".into()
    }
}

/// Another computer, reached with the system's `ssh` (`host` as `ssh` takes it: a name from `~/.ssh/config` or
/// `user@host`). Keys and agent come from the person's SSH setup; `BatchMode` makes a missing key an error instead
/// of a password prompt nobody can answer.
pub struct Ssh {
    pub host: String,
}

impl Ssh {
    /// The `ssh` command line that runs `program args` in `dir` on the host.
    pub fn command_line(&self, dir: &str, program: &str, args: &[&str]) -> anyhow::Result<Vec<String>> {
        if self.host.is_empty() || self.host.starts_with('-') || self.host.chars().any(char::is_whitespace) {
            anyhow::bail!("{:?} is not an SSH host", self.host);
        }
        let mut remote = format!(
            "cd {} && GIT_OPTIONAL_LOCKS=0 GIT_TERMINAL_PROMPT=0 LC_ALL=C exec {}",
            sh_quote(dir),
            sh_quote(program)
        );
        for a in args {
            remote.push(' ');
            remote.push_str(&sh_quote(a));
        }
        // Leeway's ssh options (Settings > SSH hosts), then the host and the command.
        let mut line = leeway_host::ssh::options(&self.host, false).args;
        line.extend([self.host.clone(), "--".into(), remote]);
        Ok(line)
    }
}

impl Host for Ssh {
    fn run(&self, dir: &str, program: &str, args: &[&str]) -> anyhow::Result<Output> {
        let line = self.command_line(dir, program, args)?;
        let mut cmd = Command::new("ssh");
        for (k, v) in leeway_host::ssh::options(&self.host, false).env {
            cmd.env(k, v);
        }
        cmd.args(&line).stdin(Stdio::null()).output().map_err(|e| anyhow::anyhow!("could not run ssh: {e}"))
    }

    fn run_input(&self, dir: &str, program: &str, args: &[&str], input: &[u8]) -> anyhow::Result<Output> {
        let line = self.command_line(dir, program, args)?;
        let mut cmd = Command::new("ssh");
        for (k, v) in leeway_host::ssh::options(&self.host, false).env {
            cmd.env(k, v);
        }
        cmd.args(&line);
        with_input(cmd, input).map_err(|e| anyhow::anyhow!("could not run ssh: {e}"))
    }

    fn label(&self) -> String {
        self.host.clone()
    }
}

/// The host a project folder is on, and the path to use there.
pub fn host_for(folder: &crate::project::Folder) -> (Box<dyn Host>, String) {
    use crate::project::Folder;
    match folder {
        Folder::Local { path } => (Box::new(Local), path.display().to_string()),
        Folder::Ssh { host, path } => (Box::new(Ssh { host: host.clone() }), path.clone()),
    }
}

/// Run `c` with `input` written to its standard input (from another thread, so a full output pipe can't stall it).
fn with_input(mut c: Command, input: &[u8]) -> std::io::Result<Output> {
    use std::io::Write;
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("no standard input"))?;
    let data = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&data));
    let out = child.wait_with_output()?;
    // A program that stops reading early (and fails, saying why) is not a write error worth reporting.
    let _ = writer.join();
    Ok(out)
}

fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@,+%".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// Git that never waits for a password, never takes the index lock and prints in plain English.
fn quiet_git(c: &mut Command) {
    c.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
}

/// A repository on a host.
pub struct Repo<'a> {
    host: &'a dyn Host,
    dir: String,
}

/// A branch, local or remote-tracking.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Branch {
    /// The short name to pass back as a side: `main`, `origin/main`.
    pub name: String,
    pub remote: bool,
    pub commit: String,
    /// Seconds since 1970 of its last commit.
    pub date: i64,
    pub subject: String,
}

/// What the review panel needs to set up a comparison.
#[derive(Clone, Debug, Serialize)]
pub struct Refs {
    /// The repository's top folder.
    pub root: String,
    pub host: String,
    /// The branch checked out, or None when HEAD is detached.
    pub current: Option<String>,
    /// HEAD's commit, or None in a repository with no commits.
    pub head: Option<String>,
    /// Newest first, local before remote.
    pub branches: Vec<Branch>,
    /// The base to suggest: the remote's default branch, else main, master, trunk or develop, else the current one.
    pub default_base: Option<String>,
    /// Files with staged, unstaged or untracked changes.
    pub changed: usize,
}

/// A commit in a branch's history.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Commit {
    pub commit: String,
    pub short: String,
    /// Its parents' commits: none for the first commit, two or more for a merge.
    pub parents: Vec<String>,
    pub author: String,
    /// Seconds since 1970, when it was committed.
    pub date: i64,
    pub subject: String,
}

/// One side of a comparison as resolved.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Side {
    /// What was asked for: a revision, [`WORKTREE`] or [`INDEX`].
    #[serde(rename = "ref")]
    pub reference: String,
    /// The commit it resolved to; None for the working tree and the index.
    pub commit: Option<String>,
}

/// A file that differs between the two sides.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FileChange {
    pub path: String,
    /// Its path on the base side, when it was renamed or copied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// `added`, `modified`, `deleted`, `renamed`, `copied`, `type` (file kind changed) or `untracked`.
    pub status: String,
    /// None for a binary file, or an untracked one that was not counted.
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub binary: bool,
}

/// The files that differ between two sides.
#[derive(Clone, Debug, Serialize)]
pub struct Compared {
    pub root: String,
    pub base: Side,
    pub target: Side,
    /// The commit the base was moved to, when the comparison starts from the merge base.
    pub merge_base: Option<String>,
    pub files: Vec<FileChange>,
    pub additions: u64,
    pub deletions: u64,
    /// More files differ than [`MAX_FILES`]; the list holds the first ones.
    pub truncated: bool,
    /// Something the person should know, such as "these branches share no history".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One line of a diff, with its number on each side. A removed line has only `old`, an added one only `new`.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Line {
    /// `context`, `add` or `del`.
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<u32>,
    pub text: String,
    /// The line has no newline at its end (git's `\ No newline at end of file`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_newline: bool,
}

/// A run of changed lines with the context around them.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// What git printed after the `@@` line's numbers: usually the enclosing function.
    pub section: String,
    pub lines: Vec<Line>,
}

/// One file's diff.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FileDiff {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    /// The diff had more than [`MAX_LINES`] lines; `hunks` holds the first ones.
    pub truncated: bool,
}

impl<'a> Repo<'a> {
    pub fn new(host: &'a dyn Host, dir: impl Into<String>) -> Repo<'a> {
        Repo { host, dir: dir.into() }
    }

    fn git_out(&self, args: &[&str]) -> anyhow::Result<Output> {
        self.host.run(&self.dir, "git", args)
    }

    /// Run git and return stdout; a non-zero exit is an error with git's own message.
    fn git(&self, args: &[&str]) -> anyhow::Result<String> {
        let out = self.git_out(args)?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
            anyhow::bail!(
                "git {} failed: {}",
                args.first().unwrap_or(&""),
                if why.is_empty() { format!("exit {}", out.status) } else { why }
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Run git and return stdout when it succeeds, None otherwise (for questions whose answer may be "no").
    fn git_opt(&self, args: &[&str]) -> Option<String> {
        let out = self.git_out(args).ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    }

    /// The repository's top folder, or an error that says the folder isn't in one.
    pub fn root(&self) -> anyhow::Result<String> {
        match self.git_opt(&["rev-parse", "--show-toplevel"]) {
            Some(r) => Ok(r),
            None => anyhow::bail!("{} is not in a git repository", self.dir),
        }
    }

    /// Branches, the current one, and a base to suggest.
    pub fn refs(&self) -> anyhow::Result<Refs> {
        let root = self.root()?;
        let current = self.git_opt(&["symbolic-ref", "--quiet", "--short", "HEAD"]);
        let head = self.git_opt(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]);
        let list = self.git(&[
            "for-each-ref",
            "--format=%(refname)%00%(refname:short)%00%(objectname)%00%(committerdate:unix)%00%(subject)",
            "refs/heads",
            "refs/remotes",
        ])?;
        let mut branches: Vec<Branch> = list
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(5, '\0').collect();
                let [full, short, commit, date, subject] = f[..] else { return None };
                // origin/HEAD is a pointer to another branch, not a branch.
                if full.starts_with("refs/remotes/") && full.ends_with("/HEAD") {
                    return None;
                }
                Some(Branch {
                    name: short.to_string(),
                    remote: full.starts_with("refs/remotes/"),
                    commit: commit.to_string(),
                    date: date.parse().unwrap_or(0),
                    subject: subject.to_string(),
                })
            })
            .collect();
        branches.sort_by(|a, b| a.remote.cmp(&b.remote).then(b.date.cmp(&a.date)).then(a.name.cmp(&b.name)));
        let has = |n: &str| branches.iter().any(|b| b.name == n);
        let default_base = self
            .git_opt(&["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"])
            .filter(|b| has(b))
            .or_else(|| {
                ["main", "master", "trunk", "develop", "origin/main", "origin/master"]
                    .iter()
                    .find(|n| has(n))
                    .map(|s| s.to_string())
            })
            .or_else(|| current.clone());
        let status = self.git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"]).unwrap_or_default();
        let changed = porcelain_paths(&status);
        Ok(Refs { root, host: self.host.label(), current, head, branches, default_base, changed })
    }

    /// The commit a revision names, or an error. Refuses anything git could read as an option.
    pub fn commit_of(&self, rev: &str) -> anyhow::Result<String> {
        let rev = check_rev(rev)?;
        let spec = format!("{rev}^{{commit}}");
        match self.git_opt(&["rev-parse", "--verify", "--quiet", "--end-of-options", &spec]) {
            Some(c) => Ok(c),
            None => anyhow::bail!("{rev} is not a branch, tag or commit in this repository"),
        }
    }

    /// A branch's history (or any revision's), newest first: `limit` commits (at most [`MAX_LOG`]) after skipping
    /// `skip`, so a long history can be read a page at a time. Empty in a repository with no commits yet.
    pub fn log(&self, rev: &str, skip: usize, limit: usize) -> anyhow::Result<Vec<Commit>> {
        let commit = self.commit_of(rev)?;
        let n = format!("--max-count={}", limit.clamp(1, MAX_LOG));
        let skip = format!("--skip={skip}");
        let out =
            self.git(&["log", "--format=%H%x00%h%x00%P%x00%an%x00%ct%x00%s", &n, &skip, "--end-of-options", &commit])?;
        Ok(out
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(6, '\0').collect();
                let [commit, short, parents, author, date, subject] = f[..] else { return None };
                Some(Commit {
                    commit: commit.to_string(),
                    short: short.to_string(),
                    parents: parents.split_whitespace().map(str::to_string).collect(),
                    author: author.to_string(),
                    date: date.parse().unwrap_or(0),
                    subject: subject.to_string(),
                })
            })
            .collect())
    }

    /// Resolve both sides, and the merge base when asked. Returns the base commit the diff starts from.
    #[allow(clippy::type_complexity)]
    fn sides(
        &self,
        base: &str,
        target: &str,
        merge_base: bool,
    ) -> anyhow::Result<(Side, Side, Option<String>, String, Option<String>)> {
        let base_commit = if base == EMPTY { EMPTY_TREE.to_string() } else { self.commit_of(base)? };
        let target_commit = match target {
            WORKTREE | INDEX => None,
            t => Some(self.commit_of(t)?),
        };
        let mut from = base_commit.clone();
        let mut mb = None;
        let mut note = None;
        if merge_base {
            let other = match &target_commit {
                Some(c) => c.clone(),
                None => self.git_opt(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).unwrap_or_default(),
            };
            if !other.is_empty() {
                match self.git_opt(&["merge-base", &base_commit, &other]) {
                    Some(m) => {
                        from = m.clone();
                        mb = Some(m);
                    }
                    None => {
                        note = Some("These sides share no history, so the diff is against the base itself.".to_string())
                    }
                }
            }
        }
        Ok((
            Side { reference: base.to_string(), commit: Some(base_commit) },
            Side { reference: target.to_string(), commit: target_commit },
            mb,
            from,
            note,
        ))
    }

    /// The diff arguments that pick the two sides: options, then `--end-of-options` and the revisions.
    fn side_args(from: &str, target: &Side) -> Vec<String> {
        let mut v: Vec<String> = vec![];
        if target.reference == INDEX {
            v.push("--cached".into());
        }
        v.push("--end-of-options".into());
        v.push(from.to_string());
        if target.reference != WORKTREE && target.reference != INDEX {
            v.push(target.commit.clone().unwrap_or_default());
        }
        v
    }

    /// The files that differ between `base` and `target`, with line counts.
    pub fn compare(&self, base: &str, target: &str, merge_base: bool) -> anyhow::Result<Compared> {
        let root = self.root()?;
        let (base_side, target_side, mb, from, note) = self.sides(base, target, merge_base)?;
        let sides = Self::side_args(&from, &target_side);
        let run = |what: &str| -> anyhow::Result<String> {
            let mut args = vec!["diff", what, "-z", "-M", "--no-color", "--no-ext-diff", "--no-textconv"];
            args.extend(sides.iter().map(String::as_str));
            self.git(&args)
        };
        let names = run("--name-status")?;
        let counts = run("--numstat")?;
        let mut files = parse_name_status(&names);
        let counted = parse_numstat(&counts);
        for f in &mut files {
            if let Some((a, d)) = counted.iter().find(|(p, _)| p == &f.path).map(|(_, c)| *c) {
                match (a, d) {
                    (Some(a), Some(d)) => {
                        f.additions = Some(a);
                        f.deletions = Some(d);
                    }
                    _ => f.binary = true,
                }
            }
        }
        if target_side.reference == WORKTREE {
            let others = self.git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
            for (i, path) in others.split('\0').filter(|p| !p.is_empty()).enumerate() {
                let mut f = FileChange {
                    path: path.to_string(),
                    old_path: None,
                    status: "untracked".into(),
                    additions: None,
                    deletions: Some(0),
                    binary: false,
                };
                if i < MAX_COUNTED_UNTRACKED {
                    if let Some(out) = self.no_index(&["--numstat", "-z"], path) {
                        match parse_numstat(&out).first().map(|(_, c)| *c) {
                            Some((Some(a), _)) => f.additions = Some(a),
                            Some((None, _)) => f.binary = true,
                            None => f.additions = Some(0),
                        }
                    }
                }
                files.push(f);
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let truncated = files.len() > MAX_FILES;
        files.truncate(MAX_FILES);
        let additions = files.iter().filter_map(|f| f.additions).sum();
        let deletions = files.iter().filter_map(|f| f.deletions).sum();
        Ok(Compared {
            root,
            base: base_side,
            target: target_side,
            merge_base: mb,
            files,
            additions,
            deletions,
            truncated,
            note,
        })
    }

    /// `git diff --no-index` of an untracked file against nothing: what it would add. Git exits 1 when there is a
    /// difference, so only a failure to run counts as an error.
    fn no_index(&self, opts: &[&str], path: &str) -> Option<String> {
        let mut args = vec!["diff", "--no-index", "--no-color", "--no-ext-diff", "--no-textconv"];
        args.extend_from_slice(opts);
        args.extend_from_slice(&["--", "/dev/null", path]);
        let out = self.git_out(&args).ok()?;
        matches!(out.status.code(), Some(0 | 1)).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// One file's diff between the two sides, as numbered lines. `context` is the number of unchanged lines kept
    /// around each change (3 by default; a large number shows the whole file). `untracked` reads an untracked file
    /// of the working tree as wholly added. `ignore_whitespace` leaves out changes that only add or remove spaces.
    #[allow(clippy::too_many_arguments)]
    pub fn file_diff(
        &self,
        base: &str,
        target: &str,
        merge_base: bool,
        path: &str,
        old_path: Option<&str>,
        context: u32,
        untracked: bool,
        ignore_whitespace: bool,
    ) -> anyhow::Result<FileDiff> {
        let path = check_path(path)?;
        let old_path = old_path.map(check_path).transpose()?;
        let unified = format!("-U{}", context.min(1_000_000));
        let text = if untracked {
            if target != WORKTREE {
                anyhow::bail!("only the working tree has untracked files");
            }
            self.no_index(&[&unified], path).ok_or_else(|| anyhow::anyhow!("could not read {path}"))?
        } else {
            let (_, target_side, _, from, _) = self.sides(base, target, merge_base)?;
            let mut args: Vec<String> = ["diff", "-M", "--no-color", "--no-ext-diff", "--no-textconv", &unified]
                .iter()
                .map(|s| s.to_string())
                .collect();
            if ignore_whitespace {
                args.push("--ignore-all-space".into());
            }
            args.extend(Self::side_args(&from, &target_side));
            args.push("--".into());
            if let Some(o) = old_path.filter(|o| *o != path) {
                args.push(o.to_string());
            }
            args.push(path.to_string());
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            self.git(&a)?
        };
        let text = if text.len() > MAX_DIFF_BYTES { &text[..floor_char(&text, MAX_DIFF_BYTES)] } else { &text[..] };
        let mut d = parse_diff(text);
        d.path = path.to_string();
        d.old_path = old_path.filter(|o| *o != path).map(str::to_string);
        if text.len() >= MAX_DIFF_BYTES {
            d.truncated = true;
        }
        Ok(d)
    }
}

fn floor_char(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// A revision as the person gave it, if git can only read it as a revision.
fn check_rev(rev: &str) -> anyhow::Result<&str> {
    let r = rev.trim();
    if r.is_empty() {
        anyhow::bail!("no branch or commit given");
    }
    if r.starts_with('-') || r.len() > 256 || r.chars().any(|c| c.is_control() || c.is_whitespace()) {
        anyhow::bail!("{r:?} is not a branch, tag or commit");
    }
    Ok(r)
}

/// A path inside the repository, as git printed it: relative, without `..` steps.
fn check_path(p: &str) -> anyhow::Result<&str> {
    if p.is_empty()
        || p.starts_with('/')
        || p.starts_with('-')
        || p.contains('\0')
        || p.split(['/', '\\']).any(|s| s == "..")
    {
        anyhow::bail!("{p:?} is not a path in this repository");
    }
    Ok(p)
}

/// How many paths `git status --porcelain=v1 -z` lists (a rename's second path is not counted twice).
fn porcelain_paths(z: &str) -> usize {
    let mut n = 0;
    let mut it = z.split('\0').filter(|s| !s.is_empty());
    while let Some(entry) = it.next() {
        n += 1;
        if entry.starts_with('R') || entry.starts_with('C') {
            it.next();
        }
    }
    n
}

/// `git diff --name-status -z -M` into files, with no counts yet.
fn parse_name_status(z: &str) -> Vec<FileChange> {
    let mut out = vec![];
    let mut it = z.split('\0');
    while let Some(code) = it.next() {
        if code.is_empty() {
            continue;
        }
        let kind = code.chars().next().unwrap_or('M');
        let (old_path, path) = if kind == 'R' || kind == 'C' {
            let old = it.next().unwrap_or("").to_string();
            (Some(old), it.next().unwrap_or("").to_string())
        } else {
            (None, it.next().unwrap_or("").to_string())
        };
        let status = match kind {
            'A' => "added",
            'D' => "deleted",
            'R' => "renamed",
            'C' => "copied",
            'T' => "type",
            _ => "modified",
        };
        out.push(FileChange {
            path,
            old_path,
            status: status.into(),
            additions: Some(0),
            deletions: Some(0),
            binary: false,
        });
    }
    out
}

/// `git diff --numstat -z` into (path, (additions, deletions)); None counts for a binary file. A rename's entry is
/// `a\td\t\0old\0new\0`; the new path is kept.
#[allow(clippy::type_complexity)]
fn parse_numstat(z: &str) -> Vec<(String, (Option<u64>, Option<u64>))> {
    let mut out = vec![];
    let mut it = z.split('\0');
    while let Some(entry) = it.next() {
        if entry.is_empty() {
            continue;
        }
        let mut f = entry.splitn(3, '\t');
        let (Some(a), Some(d), Some(p)) = (f.next(), f.next(), f.next()) else { continue };
        let path = if p.is_empty() {
            let _old = it.next();
            it.next().unwrap_or("").to_string()
        } else {
            p.to_string()
        };
        out.push((path, (a.parse().ok(), d.parse().ok())));
    }
    out
}

/// `@@ -a,b +c,d @@ section` into its numbers and section.
fn parse_hunk_header(l: &str) -> Option<(u32, u32, u32, u32, String)> {
    let rest = l.strip_prefix("@@ ")?;
    let (ranges, section) = rest.split_once(" @@").unwrap_or((rest, ""));
    let mut parts = ranges.split_whitespace();
    let range = |s: &str, sign: char| -> Option<(u32, u32)> {
        let s = s.strip_prefix(sign)?;
        match s.split_once(',') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => Some((s.parse().ok()?, 1)),
        }
    };
    let (os, ol) = range(parts.next()?, '-')?;
    let (ns, nl) = range(parts.next()?, '+')?;
    Some((os, ol, ns, nl, section.trim().to_string()))
}

/// A unified diff of one file into hunks of numbered lines.
pub fn parse_diff(text: &str) -> FileDiff {
    let mut d = FileDiff { path: String::new(), old_path: None, binary: false, hunks: vec![], truncated: false };
    let (mut old, mut new) = (0u32, 0u32);
    let mut count = 0usize;
    for l in text.split('\n') {
        if let Some((os, ol, ns, nl, section)) = l.starts_with("@@ ").then(|| parse_hunk_header(l)).flatten() {
            d.hunks.push(Hunk { old_start: os, old_lines: ol, new_start: ns, new_lines: nl, section, lines: vec![] });
            (old, new) = (os, ns);
            continue;
        }
        let Some(h) = d.hunks.last_mut() else {
            if l.starts_with("Binary files ") || l == "GIT binary patch" {
                d.binary = true;
            }
            continue;
        };
        if count >= MAX_LINES {
            d.truncated = true;
            break;
        }
        let (kind, body) = match l.as_bytes().first() {
            Some(b' ') => ("context", &l[1..]),
            Some(b'+') => ("add", &l[1..]),
            Some(b'-') => ("del", &l[1..]),
            Some(b'\\') => {
                if let Some(last) = h.lines.last_mut() {
                    last.no_newline = true;
                }
                continue;
            }
            // The empty string after the text's final newline, or a header line of a following file.
            _ => continue,
        };
        let line = match kind {
            "add" => {
                new += 1;
                Line { kind, old: None, new: Some(new - 1), text: body.to_string(), no_newline: false }
            }
            "del" => {
                old += 1;
                Line { kind, old: Some(old - 1), new: None, text: body.to_string(), no_newline: false }
            }
            _ => {
                old += 1;
                new += 1;
                Line { kind, old: Some(old - 1), new: Some(new - 1), text: body.to_string(), no_newline: false }
            }
        };
        h.lines.push(line);
        count += 1;
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn sh(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@e")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@e")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// main: a.txt (5 lines), gone.txt, move-me.txt. feature: a.txt line 3 changed and a line added, gone.txt
    /// deleted, new.txt added, move-me.txt renamed. Then main moves on with other.txt.
    fn repo() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        sh(d, &["init", "-q", "-b", "main"]);
        fs::write(d.join("a.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
        fs::write(d.join("gone.txt"), "bye\n").unwrap();
        fs::write(d.join("move-me.txt"), "a\nb\nc\nd\ne\nf\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "first"]);
        sh(d, &["checkout", "-qb", "feature"]);
        fs::write(d.join("a.txt"), "one\ntwo\nTHREE\nfour\nfive\nsix\n").unwrap();
        fs::remove_file(d.join("gone.txt")).unwrap();
        fs::write(d.join("new.txt"), "hello\n").unwrap();
        sh(d, &["mv", "move-me.txt", "moved.txt"]);
        sh(d, &["add", "-A"]);
        sh(d, &["commit", "-qm", "feature work"]);
        sh(d, &["checkout", "-q", "main"]);
        fs::write(d.join("other.txt"), "x\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "main moves on"]);
        sh(d, &["checkout", "-q", "feature"]);
        t
    }

    #[test]
    fn lists_branches_and_suggests_a_base() {
        let t = repo();
        let r = Repo::new(&Local, t.path().display().to_string());
        let refs = r.refs().unwrap();
        assert_eq!(refs.current.as_deref(), Some("feature"));
        assert_eq!(refs.default_base.as_deref(), Some("main"));
        let names: Vec<&str> = refs.branches.iter().map(|b| b.name.as_str()).collect();
        assert!(names.contains(&"main") && names.contains(&"feature"));
        assert_eq!(refs.changed, 0);
        let bare = tempfile::tempdir().unwrap();
        let e = Repo::new(&Local, bare.path().display().to_string()).refs().unwrap_err().to_string();
        assert!(e.contains("not in a git repository"), "{e}");
    }

    #[test]
    fn reads_a_branch_history_and_a_commit_against_its_parent_or_nothing() {
        let t = repo();
        let r = Repo::new(&Local, t.path().display().to_string());
        let log = r.log("feature", 0, 50).unwrap();
        let subjects: Vec<&str> = log.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(subjects, ["feature work", "first"]);
        assert_eq!(log[0].parents, [log[1].commit.clone()]);
        assert!(log[1].parents.is_empty());
        assert_eq!(r.log("feature", 1, 50).unwrap().len(), 1);
        // A commit against its parent shows that commit's own changes.
        let c = r.compare(&log[0].parents[0], &log[0].commit, false).unwrap();
        assert!(c.files.iter().any(|f| f.path == "new.txt" && f.status == "added"));
        // The first commit, against nothing, adds every file.
        let first = r.compare(EMPTY, &log[1].commit, false).unwrap();
        assert!(first.files.iter().all(|f| f.status == "added") && first.files.len() == 3, "{:?}", first.files);
        let d = r.file_diff(EMPTY, &log[1].commit, false, "a.txt", None, 3, false, false).unwrap();
        assert_eq!(d.hunks[0].lines.len(), 5);
        assert!(r.log("-x", 0, 5).is_err());
    }

    #[test]
    fn compares_from_the_merge_base_like_a_pull_request() {
        let t = repo();
        let r = Repo::new(&Local, t.path().display().to_string());
        let c = r.compare("main", "feature", true).unwrap();
        let by = |p: &str| c.files.iter().find(|f| f.path == p).cloned();
        assert!(c.merge_base.is_some());
        // other.txt came in on main after the branch started, so it is not the branch's change.
        assert!(by("other.txt").is_none());
        let a = by("a.txt").unwrap();
        assert_eq!((a.status.as_str(), a.additions, a.deletions), ("modified", Some(2), Some(1)));
        assert_eq!(by("gone.txt").unwrap().status, "deleted");
        assert_eq!(by("new.txt").unwrap().status, "added");
        let moved = by("moved.txt").unwrap();
        assert_eq!((moved.status.as_str(), moved.old_path.as_deref()), ("renamed", Some("move-me.txt")));
        assert_eq!((c.additions, c.deletions), (3, 2));
        // Straight against main, main's own new file shows as deleted on this side.
        let direct = r.compare("main", "feature", false).unwrap();
        assert_eq!(direct.files.iter().find(|f| f.path == "other.txt").unwrap().status, "deleted");
    }

    #[test]
    fn the_working_tree_includes_staged_unstaged_and_untracked() {
        let t = repo();
        let d = t.path();
        fs::write(d.join("a.txt"), "one\ntwo\nTHREE\nfour\nfive\nsix\nseven\n").unwrap();
        fs::write(d.join("fresh.txt"), "1\n2\n").unwrap();
        fs::write(d.join("staged.txt"), "s\n").unwrap();
        sh(d, &["add", "staged.txt"]);
        let r = Repo::new(&Local, d.display().to_string());
        assert_eq!(r.refs().unwrap().changed, 3);
        let w = r.compare("feature", WORKTREE, true).unwrap();
        let st = |p: &str| w.files.iter().find(|f| f.path == p).map(|f| (f.status.clone(), f.additions));
        assert_eq!(st("a.txt"), Some(("modified".into(), Some(1))));
        assert_eq!(st("staged.txt"), Some(("added".into(), Some(1))));
        assert_eq!(st("fresh.txt"), Some(("untracked".into(), Some(2))));
        assert!(w.target.commit.is_none());
        let i = r.compare("feature", INDEX, true).unwrap();
        assert_eq!(i.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["staged.txt"]);
        let fresh = r.file_diff("feature", WORKTREE, true, "fresh.txt", None, 3, true, false).unwrap();
        assert_eq!(
            fresh.hunks[0].lines.iter().map(|l| (l.kind, l.new)).collect::<Vec<_>>(),
            vec![("add", Some(1)), ("add", Some(2))]
        );
    }

    #[test]
    fn hides_changes_that_only_touch_spaces_when_asked() {
        let t = repo();
        let d = t.path();
        fs::write(d.join("a.txt"), "one\n  two\nTHREE\nfour\nfive\nsix\nseven\n").unwrap();
        let r = Repo::new(&Local, d.display().to_string());
        let all = r.file_diff("HEAD", WORKTREE, false, "a.txt", None, 0, false, false).unwrap();
        let some = r.file_diff("HEAD", WORKTREE, false, "a.txt", None, 0, false, true).unwrap();
        let texts = |f: &FileDiff| {
            f.hunks
                .iter()
                .flat_map(|h| h.lines.iter().filter(|l| l.kind != "context").map(|l| l.text.clone()))
                .collect::<Vec<_>>()
        };
        assert!(texts(&all).iter().any(|t| t.trim() == "two"));
        assert_eq!(texts(&some), vec!["seven".to_string()]);
    }

    #[test]
    fn a_file_diff_numbers_each_side() {
        let t = repo();
        let r = Repo::new(&Local, t.path().display().to_string());
        let d = r.file_diff("main", "feature", true, "a.txt", None, 3, false, false).unwrap();
        assert!(!d.binary && !d.truncated);
        let lines: Vec<(&str, Option<u32>, Option<u32>, &str)> =
            d.hunks[0].lines.iter().map(|l| (l.kind, l.old, l.new, l.text.as_str())).collect();
        assert_eq!(
            lines,
            vec![
                ("context", Some(1), Some(1), "one"),
                ("context", Some(2), Some(2), "two"),
                ("del", Some(3), None, "three"),
                ("add", None, Some(3), "THREE"),
                ("context", Some(4), Some(4), "four"),
                ("context", Some(5), Some(5), "five"),
                ("add", None, Some(6), "six"),
            ]
        );
        let renamed = r.file_diff("main", "feature", true, "moved.txt", Some("move-me.txt"), 3, false, false).unwrap();
        assert_eq!(renamed.old_path.as_deref(), Some("move-me.txt"));
        assert!(renamed.hunks.is_empty());
    }

    #[test]
    fn refuses_what_git_could_read_as_an_option() {
        let t = repo();
        let r = Repo::new(&Local, t.path().display().to_string());
        assert!(r.compare("--output=/tmp/x", "feature", true).is_err());
        assert!(r.compare("main", "-p", true).is_err());
        assert!(r.compare("nope", "feature", true).unwrap_err().to_string().contains("not a branch"));
        assert!(r.file_diff("main", "feature", true, "../etc/passwd", None, 3, false, false).is_err());
        assert!(r.file_diff("main", "feature", true, "--output=x", None, 3, false, false).is_err());
    }

    #[test]
    fn parses_hunks_and_missing_newlines() {
        let text = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ fn main\n a\n-b\n\\ No newline at end of file\n+c\n\\ No newline at end of file\n";
        let d = parse_diff(text);
        assert_eq!(d.hunks.len(), 1);
        assert_eq!(d.hunks[0].section, "fn main");
        let l = &d.hunks[0].lines;
        assert_eq!(l.len(), 3);
        assert!(l[1].no_newline && l[2].no_newline && !l[0].no_newline);
        assert!(parse_diff("Binary files a/x and b/x differ\n").binary);
        assert_eq!(parse_hunk_header("@@ -0,0 +1 @@"), Some((0, 0, 1, 1, String::new())));
    }

    #[test]
    fn ssh_quotes_every_argument() {
        let s = Ssh { host: "me@box".into() };
        let line = s.command_line("/srv/my app", "git", &["diff", "it's"]).unwrap();
        let n = line.len();
        assert!(line.contains(&"BatchMode=yes".to_string()));
        assert_eq!(line[n - 3..n - 1], ["me@box", "--"].map(String::from));
        assert_eq!(
            line[n - 1],
            "cd '/srv/my app' && GIT_OPTIONAL_LOCKS=0 GIT_TERMINAL_PROMPT=0 LC_ALL=C exec git diff 'it'\\''s'"
        );
        assert!(Ssh { host: "-oProxyCommand=x".into() }.command_line("/", "git", &[]).is_err());
    }
}
