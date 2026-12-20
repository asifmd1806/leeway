//! Review comments: notes on lines of a diff, kept per repository in `~/.leeway/reviews/`, that the person and the
//! agent talk through and resolve. See docs/review-comments.md for the design.
//!
//! * [`Store`], [`Thread`], [`Comment`] and [`Anchor`]: what is kept.
//! * [`Reviews`]: one repository's store, with the changes the window and the agent make.
//! * [`place`]: where a thread sits in a diff now (current, moved or outdated).
//! * [`message`]: the message that sends open threads to the agent.
//! * [`ReviewTool`]: the agent's `review_comments` tool.

use crate::tool::{Tool, ToolContext, ToolSpec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// The agent's tool.
pub const TOOL: &str = "review_comments";
/// The longest comment kept, in characters.
pub const MAX_BODY: usize = 20_000;
/// The most lines one thread can be about.
pub const MAX_LINES: u32 = 400;
/// Lines of context kept above and below an anchor.
pub const CONTEXT: usize = 3;

/// Held while any store is read, changed and written, so the window and the agent's tool never undo each other.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// The left side: the file before (removed lines).
    Old,
    /// The right side: the file after (added and unchanged lines).
    New,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Author {
    User,
    Agent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Open,
    Resolved,
}

/// The diff a comment was made on, or a view shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DiffRef {
    /// The left side, as the view named it: a branch, `HEAD`, a commit.
    pub base: String,
    /// The commit `base` pointed at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    /// The right side, as the view named it; None is the working tree.
    #[serde(default)]
    pub head: Option<String>,
    /// The commit `head` pointed at; None for the working tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl DiffRef {
    pub fn working_tree(base: &str) -> DiffRef {
        DiffRef { base: base.into(), ..Default::default() }
    }

    /// "main → working tree", "HEAD~1 → HEAD", "HEAD → staged changes".
    pub fn label(&self) -> String {
        let side = |s: &str| match s {
            crate::git::WORKTREE => "working tree".to_string(),
            crate::git::INDEX => "staged changes".to_string(),
            s => s.to_string(),
        };
        format!("{} → {}", side(&self.base), self.head.as_deref().map_or("working tree".to_string(), side))
    }
}

