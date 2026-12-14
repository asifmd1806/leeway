//! `leeway hostd`: the host daemon, one long-lived backend per user and version on an SSH host.
//!
//! The app reaches an SSH host by starting `leeway relay` there over `ssh` (see [`crate::remote`]). On Unix the relay
//! is only a bridge: it connects to the daemon's socket, starting the daemon first if none runs, and copies JSON lines
//! both ways (see [`bridge`]). The daemon runs the backend: the requests, answers and events are those of
//! [`crate::relay`], and its hello adds `daemon_id`, which is new each time a daemon starts. When `ssh` drops, only the
//! bridge ends.
//!
//! * Socket: `~/.leeway/run/hostd-VERSION.sock`, in a folder only this user can open, the socket itself 0600. When
//!   that path is too long for a socket, `/tmp/leeway-UID/` is used instead, after checking it belongs to this user and
//!   is closed to others.
//! * One daemon per user and version: it holds a `flock` on `hostd-VERSION.lock` beside the socket while it accepts
//!   connections.
//! * Every connection is checked against the daemon's own user id (`SO_PEERCRED` on Linux, `getpeereid` elsewhere);
//!   any other user's is closed before the hello.
//! * Several apps may be connected at once; each gets the backend's events.
//! * The daemon doesn't depend on any app being connected: when the connection drops, running turns go on, a turn
//!   waiting for a yes keeps waiting, and the app gets their events when it connects again. Every event carries a
//!   number (`seq`), and the daemon keeps the most recent ones (about 4 MB). An app's first request is
//!   `attach {client, last_seq, daemon_id}`: when the daemon is the same one and still has every event after
//!   `last_seq`, it sends them first (`replayed: true`); otherwise the app reads its open session again.
//! * It never ends by itself, except a daemon of a version that the install script has since replaced: that one ends
//!   once no app is connected and nothing runs in it. A bridge that connects while it does so starts a new one.

#![cfg(unix)]

