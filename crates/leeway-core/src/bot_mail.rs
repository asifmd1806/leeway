//! Work between bots on different computers. A bot on an SSH host and a bot on the person's computer (or on another
//! host) can't reach each other's sessions, so what one sends the other goes through the app on the person's
//! computer: each computer keeps an outbox, `~/.leeway/bot-mail.jsonl`, and the app takes the letters in it (its own,
//! and each connected host's through the host's relay) and hands each to the computer it is for.
//!
//! * A **request** is what `message_bot` sends a bot on another computer: the work, who asks and the asking bot's
//!   chat. On the computer of the bot doing it, it becomes a thread of that bot's chat, as for a bot on the same
//!   computer. It carries a `ticket`, which the asking bot's computer chooses: the thread there has it as its id, so
//!   the asking bot opens it and follows the work up by that id.
//! * A **report** is what such a thread's turn ending sends back (see [`crate::thread::report`]): the delivery for
//!   the asking bot's chat, and where that chat is ([`Route`]).
//!
//! A host writes letters while the app isn't connected; they wait in its outbox until it is.

use crate::thread::Delivery;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

/// Where an asking bot's chat is, as the app on the person's computer knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    /// The SSH host it runs on; None: the person's computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The chat's session id there.
    pub session: String,
}

/// Work one bot sends a bot on another computer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The id of the thread doing the work on the other computer, chosen by the asking bot's; a follow-up carries the
    /// same one.
    pub ticket: String,
    /// A follow-up to work sent before with this ticket.
    #[serde(default)]
    pub follow: bool,
    /// The asking bot's name.
    pub from: String,
    /// The asking bot's chat, on the computer that sent the request.
    pub session: String,
    /// The name of the bot to do the work.
    pub to: String,
    pub message: String,
    #[serde(default)]
    pub title: String,
}

/// What waits in a computer's outbox.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Letter {
    Request(Request),
    Report { route: Route, delivery: Delivery },
}

/// `~/.leeway/bot-mail.jsonl`.
pub fn outbox_path() -> PathBuf {
    crate::config::home().join("bot-mail.jsonl")
}

/// A stable operation ID, distinct from the task ticket. Old JSONL records remain readable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MailEntry {
    #[serde(default)]
    pub id: String,
    #[serde(flatten)]
    pub letter: Letter,
}

fn entry(line: &str) -> Option<MailEntry> {
    let mut entry: MailEntry = serde_json::from_str(line).ok()?;
    if entry.id.is_empty() {
        entry.id = format!("legacy:{line}");
    }
    Some(entry)
}

fn lock(path: &Path) -> anyhow::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f =
        std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("lock"))?;
    f.lock()?;
    Ok(f)
}

fn raw(path: &Path) -> anyhow::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(raw) => Ok(raw),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

type Hook = Arc<dyn Fn() + Send + Sync>;

static POSTED: Mutex<Option<Hook>> = Mutex::new(None);

/// What to do each time a letter is posted in this program (the app takes it sooner).
pub fn on_posted(hook: impl Fn() + Send + Sync + 'static) {
    *POSTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(hook));
}

/// Put `letter` in this computer's outbox.
pub fn post(letter: &Letter) -> anyhow::Result<()> {
    post_to(&outbox_path(), letter)?;
    let hook = POSTED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(h) = hook {
        h();
    }
    Ok(())
}

fn post_to(path: &Path, letter: &Letter) -> anyhow::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let id = format!("{nanos:x}-{:x}-{:x}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    post_entry(path, &MailEntry { id, letter: letter.clone() })
}

fn post_entry(path: &Path, e: &MailEntry) -> anyhow::Result<()> {
    let _held = lock(path)?;
    let mut raw = raw(path)?;
    if let Some(old) = raw.lines().filter_map(entry).find(|old| old.id == e.id) {
        anyhow::ensure!(old.letter == e.letter, "mail operation ID reused with different content");
        return Ok(());
    }
    if !raw.is_empty() && !raw.ends_with('\n') {
        raw.push('\n');
    }
    raw.push_str(&serde_json::to_string(e)?);
    raw.push('\n');
    crate::thread::durable_write(path, raw.as_bytes())
}

/// Import a report with its original operation ID (e.g. from an older held-report store).
pub fn import(e: &MailEntry) -> anyhow::Result<()> {
    post_entry(&outbox_path(), e)
}

/// Legacy destructive endpoint, retained for older apps.
pub fn take() -> Vec<Letter> {
    take_from(&outbox_path())
}

fn take_from(path: &Path) -> Vec<Letter> {
    drain(path, |_| true).unwrap_or_default()
}

