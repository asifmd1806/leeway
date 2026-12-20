//! The sessions that have a live worker: the one open in the window, and those that run on in the background. A
//! session runs in the background when it is a thread another session started (see [`leeway_core::thread`]), when
//! a thread's report wakes the session that started it, and when the person opens another session while its turn
//! is still running. A background worker ends once its session is idle; opening such a session in the window while
//! it still runs shows the same worker, with its approval prompt if one waits.

use crate::backend::{BaseRegistry, Sink, Use};
use crate::worker::{self, AppGate, AppHook, Cmd, RegistryFn, Shared, Start, UiEvent};
use leeway_core::permission::Mode;
use leeway_core::session::Session;
use leeway_core::thread::ThreadHost;
use leeway_core::Config;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, Weak};

/// A session's live worker.
pub(crate) struct Open {
    pub id: u64,
    pub tx: Sender<Cmd>,
    pub shared: Arc<Shared>,
    pub workdir: PathBuf,
    /// The session's source folders, which the review panel may also read.
    pub sources: Vec<PathBuf>,
    pub workbenches: Vec<String>,
    /// The session's project, by id.
    pub project: Option<String>,
    /// The settings the session started with, for its slash menu.
    pub config: Box<Config>,
}

impl Open {
    pub fn session_id(&self) -> Option<String> {
        self.shared.session_id.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A turn is running, or voice mode is on: the worker is still needed.
    fn busy(&self) -> bool {
        self.shared.busy.load(Ordering::SeqCst) || self.shared.voice.load(Ordering::SeqCst)
    }
}

pub(crate) struct Pool {
    /// The session open in the window. Lock it before [`Pool::bg`] when both are needed.
    pub open: Mutex<Option<Open>>,
    /// Sessions running in the background, by session id.
    pub bg: Mutex<HashMap<String, Open>>,
    pub next_id: AtomicU64,
    pub approve: Arc<AtomicU8>,
    pub suggest: Arc<AtomicBool>,
    pub titles: Arc<AtomicBool>,
    pub registry: BaseRegistry,
    pub sink: Sink,
    /// Permission modes picked in the side panel for sessions with no worker yet: the next worker started for one
    /// takes it.
    picked: Mutex<HashMap<String, Mode>>,
    /// Workers let go (another session was shown, or a background one went idle) whose threads may not have ended
    /// yet: a session opened a moment ago may still be starting its agent, which writes into the session's folder.
    /// Kept so deleting the session can wait for them (see [`Pool::let_go`]); dropped once ended.
    closing: Mutex<Vec<Arc<Shared>>>,
    me: Weak<Pool>,
}

impl Pool {
    pub fn new(
        registry: BaseRegistry,
        sink: Sink,
        approve: Arc<AtomicU8>,
        suggest: Arc<AtomicBool>,
        titles: Arc<AtomicBool>,
    ) -> Arc<Pool> {
        Arc::new_cyclic(|me| Pool {
            open: Mutex::new(None),
            bg: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(0),
            approve,
            suggest,
            titles,
            registry,
            sink,
            picked: Mutex::new(HashMap::new()),
            closing: Mutex::new(Vec::new()),
            me: me.clone(),
        })
    }