use crate::backend::{Backend, BaseRegistry, PluginInfo, Sink};
use crate::relay::{self, Out};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The longest socket path used under the home folder; past it, `/tmp/leeway-UID/` (a socket's path has a small limit,
/// 104 bytes on macOS).
const MAX_SOCKET_PATH: usize = 100;

/// How long a bridge waits for a daemon it started to accept.
const STARTING: Duration = Duration::from_secs(20);

fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

fn version() -> String {
    leeway_host::install::release().unwrap_or(leeway_core::VERSION).to_string()
}

/// The folder that holds the daemon's socket and lock.
pub fn run_dir() -> PathBuf {
    let home = leeway_core::config::home().join("run");
    if home.join(format!("hostd-{}.sock", version())).as_os_str().len() <= MAX_SOCKET_PATH {
        home
    } else {
        PathBuf::from(format!("/tmp/leeway-{}", uid()))
    }
}

/// The daemon's socket for this version.
pub fn socket_path() -> PathBuf {
    run_dir().join(format!("hostd-{}.sock", version()))
}

/// Make `dir` (only this user may open it) or check that it is so: owned by this user, closed to everyone else.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    match std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != uid() {
        return Err(std::io::Error::other(format!("{} isn't a folder of this user", dir.display())));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The user id of the process at the other end of `stream`.
pub fn peer_uid(stream: &UnixStream) -> std::io::Result<u32> {
    use std::os::fd::AsRawFd;
    let fd = stream.as_raw_fd();
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `cred` and `len` are valid for writing and `len` holds `cred`'s size.
        let r = unsafe {
            libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len)
        };
        if r != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(cred.uid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        let (mut u, mut g) = (0, 0);
        // SAFETY: both pointers are valid for writing.
        if unsafe { libc::getpeereid(fd, &mut u, &mut g) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(u)
    }
}

/// How much of the recent events a daemon keeps for an app that connects again: an app that missed more reads its
/// sessions again instead.
const RING_BYTES: usize = 4 << 20;

/// How often a daemon checks whether it may end: a daemon of a version the install script has since replaced ends
/// once no app is connected and nothing runs in it.
const RETIRE_CHECK: Duration = Duration::from_secs(30);

/// The apps connected to a daemon, the events kept for apps that connect again, and whether it has stopped taking new
/// apps.
pub struct Hub {
    id: String,
    state: Mutex<HubState>,
}

struct Client {
    n: u64,
    out: Out,
    /// Gets events: after its `attach`, or its first other request.
    live: bool,
}

#[derive(Default)]
struct HubState {
    next: u64,
    clients: Vec<Client>,
    closing: bool,
    /// The last event's number.
    seq: u64,
    /// Recent events as sent, oldest first, and their size.
    ring: VecDeque<(u64, String)>,
    ring_bytes: usize,
}

fn write_line(out: &Out, line: &str) {
    if let Ok(mut w) = out.lock() {
        let _ = writeln!(w, "{line}");
        let _ = w.flush();
    }
}

impl Hub {
    pub fn new() -> Arc<Hub> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        Arc::new(Hub { id: format!("{:x}-{:x}", std::process::id(), nanos), state: Mutex::default() })
    }

    /// This daemon's id, new on each start.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The backend's events: each is numbered (`seq`), kept for apps that connect again, and sent to every app that
    /// gets events. They are written under the hub's lock, so each app gets them in order.
    pub fn sink(self: &Arc<Self>) -> Sink {
        let hub = Arc::downgrade(self);
        Arc::new(move |v: Value| {
            let Some(hub) = hub.upgrade() else { return };
            let Ok(mut s) = hub.state.lock() else { return };
            s.seq += 1;
            let seq = s.seq;
            let line = json!({ "event": v, "seq": seq }).to_string();
            for c in s.clients.iter().filter(|c| c.live) {
                write_line(&c.out, &line);
            }
            s.ring_bytes += line.len();
            s.ring.push_back((seq, line));
            while s.ring_bytes > RING_BYTES {
                match s.ring.pop_front() {
                    Some((_, l)) => s.ring_bytes -= l.len(),
                    None => break,
                }
            }
        })
    }

    /// The hello an app gets first: the relay's, with this daemon's id.
    pub fn hello(&self) -> Value {
        let mut h = relay::hello();
        h["hello"]["daemon_id"] = json!(self.id);
        h
    }

    /// Say hello on `out` and add it to the connections, unless the daemon is closing. Both happen under the hub's
    /// lock, so a closing daemon sends no hello.
    fn join(&self, out: Out) -> Option<u64> {
        let mut s = self.state.lock().ok()?;
        if s.closing {
            return None;
        }
        relay::send(&out, &self.hello());
        s.next += 1;
        let n = s.next;
        s.clients.push(Client { n, out, live: false });
        Some(n)
    }

    /// `attach {client, last_seq, daemon_id}`: an app (connecting again, or for the first time) says which events it
    /// has. When `daemon_id` is this daemon's and every event after `last_seq` is still kept, those are sent to it
    /// first, in order, and the answer says `replayed: true`; otherwise it says false, and an app that had sessions
    /// open reads them again. From then on the app gets events.
    fn attach(&self, n: u64, args: &Value) -> Value {
        let Ok(mut s) = self.state.lock() else { return json!({"replayed": false}) };
        let last = args.get("last_seq").and_then(Value::as_u64).unwrap_or(0);
        let same = args.get("daemon_id").and_then(Value::as_str) == Some(self.id.as_str());
        let kept_from = s.ring.front().map_or(s.seq + 1, |(q, _)| *q);
        let replayed = same && last <= s.seq && kept_from <= last + 1;
        let HubState { clients, ring, .. } = &mut *s;
        if let Some(c) = clients.iter_mut().find(|c| c.n == n) {
            if replayed {
                for (_, line) in ring.iter().filter(|(q, _)| *q > last) {
                    write_line(&c.out, line);
                }
            }
            c.live = true;
        }
        json!({"replayed": replayed, "daemon_id": self.id, "seq": s.seq})
    }

    /// An app that asks for anything gets events from then on, whether or not it attached.
    fn live(&self, n: u64) {
        if let Ok(mut s) = self.state.lock() {
            if let Some(c) = s.clients.iter_mut().find(|c| c.n == n && !c.live) {
                c.live = true;
            }
        }
    }

    /// Drop a connection. The daemon carries on with whatever runs.
    fn leave(&self, n: u64) {
        if let Ok(mut s) = self.state.lock() {
            s.clients.retain(|c| c.n != n);
        }
    }

    /// Stop taking apps when none is connected and `idle` says so. True when the daemon closes now.
    fn close_if(&self, idle: impl FnOnce() -> bool) -> bool {
        let Ok(mut s) = self.state.lock() else { return false };
        if s.closing || !s.clients.is_empty() || !idle() {
            return false;
        }
        s.closing = true;
        true
    }

    /// How many apps are connected.
    pub fn connected(&self) -> usize {
        self.state.lock().map(|s| s.clients.len()).unwrap_or(0)
    }
}

