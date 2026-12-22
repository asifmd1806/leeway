//! SSH hosts as the app sees them: each one connected on its own, with Leeway's relay (`leeway relay`, see
//! [`crate::relay`]) installed and started there.
//!
//! [`Hosts`] keeps a slot for each host that should be connected: every host added in Settings > SSH hosts, every
//! host a project's folder is on, and any other host the person connected by hand. Each slot has its own thread,
//! which:
//!
//! 1. checks the host over `ssh` and whether this version of Leeway is installed there ([`install::check`]),
//! 2. installs it when it isn't ([`install::download`]: the host downloads the release itself),
//! 3. starts the relay in one long `ssh` connection ([`install::start`]) and waits for its hello,
//! 4. and when that connection ends, tries again after a pause that grows (2 s, 4 s, … up to a minute).
//!
//! Nothing here blocks anything else: a slow or unreachable host only keeps its own thread waiting. Some failures
//! need the person before a new try makes sense, so the slot waits for them: a host key `ssh` doesn't know yet
//! (Trust), a refused sign-in (fix the password or key, then Connect), a failed install (Install).
//!
//! Every change of a slot's status goes to the window as `{"kind": "hosts", "hosts": [...]}`.

use crate::backend::Sink;
use leeway_host::{hosts, install, ssh};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// How the app reaches a host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    /// Not connected, and not trying (stopped, or never started).
    #[default]
    Idle,
    Connecting,
    Connected,
    /// Couldn't connect, or the connection dropped; trying again.
    Offline,
    /// `ssh` doesn't know the host's key yet; waiting for Trust.
    Untrusted,
    /// The host's key is not the one `ssh` knows; waiting for the person to sort out `known_hosts`.
    KeyChanged,
    /// The host refused the sign-in; waiting for a new password or key.
    Denied,
}

/// The relay on a host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayState {
    /// Not checked yet.
    #[default]
    Unknown,
    NotInstalled,
    Installing,
    Starting,
    Running,
    Stopped,
    /// The install or the relay failed; waiting for Install.
    Failed,
}

/// A host's status, as Settings shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HostStatus {
    pub name: String,
    pub connection: Connection,
    pub relay: RelayState,
    /// What went wrong last, in a line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The relay's Leeway version, once it said hello.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// `linux` or `macos`, once known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    /// The home folder there, once the relay said hello.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    /// Seconds until the next try, while offline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_in: Option<u64>,
}

// ---- the relay's client ---------------------------------------------------------------------------------------------

type Pending = Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>>;

/// A running relay on another computer, spoken to over its `ssh` connection, or a daemon on this computer spoken to
/// over its socket ([`Relay::over`]).
pub struct Relay {
    /// The `ssh` program, for a relay on another computer.
    child: Mutex<Option<Child>>,
    stdin: Mutex<Box<dyn Write + Send>>,
    /// Ends a connection that has no `ssh` program to end.
    close: Option<Box<dyn Fn() + Send + Sync>>,
    pending: Pending,
    next: AtomicU64,
    alive: Arc<AtomicBool>,
    done: Mutex<mpsc::Receiver<()>>,
    /// The last lines `ssh` and the relay wrote to standard error.
    stderr: Arc<Mutex<Vec<String>>>,
    /// What the relay said first (see [`crate::relay::hello`]).
    pub hello: Value,
    /// Which relay this is, of all this app has started: a relay that starts again gets a new number.
    pub serial: u64,
    /// The host daemon's id, from the hello ([`crate::hostd`]); none where the relay runs the backend itself.
    pub daemon: Option<String>,
    /// The SSH host it runs on, as Settings > SSH hosts names it; None: a daemon on this computer.
    host: Option<String>,
}

static SERIALS: AtomicU64 = AtomicU64::new(1);

/// `use_settings` arguments with host `entry`'s worktrees folder in place of this computer's (none: the host's
/// default).
fn with_worktrees(mut args: Value, entry: Option<hosts::HostEntry>) -> Value {
    if let Some(session) = args.pointer_mut("/settings/session").and_then(Value::as_object_mut) {
        match entry.and_then(|e| e.worktrees) {
            Some(w) => session.insert("worktrees".into(), Value::String(w)),
            None => session.remove("worktrees"),
        };
    }
    args
}

/// What a host calls window `view` of this program: the view, after this program's own name (see
/// [`crate::pool::instance`]), so that it is this program's alone and the same after a reconnect.
pub fn host_view(view: &str) -> String {
    if view.is_empty() {
        crate::pool::instance().to_string()
    } else {
        format!("{}/{view}", crate::pool::instance())
    }
}

/// The thread that reads a relay's lines: its hello, answers to the requests waiting in `pending`, and events.
struct Reader {
    pending: Pending,
    alive: Arc<AtomicBool>,
    done: mpsc::Receiver<()>,
}