    /// State for a new worker, whose events reach the window tagged with its id.
    pub fn shared(&self) -> (u64, Arc<Shared>) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let sink = self.sink.clone();
        let emit: worker::Emit = Arc::new(move |ev: UiEvent| {
            let mut v = serde_json::to_value(&ev).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                o.insert("worker".into(), id.into());
            }
            sink(v);
        });
        let shared = Arc::new(Shared {
            cancel: Mutex::new(None),
            pending: Mutex::new(None),
            approve: self.approve.clone(),
            mode: Mutex::new(None),
            suggest: self.suggest.clone(),
            titles: self.titles.clone(),
            busy: AtomicBool::new(false),
            voice: AtomicBool::new(false),
            starting: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            activity: Mutex::new(None),
            session_id: Mutex::new(None),
            asking: Mutex::new(None),
            steer: Mutex::new(None),
            after: Mutex::new(None),
            emit,
        });
        let me = self.me.clone();
        *shared.after.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(move || {
            if let Some(pool) = me.upgrade() {
                pool.settle(id);
            }
        }));
        (id, shared)
    }

    /// The registry a session gets: the host's, plus the browser's tools (in a project), and the app's hook, permission
    /// gate and thread host.
    pub fn registry_fn(&self, shared: Arc<Shared>) -> RegistryFn {
        let base = self.registry.clone();
        let me = self.me.clone();
        let sink = self.sink.clone();
        Arc::new(move |config: &Config, cwd: &Path| {
            let mut r = base(config, cwd, Use::Session)?;
            // The browser works in project chats: each project has its own sign-ins (see leeway-browser). Its skill
            // says how to work in pages, and what to do when the computer has no browser.
            if config.project.is_some() {
                for t in leeway_browser::tools::tools() {
                    r.add_tool(t);
                }
                r.add_skill_source(Arc::new(leeway_browser::skill::BrowserSkill));
            }
            // A project with media generation on gets the media tools and skill; a Studio project has them already.
            #[cfg(feature = "studio")]
            if let Some(id) = config.project.as_deref() {
                let all =
                    leeway_core::project::Projects::load(&leeway_core::project::default_path()).unwrap_or_default();
                if all.get(id).is_some_and(|p| p.generation && p.workbench.as_deref() != Some("studio")) {
                    leeway_workbench_studio::media_for(&mut r, config);
                }
            }
            // A bot's chat suggests routines, which the window shows as cards, and removes them (see crate::routines).
            let sink = sink.clone();
            for t in crate::routines::tools_for(config, Arc::new(move || sink(json!({"kind": "schedules"})))) {
                r.add_tool(t);
            }
            // A bot's chat can send the other bots work (see crate::bot_messages).
            if let Some(t) = crate::bot_messages::tool_for(config, base.clone(), Arc::new(Host { pool: me.clone() })) {
                r.add_tool(t);
            }
            r.add_hook(Arc::new(AppHook { shared: shared.clone() }));
            r.set_gate(Arc::new(AppGate { shared: shared.clone() }));
            r.set_thread_host(Arc::new(Host { pool: me.clone() }));
            Ok(r)
        })
    }

    /// What runs threads and wakes their parents in this program: for runs made outside the pool (a bot's routine
    /// runs), so their reports wake the bot's chat.
    pub fn thread_host(&self) -> Arc<dyn leeway_core::thread::ThreadHost> {
        Arc::new(Host { pool: self.me.clone() })
    }

    /// Show `new` in the window. The session open before keeps running in the background while a turn runs or a
    /// tool call waits for the person; otherwise its worker ends.
    pub fn show(&self, new: Open) {
        self.put(Some(new));
    }

    /// Show no session of this process in the window (one on an SSH host is open instead); a running one goes on in
    /// the background, as when another is shown.
    pub fn hide(&self) {
        self.put(None);
    }

    fn put(&self, new: Option<Open>) {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let mut moved = false;
        if let Some(old) = open.take() {
            match old.session_id() {
                Some(sid) if old.busy() && new.as_ref().is_none_or(|n| old.session_id() != n.session_id()) => {
                    self.bg.lock().unwrap_or_else(|e| e.into_inner()).insert(sid, old);
                    moved = true;
                }
                _ => {
                    old.shared.interrupt();
                    old.shared.answer(false);
                    self.closing(old.shared.clone());
                }
            }
        }
        *open = new;
        drop(open);
        if moved {
            self.changed();
        }
    }

    /// Every worker of this program, open or in the background.
    fn all_shared(&self) -> Vec<Arc<Shared>> {
        let mut all: Vec<Arc<Shared>> = Vec::new();
        if let Some(o) = self.open.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            all.push(o.shared.clone());
        }
        all.extend(self.bg.lock().unwrap_or_else(|e| e.into_inner()).values().map(|o| o.shared.clone()));
        all
    }

    /// How many sessions have a turn running in this program now.
    pub fn turns_running(&self) -> usize {
        self.all_shared().iter().filter(|s| s.busy.load(Ordering::SeqCst)).count()
    }

    /// Stop every turn that waits for the person's yes, answering no: for a relay whose app has gone, where nobody
    /// can answer. Returns how many were stopped.
    pub fn stop_waiting(&self) -> usize {
        let mut n = 0;
        for s in self.all_shared() {
            if s.pending.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                s.interrupt();
                s.answer(false);
                n += 1;
            }
        }
        n
    }

    /// Take `session`'s background worker out of the pool, to show it in the window. Only a worker that is running
    /// a turn is worth taking; an idle one ends.
    pub fn take_bg(&self, session: &str) -> Option<Open> {
        let o = self.bg.lock().unwrap_or_else(|e| e.into_inner()).remove(session)?;
        o.busy().then_some(o)
    }

    /// The live worker of `session`, open or in the background: its command channel and state.
    pub fn live(&self, session: &str) -> Option<(Sender<Cmd>, Arc<Shared>)> {
        if let Some(o) = self.open.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if o.session_id().as_deref() == Some(session) {
                return Some((o.tx.clone(), o.shared.clone()));
            }
        }
        self.bg.lock().unwrap_or_else(|e| e.into_inner()).get(session).map(|o| (o.tx.clone(), o.shared.clone()))
    }

    /// Hand `cmd` to `session`, starting a background worker for it if none is live. A message for a session whose
    /// turn is running joins that turn. False when the session is running elsewhere (another window or the CLI).
    pub fn deliver(&self, session: &str, cmd: Cmd) -> anyhow::Result<bool> {
        // Held across the check and the send, so an idle background worker isn't let go in between.
        let open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let mut bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let live = match open.as_ref().filter(|o| o.session_id().as_deref() == Some(session)) {
            Some(o) => Some((o.tx.clone(), o.shared.clone(), true)),
            None => bg.get(session).map(|o| (o.tx.clone(), o.shared.clone(), false)),
        };
        if let Some((tx, shared, shown)) = live {
            // The window shows this session: what was sent from elsewhere shows there as the person's message.
            if let (true, Cmd::Send(text) | Cmd::Say(text)) = (shown, &cmd) {
                (shared.emit)(UiEvent::Sent { text: text.clone() });
            }
            if shared.busy.swap(true, Ordering::SeqCst) {
                // A turn is running: a message joins it; a wake isn't needed, the turn takes the inbox in.
                if let Cmd::Send(text) | Cmd::Say(text) = &cmd {
                    if !shared.steer(text) {
                        let _ = tx.send(cmd);
                    }
                }
                return Ok(true);
            }
            if tx.send(cmd).is_err() {
                shared.busy.store(false, Ordering::SeqCst);
                anyhow::bail!("the session's worker has stopped");
            }
            return Ok(true);
        }
        let found =
            Session::find_exact(&Session::root(), session).ok_or_else(|| anyhow::anyhow!("no session {session}"))?;
        if found.is_running() {
            return Ok(false);
        }
        // A mode picked for it in the side panel, or for a thread the one the session that started it picked.
        let picked = self.picked.lock().unwrap_or_else(|e| e.into_inner()).remove(session);
        let mode = picked.or_else(|| self.parent_mode(&found, open.as_ref(), &bg));
        let o = self.start(found, mode)?;
        o.shared.busy.store(true, Ordering::SeqCst);
        o.tx.send(cmd).map_err(|_| anyhow::anyhow!("the session's worker has stopped"))?;
        bg.insert(session.to_string(), o);
        drop(bg);
        drop(open);
        self.changed();
        Ok(true)
    }

    /// Hand voice mode's `cmd` to `session` (see [`worker::VoiceCmd`]), starting a background worker for it if none
    /// is live. Unlike [`Pool::deliver`] it never joins a running turn: it waits its place. The worker stays while voice
    /// mode is on. False when the session is running elsewhere.
    #[cfg_attr(not(feature = "voice"), allow(dead_code))]
    pub fn voice(&self, session: &str, cmd: worker::VoiceCmd) -> anyhow::Result<bool> {
        let open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let mut bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let live = match open.as_ref().filter(|o| o.session_id().as_deref() == Some(session)) {
            Some(o) => Some((o.tx.clone(), o.shared.clone())),
            None => bg.get(session).map(|o| (o.tx.clone(), o.shared.clone())),
        };
        let starting = matches!(cmd, worker::VoiceCmd::Start { .. });
        if let Some((tx, shared)) = live {
            if starting {
                shared.voice.store(true, Ordering::SeqCst);
            }
            tx.send(Cmd::Voice(cmd)).map_err(|_| anyhow::anyhow!("the session's worker has stopped"))?;
            return Ok(true);
        }
        // Nothing to end without a worker.
        if matches!(cmd, worker::VoiceCmd::End { .. }) {
            return Ok(true);
        }
        let found =
            Session::find_exact(&Session::root(), session).ok_or_else(|| anyhow::anyhow!("no session {session}"))?;
        if found.is_running() {
            return Ok(false);
        }
        let picked = self.picked.lock().unwrap_or_else(|e| e.into_inner()).remove(session);
        let mode = picked.or_else(|| self.parent_mode(&found, open.as_ref(), &bg));
        let o = self.start(found, mode)?;
        o.shared.voice.store(true, Ordering::SeqCst);
        o.tx.send(Cmd::Voice(cmd)).map_err(|_| anyhow::anyhow!("the session's worker has stopped"))?;
        bg.insert(session.to_string(), o);
        drop(bg);
        drop(open);
        self.changed();
        Ok(true)
    }

    /// The permission mode the session that started thread `found` picked, while it has a worker here.
    fn parent_mode(&self, found: &Session, open: Option<&Open>, bg: &HashMap<String, Open>) -> Option<Mode> {
        let parent = found.load_meta().ok()?.thread_of?;
        let pick = |o: &Open| *o.shared.mode.lock().unwrap_or_else(|e| e.into_inner());
        match open.filter(|o| o.session_id().as_deref() == Some(parent.as_str())) {
            Some(o) => pick(o),
            None => bg.get(&parent).and_then(pick),
        }
    }

    /// Session `session`'s permission mode, as its message box shows it: its worker's, or the one picked for it, or
    /// for a thread the starting session's, or the window's default.
    pub fn mode_of(&self, session: &str) -> Mode {
        if let Some((_, shared)) = self.live(session) {
            return shared.mode();
        }
        if let Some(m) = self.picked.lock().unwrap_or_else(|e| e.into_inner()).get(session) {
            return *m;
        }
        let open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        Session::find_exact(&Session::root(), session)
            .and_then(|f| self.parent_mode(&f, open.as_ref(), &bg))
            .unwrap_or_else(|| Mode::from_u8(self.approve.load(Ordering::SeqCst)))
    }

    /// A bot's permission setting changed: its sessions with a worker here follow it from their next tool call.
    pub fn set_project_mode(&self, project: &str, mode: Mode) {
        let set = |o: &Open| {
            if o.project.as_deref() == Some(project) {
                *o.shared.mode.lock().unwrap_or_else(|e| e.into_inner()) = Some(mode);
            }
        };
        if let Some(o) = self.open.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            set(o);
        }
        self.bg.lock().unwrap_or_else(|e| e.into_inner()).values().for_each(set);
    }

    /// Pick session `session`'s permission mode from its next tool call on: on its worker, or kept for the next one.
    pub fn pick_mode(&self, session: &str, mode: Mode) {
        match self.live(session) {
            Some((_, shared)) => *shared.mode.lock().unwrap_or_else(|e| e.into_inner()) = Some(mode),
            None => {
                self.picked.lock().unwrap_or_else(|e| e.into_inner()).insert(session.to_string(), mode);
            }
        }
    }

    /// A worker for `session`, opened from its folder.
    fn start(&self, session: Session, mode: Option<Mode>) -> anyhow::Result<Open> {
        let (id, shared) = self.shared();
        let make = self.registry_fn(shared.clone());
        let agent = worker::open_agent(session, &make)?;
        // A bot's sessions follow the bot's permission setting, unless a mode was picked for this one.
        *shared.mode.lock().unwrap_or_else(|e| e.into_inner()) =
            mode.or_else(|| bot_mode(agent.meta.project.as_deref()));
        *shared.session_id.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent.meta.session_id.clone());
        let o = Open {
            id,
            workdir: agent.workdir().to_path_buf(),
            sources: agent.config.source_dirs.clone(),
            workbenches: crate::workbenches::catalog().active(&agent.config),
            project: agent.meta.project.clone(),
            config: Box::new(agent.config.clone()),
            tx: worker::spawn(Start::Resume(Box::new(agent)), shared.clone(), make),
            shared,
        };
        Ok(o)
    }

    /// After each command of worker `id`: a background worker whose session went idle ends, and the window hears
    /// that sessions changed.
    fn settle(&self, id: u64) {
        let ended = {
            let mut bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
            let idle = bg.iter().find(|(_, o)| o.id == id && !o.busy()).map(|(sid, _)| sid.clone());
            let gone = idle.and_then(|sid| bg.remove(&sid));
            if let Some(o) = &gone {
                self.closing(o.shared.clone());
            }
            gone.is_some()
        };
        if ended {
            self.changed();
        }
    }

    /// Keep a let-go worker until its thread ends (see [`Pool::closing`]).
    fn closing(&self, shared: Arc<Shared>) {
        let mut list = self.closing.lock().unwrap_or_else(|e| e.into_inner());
        list.retain(|s| !s.ended.load(Ordering::SeqCst));
        if !shared.ended.load(Ordering::SeqCst) {
            list.push(shared);
        }
    }

    /// Let go of every worker of `session`, to delete it: the one shown in the window, a background one, and those
    /// let go before whose threads are still ending. Returns them all, for the caller to wait until each has ended;
    /// an error, with nothing let go, when a turn is running in one.
    pub fn let_go(&self, session: &str) -> Result<Vec<Arc<Shared>>, String> {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let mut bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let shown = open.as_ref().filter(|o| o.session_id().as_deref() == Some(session));
        if shown.is_some_and(Open::busy) || bg.get(session).is_some_and(Open::busy) {
            return Err("a turn is still running; stop it before deleting the session".into());
        }
        let mut out: Vec<Arc<Shared>> = Vec::new();
        let was_shown = shown.is_some();
        for o in [if was_shown { open.take() } else { None }, bg.remove(session)].into_iter().flatten() {
            o.shared.interrupt();
            o.shared.answer(false);
            out.push(o.shared.clone());
        }
        let in_bg = out.len() > usize::from(was_shown);
        drop(bg);
        drop(open);
        self.picked.lock().unwrap_or_else(|e| e.into_inner()).remove(session);
        let mut list = self.closing.lock().unwrap_or_else(|e| e.into_inner());
        list.retain(|s| !s.ended.load(Ordering::SeqCst));
        out.extend(
            list.iter()
                .filter(|s| s.session_id.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(session))
                .cloned(),
        );
        drop(list);
        if in_bg {
            self.changed();
        }
        Ok(out)
    }

    /// Tell the window that a background session started or ended, for its thread lists and counts. (A tool call
    /// waiting on the person, and its answer, reach the window as `approval` and `approval_done` events of the
    /// session's worker.)
    pub fn changed(&self) {
        (self.sink)(json!({"kind": "threads"}));
    }
}

/// How the sessions of the app start threads and wake the sessions that started them (see [`ThreadHost`]).
struct Host {
    pool: Weak<Pool>,
}

impl ThreadHost for Host {
    fn send(&self, thread: &str, text: &str) -> anyhow::Result<()> {
        let pool = self.pool.upgrade().ok_or_else(|| anyhow::anyhow!("the app is closing"))?;
        if !pool.deliver(thread, Cmd::Send(text.to_string()))? {
            anyhow::bail!("the thread is open somewhere else (another window or the command line); message it there");
        }
        Ok(())
    }

    fn wake(&self, parent: &str) {
        if let Some(pool) = self.pool.upgrade() {
            // A parent running elsewhere takes the reports in with its next message.
            let _ = pool.deliver(parent, Cmd::Wake);
        }
    }
}

/// The permission mode a session of `project` starts with when it is a bot: the bot's setting. None for a plain
/// project (the session follows Settings).
pub(crate) fn bot_mode(project: Option<&str>) -> Option<Mode> {
    let store = leeway_core::project::Projects::load(&leeway_core::project::default_path()).ok()?;
    let p = store.find(project?).ok().filter(|p| p.is_bot())?;
    Some(leeway_core::bot::Bot::load(p).ok()?.permissions.mode())
}
