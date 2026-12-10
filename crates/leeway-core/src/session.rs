//! A session directory. Everything a run needs or produces lives here, so a run can be resumed, inspected or edited:
//!
//! ```text
//! prompt.md          system prompt, read when the session starts
//! config.json        the session's settings
//! task.md            the first message
//! transcript.json    the items sent to the model, rewritten after every turn; the model may edit it
//! log/journal.jsonl  every call, tool call, note and edit
//! log/outputs/       full output of every tool call
//! log/result.md      how the run ended
//! log/hooks.jsonl    the hooks that ran in each turn, kept with a key for the turn's reply
//! .state/meta.json   counters, status, and the directory the session belongs to
//! .state/transcript.last_good.json   the last transcript the API accepted
//! ```

use crate::hooks::{reply_key, HookStats};
use crate::meter::Meter;
use crate::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub session_id: String,
    pub cwd: PathBuf,
    pub created: f64,
    pub updated: f64,
    pub status: String,
    pub finish_summary: Option<String>,
    pub title: Option<String>,
    /// Where `title` came from: the first message, the model, or the person.
    #[serde(skip_serializing_if = "crate::title::TitleSource::is_task")]
    pub title_by: crate::title::TitleSource,
    pub meter: Meter,
    pub transcript_edits: u64,
    pub version: String,
    /// The session this one was copied from, for a fork.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// The project the session belongs to (an id in `~/.leeway/projects.json`, see [`crate::project`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The schedule that started the session, for a scheduled run (an id in `~/.leeway/schedules.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// Files in the memory folder that the session's tool calls created, changed or removed (see
    /// [`crate::memory`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub memory: Vec<crate::memory::MemoryChange>,
}

