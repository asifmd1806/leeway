//! The terminal keeper: the desktop app's terminals on this computer run in a small process of their own, so they keep
//! running when the app quits and come back, with their recent output, when it opens again. Terminals on an SSH host
//! already do this in the host daemon ([`crate::hostd`]); this is the same for this computer.
//!
//! * The keeper is the desktop program started again with [`ARG`] and the folder it serves in. The app starts one the
//!   first time it opens a terminal and none runs; it runs in a session of its own (macOS, Linux) or with no console
//!   of its own (Windows), so the app's quitting doesn't reach it. In an AppImage it is the AppImage file that runs
//!   again, since the folder the app runs from goes away when the app quits.
//! * One keeper per user: it holds a lock on `terminals-1.lock` in `~/.leeway/run` while it serves.
//! * macOS and Linux: the app connects to `terminals-1.sock` there (0600, in a folder only this user can open), and a
//!   connection from another user is closed. Windows: the keeper listens on 127.0.0.1 and writes the port and a
//!   random token to `terminals-1.addr` there; a connection whose first line isn't the token is closed.
//! * The protocol is the relay's ([`crate::relay`]): JSON lines, the keeper's hello first (`{"hello": {"keeper": 1,
//!   "id": "..."}}`, `id` new on each start), then `{"id", "cmd", "args"}` requests answered with `{"id", "ok"}` or
//!   `{"id", "error"}`, and the terminals' events as `{"event": ...}` to every connected app.
//! * Its terminals end the usual ways: closing the terminal's tab, the shell exiting, logging out or restarting the
//!   computer. The keeper ends by itself once no app is connected and no shell runs in it.
//!
//! The app knows the keeper's terminals by ids from its own count, like a host's (see
//! [`crate::terminals::HostTerms`]); [`Keeper`] keeps which keeper terminal each one is.

use crate::backend::{Res, Sink};
use crate::terminals::{Buffer, HostTerms, TerminalInfo, Terminals};
use crate::util::err;
use leeway_host::pty::{Shell, Size};
use leeway_host::Place;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// The argument that makes the desktop program a keeper; the folder it serves in follows it.
pub const ARG: &str = "--terminal-keeper";

/// The protocol's version, in the hello and the file names. A change an older app can't follow bumps it.
const PROTOCOL: u64 = 1;

/// How long a keeper with no app connected and no shell running waits before it ends.
const IDLE: Duration = Duration::from_secs(10);

/// How long the app waits for a keeper it started to accept.
const STARTING: Duration = Duration::from_secs(20);

/// How long the app waits for the keeper's answer.
const WAIT: Duration = Duration::from_secs(30);

/// How long the keeper waits for an app that doesn't read what it sends before it drops that app.
const STALLED: Duration = Duration::from_secs(5);

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Stream = std::net::TcpStream;

/// Where a keeper serves: the folder that holds its lock and its socket (or, on Windows, its address).
#[derive(Clone, Debug)]
pub struct Paths {
    pub dir: PathBuf,
}

impl Paths {
    /// This user's: `~/.leeway/run`, or on macOS and Linux `/tmp/leeway-UID` when that path is too long for a socket.
    pub fn standard() -> Paths {
        let home = leeway_core::config::home().join("run");
        let home = std::path::absolute(&home).unwrap_or(home);
        #[cfg(unix)]
        {
            // A socket's path has a small limit, 104 bytes on macOS.
            if home.join(format!("terminals-{PROTOCOL}.sock")).as_os_str().len() > 100 {
                // SAFETY: geteuid has no preconditions.
                return Paths { dir: PathBuf::from(format!("/tmp/leeway-{}", unsafe { libc::geteuid() })) };
            }
        }
        Paths { dir: home }
    }

    fn lock(&self) -> PathBuf {
        self.dir.join(format!("terminals-{PROTOCOL}.lock"))
    }

    #[cfg(unix)]
    fn socket(&self) -> PathBuf {
        self.dir.join(format!("terminals-{PROTOCOL}.sock"))
    }

    #[cfg(windows)]
    fn address(&self) -> PathBuf {
        self.dir.join(format!("terminals-{PROTOCOL}.addr"))
    }

