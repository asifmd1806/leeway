//! Threads: background sessions a session hands work to, which report back.
//!
//! A thread is an ordinary session with a parent link ([`crate::session::Meta::thread_of`]). Unlike a subagent
//! (see [`crate::subagent`]), which the model calls and waits for inside one turn, a thread runs in the background
//! while the session that started it (its parent) goes on; the person can open it, write to it, or stop it; it keeps
//! its own history; and each time one of its turns ends, its last reply goes to the parent as a report, which wakes
//! the parent.
//!
//! The parent gets four tools: [`START`], [`MESSAGE`], [`LIST`] and [`READ`]. Threads get none of them, so only the
//! parent starts threads. What the parent keeps about its threads is in its own folder:
//!
//! ```text
//! .state/threads.json   one link per thread: its id and title, and how far the parent has read it
//! .state/inbox.jsonl    reports and notes from its threads that the parent hasn't taken in yet
//! ```
//!
//! Reports wake the parent: the program that runs threads (the [`ThreadHost`]) starts a parent turn with them, or the
//! parent's running turn takes them in before its next model call. A note that the person wrote in a thread doesn't
//! wake the parent; it is added to the parent's next turn. Each turn of the parent starts with one status line per
//! thread when anything changed since it last saw them, so the parent knows where its threads stand without keeping
//! every report.
//!
//! Threads start in the parent's working folder; independent coding threads create their own worktree before
//! editing (see [`crate::worktree`]). Read-only threads can inspect the starting folder.

use crate::catalog::{self, HelperModel};
use crate::meter::Meter;
use crate::models_file::Helpers;
use crate::plugin::Registry;
use crate::session::{Meta, Session};
use crate::tool::{Tool, ToolContext, ToolSpec};
use crate::util::{flatten_whitespace, now};
use leeway_prompts::{context, render};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod outcome;
pub use outcome::{
    begin_task_attempt, current_task_attempt, current_task_outcome, invalidate_task_outcome, record_task_outcome,
    reserve_task_completion, set_complete_with_hook, set_task_run_id, task_lifecycle_known, task_receipts, TaskAttempt,
    TaskEvidence, TaskEvidenceKind, TaskOutcome, TaskReceipt,
};

pub const START: &str = "start_thread";
pub const MESSAGE: &str = "message_thread";
pub const LIST: &str = "list_threads";
pub const READ: &str = "read_thread";
pub const TOOLS: [&str; 4] = [START, MESSAGE, LIST, READ];

/// How a message from the parent starts, so the thread (and anyone reading it) can tell it from the person's.
pub const FROM_PARENT: &str = "[from the session that started this thread]";
/// How a message from another bot starts (see [`bot_message`]): `[from the bot NAME]`.
pub const FROM_BOT: &str = "[from the bot ";

/// A message from bot `from`, as the thread it asked for gets it.
pub fn bot_message(from: &str, text: &str) -> String {
    format!("{FROM_BOT}{from}]\n{text}")
}

/// A message from another bot read back: the bot's name and the message.
pub fn from_bot(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix(FROM_BOT)?;
    let (name, rest) = rest.split_once(']')?;
    Some((name, rest.trim_start()))
}

/// Whether `text` came from a session (the thread's parent, or a bot that asked for it), not the person.
pub fn from_a_session(text: &str) -> bool {
    text.starts_with(FROM_PARENT) || from_bot(text).is_some()
}

/// Added to the prompt of a thread another bot asked for, after [`thread_note`] (`prompts/threads/asked.md.jinja`).
pub fn asked_note(from: &str) -> String {
    crate::system_prompt::SystemPrompt { base_prompt: Some(""), asked_source: Some(from), ..Default::default() }
        .render()
}

/// For a thread another bot asked for: who asked (see [`asked_note`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    /// The asking bot's chat, which its answers go to.
    pub session: String,
    /// The asking bot's name.
    pub from: String,
    /// The name of the bot doing the work.
    pub to: String,
    /// Where the asking bot's chat is, when it is on another computer: its answers go there through the app on the
    /// person's computer (see [`crate::bot_mail`]), and `session` is that chat's id there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<crate::bot_mail::Route>,
}

/// The first line of each report in the parent's transcript: `[thread report] <id> <state> <title>`.
pub const REPORT_HEAD: &str = "[thread report]";
/// The start of the note that tells the parent where its threads stand.
pub const STATUS_NOTE: &str = "[harness] your threads:";

/// Added to a thread's system prompt (`prompts/threads/thread.md.jinja`).
pub fn thread_note() -> String {
    crate::system_prompt::SystemPrompt { base_prompt: Some(""), thread_source: true, ..Default::default() }.render()
}

/// What runs threads: the program hosting the session (the app runs them on background threads).
pub trait ThreadHost: Send + Sync {
    /// Have `thread` (a session id) take `text` as its next message, in the background: open and run its session if
    /// it isn't running, or add the message to its running turn. The first message of a new thread is its task.
    fn send(&self, thread: &str, text: &str) -> anyhow::Result<()>;
    /// A thread of `parent` sent a report: run a turn of `parent` that takes in its inbox, now or once its running
    /// turn ends. Nothing to do when the parent is running a turn that takes the inbox in on its own.
    fn wake(&self, parent: &str);
}

/// Where a thread stands, from its session's own state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Made, its first turn not started yet.
    Starting,
    Working,
    /// A tool call waits for the person's yes.
    Waiting,
    /// Its last turn ended with a reply.
    Done,
    /// Stopped by the person (or a limit) before its turn ended.
    Stopped,
    Failed,
}

impl State {
    pub fn as_str(&self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Working => "working",
            State::Waiting => "waiting on you",
            State::Done => "done",
            State::Stopped => "stopped",
            State::Failed => "failed",
        }
    }

    pub fn of(session: &Session, meta: &Meta) -> State {
        if session.is_running() {
            return if session.waiting().is_some() { State::Waiting } else { State::Working };
        }
        match meta.status.as_str() {
            "new" => State::Starting,
            // A turn that is marked running but holds no lock was cut off when its program stopped.
            "idle" | "done" => State::Done,
            "interrupted" | "running" | "stopped_max_turns" | "stopped_max_cost" | "stopped_by_hook" => State::Stopped,
            _ => State::Failed,
        }
    }
}

/// The parent's link to one thread.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub id: String,
    pub title: String,
    pub started: f64,
    /// The parent has read the thread's messages up to this time (journal time).
    pub read: f64,
}

/// The threads a session started (`.state/threads.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Links {
    pub threads: Vec<Link>,
    /// The status note the parent was last given, so it is given again only when something changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub noted: Option<String>,
}

fn links_path(parent: &Path) -> PathBuf {
    parent.join(".state").join("threads.json")
}

/// Held while the links are read, changed and written (see [`Links::update`]).
fn links_lock(parent: &Path) -> anyhow::Result<std::fs::File> {
    let state = parent.join(".state");
    std::fs::create_dir_all(&state)?;
    Ok(crate::persistence::lock(&state.join("threads.lock"))?)
}

impl Links {
    /// The links of the session in `parent` (empty when it started no threads), to read. To change them, use
    /// [`Links::update`].
    pub fn load(parent: &Path) -> Links {
        Links::read(parent).unwrap_or_default()
    }