/// Serve one app on `stream` until its input ends and its requests are answered. What it started carries on.
fn serve_client(hub: &Hub, backend: &Arc<Backend>, stream: UnixStream) -> Option<()> {
    let writer = stream.try_clone().ok()?;
    let out = relay::output(Box::new(writer));
    let n = hub.join(out.clone())?;
    let input: Box<dyn BufRead + Send> = Box::new(BufReader::new(stream.try_clone().ok()?));
    let hook = |cmd: &str, args: &Value| {
        if cmd == "attach" {
            return Some(Ok(hub.attach(n, args)));
        }
        hub.live(n);
        None
    };
    relay::serve_lines(backend.clone(), input, out, Some(&hook));
    hub.leave(n);
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Some(())
}

/// Accept apps on `listener`, for as long as the process runs. Only connections from user `owner` are served.
pub fn accept(listener: UnixListener, hub: Arc<Hub>, backend: Arc<Backend>, owner: u32) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if peer_uid(&stream).ok() != Some(owner) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            continue;
        }
        let (hub, backend) = (hub.clone(), backend.clone());
        let _ = std::thread::Builder::new().name("leeway-hostd-client".into()).spawn(move || {
            serve_client(&hub, &backend, stream);
        });
    }
}

/// The lock that makes this daemon the only one of its version for this user, held while it is open.
struct Lock {
    _held: std::fs::File,
}

impl Lock {
    fn take(path: &Path) -> Option<Lock> {
        use std::os::fd::AsRawFd;
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).ok()?;
        // SAFETY: plain flock on a descriptor this function owns.
        (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(Lock { _held: f })
    }
}

/// Run the daemon (`leeway hostd`): accept apps on the socket and run what they ask, whether or not one is connected.
/// It doesn't end by itself, except a daemon of a version that the install script has since replaced: that one ends
/// once no app is connected and nothing runs in it. Returns at once when another daemon of this version runs.
pub fn run(registry: BaseRegistry, plugins: Vec<PluginInfo>) -> std::io::Result<()> {
    // SAFETY: setting signal dispositions and the file mask at startup, before other threads exist.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::umask(0o077);
    }
    let dir = run_dir();
    private_dir(&dir)?;
    let socket = socket_path();
    let Some(lock) = Lock::take(&dir.join(format!("hostd-{}.lock", version()))) else {
        return Ok(());
    };
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;

    let folder = relay::Installed::here();
    if let Some(f) = &folder {
        f.claim();
        f.sweep();
    }
    relay::forget_kept_routines();
    let hub = Hub::new();
    let backend = Arc::new(Backend::new(registry, plugins, hub.sink()));
    {
        let (hub, backend) = (hub.clone(), backend.clone());
        std::thread::spawn(move || accept(listener, hub, backend, uid()));
    }
    loop {
        std::thread::sleep(RETIRE_CHECK);
        let replaced = folder.as_ref().is_some_and(|f| f.superseded());
        if replaced && hub.close_if(|| backend.turns_running_here() == 0 && backend.terminals_running_here() == 0) {
            break;
        }
    }
    // A bridge of this version that connects from here on starts a new daemon.
    let _ = std::fs::remove_file(&socket);
    drop(lock);
    if let Some(f) = folder {
        f.release();
    }
    Ok(())
}