    /// Make the folder, closed to other users.
    fn make(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            crate::hostd::private_dir(&self.dir)
        }
        #[cfg(windows)]
        {
            std::fs::create_dir_all(&self.dir)
        }
    }
}

// ---- the keeper ----------------------------------------------------------------------------------------------------

/// In the desktop program: when it was started as a keeper, serve and exit; otherwise return at once.
pub fn run_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return;
    }
    let paths = match args.next() {
        Some(dir) => Paths { dir: PathBuf::from(dir) },
        None => Paths::standard(),
    };
    #[cfg(unix)]
    // SAFETY: setting signal dispositions and the file mask at startup, before other threads exist.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::umask(0o077);
    }
    let code = match serve(&paths, IDLE) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("leeway terminal keeper: {e}");
            1
        }
    };
    std::process::exit(code);
}

struct Client {
    n: u64,
    out: Mutex<Stream>,
}

/// The apps connected to a keeper.
#[derive(Default)]
struct Hub {
    state: Mutex<HubState>,
}

#[derive(Default)]
struct HubState {
    next: u64,
    clients: Vec<Arc<Client>>,
    closing: bool,
    /// When the last app left, or the keeper started.
    quiet_since: Option<Instant>,
}

fn send(c: &Client, v: &Value) -> bool {
    let Ok(mut w) = c.out.lock() else { return false };
    writeln!(w, "{v}").and_then(|_| w.flush()).is_ok()
}

impl Hub {
    /// The terminals' events, to every connected app; one that doesn't take them in time is dropped.
    fn sink(self: &Arc<Self>) -> Sink {
        let hub = Arc::downgrade(self);
        Arc::new(move |v: Value| {
            let Some(hub) = hub.upgrade() else { return };
            let Ok(mut s) = hub.state.lock() else { return };
            let line = json!({ "event": v });
            s.clients.retain(|c| send(c, &line));
            if s.clients.is_empty() && s.quiet_since.is_none() {
                s.quiet_since = Some(Instant::now());
            }
        })
    }

    /// Say hello on `out` and add it, unless the keeper is closing.
    fn join(&self, out: Stream, id: &str) -> Option<Arc<Client>> {
        let mut s = self.state.lock().ok()?;
        if s.closing {
            return None;
        }
        s.next += 1;
        let c = Arc::new(Client { n: s.next, out: Mutex::new(out) });
        if !send(&c, &json!({"hello": {"keeper": PROTOCOL, "id": id, "pid": std::process::id()}})) {
            return None;
        }
        s.clients.push(c.clone());
        s.quiet_since = None;
        Some(c)
    }

    fn leave(&self, n: u64) {
        if let Ok(mut s) = self.state.lock() {
            s.clients.retain(|c| c.n != n);
            if s.clients.is_empty() && s.quiet_since.is_none() {
                s.quiet_since = Some(Instant::now());
            }
        }
    }

    /// Stop taking apps when none has been connected for `idle` and `nothing_runs` says so. True when the keeper
    /// closes now.
    fn close_if(&self, idle: Duration, nothing_runs: impl FnOnce() -> bool) -> bool {
        let Ok(mut s) = self.state.lock() else { return false };
        if s.closing || !s.clients.is_empty() || s.quiet_since.is_none_or(|t| t.elapsed() < idle) || !nothing_runs() {
            return false;
        }
        s.closing = true;
        true
    }
}

#[derive(Deserialize)]
struct OpenArgs {
    folder: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    project: Option<String>,
    cols: u16,
    rows: u16,
    #[serde(default)]
    locale: Option<String>,
    keep: usize,
}

#[derive(Deserialize)]
struct IdArgs {
    id: u64,
    #[serde(default)]
    data: String,
    #[serde(default)]
    charset: Option<String>,
    #[serde(default)]
    cols: u16,
    #[serde(default)]
    rows: u16,
}

fn arg<T: serde::de::DeserializeOwned>(args: &Value) -> Res<T> {
    serde_json::from_value(args.clone()).map_err(|e| format!("bad arguments: {e}"))
}

