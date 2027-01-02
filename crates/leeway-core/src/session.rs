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
//! .state/running     there, and held locked, while a turn runs (see [`Session::mark_running`])
//! .state/seen        when the person last looked at the session in the app (see [`Session::mark_seen`])
//! .state/waiting     there while a tool call waits for the person's yes (see [`Session::mark_waiting`])
//! .state/doing.json what a running turn is doing now: the tool it runs, or the model (see [`Session::mark_doing`])
//! .state/threads.json   the threads the session started, for a session that starts threads (see [`crate::thread`])
//! .state/inbox.jsonl    what its threads sent it and it hasn't read yet (see [`crate::thread`])
//! .state/plan.json      the steps of the work, kept by the model (see [`crate::plan`])
//! .state/sent.json      messages the person sent while a turn ran that the transcript doesn't hold yet (see
//!                       [`Session::sent`])
//! .state/transcript.last_good.json   the last transcript the API accepted
//! ```

use crate::hooks::{HookStats, reply_key};
use crate::meter::Meter;
use crate::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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
    /// When a turn last ended with something to read (a reply, a stop or an error; not a stop the person asked for):
    /// the app shows the session as having news until the person opens it after this time (see [`Session::unseen`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replied: Option<f64>,
    /// The project the session belongs to (an id in `~/.leeway/projects.json`, see [`crate::project`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The owning Space, independent from project/bot identities. Absent in old sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The schedule that started the session, for a scheduled run (an id in `~/.leeway/schedules.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// Files in the memory folder that the session's tool calls created, changed or removed (see
    /// [`crate::memory`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub memory: Vec<crate::memory::MemoryChange>,
    /// For a thread: the session that started it, which its reports go to (see [`crate::thread`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_of: Option<String>,
    /// For a thread another bot asked for: which bot, and the chat its answers go to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_by: Option<crate::thread::Asked>,
    /// For a thread: the start of its last reply, its latest report to the session that started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reply: Option<String>,
    /// For a thread whose last reply ended with a question for the person: that question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks: Option<String>,
    /// For a subagent run as one of the agents (see [`crate::agents`]): the agent's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// For a session in a git worktree of its own (see [`crate::worktree`]): the folder it was made from, which it
    /// is listed under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_of: Option<PathBuf>,
    /// Persisted independent-worktree guidance for non-Space sessions. Space policy derives from the
    /// actual session role; legacy Space flags cannot force ordinary chats to change checkouts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_worktree: bool,
}

impl Meta {
    pub fn workspace_owner(&self) -> anyhow::Result<crate::config::WorkspaceOwner<'_>> {
        crate::config::WorkspaceOwner::checked(self.project.as_deref(), self.space.as_deref())
    }

    /// The role derives from the distinct Space id, not a copied config or prompt.
    pub fn is_space_primary(&self) -> bool {
        self.thread_of.is_none()
            && matches!(self.workspace_owner(), Ok(crate::config::WorkspaceOwner::Space(id))
                if self.session_id == format!("primary-{id}"))
    }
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
            replied: None,
            project: None,
            space: None,
            schedule: None,
            memory: Vec::new(),
            thread_of: None,
            asked_by: None,
            last_reply: None,
            asks: None,
            agent: None,
            worktree_of: None,
            requires_worktree: false,
        }
    }
}

/// A tool call that waits for the person's yes (see [`Session::mark_waiting`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub tool: String,
    /// What the call does, in a line (its description or command).
    pub what: String,
    /// Why the Auto mode's check stopped it; None in the Ask mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub since: f64,
}

/// What a running turn is doing now (see [`Session::mark_doing`]): the tool it runs, with its arguments shortened, or
/// no tool while it waits for the model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doing {
    /// The model-response meter turn (not the user's whole turn). This lets a reopened window distinguish
    /// a later response reusing call_0 from a completed earlier response.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_turn: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The actual provider call ID, absent for old saved sessions or while waiting for the model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub args: Value,
}

impl Doing {
    /// Running `tool` with `args`. Long text in the arguments (a file's new contents, say) is cut short: only the
    /// start of a path, command or address is needed to say what the call does.
    pub fn tool(tool: &str, args: &Value) -> Doing {
        Doing { tool: Some(tool.to_string()), args: shorten(args, 0), ..Self::default() }
    }

