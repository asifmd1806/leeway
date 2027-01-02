//! The sessions that have a live worker: the ones open in windows, and those that run on in the background. A
//! session runs in the background when it is a thread another session started (see [`leeway_core::thread`]), when
//! a thread's report wakes the session that started it, and when the person opens another session, or closes the
//! window, while its turn is still running. A background worker ends once its session is idle; opening such a
//! session in a window while it still runs shows the same worker, with its approval prompt if one waits.
//!
//! Each window has its own open session: a program that serves several (the app daemon, with a desktop app and web
//! tabs connected) names the window a request comes from with [`with_view`], and the commands that act on "the open
//! session" act on that window's. A session open in two windows has one worker, which both show.

use crate::backend::{BaseRegistry, Sink, Use};
use crate::worker::{self, AppGate, AppHook, Cmd, RegistryFn, Shared, Start, UiEvent};
use leeway_core::permission::Mode;
use leeway_core::session::Session;
use leeway_core::thread::ThreadHost;
use leeway_core::Config;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, Weak};

thread_local! {
    /// The window this thread's request came from (see [`with_view`]).
    static VIEW: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Run `f` as a request from window `view`: the open session it reads and changes is that window's. A program with
/// one window leaves it empty.
pub fn with_view<T>(view: &str, f: impl FnOnce() -> T) -> T {
    let before = VIEW.with(|v| std::mem::replace(&mut *v.borrow_mut(), view.to_string()));
    let out = f();
    VIEW.with(|v| *v.borrow_mut() = before);
    out
}

/// The window the request on this thread came from: empty for a program with one window.
pub fn current_view() -> String {
    VIEW.with(|v| v.borrow().clone())
}

/// This program's name for itself among the clients of a host, new each time it starts: the windows it names on a
/// host start with it, so they can't be taken for another program's.
pub fn instance() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        format!("{:x}-{:x}", std::process::id(), nanos)
    })
}

/// A session's live worker.
pub(crate) struct Open {
    pub id: u64,
    pub tx: Sender<Cmd>,
    pub shared: Arc<Shared>,
    /// The folder the session was opened in; [`Open::workdir`] is where it works.
    pub dir: PathBuf,
    /// The source folders it was opened with; [`Open::sources`] are the ones it works with.
    pub dirs: Vec<PathBuf>,
    pub workbenches: Vec<String>,
    /// The session's project, by id.
    pub project: Option<String>,
    pub space: Option<String>,
    /// The settings the session started with, for its slash menu.
    pub config: Box<Config>,
}

impl Open {
    /// The session's working folder: its worktree once its first message made one, else where it was opened.
    pub fn workdir(&self) -> PathBuf {
        match self.shared.moved.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some(m) => m.dir.clone(),
            None => self.dir.clone(),
        }
    }

    /// The branch of the session's own worktree, when it works in one.
    pub fn branch(&self) -> Option<String> {
        match self.shared.moved.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some(m) => Some(m.branch.clone()),
            None => self.config.worktree.as_ref().map(|w| w.branch.clone()),
        }
    }

    /// The session works in a git worktree of its own.
    pub fn in_worktree(&self) -> bool {
        self.config.worktree.is_some() || self.shared.moved.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// The session's source folders, and its repository's own checkout when it works in a worktree, which the
    /// panels may also read.
    pub fn sources(&self) -> Vec<PathBuf> {
        match self.shared.moved.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some(m) => m.folders.clone(),
            None => self.dirs.clone(),
        }
    }

    pub fn session_id(&self) -> Option<String> {
        self.shared.session_id.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A turn is running, or voice mode is on: the worker is still needed.
    fn busy(&self) -> bool {
        self.shared.busy.load(Ordering::SeqCst) || self.shared.voice.load(Ordering::SeqCst)
    }
}

/// The session open in this request's window (see [`Pool::open`]), while the windows' list is locked.
pub(crate) struct OpenSlot<'a> {
    views: std::sync::MutexGuard<'a, HashMap<String, Arc<Open>>>,
    view: String,
}

impl OpenSlot<'_> {
    pub fn as_ref(&self) -> Option<&Open> {
        self.views.get(&self.view).map(|o| &**o)
    }
}