/// Which lines a thread is about, in words that survive a new diff.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    /// The file, relative to the repository root, with `/` separators.
    pub path: String,
    /// For a renamed file, the other name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub side: Side,
    /// 1-based line numbers on `side`, both included.
    pub start: u32,
    pub end: u32,
    /// The text of those lines when the comment was made.
    pub lines: Vec<String>,
    /// Up to [`CONTEXT`] lines above and below.
    #[serde(default)]
    pub before: Vec<String>,
    #[serde(default)]
    pub after: Vec<String>,
    pub diff: DiffRef,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Anchor {
    /// "src/lib.rs, lines 40-42 (new)".
    pub fn label(&self) -> String {
        let lines = if self.start == self.end {
            format!("line {}", self.start)
        } else {
            format!("lines {}-{}", self.start, self.end)
        };
        let side = match self.side {
            Side::Old => "old",
            Side::New => "new",
        };
        format!("{}, {lines} ({side})", self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub author: Author,
    /// Markdown.
    pub body: String,
    pub created: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited: Option<f64>,
    /// For the agent's comments: the session whose agent wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resolution {
    pub by: Author,
    pub at: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    #[serde(default)]
    pub status: Status,
    pub anchor: Anchor,
    pub comments: Vec<Comment>,
    pub created: f64,
    /// The session open when the thread was started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The project open when the thread was started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// When the thread was last sent to the agent.
    #[serde(default)]
    pub sent: Option<f64>,
    #[serde(default)]
    pub resolved: Option<Resolution>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Thread {
    /// Open, with a comment of the person's newer than when it was last sent.
    pub fn has_unsent(&self) -> bool {
        self.status == Status::Open
            && self
                .comments
                .iter()
                .any(|c| c.author == Author::User && self.sent.is_none_or(|s| c.edited.unwrap_or(c.created) > s))
    }
}

/// One repository's threads: `~/.leeway/reviews/<name>-<hash>.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub threads: Vec<Thread>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Store {
    pub fn thread(&self, id: &str) -> Option<&Thread> {
        self.threads.iter().find(|t| t.id == id)
    }

    fn thread_mut(&mut self, id: &str) -> anyhow::Result<&mut Thread> {
        self.threads.iter_mut().find(|t| t.id == id).ok_or_else(|| anyhow::anyhow!("no review thread {id:?}"))
    }
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}-{}", crate::util::new_session_id())
}

fn check_body(body: &str) -> anyhow::Result<String> {
    let body = body.trim();
    anyhow::ensure!(!body.is_empty(), "the comment is empty");
    anyhow::ensure!(body.chars().count() <= MAX_BODY, "the comment is longer than {MAX_BODY} characters");
    Ok(body.to_string())
}

/// A path inside the repository: relative, `/` separators, no `..`.
fn check_rel_path(p: &str) -> anyhow::Result<String> {
    let p = p.trim().replace('\\', "/");
    anyhow::ensure!(!p.is_empty(), "the anchor has no file");
    let ok = Path::new(&p).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    anyhow::ensure!(ok && !p.starts_with('/'), "{p:?} is not a path inside the repository");
    Ok(p.trim_start_matches("./").to_string())
}

fn check_anchor(mut a: Anchor) -> anyhow::Result<Anchor> {
    a.path = check_rel_path(&a.path)?;
    a.old_path = a.old_path.as_deref().filter(|p| !p.trim().is_empty()).map(check_rel_path).transpose()?;
    anyhow::ensure!(a.start >= 1 && a.end >= a.start, "the anchor's lines {}-{} are not a range", a.start, a.end);
    anyhow::ensure!(a.end - a.start < MAX_LINES, "a comment can cover at most {MAX_LINES} lines");
    anyhow::ensure!(
        a.lines.len() == (a.end - a.start + 1) as usize,
        "the anchor covers {} lines but carries {}",
        a.end - a.start + 1,
        a.lines.len()
    );
    a.before.truncate(CONTEXT);
    a.after.truncate(CONTEXT);
    anyhow::ensure!(!a.diff.base.trim().is_empty(), "the anchor's diff has no base");
    Ok(a)
}

// ---- where a thread sits in a diff now -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaceState {
    /// The lines are where the comment was made.
    Current,
    /// The same lines are elsewhere in the file.
    Moved,
    /// The lines are gone or changed.
    Outdated,
}

/// Where a thread sits: lines on its side of the diff. For an outdated thread, the lines it was made on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Place {
    pub state: PlaceState,
    pub start: u32,
    pub end: u32,
}

fn same(a: &[impl AsRef<str>], b: &[impl AsRef<str>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.as_ref().trim_end() == y.as_ref().trim_end())
}

/// How well the lines around index `i` (block of `n`) match the anchor's context: matching lines counted outwards.
fn context_score(file: &[&str], i: usize, n: usize, a: &Anchor) -> usize {
    let above =
        a.before.iter().rev().zip(file[..i].iter().rev()).take_while(|(x, y)| x.trim_end() == y.trim_end()).count();
    let below = a.after.iter().zip(file[i + n..].iter()).take_while(|(x, y)| x.trim_end() == y.trim_end()).count();
    above + below
}

/// Where `anchor`'s lines are in `text`, the file on the anchor's side of a diff (None: the file isn't there).
pub fn place(anchor: &Anchor, text: Option<&str>) -> Place {
    let outdated = Place { state: PlaceState::Outdated, start: anchor.start, end: anchor.end };
    let Some(text) = text else { return outdated };
    let file: Vec<&str> = text.lines().collect();
    let n = anchor.lines.len();
    if n == 0 || n > file.len() {
        return outdated;
    }
    let s = anchor.start as usize - 1;
    if s + n <= file.len() && same(&file[s..s + n], &anchor.lines) {
        return Place { state: PlaceState::Current, start: anchor.start, end: anchor.end };
    }
    let found: Vec<usize> = (0..=file.len() - n).filter(|&i| same(&file[i..i + n], &anchor.lines)).collect();
    let best = found.into_iter().max_by(|&i, &j| {
        let (si, sj) = (context_score(&file, i, n, anchor), context_score(&file, j, n, anchor));
        // More context matching wins; then nearer the old place (max_by keeps the later of equals, so compare
        // distances reversed).
        si.cmp(&sj).then_with(|| i.abs_diff(s).cmp(&j.abs_diff(s)).reverse())
    });
    match best {
        Some(i) => Place { state: PlaceState::Moved, start: i as u32 + 1, end: (i + n) as u32 },
        None => outdated,
    }
}