/// Start a daemon of this program in its own session, so the `ssh` connection's end doesn't reach it. Its output goes
/// to `~/.leeway/logs/hostd.log`.
pub fn start_daemon(plugins: &[String]) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe()?;
    let logs = leeway_core::config::home().join("logs");
    let _ = std::fs::create_dir_all(&logs);
    let log = std::fs::OpenOptions::new().create(true).append(true).open(logs.join("hostd.log"))?;
    let mut cmd = std::process::Command::new(exe);
    for p in plugins {
        cmd.arg("--plugin").arg(p);
    }
    cmd.arg("hostd").stdin(std::process::Stdio::null()).stdout(log.try_clone()?).stderr(log);
    // SAFETY: setsid is async-signal-safe and touches nothing of the parent.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Connect to the daemon at `socket` and read its hello. `None` when no daemon takes the connection (none runs, or
/// the one there is closing).
fn connect(socket: &Path) -> Option<(UnixStream, String)> {
    let mut stream = UnixStream::connect(socket).ok()?;
    // Read the hello a byte at a time: what follows it (answers, events) is the bridge's to copy.
    let mut hello = Vec::new();
    let mut byte = [0u8; 1];
    while hello.last() != Some(&b'\n') {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        hello.push(byte[0]);
    }
    let hello = String::from_utf8(hello).ok()?;
    let v: Value = serde_json::from_str(hello.trim()).ok()?;
    v.get("hello")?;
    Some((stream, hello))
}

/// Connect to the daemon at `socket`, calling `start` to start one when none answers. `start` is called again each
/// second while none does: a daemon that was closing as the first was started still held the lock, so that one ended
/// at once.
pub fn attach(socket: &Path, start: &dyn Fn() -> std::io::Result<()>) -> std::io::Result<(UnixStream, String)> {
    if let Some(c) = connect(socket) {
        return Ok(c);
    }
    let until = Instant::now() + STARTING;
    let mut next_start = Instant::now();
    while Instant::now() < until {
        if Instant::now() >= next_start {
            start()?;
            next_start = Instant::now() + Duration::from_secs(1);
        }
        if let Some(c) = connect(socket) {
            return Ok(c);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(std::io::Error::other("the host daemon didn't start"))
}

/// The bridge (`leeway relay` on Unix): attach to the daemon at `socket`, starting it with `start` if needed, write
/// its hello to `output`, then copy `input` to the daemon and the daemon's lines to `output`. When `input` ends the
/// daemon is told so, and the bridge returns once it has answered what was asked and closed the connection.
pub fn bridge(
    mut input: impl Read,
    output: impl Write + Send + 'static,
    socket: &Path,
    start: &dyn Fn() -> std::io::Result<()>,
) -> std::io::Result<()> {
    let (stream, hello) = attach(socket, start)?;
    let mut output = output;
    output.write_all(hello.as_bytes())?;
    output.flush()?;
    let from = stream.try_clone()?;
    let back = std::thread::spawn(move || {
        let mut lines = BufReader::new(from);
        let mut line = String::new();
        loop {
            line.clear();
            match lines.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if output.write_all(line.as_bytes()).and_then(|_| output.flush()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut to = stream.try_clone()?;
    let _ = std::io::copy(&mut input, &mut to);
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = back.join();
    Ok(())
}

/// `leeway relay` on Unix: the bridge between `ssh`'s standard input and output and this user's daemon.
pub fn relay_stdio(plugins: Vec<String>) -> std::io::Result<()> {
    // SAFETY: setting a signal's disposition at startup, before other threads exist.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let dir = run_dir();
    private_dir(&dir)?;
    bridge(std::io::stdin(), std::io::stdout(), &socket_path(), &|| start_daemon(&plugins))
}