impl Reader {
    fn start(
        input: Box<dyn Read + Send>,
        on_event: impl Fn(Value) + Send + 'static,
        seen: Arc<AtomicU64>,
    ) -> Result<(Reader, mpsc::Receiver<Value>), String> {
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let (hello_tx, hello_rx) = mpsc::channel::<Value>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        {
            let (pending, alive) = (pending.clone(), alive.clone());
            std::thread::Builder::new()
                .name("leeway-relay-client".into())
                .spawn(move || {
                    let mut hello_tx = Some(hello_tx);
                    for line in BufReader::new(input).lines().map_while(Result::ok) {
                        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                            continue;
                        };
                        if let Some(h) = msg.get("hello") {
                            if let Some(tx) = hello_tx.take() {
                                let _ = tx.send(h.clone());
                            }
                        } else if let Some(ev) = msg.get("event") {
                            if let Some(q) = msg.get("seq").and_then(Value::as_u64) {
                                if q <= seen.load(Ordering::SeqCst) {
                                    continue;
                                }
                                seen.store(q, Ordering::SeqCst);
                            }
                            on_event(ev.clone());
                        } else if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                            let tx = pending.lock().ok().and_then(|mut p| p.remove(&id));
                            if let Some(tx) = tx {
                                let answer = match msg.get("error") {
                                    Some(e) => Err(e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string())),
                                    None => Ok(msg.get("ok").cloned().unwrap_or(Value::Null)),
                                };
                                let _ = tx.send(answer);
                            }
                        }
                    }
                    alive.store(false, Ordering::SeqCst);
                    if let Ok(mut p) = pending.lock() {
                        for (_, tx) in p.drain() {
                            let _ = tx.send(Err("the connection to the host closed".into()));
                        }
                    }
                    let _ = done_tx.send(());
                })
                .map_err(|e| e.to_string())?;
        }
        Ok((Reader { pending, alive, done: done_rx }, hello_rx))
    }
}

/// How long a relay may take to say hello: a backend starting on a slow computer.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(60);

fn tail(lines: &Mutex<Vec<String>>) -> String {
    lines.lock().map(|l| l.join("\n")).unwrap_or_default()
}

impl Relay {
    /// Start `cmd` (an `ssh` command that runs `leeway relay` there) and wait up to `timeout` for its hello.
    /// `on_event` gets the relay's backend events. When it doesn't start, the error has `ssh`'s exit code (255:
    /// the connection failed; none: it took too long) and why.
    pub fn spawn(
        cmd: Command,
        on_event: impl Fn(Value) + Send + 'static,
        timeout: Duration,
    ) -> Result<Relay, (Option<i32>, String)> {
        Relay::spawn_with(cmd, on_event, timeout, Arc::new(AtomicU64::new(0)))
    }