impl Default for Meta {
    fn default() -> Self {
        Meta {
            session_id: String::new(),
            cwd: PathBuf::new(),
            created: now(),
            updated: now(),
            status: "new".into(),
            finish_summary: None,
            title: None,
            title_by: crate::title::TitleSource::Task,
            meter: Meter { cost_known: true, ..Meter::default() },
            transcript_edits: 0,
            version: crate::VERSION.into(),
            forked_from: None,
            project: None,
            schedule: None,
            memory: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Session {
    pub dir: PathBuf,
}

impl Session {
    /// Where sessions are kept: `~/.leeway/sessions`.
    pub fn root() -> PathBuf {
        crate::config::home().join("sessions")
    }

    /// Make a new session directory under `root` for work in `cwd`, with the given settings and the default prompt,
    /// for a headless run.
    pub fn create(root: &Path, cwd: &Path, config: &crate::Config) -> anyhow::Result<Session> {
        Self::create_with(root, cwd, config, false)
    }

    /// Like [`Session::create`]; an interactive session's prompt ends with [`crate::INTERACTIVE_NOTE`].
    pub fn create_with(root: &Path, cwd: &Path, config: &crate::Config, interactive: bool) -> anyhow::Result<Session> {
        let id = crate::util::new_session_id();
        let s = Session { dir: root.join(&id) };
        std::fs::create_dir_all(s.outputs_dir())?;
        std::fs::create_dir_all(s.state_dir())?;
        let note = if interactive { crate::INTERACTIVE_NOTE } else { "" };
        std::fs::write(s.prompt_path(), format!("{}{note}", crate::DEFAULT_PROMPT))?;
        std::fs::write(s.config_path(), serde_json::to_string_pretty(config)?)?;
        let meta = Meta { session_id: id, cwd: cwd.to_path_buf(), ..Meta::default() };
        s.save_meta(&meta)?;
        Ok(s)
    }

    pub fn open(dir: &Path) -> anyhow::Result<Session> {
        if !dir.join(".state").join("meta.json").is_file() {
            anyhow::bail!("{} is not a session directory", dir.display());
        }
        Ok(Session { dir: dir.to_path_buf() })
    }

    pub fn prompt_path(&self) -> PathBuf {
        self.dir.join("prompt.md")
    }
    pub fn config_path(&self) -> PathBuf {
        self.dir.join("config.json")
    }
    pub fn task_path(&self) -> PathBuf {
        self.dir.join("task.md")
    }
    pub fn transcript_path(&self) -> PathBuf {
        self.dir.join("transcript.json")
    }
    pub fn log_dir(&self) -> PathBuf {
        self.dir.join("log")
    }
    pub fn outputs_dir(&self) -> PathBuf {
        self.log_dir().join("outputs")
    }
    pub fn hooks_log_path(&self) -> PathBuf {
        self.log_dir().join("hooks.jsonl")
    }
    pub fn result_path(&self) -> PathBuf {
        self.log_dir().join("result.md")
    }
    pub fn journal_path(&self) -> PathBuf {
        self.log_dir().join("journal.jsonl")
    }
    pub fn state_dir(&self) -> PathBuf {
        self.dir.join(".state")
    }
    pub fn meta_path(&self) -> PathBuf {
        self.state_dir().join("meta.json")
    }
    pub fn last_good_path(&self) -> PathBuf {
        self.state_dir().join("transcript.last_good.json")
    }

    pub fn load_meta(&self) -> anyhow::Result<Meta> {
        let raw = std::fs::read_to_string(self.meta_path())?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn save_meta(&self, meta: &Meta) -> anyhow::Result<()> {
        let mut m = meta.clone();
        m.updated = now();
        self.write_meta(&m)
    }

    /// Write meta.json whole, through a temporary file, so a reader (the app listing sessions while a turn saves)
    /// never sees half a file.
    fn write_meta(&self, m: &Meta) -> anyhow::Result<()> {
        let path = self.meta_path();
        let tmp = path.with_extension(format!("json.{}.{:?}.tmp", std::process::id(), std::thread::current().id()));
        std::fs::write(&tmp, serde_json::to_string_pretty(m)?)?;
        std::fs::rename(&tmp, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
        Ok(())
    }

    /// Append one event to the journal. Failures are ignored: the journal never fails a turn.
    pub fn journal(&self, kind: &str, fields: Value) {
        let mut obj = json!({"t": (now() * 1000.0).round() / 1000.0, "kind": kind});
        if let (Some(o), Value::Object(f)) = (obj.as_object_mut(), fields) {
            o.extend(f);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.journal_path()) {
            let _ = writeln!(f, "{obj}");
        }
    }

    /// Keep a turn's hook stats with its reply, so the window can show them later. Failures are ignored, as for the
    /// journal.
    pub fn log_hook_stats(&self, reply: &str, message: &str, stats: &HookStats) {
        let line = json!({
            "t": (now() * 1000.0).round() / 1000.0,
            "reply": reply_key(reply),
            "message": message.lines().next().unwrap_or("").chars().take(120).collect::<String>(),
            "hooks": stats.clone().rounded().rows,
        });
        let _ = std::fs::create_dir_all(self.log_dir());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.hooks_log_path()) {
            let _ = writeln!(f, "{line}");
        }
    }

    /// The hook stats of the turn whose reply has `key` (see [`reply_key`]), with when they were recorded: the latest,
    /// when the same reply ended more than one turn.
    pub fn hook_stats(&self, key: &str) -> Option<(HookStats, f64)> {
        let raw = std::fs::read_to_string(self.hooks_log_path()).ok()?;
        raw.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["reply"] == key).map(|v| {
            let rows = serde_json::from_value(v["hooks"].clone()).unwrap_or_default();
            (HookStats { rows }, v["t"].as_f64().unwrap_or(0.0))
        })
    }

    /// Every session under `root`, newest first.
    pub fn list(root: &Path) -> Vec<(Session, Meta)> {
        let mut out: Vec<(Session, Meta)> = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let s = Session::open(&e.path()).ok()?;
                let m = s.load_meta().ok()?;
                Some((s, m))
            })
            .collect();
        out.sort_by(|a, b| b.1.updated.partial_cmp(&a.1.updated).unwrap_or(std::cmp::Ordering::Equal));
        out
    }

    /// The most recently used session for `cwd`.
    pub fn latest_for(root: &Path, cwd: &Path) -> Option<Session> {
        Session::list(root).into_iter().find(|(_, m)| m.cwd == cwd).map(|(s, _)| s)
    }

    /// A copy of this session under a new id, to branch the conversation: the settings, prompt, first message and
    /// transcript, with the meter carried over. Logs, tool outputs and undo history stay with the original.
    pub fn fork(&self, root: &Path) -> anyhow::Result<Session> {
        let id = crate::util::new_session_id();
        let s = Session { dir: root.join(&id) };
        std::fs::create_dir_all(s.outputs_dir())?;
        std::fs::create_dir_all(s.state_dir())?;
        for (from, to) in [
            (self.prompt_path(), s.prompt_path()),
            (self.config_path(), s.config_path()),
            (self.task_path(), s.task_path()),
            (self.transcript_path(), s.transcript_path()),
            (self.last_good_path(), s.last_good_path()),
        ] {
            if from.is_file() {
                std::fs::copy(&from, &to)?;
            }
        }
        let old = self.load_meta()?;
        let meta = Meta { session_id: id, created: now(), status: "idle".into(), forked_from: Some(old.session_id.clone()), schedule: None, ..old };
        s.save_meta(&meta)?;
        s.journal("fork", json!({"from": meta.forked_from}));
        Ok(s)
    }

    /// A fork that keeps only the first `keep` items of the transcript: the conversation up to a reply, to go on from
    /// there in a new session. The fork is titled after the original, and keeps its hook stats.
    pub fn fork_at(&self, root: &Path, keep: usize) -> anyhow::Result<Session> {
        let items = crate::agent::parse_transcript(&std::fs::read(self.transcript_path())?)
            .map_err(|e| anyhow::anyhow!("{}: {e}", self.transcript_path().display()))?;
        anyhow::ensure!(keep > 0 && keep <= items.len(), "the transcript has {} items; cannot keep {keep}", items.len());
        let s = self.fork(root)?;
        let raw = serde_json::to_vec_pretty(&json!({"items": items[..keep]}))?;
        std::fs::write(s.transcript_path(), &raw)?;
        std::fs::write(s.last_good_path(), &raw)?;
        std::fs::create_dir_all(s.log_dir())?;
        if self.hooks_log_path().is_file() {
            std::fs::copy(self.hooks_log_path(), s.hooks_log_path())?;
        }
        let mut meta = s.load_meta()?;
        let title = meta.title.take().unwrap_or_else(|| "Session".into());
        meta.title = Some(if title.ends_with(" (fork)") { title } else { format!("{title} (fork)") });
        s.save_meta(&meta)?;
        s.journal("fork_at", json!({"items": keep, "of": items.len()}));
        Ok(s)
    }

    /// The session with exactly this id.
    pub fn find_exact(root: &Path, id: &str) -> Option<Session> {
        if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
            return None;
        }
        let s = Session::open(&root.join(id)).ok()?;
        (s.load_meta().ok()?.session_id == id).then_some(s)
    }