/// Requests deliberately retain their old at-most-once handoff until request acceptance is idempotent.
pub fn take_requests() -> anyhow::Result<Vec<Letter>> {
    drain(&outbox_path(), |e| matches!(&e.letter, Letter::Request(_)))
}

fn drain(path: &Path, take: impl Fn(&MailEntry) -> bool) -> anyhow::Result<Vec<Letter>> {
    let _held = lock(path)?;
    let raw = raw(path)?;
    let mut letters = Vec::new();
    let remaining: String = raw.split_inclusive('\n').filter(|line| {
        if let Some(e) = entry(line.trim_end_matches(['\r', '\n'])) {
            if take(&e) {
                letters.push(e.letter);
                return false;
            }
        }
        true
    }).collect();
    if remaining != raw {
        crate::thread::durable_write(path, remaining.as_bytes())?;
    }
    Ok(letters)
}

/// Read pending reports without removing them.
pub fn peek_reports() -> anyhow::Result<Vec<MailEntry>> {
    peek_reports_from(&outbox_path())
}

fn peek_reports_from(path: &Path) -> anyhow::Result<Vec<MailEntry>> {
    let _held = lock(path)?;
    Ok(raw(path)?.lines().filter_map(entry).filter(|e| matches!(&e.letter, Letter::Report { .. })).collect())
}

/// Acknowledge a report only after the recipient has durably accepted it.
pub fn ack_report(id: &str) -> anyhow::Result<()> {
    ack_report_from(&outbox_path(), id)
}

fn ack_report_from(path: &Path, id: &str) -> anyhow::Result<()> {
    drain(path, |e| e.id == id && matches!(&e.letter, Letter::Report { .. }))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_wait_in_the_outbox_until_taken() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bot-mail.jsonl");
        assert!(take_from(&path).is_empty());
        let req = Request {
            ticket: "t1".into(),
            from: "Atlas".into(),
            session: "s1".into(),
            to: "Scout".into(),
            message: "Hi".into(),
            ..Request::default()
        };
        let report = Letter::Report {
            route: Route { machine: Some("devbox".into()), session: "s1".into() },
            delivery: Delivery {
                t: 1.0,
                thread: "t1".into(),
                title: "Scout: Hi".into(),
                kind: "report".into(),
                state: "done".into(),
                text: "Done.".into(),
            },
        };
        post_to(&path, &Letter::Request(req.clone())).unwrap();
        post_to(&path, &report).unwrap();
        assert_eq!(take_from(&path), vec![Letter::Request(req), report]);
        assert!(take_from(&path).is_empty());
    }

    #[test]
    fn reports_survive_request_drain_and_failed_handoff() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bot-mail.jsonl");
        let report = Letter::Report {
            route: Route { machine: None, session: "s".into() },
            delivery: Delivery {
                t: 1.0, thread: "same-ticket".into(), title: "work".into(),
                kind: "report".into(), state: "done".into(), text: "done".into(),
            },
        };
        post_to(&path, &report).unwrap();
        post_to(&path, &Letter::Request(Request { ticket: "same-ticket".into(), ..Request::default() })).unwrap();
        post_to(&path, &report).unwrap();
        let before = peek_reports_from(&path).unwrap();
        assert_eq!(before.len(), 2);
        assert_ne!(before[0].id, before[1].id);
        assert_eq!(drain(&path, |e| matches!(&e.letter, Letter::Request(_))).unwrap().len(), 1);
        assert_eq!(peek_reports_from(&path).unwrap(), before);
        post_to(&path, &report).unwrap(); // new report arrives while earlier report is in transit
        ack_report_from(&path, &before[0].id).unwrap();
        ack_report_from(&path, &before[0].id).unwrap(); // acknowledgment reply lost
        let remaining = peek_reports_from(&path).unwrap();
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0], before[1]);
    }

    #[test]
    fn legacy_report_identity_is_repeatable() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bot-mail.jsonl");
        let report = Letter::Report {
            route: Route { machine: None, session: "s".into() },
            delivery: Delivery {
                t: 1.0, thread: "t".into(), title: "work".into(),
                kind: "report".into(), state: "done".into(), text: "done".into(),
            },
        };
        std::fs::write(&path, format!("{}\n", serde_json::to_string(&report).unwrap())).unwrap();
        let before = peek_reports_from(&path).unwrap();
        assert_eq!(before, peek_reports_from(&path).unwrap());
        ack_report_from(&path, &before[0].id).unwrap();
        assert!(peek_reports_from(&path).unwrap().is_empty());
    }

    #[test]
    fn a_route_on_this_computer_names_no_host() {
        let v = serde_json::to_value(Route { machine: None, session: "s".into() }).unwrap();
        assert_eq!(v, serde_json::json!({"session": "s"}));
    }
}