fn answer(terms: &Terminals, cmd: &str, args: &Value) -> Res<Value> {
    match cmd {
        "ping" => Ok(json!("pong")),
        "open" => {
            let a: OpenArgs = arg(args)?;
            let shell = Shell { program: None, locale: a.locale };
            let size = Size { cols: a.cols, rows: a.rows };
            terms.open(&Place::local(&a.folder), &a.title, a.project, size, &shell, a.keep).map(|i| json!(i))
        }
        "write" => {
            let a: IdArgs = arg(args)?;
            terms.write(a.id, &a.data, a.charset.as_deref()).map(|_| Value::Null)
        }
        "resize" => {
            let a: IdArgs = arg(args)?;
            terms.resize(a.id, Size { cols: a.cols, rows: a.rows }).map(|_| Value::Null)
        }
        "close" => terms.close(arg::<IdArgs>(args)?.id).map(|_| Value::Null),
        "list" => terms.list().map(|l| json!(l)),
        "buffer" => terms.buffer(arg::<IdArgs>(args)?.id).map(|b| json!(b)),
        _ => Err(format!("unknown command {cmd}")),
    }
}

/// Answer one app's requests, in order, until it goes.
fn serve_client(hub: &Hub, terms: &Terminals, stream: Stream, id: &str) {
    let _ = stream.set_write_timeout(Some(STALLED));
    let Ok(writer) = stream.try_clone() else { return };
    let Some(c) = hub.join(writer, id) else {
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return;
    };
    for line in BufReader::new(&stream).lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let rid = req.get("id").cloned().unwrap_or(Value::Null);
        let cmd = req.get("cmd").and_then(Value::as_str).unwrap_or_default();
        let args = req.get("args").cloned().unwrap_or(Value::Null);
        let reply = match answer(terms, cmd, &args) {
            Ok(v) => json!({"id": rid, "ok": v}),
            Err(e) => json!({"id": rid, "error": e}),
        };
        if !send(&c, &reply) {
            break;
        }
    }
    hub.leave(c.n);
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

/// The lock that makes this keeper the only one, held while it serves.
fn take_lock(path: &Path) -> io::Result<Option<std::fs::File>> {
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

fn new_id() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:x}-{:x}", std::process::id(), nanos)
}

/// Serve terminals in `paths` until no app has been connected for `idle` and no shell runs. Returns at once when
/// another keeper serves there.
pub fn serve(paths: &Paths, idle: Duration) -> io::Result<()> {
    paths.make()?;
    let Some(lock) = take_lock(&paths.lock())? else { return Ok(()) };
    let id = new_id();
    let hub = Arc::new(Hub::default());
    if let Ok(mut s) = hub.state.lock() {
        s.quiet_since = Some(Instant::now());
    }
    let terms = Arc::new(Terminals::new(hub.sink()));
    let listening = listen(paths, hub.clone(), terms.clone(), id)?;
    loop {
        std::thread::sleep(Duration::from_millis(500).min(idle));
        if hub.close_if(idle, || terms.running() == 0) {
            break;
        }
    }
    // An app that connects from here on starts a new keeper.
    let _ = std::fs::remove_file(listening);
    drop(lock);
    Ok(())
}

/// Listen for apps and serve each on its own thread; returns the file an app finds the keeper by.
#[cfg(unix)]
fn listen(paths: &Paths, hub: Arc<Hub>, terms: Arc<Terminals>, id: String) -> io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let socket = paths.socket();
    let _ = std::fs::remove_file(&socket);
    let listener = std::os::unix::net::UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    std::thread::Builder::new().name("leeway-keeper".into()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            if crate::hostd::peer_uid(&stream).ok() != Some(me) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
                continue;
            }
            let (hub, terms, id) = (hub.clone(), terms.clone(), id.clone());
            let _ = std::thread::Builder::new().name("leeway-keeper-app".into()).spawn(move || {
                serve_client(&hub, &terms, stream, &id);
            });
        }
    })?;
    Ok(socket)
}

#[cfg(windows)]
fn token() -> io::Result<String> {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; 32];
    ring::rand::SystemRandom::new().fill(&mut bytes).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether `a` and `b` are the same, taking as long whatever their first difference.