pub(crate) struct Pool {
    /// The session open in each window, by the window's view (see [`with_view`]). Lock it before [`Pool::bg`] when
    /// both are needed.
    views: Mutex<HashMap<String, Arc<Open>>>,
    /// Sessions running in the background, by session id.
    pub bg: Mutex<HashMap<String, Arc<Open>>>,
    /// How many connections use each window.
    users: Mutex<HashMap<String, usize>>,
    pub next_id: AtomicU64,
    pub approve: Arc<AtomicU8>,
    pub suggest: Arc<AtomicBool>,
    pub titles: Arc<AtomicBool>,
    pub registry: BaseRegistry,
    pub sink: Sink,
    /// Modes recorded for interrupted turns to carry on; transient and never a new explicit approval.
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
            views: Mutex::new(HashMap::new()),
            bg: Mutex::new(HashMap::new()),
            users: Mutex::new(HashMap::new()),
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
            hand_over: Mutex::new(None),
            handing_over: AtomicBool::new(false),
            pending: Mutex::new(None),
            approve: self.approve.clone(),
            permissions: Mutex::new(crate::session_permissions::State::default()),
            suggest: self.suggest.clone(),
            titles: self.titles.clone(),
            busy: AtomicBool::new(false),
            voice: AtomicBool::new(false),
            starting: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            activity: Mutex::new(None),
            session_id: Mutex::new(None),
            moved: Mutex::new(None),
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

