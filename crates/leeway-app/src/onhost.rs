//! Sessions of projects that live on an SSH host. Such a session runs on the host, in Leeway's relay there (see
//! [`crate::relay`] and [`crate::remote`]): its transcript is kept there, and its tools, commands and sandbox run
//! there. The window talks to it through this computer's backend, which passes its commands to the relay and the
//! relay's events back, with two things changed on the way:
//!
//! - **Worker ids.** Each relay numbers its workers from 1, as this backend does, so a host's worker `n` is shown to
//!   the window as `BASE * (slot + 1) + n`, the slot being the host's place in this process's list of hosts.
//! - **Project ids.** The host keeps its own project for the folder (made the first time a session starts there);
//!   the window only knows this computer's, so the host's id is swapped for this one's.
//!
//! The host's sessions are listed only while it is connected. This computer keeps only which host each of them is
//! on ([`OnHost::kept`]), so a task or a tab opened after the app starts again goes to the right host, or says that
//! host isn't connected.

use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Worker ids at or past this one are a host's (see the module's comment).
pub const BASE: u64 = 1 << 40;

#[derive(Default)]
pub struct OnHost {
    /// For each window (by its view, see [`crate::pool::with_view`]), the host whose session is open there, by key,
    /// and which backend there it was opened in ([`crate::remote::Relay::tag`]): the host's daemon, which keeps the
    /// session's worker through a dropped connection, or the relay itself where there is no daemon. Another one has
    /// lost the worker.
    open: Mutex<HashMap<String, (String, String)>>,
    /// Sessions seen on a host: session id to host key.
    sessions: Mutex<HashMap<String, String>>,
    /// This computer's project id to (host key, the host's project id).
    projects: Mutex<HashMap<String, (String, String)>>,
    /// Host keys, in the order they were first seen (their slots).
    slots: Mutex<Vec<String>>,
    /// Sessions no connected host had when last asked, and when that was.
    misses: Mutex<HashMap<String, Instant>>,
    /// Where `sessions` is kept between runs, a line (`id` tab `host`) for each session as it is first seen.
    file: Option<PathBuf>,
}

/// How long a session no host had is taken to be nowhere before the hosts are asked again.
const MISS_KEPT: Duration = Duration::from_secs(30);

impl OnHost {
    /// One that keeps which host each session is on in `file`, and starts with what it kept there before.
    pub fn kept(file: PathBuf) -> OnHost {
        let mut sessions = HashMap::new();
        for line in std::fs::read_to_string(&file).unwrap_or_default().lines() {
            if let Some((id, key)) = line.split_once('\t').filter(|(id, key)| !id.is_empty() && !key.is_empty()) {
                sessions.insert(id.to_string(), key.to_string());
            }
        }
        OnHost { sessions: Mutex::new(sessions), file: Some(file), ..OnHost::default() }
    }

    fn slot(&self, key: &str) -> u64 {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let i = slots.iter().position(|k| k == key).unwrap_or_else(|| {
            slots.push(key.to_string());
            slots.len() - 1
        });
        i as u64
    }

    /// The window's id for worker `id` on host `key`.
    pub fn to_window(&self, key: &str, id: u64) -> u64 {
        BASE * (self.slot(key) + 1) + id
    }

    /// The host and its own worker id, for one of the window's ids that is a host's.
    pub fn from_window(&self, id: u64) -> Option<(String, u64)> {
        if id < BASE {
            return None;
        }
        let slot = (id / BASE - 1) as usize;
        let key = self.slots.lock().ok()?.get(slot)?.clone();
        Some((key, id % BASE))
    }

    /// Note the host whose session this request's window opened, or that it opened none on a host.
    pub fn set_open(&self, open: Option<(String, String)>) {
        let view = crate::pool::current_view();
        let mut all = self.open.lock().unwrap_or_else(|e| e.into_inner());
        match open {
            Some(o) => all.insert(view, o),
            None => all.remove(&view),
        };
    }

    /// The host whose session this request's window has open.
    pub fn open(&self) -> Option<(String, String)> {
        self.open.lock().ok()?.get(&crate::pool::current_view()).cloned()
    }

    /// Whether any window has a session of host `key` open.
    pub fn open_anywhere(&self, key: &str) -> bool {
        self.open.lock().is_ok_and(|all| all.values().any(|(k, _)| k == key))
    }