#[cfg(any(windows, test))]
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(windows)]
fn listen(paths: &Paths, hub: Arc<Hub>, terms: Arc<Terminals>, id: String) -> io::Result<PathBuf> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = token()?;
    let address = paths.address();
    let partial = address.with_extension("addr.new");
    std::fs::write(&partial, format!("{port} {token}\n"))?;
    std::fs::rename(&partial, &address)?;
    std::thread::Builder::new().name("leeway-keeper".into()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let (hub, terms, id, token) = (hub.clone(), terms.clone(), id.clone(), token.clone());
            let _ = std::thread::Builder::new().name("leeway-keeper-app".into()).spawn(move || {
                // The first line is the token; anything else closes the connection.
                let _ = stream.set_read_timeout(Some(STALLED));
                let mut first = Vec::new();
                let mut byte = [0u8; 1];
                while first.len() <= 128 {
                    match io::Read::read(&mut &stream, &mut byte) {
                        Ok(1) if byte[0] == b'\n' => break,
                        Ok(1) => first.push(byte[0]),
                        _ => return,
                    }
                }
                if !same(first.trim_ascii(), token.as_bytes()) {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    return;
                }
                let _ = stream.set_read_timeout(None);
                serve_client(&hub, &terms, stream, &id);
            });
        }
    })?;
    Ok(address)
}

// ---- the app's side ------------------------------------------------------------------------------------------------

type Pending = Arc<Mutex<HashMap<u64, mpsc::Sender<Res<Value>>>>>;

/// A connection to the keeper.
struct Conn {
    writer: Mutex<Stream>,
    pending: Pending,
    next: AtomicU64,
    alive: Arc<AtomicBool>,
    /// The keeper's id: new each time a keeper starts.
    keeper: String,
}