    /// The registry a session gets: the host's, plus the browser command (in an owned session), and the app's hook, permission
    /// gate and thread host.
    pub fn registry_fn(&self, shared: Arc<Shared>) -> RegistryFn {
        let base = self.registry.clone();
        let me = self.me.clone();
        let sink = self.sink.clone();
        Arc::new(move |config: &Config, cwd: &Path| {
            let mut r = base(config, cwd, Use::Session)?;
            // The bundled browser skill is already in the core registry. Preserve the existing
            // owner-scoped browser command/profile boundary; guidance alone grants no tool access.
            if config.project.is_some() {
                r.add_environment(Arc::new(leeway_browser::skill::Command));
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
            #[cfg(feature = "studio")]
            if let Some(id) = config.space.as_deref() {
                let all = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).unwrap_or_default();
                if all.get(id).is_some_and(|s| s.generation && s.workbench.as_deref() != Some("studio")) {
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

    /// The session open in this request's window.
    pub fn open(&self) -> OpenSlot<'_> {
        OpenSlot { views: self.views.lock().unwrap_or_else(|e| e.into_inner()), view: current_view() }
    }

    /// Show `new` in this request's window. The session open there before keeps running in the background while a
    /// turn runs or a tool call waits for the person (or while another window shows it); otherwise its worker ends.
    pub fn show(&self, new: Arc<Open>) {
        self.put(&current_view(), Some(new));
    }

    /// Show no session of this process in this request's window (one on an SSH host is open instead); a running one
    /// goes on in the background, as when another is shown.
    pub fn hide(&self) {
        self.put(&current_view(), None);
    }

    /// Window `view` closed: its open session goes on in the background while a turn runs, as when another is shown.
    pub fn forget_view(&self, view: &str) {
        self.put(view, None);
    }

    /// A connection started using window `view` (see [`crate::relay::serve_lines`]).
    pub fn use_view(&self, view: &str) {
        *self.users.lock().unwrap_or_else(|e| e.into_inner()).entry(view.to_string()).or_default() += 1;
    }

    /// A connection stopped using window `view`; how many still use it.
    pub fn leave_view(&self, view: &str) -> usize {
        let mut users = self.users.lock().unwrap_or_else(|e| e.into_inner());
        let n = users.get(view).copied().unwrap_or(0).saturating_sub(1);
        if n == 0 {
            users.remove(view);
        } else {
            users.insert(view.to_string(), n);
        }
        n
    }

    /// How many connections use window `view`.
    pub fn view_users(&self, view: &str) -> usize {
        self.users.lock().unwrap_or_else(|e| e.into_inner()).get(view).copied().unwrap_or(0)
    }

    fn put(&self, view: &str, new: Option<Arc<Open>>) {
        let mut views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let old = views.remove(view);
        let new_sid = new.as_ref().and_then(|n| n.session_id());
        if let Some(n) = new {
            views.insert(view.to_string(), n);
        }
        let mut moved = false;
        // A worker another window (or this one, again) still shows stays as it is.
        if let Some(old) = old.filter(|o| !views.values().any(|v| Arc::ptr_eq(v, o))) {
            match old.session_id() {
                Some(sid) if old.busy() && new_sid.as_deref() != Some(sid.as_str()) => {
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
        drop(views);
        if moved {
            self.changed();
        }
    }

    /// The worker another window shows for `session`, to show it in this request's window too.
    pub fn shown_elsewhere(&self, session: &str) -> Option<Arc<Open>> {
        let here = current_view();
        let views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        views.iter().find(|(v, o)| **v != here && o.session_id().as_deref() == Some(session)).map(|(_, o)| o.clone())
    }

    /// Every worker of this program, open or in the background.
    fn all_shared(&self) -> Vec<Arc<Shared>> {
        let mut all: Vec<Arc<Shared>> = Vec::new();
        for o in self.views.lock().unwrap_or_else(|e| e.into_inner()).values() {
            if !all.iter().any(|s| Arc::ptr_eq(s, &o.shared)) {
                all.push(o.shared.clone());
            }
        }
        all.extend(self.bg.lock().unwrap_or_else(|e| e.into_inner()).values().map(|o| o.shared.clone()));
        all
    }

    /// A live voice connection can execute commands outside a text turn.
    pub(crate) fn space_has_voice(&self, id: &str) -> bool {
        let views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        views.values().chain(bg.values()).any(|o| o.space.as_deref() == Some(id) && o.shared.voice.load(Ordering::SeqCst))
    }

    /// The sessions with a turn running in this program now, and each one's permission mode.
    pub fn running_turns(&self) -> Vec<(String, Mode)> {
        let views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<(String, Mode)> = Vec::new();
        for o in views.values().chain(bg.values()) {
            if let Some(sid) = o.session_id().filter(|_| o.shared.busy.load(Ordering::SeqCst)) {
                if !out.iter().any(|(s, _)| *s == sid) {
                    out.push((sid, o.shared.mode()));
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Hand every turn running here to the program that takes over (see [`Shared::hand_over`]); the sessions handed,
    /// with each one's permission mode.
    pub fn hand_over(&self) -> Vec<(String, Mode)> {
        let turns = self.running_turns();
        for s in self.all_shared() {
            if s.busy.load(Ordering::SeqCst) {
                s.hand_over();
            }
        }
        turns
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
    pub fn take_bg(&self, session: &str) -> Option<Arc<Open>> {
        let o = self.bg.lock().unwrap_or_else(|e| e.into_inner()).remove(session)?;
        o.busy().then_some(o)
    }

    /// The live worker of `session`, open or in the background: its command channel and state.
    pub fn live(&self, session: &str) -> Option<(Sender<Cmd>, Arc<Shared>)> {
        if let Some(o) = shown(&self.views.lock().unwrap_or_else(|e| e.into_inner()), session) {
            return Some((o.tx.clone(), o.shared.clone()));
        }
        self.bg.lock().unwrap_or_else(|e| e.into_inner()).get(session).map(|o| (o.tx.clone(), o.shared.clone()))
    }

    /// Hand `cmd` to `session`, starting a background worker for it if none is live. A message for a session whose
    /// turn is running joins that turn. False when the session is running elsewhere (another window or the CLI).
    pub fn deliver(&self, session: &str, cmd: Cmd) -> anyhow::Result<bool> {
        let found = Session::find_exact(&Session::root(), session).ok_or_else(|| anyhow::anyhow!("no session {session}"))?;
        let meta = found.load_meta()?;
        let _claim = meta.space.as_deref().map(|id| worker::space_claim(id, false)).transpose()?;
        // Held across the check and the send, so an idle background worker isn't let go in between.
        let views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let mut bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let live = match shown(&views, session) {
            Some(o) => Some((o.tx.clone(), o.shared.clone(), true)),
            None => bg.get(session).map(|o| (o.tx.clone(), o.shared.clone(), false)),
        };
        if let Some((tx, shared, shown)) = live {
            // The window shows this session: what was sent from elsewhere shows there as the person's message.
            if let (true, Cmd::Send(text) | Cmd::Say(text)) = (shown, &cmd) {
                (shared.emit)(UiEvent::Sent { text: text.clone(), from: None });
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
        if found.is_running() {
            return Ok(false);
        }
        // A mode picked for it in the side panel, or for a thread the one the session that started it picked.
        let picked = self.picked.lock().unwrap_or_else(|e| e.into_inner()).remove(session);
        let mode = picked.or_else(|| self.parent_mode(&found, &views, &bg));
        let o = self.start(found, mode)?;
        o.shared.busy.store(true, Ordering::SeqCst);
        o.tx.send(cmd).map_err(|_| anyhow::anyhow!("the session's worker has stopped"))?;
        bg.insert(session.to_string(), Arc::new(o));
        drop(bg);
        drop(views);
        self.changed();
        Ok(true)
    }

    /// Hand voice mode's `cmd` to `session` (see [`worker::VoiceCmd`]), starting a background worker for it if none
    /// is live. Unlike [`Pool::deliver`] it never joins a running turn: it waits its place. The worker stays while voice
    /// mode is on. False when the session is running elsewhere.
    #[cfg_attr(not(feature = "voice"), allow(dead_code))]
    pub fn voice(&self, session: &str, cmd: worker::VoiceCmd) -> anyhow::Result<bool> {
        let views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let mut bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let live = match shown(&views, session) {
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
        let mode = picked.or_else(|| self.parent_mode(&found, &views, &bg));
        let o = self.start(found, mode)?;
        o.shared.voice.store(true, Ordering::SeqCst);
        o.tx.send(Cmd::Voice(cmd)).map_err(|_| anyhow::anyhow!("the session's worker has stopped"))?;
        bg.insert(session.to_string(), Arc::new(o));
        drop(bg);
        drop(views);
        self.changed();
        Ok(true)
    }

    /// The permission mode the session that started thread `found` picked, while it has a worker here.
    fn parent_mode(
        &self,
        found: &Session,
        views: &HashMap<String, Arc<Open>>,
        bg: &HashMap<String, Arc<Open>>,
    ) -> Option<Mode> {
        let parent = found.load_meta().ok()?.thread_of?;
        let pick = |o: &Arc<Open>| {
            let (mode, own) = o.shared.permission_state();
            own.then_some(mode)
        };
        match shown(views, &parent) {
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
        let views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let global = Mode::from_u8(self.approve.load(Ordering::SeqCst));
        Session::find_exact(&Session::root(), session)
            .and_then(|f| crate::session_permissions::saved_mode(&f, global, self.parent_mode(&f, &views, &bg)).ok())
            .unwrap_or(Mode::Ask)
    }

    /// Global or bot settings changed. Report each worker's current effective mode without answering any pending question.
    pub fn permissions_changed(&self) {
        let views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let workers: Vec<_> = views.values().chain(bg.values()).map(|o| o.shared.clone()).collect();
        drop(bg);
        drop(views);
        for shared in workers {
            shared.refresh_permission_policy();
        }
    }

    /// Save an explicit choice, even if this conversation currently has no worker.
    pub fn choose_mode(&self, session: &Session, mode: Mode) -> anyhow::Result<()> {
        let sid = session.load_meta()?.session_id;
        let views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let live = shown(&views, &sid).or_else(|| bg.get(&sid)).map(|o| o.shared.clone());
        if let Some(shared) = live {
            drop(bg);
            drop(views);
            shared.choose_permission(mode)
        } else {
            // Keep worker registration serialized with a pick for an inactive session.
            crate::session_permissions::choose_saved(session, mode, Mode::from_u8(self.approve.load(Ordering::SeqCst)))
        }
    }

    /// A previous in-flight turn's mode is transient; never save it as a fresh permission selection.
    pub fn carry_mode(&self, session: &str, mode: Mode) {
        self.picked.lock().unwrap_or_else(|e| e.into_inner()).insert(session.to_string(), mode);
    }

    /// A worker for `session`, opened from its folder.
    fn start(&self, session: Session, mode: Option<Mode>) -> anyhow::Result<Open> {
        let (id, shared) = self.shared();
        let make = self.registry_fn(shared.clone());
        let meta = session.load_meta()?;
        shared.bind_permissions(meta.project.as_deref(), Some(&session), mode)?;
        let agent = worker::open_agent(session, &make)?;
        *shared.session_id.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent.meta.session_id.clone());
        let o = Open {
            id,
            dir: agent.workdir().to_path_buf(),
            dirs: crate::worktrees::folders(&agent.config),
            workbenches: crate::workbenches::catalog().active(&agent.config),
            project: agent.meta.project.clone(),
            space: agent.meta.space.clone(),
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
            let gone = idle.as_ref().and_then(|sid| bg.remove(sid));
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
        let mut views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let mut bg = self.bg.lock().unwrap_or_else(|e| e.into_inner());
        let shown = shown(&views, session).cloned();
        if shown.as_deref().is_some_and(Open::busy) || bg.get(session).is_some_and(|o| o.busy()) {
            return Err("a turn is still running; stop it before deleting the session".into());
        }
        let mut out: Vec<Arc<Shared>> = Vec::new();
        if let Some(o) = &shown {
            views.retain(|_, v| !Arc::ptr_eq(v, o));
        }
        let in_bg = bg.contains_key(session);
        for o in [shown, bg.remove(session)].into_iter().flatten() {
            o.shared.interrupt();
            o.shared.answer(false);
            out.push(o.shared.clone());
        }
        drop(bg);
        drop(views);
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

/// The worker a window shows for `session`.
fn shown<'a>(views: &'a HashMap<String, Arc<Open>>, session: &str) -> Option<&'a Arc<Open>> {
    views.values().find(|o| o.session_id().as_deref() == Some(session))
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