    /// Give the session a title the person chose; it is never replaced by a generated one. The session keeps its
    /// place in the lists (its `updated` time stays). An agent that has the session open adopts the title the next
    /// time it saves (see [`crate::Agent`]).
    pub fn rename(&self, title: &str) -> anyhow::Result<Meta> {
        let title = crate::title::tidy(title).ok_or_else(|| anyhow::anyhow!("the title is empty"))?;
        let mut m = self.load_meta()?;
        m.title = Some(title);
        m.title_by = crate::title::TitleSource::Person;
        self.write_meta(&m)?;
        Ok(m)
    }

    /// The session whose id starts with `prefix`, when exactly one does.
    pub fn find(root: &Path, prefix: &str) -> anyhow::Result<Session> {
        let hits: Vec<Session> = Session::list(root)
            .into_iter()
            .filter(|(_, m)| m.session_id.starts_with(prefix))
            .map(|(s, _)| s)
            .collect();
        match hits.len() {
            1 => Ok(hits.into_iter().next().expect("one hit")),
            0 => anyhow::bail!("no session starts with {prefix:?}"),
            n => anyhow::bail!("{n} sessions start with {prefix:?}; give more of the id"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_is_the_persons_and_keeps_the_place() {
        let root = tempfile::tempdir().unwrap();
        let s = Session::create(root.path(), root.path(), &crate::Config::default()).unwrap();
        let before = s.load_meta().unwrap();
        assert_eq!(before.title_by, crate::title::TitleSource::Task);
        assert!(!std::fs::read_to_string(s.meta_path()).unwrap().contains("title_by"));
        let m = s.rename("  Release   notes ").unwrap();
        assert_eq!(m.title.as_deref(), Some("Release notes"));
        let back = s.load_meta().unwrap();
        assert_eq!(back.title_by, crate::title::TitleSource::Person);
        assert_eq!(back.updated, before.updated);
        assert!(s.rename("   ").is_err());
    }

    #[test]
    fn interactive_sessions_get_the_note() {
        let root = tempfile::tempdir().unwrap();
        let cfg = crate::Config::default();
        let headless = Session::create(root.path(), root.path(), &cfg).unwrap();
        assert_eq!(std::fs::read_to_string(headless.prompt_path()).unwrap(), crate::DEFAULT_PROMPT);
        let live = Session::create_with(root.path(), root.path(), &cfg, true).unwrap();
        let prompt = std::fs::read_to_string(live.prompt_path()).unwrap();
        assert!(prompt.starts_with(crate::DEFAULT_PROMPT));
        assert!(prompt.ends_with(
            "\nThis is an interactive session with a person. A reply without a tool call ends your turn and is shown \
             to them; their next message continues the session.\n"
        ));
    }

    #[test]
    fn create_list_find() {
        let root = tempfile::tempdir().unwrap();
        let cwd = Path::new("/work/a");
        let s = Session::create(root.path(), cwd, &crate::Config::default()).unwrap();
        assert!(s.prompt_path().is_file());
        let m = s.load_meta().unwrap();
        assert_eq!(m.cwd, cwd);
        assert!(m.meter.cost_known);
        s.journal("x", json!({"a": 1}));
        let line = std::fs::read_to_string(s.journal_path()).unwrap();
        assert!(line.contains("\"kind\":\"x\"") && line.contains("\"a\":1"));
        assert_eq!(Session::latest_for(root.path(), cwd).unwrap().dir, s.dir);
        assert!(Session::latest_for(root.path(), Path::new("/elsewhere")).is_none());
        assert_eq!(Session::find(root.path(), &m.session_id[..10]).unwrap().dir, s.dir);
    }
}