    /// Empty when there is no file yet; an error when the file can't be read or isn't whole.
    fn read(parent: &Path) -> anyhow::Result<Links> {
        match std::fs::read(links_path(parent)) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Links::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Change the links of the session in `parent` with `f`. Several write them: the parent's own turn (its thread
    /// tools and status note), and for a bot's chat also a task the person adds, a request from another bot and a
    /// routine's run, some from another program. So the file is locked while it is read, changed and written, and
    /// nothing one writer added is lost to another. Malformed JSON is backed up beside it before replacement;
    /// read or lock errors abort the update.
    pub fn update<R>(parent: &Path, f: impl FnOnce(&mut Links) -> R) -> anyhow::Result<R> {
        let _held = links_lock(parent)?;
        let path = links_path(parent);
        let (mut links, broken) = match std::fs::read(&path) {
            Ok(raw) => match serde_json::from_slice::<Links>(&raw) {
                Ok(links) => (links, None),
                Err(_) => (Links::default(), Some(raw)),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Links::default(), None),
            Err(e) => return Err(e.into()),
        };
        let before = links.clone();
        let r = f(&mut links);
        if links != before {
            // Preserve malformed data before replacing it, without overwriting an earlier recovery snapshot.
            if let Some(raw) = broken {
                let mut backup = path.with_extension("json.broken");
                let mut n = 0;
                while backup.try_exists()? {
                    n += 1;
                    backup = path.with_extension(format!("json.broken.{n}"));
                }
                crate::persistence::write(&backup, &raw, crate::persistence::Policy::Private)?;
            }
            durable_write(&path, &serde_json::to_vec_pretty(&links)?)?;
        }
        Ok(r)
    }

    pub fn find(&self, id: &str) -> Option<&Link> {
        self.threads.iter().find(|l| l.id == id).or_else(|| {
            let mut hits = self.threads.iter().filter(|l| !id.is_empty() && l.id.starts_with(id));
            match (hits.next(), hits.next()) {
                (Some(l), None) => Some(l),
                _ => None,
            }
        })
    }
}

pub const CHANNEL_REACTIONS: &[&str] = &["👍", "👎", "✅", "❤️", "🎉", "👀"];

/// A dedicated channel task's immutable origin. The channel owns the operation and task identity;
/// the bot's ordinary parent thread still owns its lifecycle. Never infer a channel from a transcript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelOrigin {
    pub channel: String,
    pub root_message: String,
    pub request_message: String,
    pub bot: String,
    pub task: String,
    pub submitted_text: String,
    #[serde(default)]
    pub response_required: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChannelReport {
    pub origin: ChannelOrigin,
    pub t: f64,
    pub state: String,
    pub text: String,
    #[serde(default = "publish_by_default")]
    pub publish: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaction: Option<String>,
}

fn publish_by_default() -> bool {
    true
}

fn channel_origin_path(s: &Session) -> PathBuf {
    s.state_dir().join("channel-origin.json")
}

fn channel_report_path(s: &Session) -> PathBuf {
    s.state_dir().join("channel-report.json")
}

/// Install before submitting the dedicated task. An existing origin is never changed.
pub fn set_channel_origin(s: &Session, origin: &ChannelOrigin) -> anyhow::Result<()> {
    let meta = s.load_meta()?;
    if meta.session_id != origin.task
        || meta.project.as_deref() != Some(origin.bot.as_str())
        || (meta.thread_of.is_none() && !meta.channel_interaction)
    {
        anyhow::bail!("invalid channel task origin");
    }
    let path = channel_origin_path(s);
    if path.exists() {
        anyhow::bail!("channel origin already exists");
    }
    durable_write(&path, &serde_json::to_vec(origin)?)
}

pub fn channel_origin(s: &Session) -> anyhow::Result<Option<ChannelOrigin>> {
    match std::fs::read(channel_origin_path(s)) {
        Ok(raw) => Ok(Some(serde_json::from_slice(&raw)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn channel_report(s: &Session) -> anyhow::Result<Option<ChannelReport>> {
    match std::fs::read(channel_report_path(s)) {
        Ok(raw) => Ok(Some(serde_json::from_slice(&raw)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Save only the first terminal channel-directed turn. Later private turns and forks don't publish.
/// A failed/stopped turn exposes no raw tool error or private transcript; open the task for details.
pub(crate) fn record_channel_report(
    s: &Session,
    meta: &Meta,
    input: &str,
    state: State,
    reply: &str,
    private: bool,
) -> anyhow::Result<()> {
    let Some(origin) = channel_origin(s)? else { return Ok(()) };
    if meta.session_id != origin.task
        || meta.project.as_deref() != Some(origin.bot.as_str())
        || (meta.thread_of.is_none() && !meta.channel_interaction)
        || input != origin.submitted_text
        || channel_report(s)?.is_some()
    {
        return Ok(());
    }
    let mut outcome = state.as_str().to_string();
    // A scoped sentinel is an explicit choice not to post, never a human-visible bot reply.
    let reaction =
        if meta.channel_interaction && !private && state == State::Done && origin.response_required == Some(false) {
            reply
                .trim()
                .strip_prefix("CHANNEL_REACTION:")
                .map(str::trim)
                .or_else(|| CHANNEL_REACTIONS.contains(&reply.trim()).then_some(reply.trim()))
                .filter(|emoji| CHANNEL_REACTIONS.contains(emoji))
                .map(str::to_string)
        } else {
            None
        };
    let reaction_attempt = meta.channel_interaction
        && (reply.trim().starts_with("CHANNEL_REACTION:") || CHANNEL_REACTIONS.contains(&reply.trim()));
    let no_reply = reply.trim().is_empty() || reply.trim() == "NO_CHANNEL_REPLY" || reaction_attempt;
    let publish = !private && state == State::Done && !no_reply;
    if private {
        outcome = "result withheld · private input".into();
    } else if reaction.is_some() {
        outcome = "reacted".into();
    } else if state == State::Done && no_reply {
        outcome = if origin.response_required == Some(false) {
            "no reply".into()
        } else {
            "required response missing".into()
        };
    }
    let text = if publish {
        let mut text: String = reply.chars().take(4000).collect();
        if reply.chars().count() > 4000 {
            text.push_str(if meta.channel_interaction {
                "\n… (Channel reply truncated.)"
            } else {
                "\n… (Open task for the full response.)"
            });
        }
        text
    } else {
        String::new()
    };
    let report = ChannelReport { origin, t: now(), state: outcome, text, publish, reaction };
    durable_write(&channel_report_path(s), &serde_json::to_vec(&report)?)
}

/// Something a thread sent its parent (`.state/inbox.jsonl`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
    pub t: f64,
    pub thread: String,
    pub title: String,
    /// `report` (the thread's turn ended; wakes the parent), `person` (the person wrote in the thread), `asked` (a
    /// thread another bot asked for answered it; doesn't wake the parent) or `media` (a media job the session started
    /// finished; doesn't wake it).
    pub kind: String,
    /// The thread's state when it was sent (for a report).
    #[serde(default)]
    pub state: String,
    pub text: String,
}

impl Delivery {
    pub fn wakes(&self) -> bool {
        self.kind == "report"
    }
}

fn inbox_path(parent: &Path) -> PathBuf {
    parent.join(".state").join("inbox.jsonl")
}

/// An inbox envelope. Flattening preserves compatibility with older readers of Delivery JSON lines.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct InboxEntry {
    #[serde(default)]
    pub id: String,
    #[serde(flatten)]
    pub delivery: Delivery,
}

fn inbox_entry(line: &str) -> Option<InboxEntry> {
    let mut entry: InboxEntry = serde_json::from_str(line).ok()?;
    // Older persisted inboxes have no ID. Keep their original serialized record as a stable receipt.
    if entry.id.is_empty() {
        entry.id = format!("legacy:{line}");
    }
    Some(entry)
}

/// Held while the inbox is read or changed. Never proceed unlocked when acquiring the lock fails.
fn inbox_lock(parent: &Path) -> anyhow::Result<std::fs::File> {
    Ok(crate::persistence::lock(&parent.join(".state").join("inbox.lock"))?)
}

/// Replace a small state file without exposing a partially written record to another process.
pub(crate) fn durable_write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    Ok(crate::persistence::write(path, bytes, crate::persistence::Policy::Preserve)?)
}

fn inbox_raw(parent: &Path) -> anyhow::Result<String> {
    match std::fs::read_to_string(inbox_path(parent)) {
        Ok(raw) => Ok(raw),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

/// Add a report durably, preserving the existing records if its write fails.
pub fn deliver(parent: &Path, d: &Delivery) -> anyhow::Result<()> {
    deliver_with_id(parent, d, &crate::util::new_session_id())
}

/// Accept a report with a stable transport ID. If it was already consumed, transcript receipts suppress replay.
/// IDs from other transports must be namespaced by the caller.
pub fn deliver_with_id(parent: &Path, d: &Delivery, id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!id.is_empty(), "empty delivery ID");
    let _held = inbox_lock(parent)?;
    let mut raw = inbox_raw(parent)?;
    if let Some(existing) = raw.lines().filter_map(inbox_entry).find(|entry| entry.id == id) {
        anyhow::ensure!(existing.delivery == *d, "delivery ID reused with different content");
        return Ok(());
    }
    if !raw.is_empty() && !raw.ends_with('\n') {
        raw.push('\n');
    }
    let entry = InboxEntry { id: id.to_string(), delivery: d.clone() };
    raw.push_str(&serde_json::to_string(&entry)?);
    raw.push('\n');
    durable_write(&inbox_path(parent), raw.as_bytes())
}

/// Read pending inbox records without acknowledging them.
pub(crate) fn peek_inbox(parent: &Path) -> anyhow::Result<Vec<InboxEntry>> {
    let _held = inbox_lock(parent)?;
    Ok(inbox_raw(parent)?.lines().filter_map(inbox_entry).collect())
}

/// Acknowledge only records whose receipt was durably committed. A concurrently arriving record is retained.
/// Leave unparseable records intact for diagnosis instead of dropping the entire mailbox.
pub(crate) fn ack_inbox(parent: &Path, ids: &[String]) -> anyhow::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let _held = inbox_lock(parent)?;
    let raw = inbox_raw(parent)?;
    let remaining: String = raw
        .split_inclusive('\n')
        .filter(|line| inbox_entry(line.trim_end_matches(['\r', '\n'])).is_none_or(|e| !ids.contains(&e.id)))
        .collect();
    if remaining != raw {
        durable_write(&inbox_path(parent), remaining.as_bytes())?;
    }
    Ok(())
}

/// Legacy destructive helper for callers that explicitly consume all records. The agent uses peek/ack instead.
pub fn take_inbox(parent: &Path) -> Vec<Delivery> {
    let Ok(_held) = inbox_lock(parent) else { return vec![] };
    let Ok(raw) = inbox_raw(parent) else { return vec![] };
    let entries: Vec<_> = raw.lines().filter_map(inbox_entry).collect();
    if entries.is_empty() {
        return vec![];
    }
    let remaining: String =
        raw.split_inclusive('\n').filter(|line| inbox_entry(line.trim_end_matches(['\r', '\n'])).is_none()).collect();
    if durable_write(&inbox_path(parent), remaining.as_bytes()).is_err() {
        return vec![];
    }
    entries.into_iter().map(|e| e.delivery).collect()
}

pub fn has_reports(parent: &Path) -> bool {
    peek_inbox(parent).is_ok_and(|entries| entries.iter().any(|e| e.delivery.wakes()))
}

pub fn has_media(parent: &Path) -> bool {
    peek_inbox(parent).is_ok_and(|entries| entries.iter().any(|e| e.delivery.kind == "media"))
}

/// The text of one report, as the parent's transcript holds it.
pub fn report_text(d: &Delivery) -> String {
    format!("{REPORT_HEAD} {} {} {}\n{}", d.thread, d.state, d.title, d.text.trim())
}

/// A parent's report entry read back: thread id, state, title and text (for displays).
pub fn parse_reports(text: &str) -> Vec<(String, String, String, String)> {
    let mut out: Vec<(String, String, String, String)> = vec![];
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(REPORT_HEAD) {
            let mut parts = rest.trim().splitn(2, ' ');
            let id = parts.next().unwrap_or("").to_string();
            let rest = parts.next().unwrap_or("");
            // The state can be two words ("waiting on you").
            let (state, title) =
                [State::Waiting, State::Starting, State::Working, State::Done, State::Stopped, State::Failed]
                    .iter()
                    .find_map(|s| rest.strip_prefix(s.as_str()).map(|t| (s.as_str().to_string(), t.trim().to_string())))
                    .unwrap_or_else(|| (String::new(), rest.trim().to_string()));
            out.push((id, state, title, String::new()));
        } else if let Some(last) = out.last_mut() {
            if !last.3.is_empty() {
                last.3.push('\n');
            }
            last.3.push_str(line);
        }
    }
    out
}

/// The sessions root a session's folder is in.
fn root_of(session_dir: &Path) -> PathBuf {
    session_dir.parent().map(Path::to_path_buf).unwrap_or_else(Session::root)
}

/// A thread's session, by id, next to its parent's.
fn thread_session(parent_dir: &Path, id: &str) -> Option<(Session, Meta)> {
    let s = Session::find_exact(&root_of(parent_dir), id)?;
    let m = s.load_meta().ok()?;
    Some((s, m))
}

/// One thread as the parent's tools and the app show it.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
pub struct Info {
    pub id: String,
    pub title: String,
    pub state: State,
    pub started: f64,
    pub updated: f64,
    /// The start of its last report.
    pub last: Option<String>,
    /// Messages the parent hasn't read (the thread's and the person's).
    pub unread: usize,
    /// What it waits on the person for, when it does.
    pub waiting: Option<crate::session::Waiting>,
    /// What it is doing now, while it runs (see [`crate::session::Doing`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<crate::session::Doing>,
    pub cost: Option<f64>,
    /// How far its plan is, when it keeps one (see [`crate::plan`]).
    pub plan: Option<crate::plan::Progress>,
    /// The current task is resolved by a verified outcome or an explicit manual completion.
    #[serde(default)]
    pub complete: bool,
    /// The current attempt's identity, even if interrupted before an outcome could be recorded. Legacy tasks omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    /// This task uses the explicit lifecycle, including unavailable/corrupt or reopened state.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lifecycle_known: bool,
    /// The current attempt's explicit terminal outcome, absent for legacy tasks or in-progress attempts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TaskReceipt>,
}

// How a task (a thread) began, as its hooks are told (`source`), kept in the thread's own session when it is made.
/// The person added it.
pub const SOURCE_PERSON: &str = "person";
/// The session that started it asked for it.
pub const SOURCE_CHAT: &str = "chat";
/// A run of a bot's routine.
pub const SOURCE_ROUTINE: &str = "routine";
/// Another bot asked for it.
pub const SOURCE_BOT: &str = "bot";

fn source_path(s: &Session) -> PathBuf {
    s.state_dir().join("task_source")
}

/// How the task `s` began (one of the `SOURCE_` names). A thread made before this was kept goes by its meta.
pub fn task_source(s: &Session, m: &Meta) -> String {
    match std::fs::read_to_string(source_path(s)) {
        Ok(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ if m.asked_by.is_some() => SOURCE_BOT.into(),
        _ if m.schedule.is_some() => SOURCE_ROUTINE.into(),
        _ => SOURCE_CHAT.into(),
    }
}

/// What the task hooks (`TaskCreated`, `TaskReadyForReview`, `TaskCompleted`) are told about the task `s`, and what
/// their matcher is tried on (its `source`): its id, title and first message, how it began, its project (the bot, for
/// a bot's task) and the session that started it.
pub fn hook_fields(s: &Session, m: &Meta) -> (String, Value) {
    let source = task_source(s, m);
    let description = std::fs::read_to_string(s.task_path()).ok().filter(|t| !t.trim().is_empty());
    let project = m.project.as_deref().and_then(|id| {
        let store = crate::project::Projects::load(&crate::project::default_path()).ok()?;
        store.get(id).map(|p| (p.name.clone(), p.is_bot()))
    });
    let fields = json!({
        "task_id": m.session_id,
        "task_subject": m.title,
        "task_description": description,
        "source": source,
        "project": project.as_ref().map(|(name, _)| name),
        "bot": project.as_ref().filter(|(_, bot)| *bot).map(|(name, _)| name),
        "asked_by": m.asked_by.as_ref().map(|a| a.from.clone()),
        "parent_session_id": m.thread_of,
    });
    (source, fields)
}

/// Where the time the person marked a thread complete is kept, in the thread's own session.
fn complete_path(s: &Session) -> PathBuf {
    s.state_dir().join("complete.json")
}

/// Whether the current task is resolved: a verified/accepted attempt, or a still-valid legacy manual mark.
pub fn is_complete(s: &Session, m: &Meta) -> bool {
    outcome::completion_view(s, m).0
}

/// Mark a legacy task complete, or reopen a completed task. New explicit review acceptance passes its attempt
/// through [`set_complete_with_hook`], which also serializes the veto hook and rejects stale decisions.
pub fn set_complete(s: &Session, complete: bool) -> anyhow::Result<()> {
    set_complete_with_hook(s, complete, None, |_| Ok(()))
}

/// The threads the session in `parent` started, oldest first.
pub fn list(parent: &Path) -> Vec<Info> {
    let links = Links::load(parent);
    links
        .threads
        .iter()
        .filter_map(|l| {
            let (s, m) = thread_session(parent, &l.id)?;
            // What the parent wrote itself isn't news to it.
            let unread = messages(&s, l.read).iter().filter(|m| m.from != "parent").count();
            let (complete, outcome, attempt_id, lifecycle_known) = outcome::completion_view(&s, &m);
            Some(Info {
                id: l.id.clone(),
                title: m.title.clone().unwrap_or_else(|| l.title.clone()),
                state: State::of(&s, &m),
                started: l.started,
                updated: m.updated,
                last: m.last_reply.clone(),
                unread,
                waiting: s.waiting(),
                doing: s.doing(),
                cost: m.meter.cost_known.then_some(m.meter.cost_usd),
                plan: crate::plan::Plan::load(&s.dir).map(|p| p.progress()),
                complete,
                attempt_id,
                lifecycle_known,
                outcome,
            })
        })
        .collect()
}

/// A message of a thread, as [`READ`] shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub t: f64,
    /// `parent`, `person`, `bot` (the bot that asked for it) or `thread`.
    pub from: &'static str,
    pub text: String,
}

/// The thread's messages after time `after`: its task, what the parent and the person wrote, and its replies (not
/// its tool calls). Read from its journal, which compaction leaves alone.
pub fn messages(s: &Session, after: f64) -> Vec<Message> {
    let mut out = vec![];
    let Ok(raw) = std::fs::read_to_string(s.journal_path()) else { return out };
    let mut first = true;
    for line in raw.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let t = v["t"].as_f64().unwrap_or(0.0);
        let kind = v["kind"].as_str().unwrap_or("");
        let (from, text) = match kind {
            "start" if first => {
                first = false;
                let task = std::fs::read_to_string(s.task_path()).unwrap_or_default();
                match from_bot(&task) {
                    Some((_, rest)) => ("bot", rest.trim().to_string()),
                    None => ("parent", task.strip_prefix(FROM_PARENT).unwrap_or(&task).trim().to_string()),
                }
            }
            "user" | "steer" => {
                let text = v["text"].as_str().unwrap_or("").to_string();
                match (text.strip_prefix(FROM_PARENT), from_bot(&text)) {
                    (Some(rest), _) => ("parent", rest.trim().to_string()),
                    (None, Some((_, rest))) => ("bot", rest.trim().to_string()),
                    (None, None) => ("person", text),
                }
            }
            "assistant" => ("thread", v["text"].as_str().unwrap_or("").to_string()),
            _ => continue,
        };
        if t > after && !text.trim().is_empty() {
            out.push(Message { t, from, text });
        }
    }
    out
}

/// The status note for a parent, when its threads' state changed since it was last given one (and records it as
/// given). None when nothing changed or it has no threads.
pub fn status_note(parent: &Path) -> Option<String> {
    if Links::load(parent).threads.is_empty() {
        return None;
    }
    let mut lines = vec![STATUS_NOTE.to_string()];
    for i in list(parent) {
        let last = i.last.as_deref().map(|l| format!(": {}", one_line(l, 120))).unwrap_or_default();
        let unread = if i.unread > 0 { format!(", {} unread", i.unread) } else { String::new() };
        let state = if i.complete {
            if i.outcome.as_ref().is_some_and(TaskReceipt::verified) {
                "verified complete"
            } else if i.outcome.as_ref().is_some_and(|r| r.accepted_at.is_some()) {
                "review accepted by the person"
            } else {
                "marked complete by the person"
            }
        } else if i.state == State::Done {
            if i.outcome.as_ref().is_some_and(|r| r.completion_error.is_some() || r.accepted_at.is_some()) {
                "outcome blocked"
            } else {
                match i.outcome.as_ref().map(|r| &r.outcome) {
                    Some(TaskOutcome::Review { .. }) => "ready for review",
                    Some(TaskOutcome::Input { .. }) => "waiting for input",
                    Some(TaskOutcome::Blocked { .. } | TaskOutcome::Verified { .. }) => "outcome blocked",
                    None if i.lifecycle_known => "outcome unverified",
                    None => i.state.as_str(),
                }
            }
        } else {
            i.state.as_str()
        };
        lines.push(format!("- \"{}\" ({}): {state}{unread}{last}", i.title, i.id));
    }
    let note = lines.join("\n");
    // Only the note given is recorded, on the links as they are now: a thread added meanwhile stays.
    let new = Links::update(parent, |links| {
        if links.noted.as_deref() == Some(note.as_str()) {
            return false;
        }
        links.noted = Some(note.clone());
        true
    });
    match new {
        Ok(false) => None,
        _ => Some(note),
    }
}

/// Forget the status note given last, so the next turn gets one again (after compaction took it out).
pub fn forget_status_note(parent: &Path) {
    let _ = Links::update(parent, |links| links.noted = None);
}

fn one_line(text: &str, max: usize) -> String {
    let flat = flatten_whitespace(text);
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}…", flat.chars().take(max).collect::<String>())
    }
}

/// The question a reply ends with, when its last line asks one: that line's last sentence.
pub fn question_of(reply: &str) -> Option<String> {
    let line = reply.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let line = line.trim_start_matches(['-', '*', '#', '>', ' ']).trim_end_matches(['*', '_']);
    let body = line.strip_suffix('?')?;
    let start = [". ", "! ", "? "].iter().filter_map(|p| body.rfind(p).map(|i| i + 2)).max().unwrap_or(0);
    let q = body[start..].trim().trim_start_matches(['*', '_']);
    (!q.is_empty()).then(|| one_line(&format!("{q}?"), 200))
}

/// What a thread's turn ending sends: its reply as a report, and the start of the reply kept in its meta. `meta` is
/// the thread's. The report goes to its parent, which it wakes; for a thread another bot asked for, it goes to that
/// bot's chat instead, which it wakes, and the parent gets it as a note; when that bot is on another computer, it goes
/// to this computer's outbox for the app to take there (see [`crate::bot_mail`]). Returns the session to wake here.
pub fn report(thread: &Session, meta: &mut Meta, state: State, reply: &str) -> Option<String> {
    let parent = meta.thread_of.clone()?;
    let root = root_of(&thread.dir);
    let parent_dir = root.join(&parent);
    if !parent_dir.is_dir() {
        return None;
    }
    let text = if reply.trim().is_empty() {
        "(the thread's turn ended without a reply)".to_string()
    } else {
        reply.to_string()
    };
    meta.last_reply = Some(text.chars().take(500).collect());
    meta.asks = question_of(&text);
    let title = meta.title.clone().unwrap_or_default();
    let d = Delivery {
        t: now(),
        thread: meta.session_id.clone(),
        title: title.clone(),
        kind: "report".into(),
        state: state.as_str().into(),
        text,
    };
    if let Some(asked) = &meta.asked_by {
        let topic = title.strip_prefix(&format!("{}: ", asked.from)).unwrap_or(&title);
        if let Some(route) = &asked.route {
            // The asking bot is on another computer: the answer goes there through the app.
            let answer = Delivery { title: format!("{}: {topic}", asked.to), ..d.clone() };
            let letter = crate::bot_mail::Letter::Report { route: route.clone(), delivery: answer };
            if crate::bot_mail::post(&letter).is_ok() {
                let _ = deliver(&parent_dir, &Delivery { kind: "asked".into(), text: one_line(&d.text, 400), ..d });
                return None;
            }
        }
        let asker = root.join(&asked.session);
        if asked.route.is_none() && asker.is_dir() {
            let answer = Delivery { title: format!("{}: {topic}", asked.to), ..d.clone() };
            if deliver(&asker, &answer).is_ok() {
                let _ = deliver(&parent_dir, &Delivery { kind: "asked".into(), text: one_line(&d.text, 400), ..d });
                return Some(asked.session.clone());
            }
        }
    }
    deliver(&parent_dir, &d).ok()?;
    Some(parent)
}

/// The person wrote `text` in a thread: tell its parent with its next turn (without waking it).
pub fn note_person_message(thread: &Session, meta: &Meta, text: &str) {
    let Some(parent) = &meta.thread_of else { return };
    let parent_dir = root_of(&thread.dir).join(parent);
    if !parent_dir.is_dir() {
        return;
    }
    let d = Delivery {
        t: now(),
        thread: meta.session_id.clone(),
        title: meta.title.clone().unwrap_or_default(),
        kind: "person".into(),
        state: String::new(),
        text: one_line(text, 400),
    };
    let _ = deliver(&parent_dir, &d);
}

/// The meters of the threads the session in `parent` started (to count their spending as the parent's). `skip`: a
/// thread to leave out.
pub fn thread_meters(parent: &Path, skip: Option<&str>) -> Vec<Meter> {
    Links::load(parent)
        .threads
        .iter()
        .filter(|l| Some(l.id.as_str()) != skip)
        .filter_map(|l| thread_session(parent, &l.id).map(|(_, m)| m.meter))
        .collect()
}

// Channel conversations can start or update actual work for the addressed bot. Only tasks
// created from the same public discussion are visible to this scoped tool. The normal bot chat
// owns the work and receives the normal task reports; a hidden interaction does not become a task.
const CHANNEL_TASK_TOOL: &str = "channel_task";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ChannelTaskScope {
    channel: String,
    root_message: String,
    bot: String,
}
fn channel_task_scope(s: &Session) -> Option<ChannelTaskScope> {
    serde_json::from_slice(&std::fs::read(s.state_dir().join("channel-work.json")).ok()?).ok()
}
struct ChannelTaskTool(Arc<dyn ThreadHost>);
impl Tool for ChannelTaskTool {
    fn harmless(&self, _: &Value) -> bool {
        true
    }
    fn spec(&self) -> ToolSpec {
        ToolSpec { name: CHANNEL_TASK_TOOL.into(), description: "Manage real background work for this bot in this specific channel discussion. List existing work first when a follow-up could refer to it. Start only meaningful work, not a question or ordinary conversation. Update a same-thread task when appropriate. Normal bot task lifecycle and approvals apply.".into(),
            parameters: json!({"type":"object","properties":{
                "operation":{"type":"string","enum":["list","start","update"]},
                "title":{"type":"string","description":"Brief task title for start"},
                "message":{"type":"string","description":"Complete task or additional instruction, with relevant public context"},
                "task":{"type":"string","description":"Same-thread task ID from list, for update"}
            },"required":["operation"]}) }
    }
    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let current = Session::open(ctx.session_dir).map_err(|e| e.to_string())?;
        let meta = current.load_meta().map_err(|e| e.to_string())?;
        if !meta.channel_interaction {
            return Err("Not an addressed channel conversation.".into());
        }
        let origin = channel_origin(&current).map_err(|e| e.to_string())?.ok_or("Missing channel origin")?;
        let scope = ChannelTaskScope { channel: origin.channel, root_message: origin.root_message, bot: origin.bot };
        if meta.project.as_deref() != Some(scope.bot.as_str()) {
            return Err("Wrong channel bot.".into());
        }
        let store = crate::project::Projects::load(&crate::project::default_path()).map_err(|e| e.to_string())?;
        let project = store.find(&scope.bot).map_err(|e| e.to_string())?;
        if !project.is_bot() || !project.workdir.is_local() {
            return Err("Channel tasks are local only.".into());
        }
        let bot = crate::bot::Bot::load(project).map_err(|e| e.to_string())?;
        if bot.paused {
            return Err("The bot is paused.".into());
        }
        let root = root_of(ctx.session_dir);
        let parent = bot.chat.and_then(|id| Session::find_exact(&root, &id)).ok_or("The bot's chat is unavailable")?;
        let pm = parent.load_meta().map_err(|e| e.to_string())?;
        if pm.project.as_deref() != Some(scope.bot.as_str()) || pm.thread_of.is_some() || pm.channel_interaction {
            return Err("Invalid bot chat.".into());
        }
        let links = Links::load(&parent.dir);
        let scoped = |id: &str| -> Option<Session> {
            links.find(id)?;
            let task = Session::find_exact(&root, id)?;
            let m = task.load_meta().ok()?;
            (m.thread_of.as_deref() == Some(pm.session_id.as_str())
                && m.project.as_deref() == Some(scope.bot.as_str())
                && channel_task_scope(&task).as_ref() == Some(&scope))
            .then_some(task)
        };
        match arg(args, "operation") {
            "list" => {
                let rows: Vec<_> = links
                    .threads
                    .iter()
                    .filter_map(|l| {
                        let task = scoped(&l.id)?;
                        let m = task.load_meta().ok()?;
                        Some(json!({"task":l.id,"title":l.title,"state":State::of(&task,&m).as_str()}))
                    })
                    .collect();
                Ok(json!(rows).to_string())
            }
            "start" => {
                let message = arg(args, "message");
                if message.is_empty() {
                    return Err("A task needs instructions.".into());
                }
                let config = thread_config(ctx.config, None, ctx.workdir);
                let task = Session::create_with(&root, ctx.workdir, &config, true).map_err(|e| e.to_string())?;
                let title = crate::title::tidy(arg(args, "title")).unwrap_or_else(|| "Channel work".into());
                durable_write(
                    &task.state_dir().join("channel-work.json"),
                    &serde_json::to_vec(&scope).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                adopt(&parent.dir, &pm, &task, &title, crate::title::TitleSource::Model).map_err(|e| e.to_string())?;
                let id = task.load_meta().map_err(|e| e.to_string())?.session_id;
                self.0
                    .send(&id, &format!("{FROM_PARENT}\n{message}"))
                    .map_err(|e| format!("Task {id} created; handoff uncertain: {e}"))?;
                Ok(format!(
                    "Started task {id} on the bot's task board. It reports to the bot's chat. Do not claim its result until verified."
                ))
            }
            "update" => {
                let id = arg(args, "task");
                let message = arg(args, "message");
                if message.is_empty() || scoped(id).is_none() {
                    return Err("Choose existing work from this channel thread and provide instructions.".into());
                }
                self.0
                    .send(id, &format!("{FROM_PARENT}\n{message}"))
                    .map_err(|e| format!("Task update uncertain: {e}"))?;
                Ok(format!("Sent additional instructions to task {id}."))
            }
            _ => Err("Choose list, start, or update.".into()),
        }
    }
}

/// Give the parent the thread tools when `threads` is on, the program hosts threads and the session isn't a thread
/// itself; take them away otherwise.
pub fn install(registry: &mut Registry, config: &crate::Config, meta: &Meta) {
    for name in TOOLS {
        registry.remove_tool(name);
    }
    let Some(host) = registry.thread_host() else { return };
    if meta.channel_interaction {
        registry.add_tool(Arc::new(ChannelTaskTool(host)));
        return;
    }
    if !config.threads || meta.thread_of.is_some() {
        return;
    }
    let helpers = Helpers::new(config, registry);
    let shared = Arc::new(Shared { host, helpers });
    registry.add_tool(Arc::new(StartTool(shared.clone())));
    registry.add_tool(Arc::new(MessageTool(shared.clone())));
    registry.add_tool(Arc::new(ListTool));
    registry.add_tool(Arc::new(ReadTool));
}

struct Shared {
    host: Arc<dyn ThreadHost>,
    /// The models a thread can run on.
    helpers: Helpers,
}

struct StartTool(Arc<Shared>);
struct MessageTool(Arc<Shared>);
struct ListTool;
struct ReadTool;

fn parent_meta(ctx: &ToolContext<'_>) -> Result<Meta, String> {
    Session::open(ctx.session_dir)
        .and_then(|s| s.load_meta())
        .map_err(|e| format!("could not read this session: {e:#}"))
}

/// The settings a thread of a session with `parent` gets: the session's own, on `model` when one was picked, working
/// in `workdir`. A thread on another model is still a whole session the person follows, so it keeps its parent's
/// plan, artifacts and canvas (a subagent on that model has none of them); only starting threads of its own is off.
fn thread_config(parent: &crate::Config, model: Option<&HelperModel>, workdir: &Path) -> crate::Config {
    let mut config = match model {
        Some(choice)
            if choice.provider != parent.provider
                || choice.model != parent.model
                || choice.reasoning_effort != parent.reasoning_effort =>
        {
            let mut c = catalog::subagent_config(parent, choice);
            c.subagents = parent.subagents;
            c.plan = parent.plan;
            c.artifacts = parent.artifacts;
            c.artifacts_auto = parent.artifacts_auto;
            c.canvas = parent.canvas;
            c
        }
        _ => parent.clone(),
    };
    config.threads = false;
    config.workdir = Some(workdir.to_path_buf());
    config
}

/// Make a thread of the session in `ctx` (its session folder, link and prompt), without starting it. Returns its id.
pub fn create(ctx: &ToolContext<'_>, title: &str, model: Option<&HelperModel>) -> Result<String, String> {
    let parent = parent_meta(ctx)?;
    if parent.thread_of.is_some() {
        return Err("a thread can't start threads; only the session that started it can".into());
    }
    let config = thread_config(ctx.config, model, ctx.workdir);
    let root = root_of(ctx.session_dir);
    let s = Session::create_with(&root, ctx.workdir, &config, true)
        .map_err(|e| format!("could not make the thread's session: {e:#}"))?;
    let title = crate::title::tidy(title).unwrap_or_else(|| "Thread".into());
    adopt(ctx.session_dir, &parent, &s, &title, crate::title::TitleSource::Model).map_err(|e| format!("{e:#}"))?;
    Ok(s.load_meta().map_err(|e| e.to_string())?.session_id)
}

/// Make the new session `s` a thread of the session in `parent_dir` (whose meta is `parent`): the thread note in its
/// prompt, its parent link, project and title in its meta, and a link in the parent's list. Its first turn must not
/// have started. The scheduler uses this for a bot's routine runs, which are threads of the bot's chat.
pub fn adopt(
    parent_dir: &Path,
    parent: &Meta,
    s: &Session,
    title: &str,
    title_by: crate::title::TitleSource,
) -> anyhow::Result<()> {
    if parent.thread_of.is_some() {
        anyhow::bail!("a thread can't have threads");
    }
    let prompt = std::fs::read_to_string(s.prompt_path()).unwrap_or_default();
    let note = thread_note();
    if !prompt.ends_with(&note) {
        let prompt = crate::system_prompt::SystemPrompt {
            base_prompt: Some(&prompt),
            thread_source: true,
            ..Default::default()
        }
        .render();
        std::fs::write(s.prompt_path(), prompt)?;
    }
    let meta = s.load_meta()?;
    let source = match title_by {
        crate::title::TitleSource::Task => SOURCE_PERSON,
        crate::title::TitleSource::Model => SOURCE_CHAT,
        crate::title::TitleSource::Person if meta.asked_by.is_some() => SOURCE_BOT,
        crate::title::TitleSource::Person if meta.schedule.is_some() => SOURCE_ROUTINE,
        crate::title::TitleSource::Person => SOURCE_PERSON,
    };
    let id = meta.session_id.clone();
    s.save_meta(&Meta {
        thread_of: Some(parent.session_id.clone()),
        project: parent.project.clone(),
        title: Some(title.to_string()),
        title_by,
        ..meta
    })?;
    std::fs::create_dir_all(s.state_dir())?;
    std::fs::write(source_path(s), source)?;
    let t = now();
    Links::update(parent_dir, |links| links.threads.push(Link { id, title: title.to_string(), started: t, read: t }))
        .map_err(|e| anyhow::anyhow!("could not record the thread: {e:#}"))?;
    Ok(())
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// The parent's link to the thread `id` names (its own threads only).
fn own_link(ctx: &ToolContext<'_>, id: &str) -> Result<Link, String> {
    Links::load(ctx.session_dir)
        .find(id)
        .cloned()
        .ok_or_else(|| format!("no thread {id:?} of this session; {LIST} shows its threads"))
}

impl Tool for StartTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: START.into(),
            description: render(
                "tools/start_thread.md.jinja",
                context! { subagent => crate::subagent::NAME, helpers => self.0.helpers.description() },
            ),
            parameters: self.parameters(),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        self.start(args, ctx)
    }
}

impl StartTool {
    fn parameters(&self) -> Value {
        let mut p = json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "A short name for the thread, a few words."},
                    "task": {"type": "string", "description": "The whole task, written for someone who hasn't seen this conversation: what to do, where, which files are its own, and what to report."}
                },
                "required": ["title", "task"]
        });
        self.0.helpers.add_parameters(&mut p);
        p
    }

    fn start(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let task = arg(args, "task");
        if task.is_empty() {
            return Err(format!("{START}: `task` is empty; no thread was started"));
        }
        let opt = |k: &str| Some(arg(args, k)).filter(|v| !v.is_empty());
        let (model, note) = if self.0.helpers.choosing() {
            let (m, n) = self.0.helpers.choose(opt("model"), opt("effort")).map_err(|e| format!("{START}: {e}"))?;
            (Some(m), n)
        } else {
            (None, None)
        };
        let id = create(ctx, arg(args, "title"), model.as_ref()).map_err(|e| format!("{START}: {e}"))?;
        self.0
            .host
            .send(&id, &format!("{FROM_PARENT}\n{task}"))
            .map_err(|e| format!("{START}: the thread {id} was made but couldn't start: {e:#}"))?;
        let on = model
            .map(|m| {
                format!(
                    " on {}/{}{}",
                    m.provider,
                    m.model,
                    m.reasoning_effort.map(|e| format!(", effort {e}")).unwrap_or_default()
                )
            })
            .unwrap_or_default();
        let note = note.map(|n| format!(" ({n})")).unwrap_or_default();
        Ok(format!(
            "Started thread {id}{on}{note}. It works in the background and its report arrives as a message when its \
             turn ends; carry on meanwhile."
        ))
    }
}