impl Conn {
    fn call(&self, cmd: &str, args: Value) -> Res<Value> {
        if !self.alive.load(Ordering::SeqCst) {
            return Err("the terminals' process closed".into());
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().map_err(err)?.insert(id, tx);
        let line = json!({"id": id, "cmd": cmd, "args": args}).to_string();
        let written = self
            .writer
            .lock()
            .map_err(err)
            .and_then(|mut w| writeln!(w, "{line}").and_then(|_| w.flush()).map_err(err));
        if let Err(e) = written {
            self.pending.lock().ok().map(|mut p| p.remove(&id));
            return Err(e);
        }
        match rx.recv_timeout(WAIT) {
            Ok(a) => a,
            Err(_) => {
                self.pending.lock().ok().map(|mut p| p.remove(&id));
                Err(format!("the terminals' process didn't answer {cmd} in time"))
            }
        }
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Ok(w) = self.writer.lock() {
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// How the app starts a keeper.
pub type Launch = Arc<dyn Fn(&Paths) -> io::Result<()> + Send + Sync>;

/// The app's way to its terminals in the keeper: it connects when it first needs to, starts the keeper when it opens a
/// terminal and none runs, and passes the keeper's terminal events on to the window with the window's ids.
pub struct Keeper {
    paths: Paths,
    launch: Launch,
    sink: Sink,
    conn: Mutex<Option<Arc<Conn>>>,
    /// The window's ids for the keeper's terminals, under the keeper's id.
    ids: Arc<HostTerms>,
}

impl Keeper {
    /// The keeper in `paths`, started with `launch`; events go to `sink`.
    pub fn new(paths: Paths, launch: Launch, sink: Sink) -> Keeper {
        Keeper { paths, launch, sink, conn: Mutex::new(None), ids: Arc::default() }
    }

    /// This user's keeper, started as this program again (see [`start_this_program`]).
    pub fn standard(sink: Sink) -> Keeper {
        Keeper::new(Paths::standard(), Arc::new(start_this_program), sink)
    }

    fn connect_once(&self) -> Option<Conn> {
        #[cfg(unix)]
        let stream = Stream::connect(self.paths.socket()).ok()?;
        #[cfg(windows)]
        let stream = {
            let text = std::fs::read_to_string(self.paths.address()).ok()?;
            let mut parts = text.split_whitespace();
            let port: u16 = parts.next()?.parse().ok()?;
            let token = parts.next()?;
            let s =
                Stream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2)).ok()?;
            let mut w = &s;
            writeln!(w, "{token}").ok()?;
            s
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut lines = BufReader::new(stream.try_clone().ok()?);
        let mut hello = String::new();
        lines.read_line(&mut hello).ok()?;
        let hello: Value = serde_json::from_str(hello.trim()).ok()?;
        if hello.pointer("/hello/keeper").and_then(Value::as_u64) != Some(PROTOCOL) {
            return None;
        }
        let keeper = hello.pointer("/hello/id").and_then(Value::as_str)?.to_string();
        let _ = stream.set_read_timeout(None);
        let pending: Pending = Arc::default();
        let alive = Arc::new(AtomicBool::new(true));
        let (p, a, ids, sink, key) =
            (pending.clone(), alive.clone(), self.ids.clone(), self.sink.clone(), keeper.clone());
        std::thread::Builder::new()
            .name("leeway-keeper-client".into())
            .spawn(move || {
                for line in lines.lines().map_while(Result::ok) {
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                    if let Some(ev) = msg.get("event") {
                        if let Some(ev) = ids.localize(&key, ev.clone()) {
                            sink(ev);
                        }
                    } else if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                        if let Some(tx) = p.lock().ok().and_then(|mut p| p.remove(&id)) {
                            let _ = tx.send(match msg.get("error") {
                                Some(e) => Err(e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string())),
                                None => Ok(msg.get("ok").cloned().unwrap_or(Value::Null)),
                            });
                        }
                    }
                }
                a.store(false, Ordering::SeqCst);
                if let Ok(mut p) = p.lock() {
                    for (_, tx) in p.drain() {
                        let _ = tx.send(Err("the terminals' process closed".into()));
                    }
                }
                // The window lists its terminals again: those the keeper had are gone with it.
                sink(json!({"kind": "terminals_reload"}));
            })
            .ok()?;
        Some(Conn { writer: Mutex::new(stream), pending, next: AtomicU64::new(1), alive, keeper })
    }

    /// The connection to the keeper; when none runs, None, or with `start`, a new keeper's.
    fn conn(&self, start: bool) -> Res<Option<Arc<Conn>>> {
        let mut slot = self.conn.lock().map_err(err)?;
        if let Some(c) = slot.as_ref().filter(|c| c.alive.load(Ordering::SeqCst)) {
            return Ok(Some(c.clone()));
        }
        let found = match self.connect_once() {
            Some(c) => Some(c),
            None if !start => None,
            None => {
                let until = Instant::now() + STARTING;
                let mut next_start = Instant::now();
                let mut found = None;
                while found.is_none() && Instant::now() < until {
                    if Instant::now() >= next_start {
                        (self.launch)(&self.paths)
                            .map_err(|e| format!("couldn't start the terminals' process: {e}"))?;
                        next_start = Instant::now() + Duration::from_secs(1);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                    found = self.connect_once();
                }
                Some(found.ok_or("the terminals' process didn't start")?)
            }
        };
        let Some(c) = found.map(Arc::new) else {
            *slot = None;
            return Ok(None);
        };
        // A keeper that started again has none of the terminals the window knew.
        if let Some(old) = slot.as_ref().filter(|o| o.keeper != c.keeper) {
            self.ids.keep_only(&old.keeper, &[]);
        }
        *slot = Some(c.clone());
        Ok(Some(c))
    }

    /// Open a terminal in the keeper, known to the window as `id`. The outer error: the keeper couldn't be reached
    /// (the app then opens the terminal itself); the inner one: the keeper couldn't open it.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &self,
        id: u64,
        place: &Place,
        title: &str,
        project: Option<String>,
        size: Size,
        shell: &Shell,
        keep: usize,
    ) -> Result<Res<TerminalInfo>, String> {
        let c = self.conn(true)?.ok_or("no terminals' process")?;
        let args = json!({
            "folder": place.path, "title": title, "project": project, "cols": size.cols, "rows": size.rows,
            "locale": shell.locale, "keep": keep,
        });
        Ok(c.call("open", args).and_then(|v| serde_json::from_value::<TerminalInfo>(v).map_err(err)).map(|mut info| {
            self.ids.add(id, &c.keeper, info.id);
            info.id = id;
            info
        }))
    }

    /// Run `cmd` for the window's terminal `id` in the keeper, when it is one of the keeper's; None otherwise.
    fn call_for(&self, id: u64, cmd: &str, mut args: Value) -> Option<Res<Value>> {
        let current = self.conn.lock().ok()?.as_ref().map(|c| c.keeper.clone());
        let (key, theirs) = self.ids.find(id)?;
        if current.as_deref() != Some(key.as_str()) {
            self.ids.remove(id);
            return Some(Err("the terminal has ended".into()));
        }
        args["id"] = theirs.into();
        Some(
            self.conn(false)
                .and_then(|c| c.ok_or_else(|| "the terminal has ended".to_string()))
                .and_then(|c| c.call(cmd, args)),
        )
    }

    pub fn write(&self, id: u64, data: &str, charset: Option<&str>) -> Option<Res<()>> {
        Some(self.call_for(id, "write", json!({"data": data, "charset": charset}))?.map(drop))
    }

    pub fn resize(&self, id: u64, size: Size) -> Option<Res<()>> {
        Some(self.call_for(id, "resize", json!({"cols": size.cols, "rows": size.rows}))?.map(drop))
    }

    pub fn close(&self, id: u64) -> Option<Res<()>> {
        let r = self.call_for(id, "close", json!({}))?;
        self.ids.remove(id);
        Some(r.map(drop))
    }

    pub fn buffer(&self, id: u64) -> Option<Res<Buffer>> {
        Some(self.call_for(id, "buffer", json!({}))?.and_then(|v| serde_json::from_value(v).map_err(err)))
    }

    /// The keeper's terminals with the window's ids, when a keeper runs; one the window didn't know yet (opened
    /// before the app last started) gets an id from `new_id`.
    pub fn list(&self, new_id: &dyn Fn() -> u64) -> Vec<TerminalInfo> {
        let Ok(Some(c)) = self.conn(false) else { return Vec::new() };
        let Ok(list) =
            c.call("list", json!({})).and_then(|v| serde_json::from_value::<Vec<TerminalInfo>>(v).map_err(err))
        else {
            return Vec::new();
        };
        self.ids.keep_only(&c.keeper, &list.iter().map(|t| t.id).collect::<Vec<_>>());
        list.into_iter()
            .map(|mut t| {
                t.id = self.ids.ours(&c.keeper, t.id).unwrap_or_else(|| {
                    let id = new_id();
                    self.ids.add(id, &c.keeper, t.id);
                    id
                });
                t
            })
            .collect()
    }
}

/// Start a keeper as this program again, on its own: in a session of its own on macOS and Linux, with no console on
/// Windows, so the app's quitting doesn't end it. Its output goes to `~/.leeway/logs/terminals.log`.
pub fn start_this_program(paths: &Paths) -> io::Result<()> {
    // In an AppImage the program runs from a folder that goes away when the app quits; the AppImage file stays.
    let program = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .map_or_else(std::env::current_exe, Ok)?;
    let mut cmd = Command::new(program);
    cmd.arg(ARG).arg(&paths.dir).current_dir(&paths.dir).stdin(Stdio::null());
    let logs = leeway_core::config::home().join("logs");
    let log = std::fs::create_dir_all(&logs)
        .and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(logs.join("terminals.log")));
    match log {
        Ok(log) => cmd.stdout(log.try_clone()?).stderr(log),
        Err(_) => cmd.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    detach(&mut cmd);
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(unix)]
fn detach(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setsid is async-signal-safe and touches nothing of the parent.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(windows)]
fn detach(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use base64::Engine as _;

    fn collect() -> (Sink, Arc<Mutex<Vec<Value>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        (Arc::new(move |v: Value| s.lock().unwrap().push(v)), seen)
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}");
    }