// ---- one repository's store ----------------------------------------------------------------------------------------

/// The repository (`git rev-parse --show-toplevel`) that `dir` is in, or `dir` itself when it is in none.
pub fn repo_root(dir: &Path) -> PathBuf {
    let out = Command::new("git").arg("-C").arg(dir).args(["rev-parse", "--show-toplevel"]).output();
    if let Ok(o) = out {
        if o.status.success() {
            let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !p.is_empty() {
                return PathBuf::from(p);
            }
        }
    }
    dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())
}

/// Whether `dir` is inside a git repository: a `.git` folder or file in it or a folder above. Starts no program.
pub fn in_git_repo(dir: &Path) -> bool {
    let start = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    start.ancestors().any(|d| d.join(".git").exists())
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// Where the threads of `repo` are kept: `~/.leeway/reviews/<name>-<hash>.json`.
pub fn store_path(repo: &Path) -> PathBuf {
    let full = repo.to_string_lossy();
    let name: String = repo
        .file_name()
        .map(|n| {
            n.to_string_lossy()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
                .take(40)
                .collect()
        })
        .filter(|n: &String| !n.is_empty())
        .unwrap_or_else(|| "root".into());
    crate::config::home().join("reviews").join(format!("{name}-{:012x}.json", fnv(&full) & 0xffff_ffff_ffff))
}

/// One repository's review threads, and the changes the window and the agent make to them.
#[derive(Clone, Debug)]
pub struct Reviews {
    pub repo: PathBuf,
    pub path: PathBuf,
}

impl Reviews {
    /// The threads of the repository `dir` is in.
    pub fn for_folder(dir: &Path) -> Reviews {
        let repo = repo_root(dir);
        let path = store_path(&repo);
        Reviews { repo, path }
    }

    /// Read the store; a missing file is no threads.
    pub fn load(&self) -> anyhow::Result<Store> {
        let mut store = match std::fs::read_to_string(&self.path) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", self.path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::default(),
            Err(e) => return Err(anyhow::anyhow!("{}: {e}", self.path.display())),
        };
        store.repo = self.repo.display().to_string();
        Ok(store)
    }

    fn save(&self, store: &Store) -> anyhow::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_string_pretty(store)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    /// Read the store, change it with `f` and write it back, holding the lock throughout.
    pub fn change<T>(&self, f: impl FnOnce(&mut Store) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut store = self.load()?;
        let out = f(&mut store)?;
        self.save(&store)?;
        Ok(out)
    }

    /// Run git in the repository; its output, or None when it fails.
    fn git(&self, args: &[&str]) -> Option<Vec<u8>> {
        let o = Command::new("git").arg("-C").arg(&self.repo).args(args).output().ok()?;
        o.status.success().then_some(o.stdout)
    }

    /// The commit `rev` names, or None.
    pub fn commit_of(&self, rev: &str) -> Option<String> {
        if rev.trim().is_empty() || rev.starts_with('-') || rev.starts_with(':') {
            return None;
        }
        let out = self.git(&["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")])?;
        let s = String::from_utf8_lossy(&out).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    /// The file `path` on `side` of `diff`: from the working tree, the index (`git show :<path>`), or
    /// `git show <commit>:<path>`. None when it isn't there. The review page's sides [`crate::git::WORKTREE`] and
    /// [`crate::git::INDEX`] name the working tree and the index.
    pub fn side_text(&self, side: Side, path: &str, diff: &DiffRef) -> Option<String> {
        let path = check_rel_path(path).ok()?;
        let rev = match side {
            Side::Old => Some(diff.base_commit.clone().unwrap_or_else(|| diff.base.clone())),
            Side::New => diff.head_commit.clone().or_else(|| diff.head.clone()),
        };
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        match rev.as_deref() {
            None | Some(crate::git::WORKTREE) => std::fs::read(self.repo.join(&path)).ok().map(text),
            Some(crate::git::INDEX) => self.git(&["show", &format!(":{path}")]).map(text),
            Some(rev) if !rev.trim().is_empty() && !rev.starts_with('-') && !rev.starts_with(':') => {
                self.git(&["show", &format!("{rev}:{path}")]).map(text)
            }
            Some(_) => None,
        }
    }

    /// Where `thread` sits in `diff` (None: the diff it was made on).
    pub fn place_in(&self, thread: &Thread, diff: Option<&DiffRef>) -> Place {
        let a = &thread.anchor;
        let diff = diff.unwrap_or(&a.diff);
        let text = self
            .side_text(a.side, &a.path, diff)
            .or_else(|| a.old_path.as_deref().and_then(|p| self.side_text(a.side, p, diff)));
        place(a, text.as_deref())
    }

    /// The threads, oldest first, each with where it sits in `diff`. Resolved threads only with `include_resolved`.
    pub fn placed(&self, diff: Option<&DiffRef>, include_resolved: bool) -> anyhow::Result<Vec<(Thread, Place)>> {
        let store = self.load()?;
        Ok(store
            .threads
            .into_iter()
            .filter(|t| include_resolved || t.status == Status::Open)
            .map(|t| {
                let p = self.place_in(&t, diff);
                (t, p)
            })
            .collect())
    }

    /// Start a thread with the person's first comment.
    pub fn add(
        &self,
        anchor: Anchor,
        body: &str,
        session_id: Option<&str>,
        project: Option<&str>,
    ) -> anyhow::Result<Thread> {
        let mut anchor = check_anchor(anchor)?;
        let body = check_body(body)?;
        if anchor.diff.base_commit.is_none() {
            anchor.diff.base_commit = self.commit_of(&anchor.diff.base);
        }
        if anchor.diff.head_commit.is_none() {
            anchor.diff.head_commit = anchor.diff.head.as_deref().and_then(|h| self.commit_of(h));
        }
        let now = crate::util::now();
        let t = Thread {
            id: new_id("r"),
            status: Status::Open,
            anchor,
            comments: vec![Comment {
                id: new_id("c"),
                author: Author::User,
                body,
                created: now,
                edited: None,
                session_id: None,
                extra: Map::new(),
            }],
            created: now,
            session_id: session_id.filter(|s| !s.is_empty()).map(str::to_string),
            project: project.filter(|s| !s.is_empty()).map(str::to_string),
            sent: None,
            resolved: None,
            extra: Map::new(),
        };
        self.change(|s| {
            s.threads.push(t.clone());
            Ok(t)
        })
    }

    /// Add a comment to a thread. The agent's comments record its session.
    pub fn reply(&self, thread: &str, author: Author, body: &str, session_id: Option<&str>) -> anyhow::Result<Thread> {
        let body = check_body(body)?;
        self.change(|s| {
            let t = s.thread_mut(thread)?;
            t.comments.push(Comment {
                id: new_id("c"),
                author,
                body,
                created: crate::util::now(),
                edited: None,
                session_id: if author == Author::Agent { session_id.map(str::to_string) } else { None },
                extra: Map::new(),
            });
            Ok(t.clone())
        })
    }

    /// Change the text of one of the person's comments.
    pub fn edit(&self, thread: &str, comment: &str, body: &str) -> anyhow::Result<Thread> {
        let body = check_body(body)?;
        self.change(|s| {
            let t = s.thread_mut(thread)?;
            let c = t
                .comments
                .iter_mut()
                .find(|c| c.id == comment)
                .ok_or_else(|| anyhow::anyhow!("no comment {comment:?} in that thread"))?;
            anyhow::ensure!(c.author == Author::User, "only your own comments can be edited");
            if c.body != body {
                c.body = body;
                c.edited = Some(crate::util::now());
            }
            Ok(t.clone())
        })
    }

    /// Delete one of the person's comments. A thread whose last comment goes is deleted; then None is returned.
    pub fn delete(&self, thread: &str, comment: &str) -> anyhow::Result<Option<Thread>> {
        self.change(|s| {
            let t = s.thread_mut(thread)?;
            let i = t
                .comments
                .iter()
                .position(|c| c.id == comment)
                .ok_or_else(|| anyhow::anyhow!("no comment {comment:?} in that thread"))?;
            anyhow::ensure!(t.comments[i].author == Author::User, "only your own comments can be deleted");
            t.comments.remove(i);
            if t.comments.is_empty() {
                s.threads.retain(|x| x.id != thread);
                return Ok(None);
            }
            Ok(Some(t.clone()))
        })
    }

    /// Resolve or reopen a thread, with an optional comment first.
    pub fn resolve(
        &self,
        thread: &str,
        by: Author,
        resolved: bool,
        body: Option<&str>,
        session_id: Option<&str>,
    ) -> anyhow::Result<Thread> {
        let body = body.filter(|b| !b.trim().is_empty()).map(check_body).transpose()?;
        self.change(|s| {
            let t = s.thread_mut(thread)?;
            let now = crate::util::now();
            if let Some(body) = body {
                t.comments.push(Comment {
                    id: new_id("c"),
                    author: by,
                    body,
                    created: now,
                    edited: None,
                    session_id: if by == Author::Agent { session_id.map(str::to_string) } else { None },
                    extra: Map::new(),
                });
            }
            if resolved {
                t.status = Status::Resolved;
                t.resolved = Some(Resolution { by, at: now });
            } else {
                t.status = Status::Open;
                t.resolved = None;
            }
            Ok(t.clone())
        })
    }

    /// The threads to send to the agent: `ids` when given (open ones), else the open threads with something new from
    /// the person. Each with where it sits in `diff`.
    pub fn to_send(&self, ids: Option<&[String]>, diff: Option<&DiffRef>) -> anyhow::Result<Vec<(Thread, Place)>> {
        Ok(self
            .placed(diff, false)?
            .into_iter()
            .filter(|(t, _)| match ids {
                Some(ids) => ids.iter().any(|i| i == &t.id),
                None => t.has_unsent(),
            })
            .collect())
    }

    /// Note that these threads were sent now.
    pub fn mark_sent(&self, ids: &[String]) -> anyhow::Result<()> {
        let now = crate::util::now();
        self.change(|s| {
            for t in s.threads.iter_mut().filter(|t| ids.contains(&t.id)) {
                t.sent = Some(now);
            }
            Ok(())
        })
    }
}

