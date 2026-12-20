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
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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

fn lock(path: &Path) -> Option<std::fs::File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    let f =
        std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("lock")).ok()?;
    f.lock().ok()?;
    Some(f)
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
    let _held = lock(path);
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", serde_json::to_string(letter)?)?;
    Ok(())
}

/// Take every letter in this computer's outbox, oldest first, leaving it empty.
pub fn take() -> Vec<Letter> {
    take_from(&outbox_path())
}

fn take_from(path: &Path) -> Vec<Letter> {
    let _held = lock(path);
    let Ok(raw) = std::fs::read_to_string(path) else { return vec![] };
    let _ = std::fs::remove_file(path);
    raw.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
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
    fn a_route_on_this_computer_names_no_host() {
        let v = serde_json::to_value(Route { machine: None, session: "s".into() }).unwrap();
        assert_eq!(v, serde_json::json!({"session": "s"}));
    }
}