impl Tool for MessageTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: MESSAGE.into(),
            description: render("tools/message_thread.md.jinja", context! { start_thread => START }),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "The thread's id."},
                    "message": {"type": "string"}
                },
                "required": ["id", "message"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let link = own_link(ctx, arg(args, "id")).map_err(|e| format!("{MESSAGE}: {e}"))?;
        let message = arg(args, "message");
        if message.is_empty() {
            return Err(format!("{MESSAGE}: `message` is empty; nothing was sent"));
        }
        self.0
            .host
            .send(&link.id, &format!("{FROM_PARENT}\n{message}"))
            .map_err(|e| format!("{MESSAGE}: couldn't send to {}: {e:#}", link.id))?;
        Ok(format!("Sent to thread \"{}\" ({}). Its report will arrive as a message.", link.title, link.id))
    }
}

impl Tool for ListTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: LIST.into(),
            description: render("tools/list_threads.md.jinja", ()),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let all = list(ctx.session_dir);
        if all.is_empty() {
            return Ok("This session has started no threads.".into());
        }
        let lines: Vec<String> = all
            .iter()
            .map(|i| {
                let last =
                    i.last.as_deref().map(|l| format!("\n  last report: {}", one_line(l, 300))).unwrap_or_default();
                let waiting =
                    i.waiting.as_ref().map(|w| format!(" (asks to run {}: {})", w.tool, w.what)).unwrap_or_default();
                let plan = i
                    .plan
                    .as_ref()
                    .map(|p| {
                        let now = p.now.as_deref().map(|n| format!(", now: {}", one_line(n, 120))).unwrap_or_default();
                        format!(", plan {} of {} done{now}", p.done, p.total)
                    })
                    .unwrap_or_default();
                format!("- {} \"{}\": {}{waiting}{plan}, {} unread{last}", i.id, i.title, i.state.as_str(), i.unread)
            })
            .collect();
        Ok(lines.join("\n"))
    }
}