// ---- telling the agent ---------------------------------------------------------------------------------------------

fn fence(lines: &[String]) -> String {
    let longest = lines.iter().map(|l| l.chars().filter(|&c| c == '`').count()).max().unwrap_or(0);
    let f = "`".repeat(3.max(longest + 1));
    format!("{f}\n{}\n{f}", lines.join("\n"))
}

fn where_line(t: &Thread, p: &Place) -> String {
    let mut a = t.anchor.clone();
    a.start = p.start;
    a.end = p.end;
    let mut s = a.label();
    if p.state == PlaceState::Outdated {
        s.push_str(", outdated: the lines have changed since");
    }
    s
}

fn conversation(t: &Thread) -> String {
    t.comments
        .iter()
        .map(|c| {
            let who = match c.author {
                Author::User => "Reviewer",
                Author::Agent => "Agent",
            };
            format!("{who}: {}", c.body)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The message that sends `threads` to the agent, made on `diff`.
pub fn message(threads: &[(Thread, Place)], diff: &DiffRef) -> String {
    let n = threads.len();
    let mut out = format!(
        "Review comments on the diff {}: {n} open thread{}. Make the changes they ask for, then answer each thread \
         with the {TOOL} tool: reply to say what you did or to ask, or resolve it when it is done.",
        diff.label(),
        if n == 1 { "" } else { "s" }
    );
    for (i, (t, p)) in threads.iter().enumerate() {
        out.push_str(&format!(
            "\n\n{}. Thread {} · {}\n{}\n{}",
            i + 1,
            t.id,
            where_line(t, p),
            fence(&t.anchor.lines),
            conversation(t)
        ));
    }
    out
}

// ---- the agent's tool ----------------------------------------------------------------------------------------------

/// `review_comments`: list the review threads on the working folder's repository, reply to them, resolve or reopen
/// them. Registered for sessions whose working folder is in a git repository.
pub struct ReviewTool;

impl Tool for ReviewTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: TOOL.into(),
            description: "Review comments the person left on lines of a diff in this repository. `list` shows the \
                          open threads (with `all`, resolved ones too); `reply` answers a thread; `resolve` closes \
                          one, `reopen` opens it again, each with an optional comment in `body`."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list", "reply", "resolve", "reopen"]},
                    "thread": {"type": "string", "description": "The thread's id (r-…), for reply, resolve and reopen."},
                    "body": {"type": "string", "description": "Your comment, in Markdown."},
                    "all": {"type": "boolean", "description": "list: include resolved threads."}
                },
                "required": ["action"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let action = args.get("action").and_then(Value::as_str).unwrap_or("");
        let thread = args.get("thread").and_then(Value::as_str).map(str::trim).unwrap_or("");
        let body = args.get("body").and_then(Value::as_str).unwrap_or("");
        let session = ctx.session_dir.file_name().map(|n| n.to_string_lossy().into_owned());
        let reviews = Reviews::for_folder(ctx.workdir);
        let need_thread = || if thread.is_empty() { Err(format!("{TOOL}: {action} needs `thread`")) } else { Ok(()) };
        let r = match action {
            "list" => {
                let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
                let list = reviews.placed(None, all).map_err(|e| e.to_string())?;
                if list.is_empty() {
                    return Ok(if all {
                        "No review threads in this repository."
                    } else {
                        "No open review threads in this repository."
                    }
                    .into());
                }
                let parts: Vec<String> = list
                    .iter()
                    .map(|(t, p)| {
                        let state = if t.status == Status::Resolved { " [resolved]" } else { "" };
                        format!(
                            "Thread {}{state} · {}\n{}\n{}",
                            t.id,
                            where_line(t, p),
                            fence(&t.anchor.lines),
                            conversation(t)
                        )
                    })
                    .collect();
                return Ok(crate::util::truncate_middle(&parts.join("\n\n"), 30_000, None));
            }
            "reply" => {
                need_thread()?;
                reviews
                    .reply(thread, Author::Agent, body, session.as_deref())
                    .map(|_| format!("Replied to thread {thread}."))
            }
            "resolve" => {
                need_thread()?;
                reviews
                    .resolve(thread, Author::Agent, true, Some(body), session.as_deref())
                    .map(|_| format!("Resolved thread {thread}."))
            }
            "reopen" => {
                need_thread()?;
                reviews
                    .resolve(thread, Author::Agent, false, Some(body), session.as_deref())
                    .map(|_| format!("Reopened thread {thread}."))
            }
            other => return Err(format!("{TOOL}: unknown action {other:?}; use list, reply, resolve or reopen")),
        };
        r.map_err(|e| format!("{TOOL}: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(start: u32, lines: &[&str]) -> Anchor {
        Anchor {
            path: "src/a.rs".into(),
            old_path: None,
            side: Side::New,
            start,
            end: start + lines.len() as u32 - 1,
            lines: lines.iter().map(|s| s.to_string()).collect(),
            before: vec![],
            after: vec![],
            diff: DiffRef::working_tree("HEAD"),
            extra: Map::new(),
        }
    }

    #[test]
    fn place_finds_current_moved_and_outdated() {
        let a = anchor(2, &["b", "c"]);
        assert_eq!(place(&a, Some("a\nb\nc\nd")), Place { state: PlaceState::Current, start: 2, end: 3 });
        assert_eq!(place(&a, Some("a\nb  \nc\nd")).state, PlaceState::Current, "trailing white space is ignored");
        assert_eq!(place(&a, Some("x\ny\na\nb\nc")), Place { state: PlaceState::Moved, start: 4, end: 5 });
        assert_eq!(place(&a, Some("a\nB\nc")).state, PlaceState::Outdated);
        assert_eq!(place(&a, None), Place { state: PlaceState::Outdated, start: 2, end: 3 });
        assert_eq!(place(&a, Some("")).state, PlaceState::Outdated);
    }

    #[test]
    fn place_picks_the_copy_with_matching_context_then_the_nearest() {
        let mut a = anchor(5, &["return x;"]);
        a.before = vec!["fn two() {".into()];
        let file = "fn one() {\nreturn x;\n}\nfn two() {\nlet y = 1;\nreturn x;\n}";
        // Line 5 is now "let y = 1;"; both copies of "return x;" qualify, the one under "fn two() {" ... is not
        // directly under it, so context scores tie and the nearest to line 5 (line 6) wins.
        assert_eq!(place(&a, Some(file)), Place { state: PlaceState::Moved, start: 6, end: 6 });
        let file = "fn two() {\nreturn x;\n}\nx\nx\nx\nx\nreturn x;";
        assert_eq!(
            place(&a, Some(file)),
            Place { state: PlaceState::Moved, start: 2, end: 2 },
            "context beats nearness"
        );
    }

    fn reviews(tmp: &Path) -> Reviews {
        Reviews { repo: tmp.to_path_buf(), path: tmp.join("store.json") }
    }

    #[test]
    fn add_reply_edit_resolve_delete_and_keep_unknown_keys() {
        let tmp = tempfile::tempdir().unwrap();
        let r = reviews(tmp.path());
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src/a.rs"), "a\nb\nc\n").unwrap();
        let t = r.add(anchor(2, &["b"]), "  why b?  ", Some("s1"), None).unwrap();
        assert_eq!(t.comments[0].body, "why b?");
        assert_eq!(t.session_id.as_deref(), Some("s1"));
        assert!(t.has_unsent());
        assert!(r.add(anchor(2, &["b"]), " ", None, None).is_err());
        let mut bad = anchor(2, &["b"]);
        bad.path = "../etc/passwd".into();
        assert!(r.add(bad, "x", None, None).is_err());
        let mut bad = anchor(2, &["b"]);
        bad.end = 4;
        assert!(r.add(bad, "x", None, None).is_err(), "lines must match the range");

        let t = r.reply(&t.id, Author::Agent, "because", Some("s2")).unwrap();
        assert_eq!(t.comments[1].session_id.as_deref(), Some("s2"));
        assert!(r.edit(&t.id, &t.comments[1].id, "no").is_err(), "the agent's comments are not the person's to edit");
        let t = r.edit(&t.id, &t.comments[0].id, "why b, really?").unwrap();
        assert!(t.comments[0].edited.is_some());

        let placed = r.placed(None, false).unwrap();
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].1.state, PlaceState::Current);
        r.mark_sent(std::slice::from_ref(&t.id)).unwrap();
        assert!(r.to_send(None, None).unwrap().is_empty(), "nothing new since it was sent");
        std::thread::sleep(std::time::Duration::from_millis(5));
        r.reply(&t.id, Author::User, "and c?", None).unwrap();
        assert_eq!(r.to_send(None, None).unwrap().len(), 1);

        let t = r.resolve(&t.id, Author::Agent, true, Some("done"), Some("s2")).unwrap();
        assert_eq!(t.status, Status::Resolved);
        assert_eq!(t.resolved.as_ref().unwrap().by, Author::Agent);
        assert!(r.placed(None, false).unwrap().is_empty());
        assert_eq!(r.placed(None, true).unwrap().len(), 1);
        assert!(r.to_send(None, None).unwrap().is_empty(), "resolved threads aren't sent");
        let t = r.resolve(&t.id, Author::User, false, None, None).unwrap();
        assert_eq!(t.status, Status::Open);
        assert!(t.resolved.is_none());

        let mut raw: Value = serde_json::from_str(&std::fs::read_to_string(&r.path).unwrap()).unwrap();
        raw["threads"][0]["label"] = "nit".into();
        raw["threads"][0]["anchor"]["hunk"] = "@@ -1 +1 @@".into();
        std::fs::write(&r.path, raw.to_string()).unwrap();
        let t = r.reply(&t.id, Author::User, "ok", None).unwrap();
        assert_eq!(t.extra["label"], "nit");
        assert_eq!(t.anchor.extra["hunk"], "@@ -1 +1 @@");

        let user_comments: Vec<String> =
            t.comments.iter().filter(|c| c.author == Author::User).map(|c| c.id.clone()).collect();
        assert!(r.delete(&t.id, &t.comments[1].id).is_err(), "not the agent's");
        for (i, c) in user_comments.iter().enumerate() {
            let left = r.delete(&t.id, c).unwrap();
            assert!(left.is_some(), "the agent's comments are still there after {i}");
        }
        assert_eq!(r.load().unwrap().threads.len(), 1);
    }

    #[test]
    fn deleting_the_last_comment_deletes_the_thread() {
        let tmp = tempfile::tempdir().unwrap();
        let r = reviews(tmp.path());
        let t = r.add(anchor(1, &["a"]), "x", None, None).unwrap();
        assert_eq!(r.delete(&t.id, &t.comments[0].id).unwrap(), None);
        assert!(r.load().unwrap().threads.is_empty());
    }

    #[test]
    fn message_lists_each_thread_with_its_code_and_conversation() {
        let mut t = Thread {
            id: "r-1".into(),
            status: Status::Open,
            anchor: anchor(2, &["let a = `b`;", "```"]),
            comments: vec![],
            created: 0.0,
            session_id: None,
            project: None,
            sent: None,
            resolved: None,
            extra: Map::new(),
        };
        for (author, body) in [(Author::User, "Rename a."), (Author::Agent, "To what?"), (Author::User, "count")] {
            t.comments.push(Comment {
                id: "c".into(),
                author,
                body: body.into(),
                created: 0.0,
                edited: None,
                session_id: None,
                extra: Map::new(),
            });
        }
        let moved = Place { state: PlaceState::Moved, start: 7, end: 8 };
        let gone = Place { state: PlaceState::Outdated, start: 2, end: 3 };
        let m = message(&[(t.clone(), moved), (t, gone)], &DiffRef::working_tree("main"));
        assert!(m.starts_with("Review comments on the diff main → working tree: 2 open threads."));
        assert!(m.contains("1. Thread r-1 · src/a.rs, lines 7-8 (new)\n````\nlet a = `b`;\n```\n````\nReviewer: Rename a.\nAgent: To what?\nReviewer: count"));
        assert!(m.contains("2. Thread r-1 · src/a.rs, lines 2-3 (new), outdated: the lines have changed since"));
    }

    #[test]
    fn store_paths_are_per_repository() {
        let a = store_path(Path::new("/home/me/app"));
        let b = store_path(Path::new("/work/app"));
        assert_ne!(a, b);
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("app-"));
        assert!(store_path(Path::new("/")).file_name().unwrap().to_string_lossy().starts_with("root-"));
    }

    #[test]
    fn side_text_reads_the_working_tree_and_commits() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let git = |args: &[&str]| {
            let ok =
                Command::new("git").arg("-C").arg(dir).args(args).output().map(|o| o.status.success()).unwrap_or(false);
            assert!(ok, "git {args:?}");
        };
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        git(&["init", "-q"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "T"]);
        std::fs::write(dir.join("f.txt"), "one\ntwo\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "first"]);
        std::fs::write(dir.join("f.txt"), "zero\none\ntwo\n").unwrap();
        assert!(in_git_repo(dir));
        let r = Reviews { repo: repo_root(dir), path: dir.join(".store.json") };
        let d = DiffRef::working_tree("HEAD");
        assert_eq!(r.side_text(Side::Old, "f.txt", &d).as_deref(), Some("one\ntwo\n"));
        assert_eq!(r.side_text(Side::New, "f.txt", &d).as_deref(), Some("zero\none\ntwo\n"));
        assert_eq!(r.side_text(Side::Old, "../f.txt", &d), None);
        let mut a = anchor(1, &["one"]);
        a.path = "f.txt".into();
        let t = r.add(a, "hm", None, None).unwrap();
        assert!(t.anchor.diff.base_commit.is_some(), "the base's commit is kept");
        let (_, p) = &r.placed(None, false).unwrap()[0];
        assert_eq!(*p, Place { state: PlaceState::Moved, start: 2, end: 2 });
        let old = DiffRef { base: "HEAD".into(), head: Some("HEAD".into()), ..Default::default() };
        assert_eq!(r.placed(Some(&old), false).unwrap()[0].1.state, PlaceState::Current);
        // The review page's sides: the working tree and the index.
        let w = DiffRef { base: "HEAD".into(), head: Some(crate::git::WORKTREE.into()), ..Default::default() };
        assert_eq!(r.side_text(Side::New, "f.txt", &w).as_deref(), Some("zero\none\ntwo\n"));
        let i = DiffRef { base: "HEAD".into(), head: Some(crate::git::INDEX.into()), ..Default::default() };
        assert_eq!(r.side_text(Side::New, "f.txt", &i).as_deref(), Some("one\ntwo\n"));
        assert_eq!(r.commit_of(crate::git::INDEX), None);
    }
}