    fn text(b: &Buffer) -> String {
        String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(&b.data).unwrap()).into_owned()
    }

    /// A keeper in `paths` on a thread of this test, as the app would start one.
    fn launcher(started: Arc<AtomicU64>) -> Launch {
        Arc::new(move |p: &Paths| {
            started.fetch_add(1, Ordering::SeqCst);
            let p = p.clone();
            std::thread::spawn(move || serve(&p, Duration::from_millis(300)));
            Ok(())
        })
    }

    fn open(k: &Keeper, id: u64, dir: &Path) -> TerminalInfo {
        let shell = Shell { program: None, locale: None };
        k.open(id, &Place::local(dir), "t", Some("p1".into()), Size { cols: 80, rows: 24 }, &shell, 1 << 20)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_terminal_outlives_the_app_and_comes_back() {
        let run = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let paths = Paths { dir: run.path().join("run") };
        let started = Arc::new(AtomicU64::new(0));

        // The app opens a terminal: the keeper starts, the window's id is the app's own.
        let (sink, seen) = collect();
        let app = Keeper::new(paths.clone(), launcher(started.clone()), sink);
        let info = open(&app, 41, work.path());
        assert_eq!((info.id, info.project.as_deref(), info.remote), (41, Some("p1"), false));
        assert_eq!(started.load(Ordering::SeqCst), 1);
        app.write(41, "echo first''run\n", None).unwrap().unwrap();
        until("output", || seen.lock().unwrap().iter().any(|v| v["kind"] == "terminal_output" && v["terminal"] == 41));
        until("the buffer", || text(&app.buffer(41).unwrap().unwrap()).contains("firstrun"));
        assert!(app.write(7, "x", None).is_none(), "a terminal the keeper doesn't have is the app's own");

        // The app quits; the shell keeps running and printing.
        app.write(41, "sleep 0.5; echo while''away\n", None).unwrap().unwrap();
        drop(app);
        std::thread::sleep(Duration::from_millis(1200));

        // The app opens again: it finds the terminal with what it printed meanwhile, under an id of its own count.
        let (sink, seen) = collect();
        let app = Keeper::new(paths.clone(), launcher(started.clone()), sink);
        let list = app.list(&|| 3);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id, list[0].exited, list[0].title.as_str()), (3, None, "t"));
        let back = text(&app.buffer(3).unwrap().unwrap());
        assert!(back.contains("firstrun") && back.contains("whileaway"), "{back}");
        assert_eq!(app.list(&|| 99)[0].id, 3, "the same terminal keeps its id");
        app.write(3, "exit 4\n", None).unwrap().unwrap();
        until("the exit", || {
            seen.lock().unwrap().iter().any(|v| v["kind"] == "terminal_exit" && v["terminal"] == 3 && v["code"] == 4)
        });
        app.close(3).unwrap().unwrap();
        assert!(app.list(&|| 5).is_empty());
        assert_eq!(started.load(Ordering::SeqCst), 1, "one keeper served both");

        // Nothing runs and no app is connected: the keeper ends, and the window hears so.
        drop(app);
        until("the keeper to end", || !paths.socket().exists());
        let (sink, _) = collect();
        assert!(Keeper::new(paths.clone(), launcher(started.clone()), sink).list(&|| 1).is_empty());
        assert_eq!(started.load(Ordering::SeqCst), 1, "listing doesn't start a keeper");
    }

    #[test]
    fn closing_a_tab_ends_its_shell_and_a_second_keeper_steps_aside() {
        let run = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let paths = Paths { dir: run.path().join("run") };
        let started = Arc::new(AtomicU64::new(0));
        let (sink, _) = collect();
        let app = Keeper::new(paths.clone(), launcher(started.clone()), sink);
        open(&app, 1, work.path());
        // Another keeper started now finds the lock taken and returns.
        serve(&paths, Duration::from_millis(100)).unwrap();
        assert!(paths.socket().exists());
        app.write(1, "sleep 30\n", None).unwrap().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        app.close(1).unwrap().unwrap();
        assert!(app.list(&|| 9).is_empty());
        // With its shell stopped and the app gone, the keeper has nothing left to keep.
        drop(app);
        until("the keeper to end", || !paths.socket().exists());
    }

    #[test]
    fn tokens_are_compared_whole() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd") && !same(b"abc", b"ab"));
    }
}