impl Tool for ReadTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: READ.into(),
            description: render("tools/read_thread.md.jinja", ()),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "The thread's id."},
                    "all": {"type": "boolean", "description": "Read every message, not only the unread ones."}
                },
                "required": ["id"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let link = own_link(ctx, arg(args, "id")).map_err(|e| format!("{READ}: {e}"))?;
        let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
        let (s, m) =
            thread_session(ctx.session_dir, &link.id).ok_or_else(|| format!("{READ}: thread {} is gone", link.id))?;
        let msgs = messages(&s, if all { 0.0 } else { link.read });
        let state = State::of(&s, &m);
        let mut out = format!(
            "Thread \"{}\" ({}), {}. {} message(s){}:",
            link.title,
            link.id,
            state.as_str(),
            msgs.len(),
            if all { "" } else { " since you last read it" }
        );
        for msg in &msgs {
            let who = match msg.from {
                "parent" => "you",
                "person" => "the person",
                "bot" => "the bot that asked",
                _ => "thread",
            };
            out.push_str(&format!("\n\n[{who}]\n{}", msg.text.trim()));
        }
        if let Some(last) = msgs.last() {
            let _ = Links::update(ctx.session_dir, |links| {
                if let Some(l) = links.threads.iter_mut().find(|l| l.id == link.id) {
                    l.read = l.read.max(last.t);
                }
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_preview_keeps_its_character_limit_and_ellipsis() {
        assert_eq!(one_line(" \t", 0), "");
        assert_eq!(one_line("a", 0), "…");
        assert_eq!(one_line(" é\n世界 ", 4), "é 世界");
        assert_eq!(one_line(" é\n世界 ", 3), "é 世…");
        for max in [120, 200, 300, 400] {
            let long = "🙂".repeat(max + 1);
            assert_eq!(one_line(&long, max), format!("{}…", "🙂".repeat(max)));
        }
    }

    #[test]
    fn links_written_at_once_all_stay() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().to_path_buf();
        std::thread::scope(|scope| {
            for w in 0..8 {
                let parent = &parent;
                scope.spawn(move || {
                    for i in 0..25 {
                        Links::update(parent, |l| l.threads.push(Link { id: format!("{w}-{i}"), ..Link::default() }))
                            .unwrap();
                        // The status note's write, at the same time: it keeps what others added.
                        Links::update(parent, |l| l.noted = Some(format!("{w}-{i}"))).unwrap();
                    }
                });
            }
        });
        assert_eq!(Links::load(&parent).threads.len(), 200);
    }

    #[test]
    fn link_update_aborts_before_mutation_if_lock_cannot_be_opened() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".state/threads.lock")).unwrap();
        let mut called = false;
        assert!(Links::update(dir.path(), |_| called = true).is_err());
        assert!(!called);
        assert!(!links_path(dir.path()).exists());
    }

    #[test]
    fn a_broken_links_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".state")).unwrap();
        std::fs::write(links_path(dir.path()), b"{\"threads\": [").unwrap();
        Links::update(dir.path(), |l| l.threads.push(Link { id: "a".into(), ..Link::default() })).unwrap();
        assert_eq!(Links::load(dir.path()).threads.len(), 1);
        let first = dir.path().join(".state/threads.json.broken");
        assert_eq!(std::fs::read(&first).unwrap(), b"{\"threads\": [");
        std::fs::write(links_path(dir.path()), b"second bad record").unwrap();
        Links::update(dir.path(), |l| l.threads.push(Link { id: "b".into(), ..Link::default() })).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"{\"threads\": [");
        assert_eq!(std::fs::read(dir.path().join(".state/threads.json.broken.1")).unwrap(), b"second bad record");
    }

    #[test]
    fn a_reply_that_ends_with_a_question_asks_it() {
        assert_eq!(
            question_of("Drafted it.\n\nShort and friendly, or formal?").as_deref(),
            Some("Short and friendly, or formal?")
        );
        assert_eq!(question_of("I found 3 errors. **Should I fix them?**").as_deref(), Some("Should I fix them?"));
        assert_eq!(question_of("Is this right? Done, 4 files changed.\n"), None);
        assert_eq!(question_of("All done."), None);
        assert_eq!(question_of(""), None);
    }

    #[test]
    fn hidden_channel_reaction_is_scoped_and_not_a_required_text_reply() {
        let dir = tempfile::tempdir().unwrap();
        for (id, required, reply, private, expected, reaction) in [
            ("optional-lane-1", false, "CHANNEL_REACTION:👍", false, "reacted", Some("👍")),
            ("required-lane-1", true, "👍", false, "required response missing", None),
            ("private-lane-1", false, "CHANNEL_REACTION:✅", true, "result withheld · private input", None),
        ] {
            let s = Session::create_as(dir.path(), id, dir.path(), &crate::Config::default(), true).unwrap();
            let mut m = s.load_meta().unwrap();
            m.channel_interaction = true;
            m.project = Some("bot-id".into());
            s.save_meta(&m).unwrap();
            let origin = ChannelOrigin {
                channel: "c".into(),
                root_message: "r".into(),
                request_message: "q".into(),
                bot: "bot-id".into(),
                task: id.into(),
                submitted_text: "addressed".into(),
                response_required: Some(required),
            };
            set_channel_origin(&s, &origin).unwrap();
            record_channel_report(&s, &m, "other input", State::Done, reply, private).unwrap();
            assert!(channel_report(&s).unwrap().is_none());
            record_channel_report(&s, &m, "addressed", State::Done, reply, private).unwrap();
            let report = channel_report(&s).unwrap().unwrap();
            assert_eq!(report.state, expected);
            assert_eq!(report.reaction.as_deref(), reaction);
            assert!(!report.publish);
            record_channel_report(&s, &m, "addressed", State::Done, "Later private reply", false).unwrap();
            assert_eq!(channel_report(&s).unwrap().unwrap().state, expected);
        }
    }

    #[test]
    fn reports_read_back() {
        let d = Delivery {
            t: 1.0,
            thread: "abc".into(),
            title: "Fix the login".into(),
            kind: "report".into(),
            state: State::Waiting.as_str().into(),
            text: "line one\nline two".into(),
        };
        let both = format!("{}\n\n{}", report_text(&d), report_text(&Delivery { state: "done".into(), ..d.clone() }));
        let r = parse_reports(&both);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].0, "abc");
        assert_eq!(r[0].1, "waiting on you");
        assert_eq!(r[0].2, "Fix the login");
        assert_eq!(r[0].3.trim(), "line one\nline two");
        assert_eq!(r[1].1, "done");
    }

    #[test]
    fn a_thread_on_another_model_keeps_artifacts_and_its_plan() {
        let parent = crate::Config::layered(&[serde_json::json!({
            "provider": "a", "model": "big", "headers": {"X-Fake-Sentinel": "old"},
            "request_extra": {"old": true}
        })])
        .unwrap();
        let other = HelperModel { provider: "a".into(), model: "small".into(), reasoning_effort: None };
        let c = thread_config(&parent, Some(&other), Path::new("/work"));
        assert_eq!(c.model, "small");
        assert!(c.artifacts && c.artifacts_auto && c.plan && c.canvas && c.subagents);
        assert!(!c.threads);
        assert_eq!(c.workdir.as_deref(), Some(Path::new("/work")));
        assert_eq!(c.headers["X-Fake-Sentinel"], "old");
        let cross = HelperModel { provider: "b".into(), ..other.clone() };
        let switched = thread_config(&parent, Some(&cross), Path::new("/work"));
        assert!(switched.headers.is_empty() && switched.request_extra.is_none());
        assert!(switched.artifacts && switched.plan && !switched.threads);
        // A parent with them off passes that on.
        let off = crate::Config { artifacts: false, artifacts_auto: false, ..parent.clone() };
        let c = thread_config(&off, Some(&other), Path::new("/work"));
        assert!(!c.artifacts && !c.artifacts_auto);
    }

    #[test]
    fn peek_survives_restart_and_ack_preserves_new_arrivals_and_legacy_records() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path();
        std::fs::create_dir_all(parent.join(".state")).unwrap();
        let d = Delivery {
            t: 1.0,
            thread: "t".into(),
            title: "x".into(),
            kind: "report".into(),
            state: "done".into(),
            text: "first".into(),
        };
        // A legacy delivery is still readable and has a stable receipt across reads.
        std::fs::write(inbox_path(parent), format!("{}\n", serde_json::to_string(&d).unwrap())).unwrap();
        let before = peek_inbox(parent).unwrap();
        let idem = peek_inbox(parent).unwrap();
        assert_eq!(before[0].id, idem[0].id);
        // A crash before acknowledging cannot remove it; new messages don't get removed by its ack.
        let next = Delivery { text: "next".into(), ..d.clone() };
        deliver(parent, &next).unwrap();
        ack_inbox(parent, &[before[0].id.clone()]).unwrap();
        let after = peek_inbox(parent).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].delivery, next);
        ack_inbox(parent, &[before[0].id.clone()]).unwrap();
        assert_eq!(peek_inbox(parent).unwrap()[0].id, after[0].id);
        ack_inbox(parent, &[after[0].id.clone()]).unwrap();
        assert!(peek_inbox(parent).unwrap().is_empty());
    }

    #[test]
    fn inbox_is_taken_once() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".state")).unwrap();
        let d = |kind: &str| Delivery {
            t: 1.0,
            thread: "t".into(),
            title: "x".into(),
            kind: kind.into(),
            state: String::new(),
            text: "hi".into(),
        };
        deliver(dir.path(), &d("person")).unwrap();
        assert!(!has_reports(dir.path()) && !has_media(dir.path()));
        deliver(dir.path(), &d("report")).unwrap();
        assert!(has_reports(dir.path()));
        // A note about a finished media job is taken in, but doesn't wake the session.
        deliver(dir.path(), &d("media")).unwrap();
        assert!(has_media(dir.path()) && !d("media").wakes());
        let got = take_inbox(dir.path());
        assert_eq!(got.len(), 3);
        assert!(take_inbox(dir.path()).is_empty());
    }
}