    /// [`Relay::spawn`], where `seen` is the number (`seq`) of the last event already passed on from this host: an
    /// event the host sends again after a reconnect, with a number at or below it, is passed over.
    pub fn spawn_with(
        mut cmd: Command,
        on_event: impl Fn(Value) + Send + 'static,
        timeout: Duration,
        seen: Arc<AtomicU64>,
    ) -> Result<Relay, (Option<i32>, String)> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| (None, format!("could not start ssh: {e}")))?;
        let stdin = child.stdin.take().ok_or((None, "no input to the relay".to_string()))?;
        let stdout = child.stdout.take().ok_or((None, "no output from the relay".to_string()))?;
        let stderr_pipe = child.stderr.take();
        let stderr = Arc::new(Mutex::new(Vec::<String>::new()));
        if let Some(pipe) = stderr_pipe {
            let lines = stderr.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    if let Ok(mut l) = lines.lock() {
                        l.push(line);
                        if l.len() > 20 {
                            l.remove(0);
                        }
                    }
                }
            });
        }
        let (reader, hello_rx) = Reader::start(Box::new(stdout), on_event, seen).map_err(|e| (None, e))?;
        let hello = match hello_rx.recv_timeout(timeout) {
            Ok(h) => h,
            Err(e) => {
                if e == mpsc::RecvTimeoutError::Timeout {
                    let _ = child.kill();
                }
                let code = child.wait().ok().and_then(|s| s.code());
                // Give the stderr reader a moment to take the last lines.
                std::thread::sleep(Duration::from_millis(100));
                let why = tail(&stderr);
                return Err((
                    code,
                    match e {
                        mpsc::RecvTimeoutError::Timeout => format!(
                            "the relay didn't start in time{}",
                            if why.is_empty() { String::new() } else { format!(": {why}") }
                        ),
                        mpsc::RecvTimeoutError::Disconnected if why.is_empty() => {
                            "the relay ended before it started".into()
                        }
                        mpsc::RecvTimeoutError::Disconnected => why,
                    },
                ));
            }
        };
        Ok(Relay::made(reader, hello, Box::new(stdin), Some(child), None, stderr))
    }

    /// A daemon on this computer, spoken to over a connection already made: `input` is what it sends, `output` where
    /// requests go, and `close` ends the connection. Waits up to `timeout` for its hello.
    pub fn over(
        input: Box<dyn Read + Send>,
        output: Box<dyn Write + Send>,
        close: Box<dyn Fn() + Send + Sync>,
        on_event: impl Fn(Value) + Send + 'static,
        timeout: Duration,
        seen: Arc<AtomicU64>,
    ) -> Result<Relay, String> {
        let (reader, hello_rx) = Reader::start(input, on_event, seen)?;
        match hello_rx.recv_timeout(timeout) {
            Ok(hello) => Ok(Relay::made(reader, hello, output, None, Some(close), Arc::default())),
            Err(_) => {
                close();
                Err("the daemon didn't say hello".into())
            }
        }
    }

    fn made(
        reader: Reader,
        hello: Value,
        stdin: Box<dyn Write + Send>,
        child: Option<Child>,
        close: Option<Box<dyn Fn() + Send + Sync>>,
        stderr: Arc<Mutex<Vec<String>>>,
    ) -> Relay {
        Relay {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            close,
            pending: reader.pending,
            next: AtomicU64::new(1),
            alive: reader.alive,
            done: Mutex::new(reader.done),
            stderr,
            daemon: hello.get("daemon_id").and_then(Value::as_str).map(str::to_string),
            hello,
            serial: SERIALS.fetch_add(1, Ordering::Relaxed),
            host: None,
        }
    }

    /// The relay runs on SSH host `target`: the settings it is handed carry that host's own worktrees folder.
    pub fn on_host(mut self, target: &str) -> Relay {
        self.host = Some(hosts::host_part(target).to_string());
        self
    }

    /// Which backend on the host this connection reaches: its daemon, which outlives connections, or else this relay.
    pub fn tag(&self) -> String {
        self.daemon.clone().unwrap_or_else(|| format!("relay-{}", self.serial))
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Run `cmd` there (any command of [`crate::backend::Backend::call`]) and wait up to `timeout` for its answer. A
    /// request from a window of a program with several carries the window's view.
    pub fn call(&self, cmd: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        if !self.is_alive() {
            return Err("the connection to the host closed".into());
        }
        // Settings go to each host with its own worktrees folder (Settings > SSH hosts), not this computer's.
        let args = match (&self.host, cmd) {
            (Some(h), "use_settings") => {
                with_worktrees(args, hosts::HostsFile::load().ok().and_then(|f| f.get(h).cloned()))
            }
            _ => args,
        };
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().map_err(|e| e.to_string())?.insert(id, tx);
        // The window this request comes from (see crate::pool::with_view): a host keeps each window's open session
        // apart, and through a dropped connection.
        let view = crate::pool::current_view();
        let view = match (self.child_less(), view.is_empty()) {
            (false, _) => Some(host_view(&view)),
            (true, true) => None,
            (true, false) => Some(view),
        };
        let line = match view {
            None => json!({"id": id, "cmd": cmd, "args": args}),
            Some(v) => json!({"id": id, "cmd": cmd, "args": args, "view": v}),
        }
        .to_string();
        let written = self.stdin.lock().map_err(|e| e.to_string()).and_then(|mut w| {
            writeln!(w, "{line}").and_then(|_| w.flush()).map_err(|_| "the connection to the host closed".to_string())
        });
        if let Err(e) = written {
            self.pending.lock().ok().map(|mut p| p.remove(&id));
            return Err(e);
        }
        match rx.recv_timeout(timeout) {
            Ok(answer) => answer,
            Err(_) => {
                self.pending.lock().ok().map(|mut p| p.remove(&id));
                Err(format!("the host didn't answer {cmd} in time"))
            }
        }
    }

    /// Whether this is a connection to a daemon on this computer ([`Relay::over`]), not to a host.
    fn child_less(&self) -> bool {
        self.close.is_some()
    }

    /// Wait until the connection ends, or `timeout` passes (then `false`).
    pub fn wait(&self, timeout: Duration) -> bool {
        if !self.is_alive() {
            return true;
        }
        let Ok(done) = self.done.lock() else {
            return !self.is_alive();
        };
        matches!(done.recv_timeout(timeout), Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected))
    }

    /// End the connection.
    pub fn stop(&self) {
        if let Ok(mut c) = self.child.lock() {
            if let Some(c) = c.as_mut() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        if let Some(close) = &self.close {
            close();
        }
    }

    /// How the connection ended: `ssh`'s exit code (255: the connection failed) and its last lines.
    pub fn ending(&self) -> (Option<i32>, String) {
        let code =
            self.child.lock().ok().and_then(|mut c| c.as_mut().and_then(|c| c.wait().ok())).and_then(|s| s.code());
        (code, tail(&self.stderr))
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---- what went wrong ------------------------------------------------------------------------------------------------

/// Why `ssh` couldn't connect, from what it wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Untrusted(String),
    KeyChanged(String),
    Denied(String),
    Offline(String),
}

/// The line worth showing from what `ssh` wrote.
fn last_line(stderr: &str) -> String {
    stderr
        .lines()
        .map(|l| l.trim().trim_start_matches("leeway-install: "))
        .rfind(|l| {
            !l.is_empty()
                && !l.starts_with("leeway-")
                && !l.starts_with("@@@")
                && !l.starts_with("Warning: Permanently added")
        })
        .unwrap_or("ssh could not connect")
        .to_string()
}

pub fn classify(stderr: &str) -> Refusal {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("identification has changed") || lower.contains("host key for") && lower.contains("has changed") {
        Refusal::KeyChanged("the host's key is not the one ssh knows for it".into())
    } else if lower.contains("host key verification failed")
        || lower.contains("no matching host key") && lower.contains("known")
    {
        Refusal::Untrusted("ssh doesn't know this host's key yet".into())
    } else if lower.contains("permission denied") || lower.contains("too many authentication failures") {
        Refusal::Denied(last_line(stderr))
    } else {
        Refusal::Offline(last_line(stderr))
    }
}

/// The pause before try `n` (from 0) after a failure: 2 s, 4 s, 8 s, … up to a minute.
pub fn backoff(n: u32) -> Duration {
    Duration::from_secs((2u64 << n.min(5)).min(60))
}

// ---- the slots ------------------------------------------------------------------------------------------------------

#[derive(Default)]
struct SlotState {
    status: HostStatus,
    /// Should be connected.
    want: bool,
    /// Waiting for the person before trying again.
    hold: bool,
    /// Accept the host's key on the next try (Trust).
    trust: bool,
    /// Taken off the list: the thread ends.
    gone: bool,
    /// Counts the person's actions, so a pause between tries ends early on one.
    poke: u64,
}

struct Slot {
    /// What `ssh` connects to: a host name, or `user@host` from a project's folder.
    target: Mutex<String>,
    state: Mutex<SlotState>,
    wake: Condvar,
    relay: Mutex<Option<Arc<Relay>>>,
    /// The host daemon the last connection reached, and the last event passed on from it: a connection to the same
    /// daemon asks for the events after it ([`attach`]).
    daemon: Mutex<Option<String>>,
    seen: Arc<AtomicU64>,
}

impl Slot {
    fn target(&self) -> String {
        self.target.lock().map(|t| t.clone()).unwrap_or_default()
    }
}

/// Where relays come from: the version to run there and the download address.
#[derive(Clone, Debug)]
pub struct Source {
    pub version: Option<String>,
    pub url: Option<String>,
}

/// The version hosts run: `LEEWAY_RELAY_VERSION`, else the release this program is.
pub fn relay_version() -> Option<String> {
    std::env::var("LEEWAY_RELAY_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| install::release().map(str::to_string))
}

/// Where hosts download `version` from: the address in Settings, else the GitHub release.
pub fn download_url(file: &hosts::HostsFile, version: &str) -> String {
    install::download_url(file.downloads.as_deref().unwrap_or(install::DEFAULT_DOWNLOADS), version)
}

type EventHook = Arc<dyn Fn(&str, Value) + Send + Sync>;

struct Inner {
    sink: Sink,
    slots: Mutex<BTreeMap<String, Arc<Slot>>>,
    started: AtomicBool,
    /// Where relays' backend events go (remote sessions); dropped until something listens.
    on_event: Mutex<Option<EventHook>>,
}

/// The app's SSH hosts and their connections (see the module's comment).
#[derive(Clone)]
pub struct Hosts {
    inner: Arc<Inner>,
}

/// The key a host's slot is kept under: the host part of its target, in lower case.
pub fn key(target: &str) -> String {
    hosts::host_part(target).to_ascii_lowercase()
}

impl Hosts {
    pub fn new(sink: Sink) -> Hosts {
        Hosts {
            inner: Arc::new(Inner {
                sink,
                slots: Mutex::new(BTreeMap::new()),
                started: AtomicBool::new(false),
                on_event: Mutex::new(None),
            }),
        }
    }

    /// Send relays' backend events to `hook` (with the host's key).
    pub fn on_event(&self, hook: impl Fn(&str, Value) + Send + Sync + 'static) {
        if let Ok(mut h) = self.inner.on_event.lock() {
            *h = Some(Arc::new(hook));
        }
    }

    /// Start connecting `targets` (the hosts that should always be connected), each on its own thread. Until this
    /// runs nothing connects, so the relay itself, the CLI and tests make no connections.
    pub fn start(&self, targets: &[String]) {
        self.inner.started.store(true, Ordering::SeqCst);
        self.sync(targets);
    }

    pub fn started(&self) -> bool {
        self.inner.started.load(Ordering::SeqCst)
    }

    /// Make sure each of `targets` has a slot that is connecting; slots for other hosts that were connected by hand
    /// stay.
    pub fn sync(&self, targets: &[String]) {
        if !self.started() {
            return;
        }
        for t in targets {
            self.slot(t, true);
        }
    }

    fn slot(&self, target: &str, want: bool) -> Arc<Slot> {
        let k = key(target);
        let mut slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = slots.get(&k) {
            if want {
                let mut st = s.state.lock().unwrap_or_else(|e| e.into_inner());
                if !st.want {
                    st.want = true;
                    st.poke += 1;
                    s.wake.notify_all();
                }
            }
            return s.clone();
        }
        let slot = Arc::new(Slot {
            target: Mutex::new(target.to_string()),
            state: Mutex::new(SlotState {
                status: HostStatus { name: k.clone(), ..Default::default() },
                want,
                ..Default::default()
            }),
            wake: Condvar::new(),
            relay: Mutex::new(None),
            daemon: Mutex::new(None),
            seen: Arc::new(AtomicU64::new(0)),
        });
        slots.insert(k.clone(), slot.clone());
        let weak = Arc::downgrade(&self.inner);
        let s = slot.clone();
        let _ = std::thread::Builder::new().name(format!("leeway-host-{k}")).spawn(move || run(weak, s));
        slot
    }

    /// Use `cmd`, a relay started some other way, as host `target`'s connection: for tests, which have no SSH. Nothing
    /// connects again when it ends.
    #[doc(hidden)]
    pub fn adopt(&self, target: &str, cmd: Command) -> Result<(), String> {
        let slot = self.slot(target, false);
        let weak = Arc::downgrade(&self.inner);
        let k = key(target);
        let on_event = move |ev: Value| {
            if let Some(hook) = weak.upgrade().and_then(|i| i.on_event.lock().ok().and_then(|h| h.clone())) {
                hook(&k, ev);
            }
        };
        let relay = Arc::new(
            Relay::spawn_with(cmd, on_event, HELLO_TIMEOUT, slot.seen.clone()).map_err(|(_, e)| e)?.on_host(target),
        );
        attach(&self.inner, &slot, &relay);
        if let Ok(mut r) = slot.relay.lock() {
            *r = Some(relay);
        }
        update(&self.inner, &slot, |s| {
            s.connection = Connection::Connected;
            s.relay = RelayState::Running;
        });
        Ok(())
    }

    /// Every host's status.
    pub fn statuses(&self) -> Vec<HostStatus> {
        let slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
        slots.values().map(|s| s.state.lock().unwrap_or_else(|e| e.into_inner()).status.clone()).collect()
    }

    /// One host's status; idle when it has no slot.
    pub fn status(&self, target: &str) -> HostStatus {
        let k = key(target);
        let slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
        slots
            .get(&k)
            .map(|s| s.state.lock().unwrap_or_else(|e| e.into_inner()).status.clone())
            .unwrap_or(HostStatus { name: k, ..Default::default() })
    }

    /// The running relay on a host, if it has one.
    pub fn relay(&self, target: &str) -> Option<Arc<Relay>> {
        let slots = self.inner.slots.lock().ok()?;
        let r = slots.get(&key(target))?.relay.lock().ok()?.clone();
        r.filter(|r| r.is_alive())
    }

    /// Every running relay, by host key.
    pub fn relays(&self) -> Vec<(String, Arc<Relay>)> {
        let slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
        slots
            .iter()
            .filter_map(|(k, s)| {
                let r = s.relay.lock().ok()?.clone()?;
                r.is_alive().then(|| (k.clone(), r))
            })
            .collect()
    }

    fn act(&self, target: &str, f: impl FnOnce(&mut SlotState)) {
        let slot = self.slot(target, false);
        if let Ok(mut st) = slot.state.lock() {
            f(&mut st);
            st.poke += 1;
        }
        slot.wake.notify_all();
    }

    /// Connect (again) now, and stop waiting for the person: the Connect and Install buttons. `target` replaces the
    /// slot's target when given (a host renamed or edited).
    pub fn connect(&self, target: &str) {
        let slot = self.slot(target, false);
        if let Ok(mut t) = slot.target.lock() {
            *t = target.to_string();
        }
        self.act(target, |st| {
            st.want = true;
            st.hold = false;
        });
        // A relay that is running keeps running; a new one starts only when it ended.
    }

    /// Accept the host's key and connect: the Trust button.
    pub fn trust(&self, target: &str) {
        self.act(target, |st| {
            st.want = true;
            st.hold = false;
            st.trust = true;
        });
    }

    /// Stop the relay and stay disconnected until Connect.
    pub fn stop(&self, target: &str) {
        self.act(target, |st| st.want = false);
        if let Some(slot) = self.inner.slots.lock().ok().and_then(|s| s.get(&key(target)).cloned()) {
            if let Some(r) = slot.relay.lock().ok().and_then(|r| r.clone()) {
                r.stop();
            }
        }
    }

    /// Take a host off the list: stop it and end its thread.
    pub fn forget(&self, target: &str) {
        let slot = self.inner.slots.lock().ok().and_then(|mut s| s.remove(&key(target)));
        if let Some(slot) = slot {
            if let Ok(mut st) = slot.state.lock() {
                st.gone = true;
                st.want = false;
            }
            slot.wake.notify_all();
            if let Some(r) = slot.relay.lock().ok().and_then(|r| r.clone()) {
                r.stop();
            }
        }
        self.publish();
    }

    fn publish(&self) {
        (self.inner.sink)(json!({"kind": "hosts", "hosts": self.statuses()}));
    }
}

fn update(inner: &Arc<Inner>, slot: &Slot, f: impl FnOnce(&mut HostStatus)) {
    if let Ok(mut st) = slot.state.lock() {
        f(&mut st.status);
    }
    Hosts { inner: inner.clone() }.publish();
}

/// What one try came to.
enum Outcome {
    /// The person stopped it, or the host was taken off the list.
    Stopped,
    /// Try again after a pause; `ran` is how long the relay ran (a long run resets the pause).
    Retry { ran: Duration },
    /// Wait for the person.
    Hold,
}

fn run(weak: Weak<Inner>, slot: Arc<Slot>) {
    let mut failures = 0u32;
    loop {
        // Wait until the host should be connected.
        {
            let mut st = slot.state.lock().unwrap_or_else(|e| e.into_inner());
            while !st.gone && (!st.want || st.hold) {
                st = slot.wake.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            if st.gone {
                return;
            }
        }
        let Some(inner) = weak.upgrade() else { return };
        let outcome = attempt(&inner, &slot);
        match outcome {
            Outcome::Stopped => {
                failures = 0;
                update(&inner, &slot, |s| {
                    s.connection = Connection::Idle;
                    if s.relay == RelayState::Running || s.relay == RelayState::Starting {
                        s.relay = RelayState::Stopped;
                    }
                    s.retry_in = None;
                });
            }
            Outcome::Hold => {
                failures = 0;
                if let Ok(mut st) = slot.state.lock() {
                    st.hold = true;
                }
                update(&inner, &slot, |s| s.retry_in = None);
            }
            Outcome::Retry { ran } => {
                if ran > Duration::from_secs(60) {
                    failures = 0;
                }
                let pause = backoff(failures);
                failures = failures.saturating_add(1);
                update(&inner, &slot, |s| s.retry_in = Some(pause.as_secs()));
                drop(inner);
                let until = Instant::now() + pause;
                let mut st = slot.state.lock().unwrap_or_else(|e| e.into_inner());
                let poke = st.poke;
                while !st.gone && st.poke == poke && Instant::now() < until {
                    st = slot
                        .wake
                        .wait_timeout(st, until.saturating_duration_since(Instant::now()))
                        .map(|(g, _)| g)
                        .unwrap_or_else(|e| e.into_inner().0);
                }
                if st.poke != poke {
                    failures = 0;
                }
                st.status.retry_in = None;
            }
        }
    }
}

fn wanted(slot: &Slot) -> bool {
    slot.state.lock().map(|st| st.want && !st.gone).unwrap_or(false)
}

fn refused(inner: &Arc<Inner>, slot: &Slot, why: Refusal) -> Outcome {
    let (connection, error, hold) = match why {
        Refusal::Untrusted(e) => (Connection::Untrusted, e, true),
        Refusal::KeyChanged(e) => (Connection::KeyChanged, e, true),
        Refusal::Denied(e) => (Connection::Denied, e, true),
        Refusal::Offline(e) => (Connection::Offline, e, false),
    };
    update(inner, slot, |s| {
        s.connection = connection;
        s.error = Some(error);
    });
    if hold {
        Outcome::Hold
    } else {
        Outcome::Retry { ran: Duration::ZERO }
    }
}

fn attempt(inner: &Arc<Inner>, slot: &Arc<Slot>) -> Outcome {
    let target = slot.target();
    update(inner, slot, |s| {
        s.connection = Connection::Connecting;
        s.error = None;
    });
    let trust = slot.state.lock().map(|mut st| std::mem::take(&mut st.trust)).unwrap_or(false);
    if trust {
        if let Err(why) = accept_key(&target) {
            return refused(inner, slot, why);
        }
    }
    let file = hosts::HostsFile::load().unwrap_or_default();
    let Some(version) = relay_version() else {
        update(inner, slot, |s| {
            s.relay = RelayState::Failed;
            s.error = Some("this build of Leeway isn't a release, so there is nothing to install on hosts".into());
        });
        return Outcome::Hold;
    };
    let url = download_url(&file, &version);

    // 1. Reach the host, and see whether this version is there.
    let probe = match install::check(&target, &version) {
        Ok(p) => p,
        Err(install::InstallError::Connection(e)) => return refused(inner, slot, classify(&e)),
        Err(e) => {
            update(inner, slot, |s| {
                s.connection = Connection::Connected;
                s.relay = RelayState::Failed;
                s.error = Some(e.to_string());
            });
            return Outcome::Hold;
        }
    };
    update(inner, slot, |s| {
        s.connection = Connection::Connected;
        s.os = Some(probe.os.clone()).filter(|o| !o.is_empty());
        s.relay = if probe.path.is_some() { RelayState::Starting } else { RelayState::NotInstalled };
    });
    if !wanted(slot) {
        return Outcome::Stopped;
    }

    // 2. Install it there.
    if probe.path.is_none() {
        update(inner, slot, |s| s.relay = RelayState::Installing);
        match install::download(&target, &version, &url) {
            Ok(_) => update(inner, slot, |s| s.relay = RelayState::Starting),
            Err(install::InstallError::Connection(e)) => return refused(inner, slot, classify(&e)),
            Err(e) => {
                update(inner, slot, |s| {
                    s.relay = RelayState::Failed;
                    s.error = Some(e.to_string());
                });
                return Outcome::Hold;
            }
        }
        if !wanted(slot) {
            return Outcome::Stopped;
        }
    }

    // 3. Start the relay.
    let cmd = match install::start(&target, &version, &url, &["relay"]) {
        Ok(c) => c,
        Err(e) => {
            update(inner, slot, |s| {
                s.relay = RelayState::Failed;
                s.error = Some(e.to_string());
            });
            return Outcome::Hold;
        }
    };
    let weak = Arc::downgrade(inner);
    let k = key(&target);
    let on_event = move |ev: Value| {
        if let Some(inner) = weak.upgrade() {
            let hook = inner.on_event.lock().ok().and_then(|h| h.clone());
            if let Some(hook) = hook {
                hook(&k, ev);
            }
        }
    };
    let relay = match Relay::spawn_with(cmd, on_event, HELLO_TIMEOUT, slot.seen.clone()) {
        Ok(r) => Arc::new(r.on_host(&target)),
        Err((Some(255), e)) => return refused(inner, slot, classify(&e)),
        Err((_, e)) => {
            // The relay itself didn't start (a failed download, or the program failed): try again later.
            update(inner, slot, |s| {
                s.relay = RelayState::Failed;
                s.error = Some(last_line(&e));
            });
            return Outcome::Retry { ran: Duration::ZERO };
        }
    };
    let hello = relay.hello.clone();
    attach(inner, slot, &relay);
    if let Ok(mut r) = slot.relay.lock() {
        *r = Some(relay.clone());
    }
    let started = Instant::now();
    update(inner, slot, |s| {
        s.connection = Connection::Connected;
        s.relay = RelayState::Running;
        s.error = None;
        s.version = hello.get("version").and_then(Value::as_str).map(str::to_string);
        s.home = hello.get("home").and_then(Value::as_str).map(str::to_string);
        if let Some(os) = hello.get("os").and_then(Value::as_str) {
            s.os = Some(os.to_string());
        }
    });

    // 4. Wait for the connection to end, or for the person to stop it.
    loop {
        if relay.wait(Duration::from_millis(500)) {
            break;
        }
        if !wanted(slot) {
            relay.stop();
            relay.wait(Duration::from_secs(5));
            break;
        }
    }
    if let Ok(mut r) = slot.relay.lock() {
        *r = None;
    }
    let ran = started.elapsed();
    if !wanted(slot) {
        return Outcome::Stopped;
    }
    let (code, stderr) = relay.ending();
    if code == Some(255) {
        update(inner, slot, |s| {
            s.connection = Connection::Offline;
            s.relay = RelayState::Unknown;
            s.error = Some(if stderr.trim().is_empty() { "the connection dropped".into() } else { last_line(&stderr) });
        });
    } else {
        update(inner, slot, |s| {
            s.connection = Connection::Offline;
            s.relay = RelayState::Stopped;
            s.error = Some(if stderr.trim().is_empty() { "the relay ended".into() } else { last_line(&stderr) });
        });
    }
    Outcome::Retry { ran }
}

/// Start getting `relay`'s events: tell the host's daemon which of its events this app already has
/// ([`crate::hostd`]), so it sends the ones missed while the connection was down. The event hook then hears
/// `{"kind": "reattached", "same", "replayed"}`: whether it is the daemon of the last connection, and whether it sent
/// everything missed, so the window knows what to read again. A relay without a daemon has nothing to resend.
fn attach(inner: &Arc<Inner>, slot: &Slot, relay: &Relay) {
    let Some(now) = relay.daemon.clone() else {
        return;
    };
    let before = slot.daemon.lock().ok().and_then(|mut d| d.replace(now.clone()));
    if before.as_deref() != Some(now.as_str()) {
        // Another daemon numbers its events from 1 again.
        slot.seen.store(0, Ordering::SeqCst);
    }
    let last = slot.seen.load(Ordering::SeqCst);
    let answer =
        relay.call("attach", json!({"client": "app", "last_seq": last, "daemon_id": before}), Duration::from_secs(30));
    let replayed = answer.as_ref().ok().and_then(|a| a.get("replayed")).and_then(Value::as_bool).unwrap_or(false);
    let same = before.as_deref() == Some(now.as_str());
    let hook = inner.on_event.lock().ok().and_then(|h| h.clone());
    if let Some(hook) = hook {
        hook(&key(&slot.target()), json!({"kind": "reattached", "same": same, "replayed": replayed}));
    }
}

/// Add the host's key to `known_hosts`, as `ssh` would after "yes" to "continue connecting?": only a key it doesn't
/// know yet (`accept-new`), never one that changed.
fn accept_key(target: &str) -> Result<(), Refusal> {
    let mut cmd = ssh::command(target, false);
    cmd.args(["-o", "StrictHostKeyChecking=accept-new"]).arg(target).arg("true");
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| Refusal::Offline(format!("could not start ssh: {e}")))?;
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    match child.wait().map(|s| s.code()) {
        Ok(Some(0)) => Ok(()),
        Ok(Some(255)) => match classify(&err) {
            // A key already known is fine; anything else is why the next step would fail too.
            Refusal::Untrusted(e) => Err(Refusal::Untrusted(e)),
            other => Err(other),
        },
        // The remote `true` ran: the key is accepted.
        _ => Ok(()),
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_told_apart() {
        assert!(matches!(
            classify("No ED25519 host key is known for box and you have requested strict checking.\r\nHost key verification failed."),
            Refusal::Untrusted(_)
        ));
        assert!(matches!(
            classify(
                "@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nHost key verification failed."
            ),
            Refusal::KeyChanged(_)
        ));
        assert_eq!(
            classify("me@box: Permission denied (publickey,password)."),
            Refusal::Denied("me@box: Permission denied (publickey,password).".into())
        );
        assert_eq!(
            classify("ssh: connect to host box port 22: Connection refused"),
            Refusal::Offline("ssh: connect to host box port 22: Connection refused".into())
        );
        assert_eq!(classify(""), Refusal::Offline("ssh could not connect".into()));
    }

    #[test]
    fn pauses_grow_to_a_minute() {
        assert_eq!(backoff(0), Duration::from_secs(2));
        assert_eq!(backoff(1), Duration::from_secs(4));
        assert_eq!(backoff(4), Duration::from_secs(32));
        assert_eq!(backoff(5), Duration::from_secs(60));
        assert_eq!(backoff(40), Duration::from_secs(60));
    }

    #[test]
    fn keys_are_the_host_part() {
        assert_eq!(key("me@GPU"), "gpu");
        assert_eq!(key("ssh://me@box:2222"), "box");
        assert_eq!(key("build"), "build");
    }

    // A stand-in relay: says hello, answers every request with "pong", and sends one event.
    fn fake() -> Command {
        let script = r#"echo '{"hello":{"protocol":1,"version":"9.9.9","home":"/home/x","os":"linux"}}'
echo '{"event":{"kind":"note","text":"hi"}}'
while read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case $line in *'"cmd":"fail"'*) echo "{\"id\":$id,\"error\":\"no\"}" ;; *) echo "{\"id\":$id,\"ok\":\"pong\"}" ;; esac
done"#;
        let mut c = Command::new("sh");
        c.arg("-c").arg(script);
        c
    }

    #[test]
    fn a_host_is_handed_its_own_worktrees_folder() {
        let args = json!({"settings": {"session": {"titles": true, "worktrees": "/mine"}}});
        let entry = |w: Option<&str>| {
            Some(hosts::HostEntry { name: "gpu".into(), worktrees: w.map(Into::into), ..Default::default() })
        };
        let theirs = with_worktrees(args.clone(), entry(Some("/srv/wt")));
        assert_eq!(theirs["settings"]["session"], json!({"titles": true, "worktrees": "/srv/wt"}));
        let none = with_worktrees(args, entry(None));
        assert_eq!(none["settings"]["session"], json!({"titles": true}));
    }

    #[test]
    fn the_client_speaks_the_relays_protocol() {
        let (tx, rx) = mpsc::channel();
        let r = Relay::spawn(
            fake(),
            move |ev| {
                let _ = tx.send(ev);
            },
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(r.hello["version"], "9.9.9");
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap()["text"], "hi");
        assert_eq!(r.call("ping", Value::Null, Duration::from_secs(5)).unwrap(), "pong");
        assert_eq!(r.call("fail", Value::Null, Duration::from_secs(5)).unwrap_err(), "no");
        r.stop();
        assert!(r.wait(Duration::from_secs(5)));
        assert!(r.call("ping", Value::Null, Duration::from_secs(1)).is_err());
    }

    #[test]
    fn a_relay_that_ends_early_says_why() {
        let mut c = Command::new("sh");
        c.arg("-c").arg("echo 'leeway-install: could not download x' >&2; exit 5");
        let (code, e) = Relay::spawn(c, |_| {}, Duration::from_secs(5)).err().unwrap();
        assert_eq!(code, Some(5));
        assert!(e.contains("could not download"), "{e}");
    }

    #[test]
    fn nothing_connects_before_start() {
        let hosts = Hosts::new(Arc::new(|_| {}));
        hosts.sync(&["box".into()]);
        assert!(hosts.statuses().is_empty());
        assert_eq!(hosts.status("me@box").connection, Connection::Idle);
    }
}