    /// Window `view` closed.
    pub fn forget_view(&self, view: &str) {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).remove(view);
    }

    pub fn note_session(&self, id: &str, key: &str) {
        if id.is_empty() || key.is_empty() || id.contains(['\t', '\n']) || key.contains(['\t', '\n']) {
            return;
        }
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if sessions.insert(id.to_string(), key.to_string()).as_deref() == Some(key) {
            return;
        }
        let Some(file) = &self.file else { return };
        let kept = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(file))
            .and_then(|mut f| writeln!(f, "{id}\t{key}"));
        if let Err(e) = kept {
            tracing::warn!(target: "hosts", "could not keep {}: {e}", file.display());
        }
    }

    /// No connected host had session `id` just now.
    pub fn note_miss(&self, id: &str) {
        let mut misses = self.misses.lock().unwrap_or_else(|e| e.into_inner());
        misses.retain(|_, at| at.elapsed() < MISS_KEPT);
        misses.insert(id.to_string(), Instant::now());
    }

    /// Whether no connected host had session `id` when asked a moment ago.
    pub fn missed_lately(&self, id: &str) -> bool {
        self.misses.lock().ok().and_then(|m| m.get(id).map(|at| at.elapsed() < MISS_KEPT)).unwrap_or(false)
    }

    /// The host a session was seen on.
    pub fn session_host(&self, id: &str) -> Option<String> {
        self.sessions.lock().ok()?.get(id).cloned()
    }

    pub fn note_project(&self, local: &str, key: &str, theirs: &str) {
        self.projects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(local.to_string(), (key.to_string(), theirs.to_string()));
    }

    /// The host's id for this computer's project `local`.
    pub fn their_project(&self, local: &str) -> Option<String> {
        self.projects.lock().ok()?.get(local).map(|(_, t)| t.clone())
    }

    /// This computer's id for the host's project `theirs`.
    pub fn our_project(&self, key: &str, theirs: &str) -> Option<String> {
        let p = self.projects.lock().ok()?;
        p.iter().find(|(_, (k, t))| k == key && t == theirs).map(|(l, _)| l.clone())
    }

    /// Make an answer or an event from host `key` the window's: worker ids, project ids, and the sessions it names
    /// noted as the host's. A project the host has that this computer doesn't becomes none.
    pub fn localize(&self, key: &str, v: &mut Value) {
        crate::tool_view::remote_ui(v);
        match v {
            Value::Array(items) => items.iter_mut().for_each(|i| self.localize(key, i)),
            Value::Object(o) => {
                if let Some(w) = o.get("worker").and_then(Value::as_u64) {
                    o.insert("worker".into(), self.to_window(key, w).into());
                }
                if let Some(p) = o.get("project").and_then(Value::as_str).map(str::to_string) {
                    o.insert("project".into(), self.our_project(key, &p).map(Value::String).unwrap_or(Value::Null));
                }
                // A session row (`id`, with `status`), an opened session (`session_id`) or a `session` event.
                let session = if o.get("kind").and_then(Value::as_str) == Some("session") || o.contains_key("status") {
                    o.get("id")
                } else {
                    o.get("session_id")
                };
                if let Some(id) = session.and_then(Value::as_str).map(str::to_string) {
                    self.note_session(&id, key);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn worker_ids_come_back_to_their_host() {
        let o = OnHost::default();
        let a = o.to_window("gpu", 3);
        let b = o.to_window("nas", 3);
        assert!(a >= BASE && b >= BASE && a != b);
        assert_eq!(o.from_window(a), Some(("gpu".into(), 3)));
        assert_eq!(o.from_window(b), Some(("nas".into(), 3)));
        assert_eq!(o.from_window(3), None);
        assert!(b < (1u64 << 53), "the window's numbers are doubles");
    }

    #[test]
    fn which_host_a_session_is_on_is_kept_between_runs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("host-sessions");
        let o = OnHost::kept(file.clone());
        o.note_session("s1", "gpu");
        o.note_session("s1", "gpu");
        o.note_session("s2", "nas");
        o.note_session("s2", "gpu");
        let again = OnHost::kept(file.clone());
        assert_eq!(again.session_host("s1").as_deref(), Some("gpu"));
        assert_eq!(again.session_host("s2").as_deref(), Some("gpu"));
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 3);
    }

    #[test]
    fn answers_are_made_the_windows() {
        let o = OnHost::default();
        o.note_project("p-here", "gpu", "p-there");
        let mut opened = json!({"worker": 2, "session_id": "s1", "project": "p-there"});
        o.localize("gpu", &mut opened);
        assert_eq!(opened["project"], "p-here");
        assert_eq!(o.from_window(opened["worker"].as_u64().unwrap()), Some(("gpu".into(), 2)));
        assert_eq!(o.session_host("s1").as_deref(), Some("gpu"));
        let mut rows = json!([{"id": "s2", "status": "idle", "project": "p-other"}]);
        o.localize("gpu", &mut rows);
        assert_eq!(rows[0]["project"], Value::Null);
        assert_eq!(o.session_host("s2").as_deref(), Some("gpu"));
        assert_eq!(o.their_project("p-here").as_deref(), Some("p-there"));
    }
}