    pub fn tool_call(tool: &str, args: &Value, call_id: &str) -> Doing {
        Doing { call_id: Some(call_id.to_string()), ..Self::tool(tool, args) }
    }

    pub fn model_response(turn: u64) -> Doing {
        Doing { response_turn: Some(turn), ..Self::default() }
    }

    pub fn in_response(self, turn: u64) -> Doing {
        Doing { response_turn: Some(turn), ..self }
    }
}

fn shorten(v: &Value, depth: usize) -> Value {
    const MAX: usize = 200;
    match v {
        Value::String(s) if s.chars().count() > MAX => Value::String(s.chars().take(MAX).collect()),
        Value::Array(a) if depth < 2 => Value::Array(a.iter().take(5).map(|x| shorten(x, depth + 1)).collect()),
        Value::Object(o) if depth < 2 => {
            Value::Object(o.iter().map(|(k, x)| (k.clone(), shorten(x, depth + 1))).collect())
        }
        Value::Array(_) | Value::Object(_) => Value::Null,
        _ => v.clone(),
    }
}

/// Held while a turn runs (see [`Session::mark_running`]); dropping it clears the mark.
#[derive(Debug)]
pub struct Running {
    file: std::fs::File,
    path: PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Remove the file first, then let the handle close (which releases the lock).
        let _ = std::fs::remove_file(&self.path);
        let _ = self.file.unlock();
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

    /// Like [`Session::create`]; an interactive session's prompt ends with [`crate::interactive_note`].
    pub fn create_with(root: &Path, cwd: &Path, config: &crate::Config, interactive: bool) -> anyhow::Result<Session> {
        Self::create_as(root, &crate::util::new_session_id(), cwd, config, interactive)
    }

    /// Like [`Session::create_with`], with the id `id`, which another computer chose (a bot's work for a bot there
    /// is known by the same id on both). Refused when `id` isn't shaped like a session id or is taken.
    pub fn create_as(
        root: &Path,
        id: &str,
        cwd: &Path,
        config: &crate::Config,
        interactive: bool,
    ) -> anyhow::Result<Session> {
        config.workspace_owner()?;
        let shaped =
            (8..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !shaped {
            anyhow::bail!("{id:?} isn't a session id");
        }
        let s = Session { dir: root.join(id) };
        if s.dir.exists() {
            anyhow::bail!("there is already a session {id}");
        }
        let id = id.to_string();
        std::fs::create_dir_all(s.outputs_dir())?;
        std::fs::create_dir_all(s.state_dir())?;
        std::fs::write(s.prompt_path(), crate::system_prompt::source(interactive))?;
        std::fs::write(s.config_path(), serde_json::to_string_pretty(config)?)?;
        let worktree_of = config.worktree.as_ref().map(|w| match cwd.strip_prefix(&w.checkout) {
            Ok(rel) => w.repo.join(rel),
            Err(_) => w.repo.clone(),
        });
        let requires_worktree = crate::system_prompt::independent_worktree(config);
        let meta = Meta {
            session_id: id,
            cwd: cwd.to_path_buf(),
            worktree_of,
            requires_worktree,
            project: config.project.clone(),
            space: config.space.clone(),
            ..Meta::default()
        };
        s.save_meta(&meta)?;
        Ok(s)
    }

    /// Materialize a Space's reserved primary once, with no model call. Publish the
    /// complete directory atomically (staging is outside the session listing) while
    /// a cross-process lock serializes concurrent requests. Never adopt an unrelated
    /// or incomplete directory with the reserved name.
    pub fn create_space_primary(
        root: &Path,
        space: &crate::space::Space,
        cwd: &Path,
        config: &crate::Config,
    ) -> anyhow::Result<Session> {
        let id = space
            .primary_session_id()
            .ok_or_else(|| anyhow::anyhow!("this Space has no local primary conversation"))?;
        anyhow::ensure!(
            config.workspace_owner()? == crate::config::WorkspaceOwner::Space(&space.id) && config.bot.is_none(),
            "the primary conversation needs its own Space configuration"
        );
        std::fs::create_dir_all(root)?;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".space-primary.lock"))?;
        lock.lock()?;
        if let Some(existing) = Self::find_space_primary(root, space)? {
            return Ok(existing);
        }
        let cwd = std::fs::canonicalize(cwd)?;
        anyhow::ensure!(
            space.workdir.local_path() == Some(cwd.as_path()),
            "the primary conversation must use its Space's working folder"
        );
        let mut config = config.clone();
        // The Space owns the working folder: a machine-wide config must not
        // silently move the newly materialized primary elsewhere on resume.
        config.workdir = Some(cwd.clone());
        let target = root.join(&id);
        let staging = tempfile::Builder::new().prefix(".space-primary-staging-").tempdir_in(root)?;
        let s = Self::create_as(staging.path(), &id, &cwd, &config, true)?;
        let mut meta = s.load_meta()?;
        meta.space = Some(space.id.clone());
        meta.title = Some("Primary conversation".to_string());
        meta.title_by = crate::title::TitleSource::Person;
        s.save_meta(&meta)?;
        // The final directory appears at once with a complete meta.json. A crash
        // while preparing it leaves only a hidden staging directory, not a visible session.
        std::fs::rename(&s.dir, &target)?;
        Self::open(&target)
    }

    /// Find a previously materialized primary without probing a provider or
    /// re-reading its creation configuration. A collision is an error, not a miss.
    pub fn find_space_primary(root: &Path, space: &crate::space::Space) -> anyhow::Result<Option<Session>> {
        let id = space
            .primary_session_id()
            .ok_or_else(|| anyhow::anyhow!("this Space has no local primary conversation"))?;
        let target = root.join(&id);
        match std::fs::symlink_metadata(&target) {
            Ok(info) => {
                anyhow::ensure!(info.file_type().is_dir(), "the reserved primary id is occupied");
                let s = Self::find_exact(root, &id)
                    .ok_or_else(|| anyhow::anyhow!("the reserved primary conversation is incomplete"))?;
                let meta = s.load_meta()?;
                anyhow::ensure!(
                    meta.is_space_primary() && meta.space.as_deref() == Some(space.id.as_str()),
                    "the reserved primary id belongs to another session"
                );
                Ok(Some(s))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn open(dir: &Path) -> anyhow::Result<Session> {
        if !dir.join(".state").join("meta.json").is_file() {
            anyhow::bail!("{} is not a session directory", dir.display());
        }
        let session = Session { dir: dir.to_path_buf() };
        session.load_meta()?;
        Ok(session)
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
    pub fn running_path(&self) -> PathBuf {
        self.state_dir().join("running")
    }
    pub fn seen_path(&self) -> PathBuf {
        self.state_dir().join("seen")
    }
    pub fn waiting_path(&self) -> PathBuf {
        self.state_dir().join("waiting")
    }
    pub fn sent_path(&self) -> PathBuf {
        self.state_dir().join("sent.json")
    }

    /// Messages the person sent while a turn ran that the transcript doesn't hold yet, oldest first. The agent takes
    /// them in before its next model call (see [`crate::agent::Agent::steer_handle`]); until then they are kept
    /// here, so every window shows them and none is lost if the program stops first.
    pub fn sent(&self) -> Vec<String> {
        std::fs::read(self.sent_path()).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
    }

    /// Keep `texts` as the messages still on their way (see [`Session::sent`]); none removes the file.
    pub fn save_sent(&self, texts: &[String]) {
        let path = self.sent_path();
        if texts.is_empty() {
            let _ = std::fs::remove_file(&path);
            return;
        }
        let Ok(raw) = serde_json::to_vec(texts) else { return };
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, raw).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// A tool call of this session waits for the person's yes: say so in `.state/waiting`, so any window (and any
    /// program) can count what waits on the person. Cleared with [`Session::clear_waiting`].
    pub fn mark_waiting(&self, w: &Waiting) {
        if let Ok(raw) = serde_json::to_vec(w) {
            let _ = std::fs::write(self.waiting_path(), raw);
        }
    }

    pub fn clear_waiting(&self) {
        let _ = std::fs::remove_file(self.waiting_path());
    }

    pub fn doing_path(&self) -> PathBuf {
        self.state_dir().join("doing.json")
    }

    /// Say what the running turn is doing now in `.state/doing.json`, so any window can show it on the conversation's
    /// activity line, its row and its task (see [`Session::doing`]).
    pub fn mark_doing(&self, d: &Doing) {
        let Ok(raw) = serde_json::to_vec(d) else { return };
        let path = self.doing_path();
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, raw).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// What the running turn is doing now; None when no turn runs. A turn that hasn't said yet waits for the model.
    pub fn doing(&self) -> Option<Doing> {
        if !self.is_running() {
            return None;
        }
        Some(
            std::fs::read(self.doing_path()).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default(),
        )
    }

    /// The tool call waiting for the person, if one is. A mark left by a program that stopped doesn't count: the
    /// session must also be running (see [`Session::is_running`]).
    pub fn waiting(&self) -> Option<Waiting> {
        let raw = std::fs::read(self.waiting_path()).ok()?;
        if !self.is_running() {
            return None;
        }
        serde_json::from_slice(&raw).ok()
    }

    /// Mark the session as running until the returned guard is dropped: `.state/running` is written and held under an
    /// exclusive lock. Any process can then tell, with [`Session::is_running`], whether a turn is running, and a
    /// process that dies mid-turn leaves no false mark (the lock goes with it). None when the mark can't be made, or
    /// another process holds it already.
    pub fn mark_running(&self) -> Option<Running> {
        let path = self.running_path();
        let mut file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).ok()?;
        file.try_lock().ok()?;
        let _ = file.set_len(0);
        let _ = write!(file, "{}", std::process::id());
        Some(Running { file, path })
    }

    /// Whether a turn is running in this session, in this process or another (see [`Session::mark_running`]).
    pub fn is_running(&self) -> bool {
        let Ok(file) = std::fs::File::open(self.running_path()) else { return false };
        matches!(file.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock))
    }

    /// The ids of the sessions under `root` with a turn running now.
    pub fn running(root: &Path) -> Vec<String> {
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .filter(|e| {
                let s = Session { dir: e.path() };
                s.is_running() && s.load_meta().is_ok()
            })
            .filter_map(|e| e.file_name().into_string().ok())
            .collect()
    }

    /// When the person last looked at the session in the app.
    pub fn seen(&self) -> Option<f64> {
        std::fs::read_to_string(self.seen_path()).ok()?.trim().parse().ok()
    }

    /// The person is looking at the session now.
    pub fn mark_seen(&self) -> anyhow::Result<()> {
        std::fs::write(self.seen_path(), now().to_string())?;
        Ok(())
    }

    /// Whether a turn has ended since the person last looked at the session.
    pub fn unseen(&self, meta: &Meta) -> bool {
        meta.replied.is_some_and(|r| r > self.seen().unwrap_or(0.0))
    }

    pub fn load_meta(&self) -> anyhow::Result<Meta> {
        let raw = std::fs::read_to_string(self.meta_path())?;
        // Retired private interaction sessions must never become ordinary conversations.
        // Check only the persisted marker before admitting metadata. Typed decoding rejects
        // malformed or duplicate marker values and preserves Meta's existing validation.
        #[derive(Deserialize)]
        struct RetiredInteractionGuard {
            #[serde(default, rename = "channel_interaction")]
            retired: bool,
        }
        let guard: RetiredInteractionGuard = serde_json::from_str(&raw)?;
        anyhow::ensure!(!guard.retired, "retired internal interaction is not an available session");
        let meta: Meta = serde_json::from_str(&raw)?;
        meta.workspace_owner()?;
        Ok(meta)
    }

    pub fn save_meta(&self, meta: &Meta) -> anyhow::Result<()> {
        let mut m = meta.clone();
        m.updated = now();
        self.write_meta(&m)
    }

    /// Write meta.json whole, through a temporary file, so a reader (the app listing sessions while a turn saves)
    /// never sees half a file.
    fn write_meta(&self, m: &Meta) -> anyhow::Result<()> {
        m.workspace_owner()?;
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

    /// Keep one hook command's run in the hooks log, and its line in `hooks-debug.log` when hook debugging is on
    /// (see [`crate::hooks::debug_on`]). Failures are ignored, as for the journal.
    pub fn log_hook_run(&self, run: &crate::hooks::HandlerRun) {
        let mut line = serde_json::to_value(run).unwrap_or_default();
        if let Some(o) = line.as_object_mut() {
            o.insert("t".into(), json!((now() * 1000.0).round() / 1000.0));
            o.insert("kind".into(), json!("run"));
        }
        let _ = std::fs::create_dir_all(self.log_dir());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.hooks_log_path()) {
            let _ = writeln!(f, "{line}");
        }
        if crate::hooks::debug_on() {
            if let Ok(mut f) =
                std::fs::OpenOptions::new().create(true).append(true).open(self.log_dir().join("hooks-debug.log"))
            {
                let _ = writeln!(f, "{}", run.debug_line());
            }
        }
    }

    /// Every hook command's run kept in the hooks log, oldest first.
    pub fn hook_runs(&self) -> Vec<crate::hooks::HandlerRun> {
        let raw = std::fs::read_to_string(self.hooks_log_path()).unwrap_or_default();
        raw.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["kind"] == "run")
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect()
    }

    /// The hook commands that ran in the turn whose reply has `key`: those logged after the turn before it.
    pub fn hook_runs_of(&self, key: &str) -> Vec<crate::hooks::HandlerRun> {
        let raw = std::fs::read_to_string(self.hooks_log_path()).unwrap_or_default();
        let lines: Vec<Value> = raw.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let Some(end) = lines.iter().rposition(|v| v["reply"] == key) else { return vec![] };
        let start = lines[..end].iter().rposition(|v| v.get("reply").is_some()).map(|i| i + 1).unwrap_or(0);
        lines[start..end]
            .iter()
            .filter(|v| v["kind"] == "run")
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect()
    }

    /// The hook stats of the turn whose reply has `key` (see [`reply_key`]), with when they were recorded: the latest,
    /// when the same reply ended more than one turn.
    pub fn hook_stats(&self, key: &str) -> Option<(HookStats, f64)> {
        let raw = std::fs::read_to_string(self.hooks_log_path()).ok()?;
        raw.lines()
            .rev()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v.get("reply").is_some() && v["reply"] == key)
            .map(|v| {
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
                let s = Session { dir: e.path() };
                let m = s.load_meta().ok()?;
                Some((s, m))
            })
            .collect();
        out.sort_by(|a, b| b.1.updated.partial_cmp(&a.1.updated).unwrap_or(std::cmp::Ordering::Equal));
        out
    }

    /// The most recently used visible session for `cwd`.
    pub fn latest_for(root: &Path, cwd: &Path) -> Option<Session> {
        Self::list(root).into_iter().find(|(_, m)| m.cwd == cwd).map(|(s, _)| s)
    }

    /// A copy of this session under a new id, to branch the conversation: the settings, prompt, first message,
    /// transcript and plan. Logs, tool outputs, undo history and spending stay with the original: the fork's meter starts at
    /// zero, so its cost is only what is spent in it and adding up sessions counts nothing twice.
    pub fn fork(&self, root: &Path) -> anyhow::Result<Session> {
        let old = self.load_meta()?;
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
            (self.state_dir().join("plan.json"), s.state_dir().join("plan.json")),
        ] {
            if from.is_file() {
                std::fs::copy(&from, &to)?;
            }
        }
        let meta = Meta {
            session_id: id,
            created: now(),
            status: "idle".into(),
            forked_from: Some(old.session_id.clone()),
            replied: None,
            schedule: None,
            meter: Meter { cost_known: true, ..Meter::default() },
            transcript_edits: 0,
            memory: Vec::new(),
            // A fork of a thread is a session of its own: it reports to no one.
            thread_of: None,
            last_reply: None,
            asks: None,
            ..old
        };
        s.save_meta(&meta)?;
        s.journal("fork", json!({"from": meta.forked_from}));
        Ok(s)
    }

    /// A fork that keeps only the first `keep` items of the transcript: the conversation up to a reply, to go on from
    /// there in a new session. `keep` may be 0, for a fork that starts again from the first message. The fork is
    /// titled after the original, and keeps its hook stats.
    pub fn fork_at(&self, root: &Path, keep: usize) -> anyhow::Result<Session> {
        self.load_meta()?;
        let items = self.items()?;
        anyhow::ensure!(keep <= items.len(), "the transcript has {} items; cannot keep {keep}", items.len());
        let s = self.fork(root)?;
        let raw = serde_json::to_vec_pretty(&json!({"items": items[..keep]}))?;
        std::fs::write(s.transcript_path(), &raw)?;
        // The plan is the one at the end of the conversation, not at the point the fork goes back to.
        let _ = std::fs::remove_file(s.state_dir().join("plan.json"));
        if keep > 0 {
            std::fs::write(s.last_good_path(), &raw)?;
        } else {
            // Nothing was sent yet: the first message starts the session again, with its context block.
            let _ = std::fs::remove_file(s.last_good_path());
            let _ = std::fs::remove_file(s.task_path());
        }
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

    /// A fork that ends just before the person's message number `message` (0 for the first): the conversation as it
    /// stood when they sent it, to send it again, changed, in a new session. Returns the fork and the message's text
    /// as they typed it (without the context block the first message carries), or None for the text when the session
    /// has fewer messages than that, in which case the fork holds the whole conversation.
    pub fn fork_before(&self, root: &Path, message: usize) -> anyhow::Result<(Session, Option<String>)> {
        let items = self.items()?;
        let at = items.iter().enumerate().filter(|(_, i)| i.is_message()).nth(message);
        let (keep, text) = match at {
            Some((i, it)) => (i, Some(message_text(it))),
            None => (items.len(), None),
        };
        Ok((self.fork_at(root, keep)?, text))
    }

    /// The transcript's items; none when nothing was sent yet.
    pub fn items(&self) -> anyhow::Result<Vec<crate::Item>> {
        match std::fs::read(self.transcript_path()) {
            Ok(raw) => crate::agent::parse_transcript(&raw)
                .map_err(|e| anyhow::anyhow!("{}: {e}", self.transcript_path().display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    /// The session with exactly this id.
    pub fn find_exact(root: &Path, id: &str) -> Option<Session> {
        if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
            return None;
        }
        let s = Session { dir: root.join(id) };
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
        let hits: Vec<Session> =
            Session::list(root).into_iter().filter(|(_, m)| m.session_id.starts_with(prefix)).map(|(s, _)| s).collect();
        match hits.len() {
            1 => Ok(hits.into_iter().next().expect("one hit")),
            0 => anyhow::bail!("no session starts with {prefix:?}"),
            n => anyhow::bail!("{n} sessions start with {prefix:?}; give more of the id"),
        }
    }
}

/// The text of a message as the person typed it: the first message's `<context>` block left out.
pub fn message_text(item: &crate::Item) -> String {
    let t = item.text();
    match t.strip_prefix("<context>").and_then(|rest| rest.split_once("</context>")) {
        Some((_, after)) => after.trim_start().to_string(),
        None => t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_made_with_a_chosen_id_needs_a_free_well_shaped_one() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::Config::default();
        let s = Session::create_as(root.path(), "20261217-053000-abc123", root.path(), &config, true).unwrap();
        assert_eq!(s.load_meta().unwrap().session_id, "20261217-053000-abc123");
        assert!(Session::create_as(root.path(), "20261217-053000-abc123", root.path(), &config, true).is_err());
        for bad in ["../outside", "a/b-c-d-e-f", "short", ""] {
            assert!(Session::create_as(root.path(), bad, root.path(), &config, true).is_err(), "{bad}");
        }
        assert!(!root.path().parent().unwrap().join("outside").exists());
    }

    #[test]
    fn a_space_primary_is_stable_and_created_once_without_adopting_existing_sessions() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("sessions");
        let work = temp.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let mut spaces = crate::space::Spaces::default();
        let p = spaces
            .create(crate::space::Draft {
                name: "Existing Space".into(),
                workdir: Some(crate::project::Folder::Local { path: work.clone() }),
                ..Default::default()
            })
            .unwrap();
        let id = p.primary_session_id().unwrap();
        let config = crate::Config { space: Some(p.id.clone()), ..Default::default() };
        std::thread::scope(|scope| {
            let a = scope.spawn(|| Session::create_space_primary(&root, &p, &work, &config).unwrap());
            let b = scope.spawn(|| Session::create_space_primary(&root, &p, &work, &config).unwrap());
            assert_eq!(a.join().unwrap().dir, b.join().unwrap().dir);
        });
        assert_eq!(Session::list(&root).len(), 1);
        let primary = Session::find_exact(&root, &id).unwrap();
        let meta = primary.load_meta().unwrap();
        assert!(meta.is_space_primary());
        assert_eq!(meta.space.as_deref(), Some(p.id.as_str()));
        assert_eq!(meta.title.as_deref(), Some("Primary conversation"));
        assert!(primary.items().unwrap().is_empty());
        assert_eq!(Session::find_space_primary(&root, &p).unwrap().unwrap().dir, primary.dir);
        let saved: crate::Config = serde_json::from_slice(&std::fs::read(primary.config_path()).unwrap()).unwrap();
        assert_eq!(saved.workdir, p.workdir.local_path().map(Path::to_path_buf));
        let fork = primary.fork(&root).unwrap();
        assert!(!fork.load_meta().unwrap().is_space_primary());
        assert_eq!(fork.load_meta().unwrap().space, Some(p.id.clone()));
        assert!(meta.project.is_none());
        assert_eq!(spaces.set_archived([id.as_str()], true), 0);
        assert!(!spaces.is_archived(&id));

        // No partial or other-owner session can masquerade as the primary.
        let other_root = temp.path().join("other_sessions");
        Session::create_as(&other_root, &id, &work, &crate::Config::default(), true).unwrap();
        assert!(Session::create_space_primary(&other_root, &p, &work, &config).is_err());
        assert_eq!(Session::find_exact(&other_root, &id).unwrap().load_meta().unwrap().project, None);
        assert!(Session::create_space_primary(&root, &p, &work, &crate::Config::default()).is_err());
        spaces.remove(&p.id).unwrap();
        assert_eq!(spaces.set_archived([id.as_str()], true), 1);
    }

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
    fn what_a_turn_does_shows_only_while_it_runs() {
        let root = tempfile::tempdir().unwrap();
        let s = Session::create(root.path(), root.path(), &crate::Config::default()).unwrap();
        s.mark_doing(&Doing::tool_call("bash", &json!({"command": "ls"}), "call-1").in_response(7));
        assert_eq!(s.doing(), None);
        let guard = s.mark_running().expect("mark");
        assert_eq!(s.doing().and_then(|d| d.tool), Some("bash".to_string()));
        assert_eq!(s.doing().and_then(|d| d.call_id), Some("call-1".to_string()));
        assert_eq!(s.doing().and_then(|d| d.response_turn), Some(7));
        let legacy = serde_json::from_value::<Doing>(json!({"tool":"bash","args":{}})).unwrap();
        assert_eq!(legacy.call_id, None);
        assert_eq!(legacy.response_turn, None);
        s.mark_doing(&Doing::model_response(8));
        assert_eq!(s.doing(), Some(Doing::model_response(8)));
        drop(guard);
        // Long text in the arguments is cut short; the command or path stays.
        let d = Doing::tool("files__write_file", &json!({"path": "a.md", "content": "x".repeat(5000)}));
        assert_eq!(d.args["path"], "a.md");
        assert_eq!(d.args["content"].as_str().unwrap().len(), 200);
    }

    #[test]
    fn running_is_marked_while_the_guard_lives() {
        let root = tempfile::tempdir().unwrap();
        let cfg = crate::Config::default();
        let a = Session::create(root.path(), root.path(), &cfg).unwrap();
        let b = Session::create(root.path(), root.path(), &cfg).unwrap();
        let id = a.load_meta().unwrap().session_id;
        assert!(!a.is_running());
        let guard = a.mark_running().expect("mark");
        assert!(a.is_running());
        assert!(!b.is_running());
        assert_eq!(Session::running(root.path()), vec![id]);
        // A second runner of the same session doesn't take the mark.
        assert!(a.mark_running().is_none());
        drop(guard);
        assert!(!a.is_running());
        assert!(Session::running(root.path()).is_empty());
        // A file left behind with no lock on it (its process died) is not a run.
        std::fs::write(a.running_path(), "123").unwrap();
        assert!(!a.is_running());
        assert!(a.mark_running().is_some());
    }

    #[test]
    fn news_is_unseen_until_marked_seen() {
        let root = tempfile::tempdir().unwrap();
        let s = Session::create(root.path(), root.path(), &crate::Config::default()).unwrap();
        let mut m = s.load_meta().unwrap();
        assert!(!s.unseen(&m), "a session with no turn has no news");
        m.replied = Some(now());
        assert!(s.unseen(&m));
        s.mark_seen().unwrap();
        assert!(!s.unseen(&m));
        m.replied = Some(now() + 5.0);
        assert!(s.unseen(&m));
        // A fork starts with no news.
        s.save_meta(&m).unwrap();
        let f = s.fork(root.path()).unwrap();
        assert!(!f.unseen(&f.load_meta().unwrap()));
    }

    #[test]
    fn interactive_sessions_get_the_note() {
        let root = tempfile::tempdir().unwrap();
        let cfg = crate::Config::default();
        let headless = Session::create(root.path(), root.path(), &cfg).unwrap();
        assert_eq!(std::fs::read_to_string(headless.prompt_path()).unwrap(), crate::default_prompt());
        let live = Session::create_with(root.path(), root.path(), &cfg, true).unwrap();
        let prompt = std::fs::read_to_string(live.prompt_path()).unwrap();
        assert!(prompt.starts_with(&crate::default_prompt()));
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

    #[test]
    fn retired_internal_sessions_are_never_opened_or_selected() {
        let root = tempfile::tempdir().unwrap();
        let cwd = Path::new("/work/a");
        let visible = Session::create(root.path(), cwd, &crate::Config::default()).unwrap();
        let hidden = Session::create(root.path(), cwd, &crate::Config::default()).unwrap();
        let mut old = serde_json::to_value(hidden.load_meta().unwrap()).unwrap();
        let id = old["session_id"].as_str().unwrap().to_owned();
        old["channel_interaction"] = json!(true);
        old["updated"] = json!(visible.load_meta().unwrap().updated + 100.0);
        let raw = serde_json::to_vec(&old).unwrap();
        std::fs::write(hidden.meta_path(), &raw).unwrap();
        assert!(hidden.load_meta().is_err());
        assert!(Session::open(&hidden.dir).is_err());
        assert!(Session::find_exact(root.path(), &id).is_none());
        assert!(Session::find(root.path(), &id).is_err());
        assert_eq!(Session::list(root.path()).len(), 1);
        assert_eq!(Session::latest_for(root.path(), cwd).unwrap().dir, visible.dir);
        let running = hidden.mark_running().unwrap();
        assert!(!Session::running(root.path()).contains(&id));
        drop(running);
        assert!(hidden.fork(root.path()).is_err());
        assert!(hidden.fork_at(root.path(), 0).is_err());
        assert_eq!(std::fs::read(hidden.meta_path()).unwrap(), raw);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);

        // A duplicate or malformed old marker must not be interpreted as an available session.
        let duplicate = format!(
            "{{\"channel_interaction\":false,{}",
            String::from_utf8(raw.clone()).unwrap().trim_start_matches('{')
        );
        std::fs::write(hidden.meta_path(), duplicate.as_bytes()).unwrap();
        assert!(Session::open(&hidden.dir).is_err());
        assert_eq!(std::fs::read(hidden.meta_path()).unwrap(), duplicate.as_bytes());
        old["channel_interaction"] = json!("false");
        std::fs::write(hidden.meta_path(), serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(Session::open(&hidden.dir).is_err());
        old["channel_interaction"] = json!(false);
        std::fs::write(hidden.meta_path(), serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(Session::open(&hidden.dir).is_ok());
    }
}
