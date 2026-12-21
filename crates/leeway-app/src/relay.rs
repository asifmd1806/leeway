//! `leeway relay`: the backend on another computer, spoken to over SSH.
//!
//! A project whose folder is on an SSH host runs its sessions there: the agent, its tools, commands, the sandbox,
//! memory and transcripts are all on that computer. The app on this computer starts `leeway relay` there through
//! `ssh` (see [`crate::remote`]) and sends it the same commands the window sends the local backend ([`Backend::call`]);
//! the relay runs them with its own backend and sends back the answers and the backend's events.
//!
//! The protocol is JSON, one message per line, on the relay's standard input and output:
//!
//! * First the relay says who it is: `{"hello": {"protocol": 2, "version": "0.1.20", "home": "/home/me", "os":
//!   "linux", "arch": "x86_64", "daemon_id": "..."}}`. `daemon_id` comes from the host daemon ([`crate::hostd`]),
//!   which on Linux and macOS runs the backend while `leeway relay` is only a bridge to it.
//! * A request: `{"id": 7, "cmd": "list_sessions", "args": {...}}`. Each runs on its own thread, so a slow one never
//!   holds up the others. Each connection to a daemon is a window with its own open session; a client that carries
//!   several windows over one connection (a web server's tabs, or the app daemon's windows reaching a host) adds
//!   `"view": "..."` to name the window a request comes from, and `view_closed {"view": "..."}` when one goes (see
//!   [`view_of`]).
//! * Its answer: `{"id": 7, "ok": ...}` or `{"id": 7, "error": "..."}`, in whatever order they finish.
//! * An event from the backend, at any time: `{"event": {...}}`.
//!
//! When its input ends (the app quit, was upgraded, or the connection dropped) the relay takes no new work but doesn't
//! stop what it is doing: it answers the requests it has, lets every running turn finish with its commands and tool
//! calls ([`drain`]), and only then ends. A turn that waits for the person's yes is stopped, since nobody is left to
//! answer it. It ignores the hang-up signal, and once the input ends its output goes nowhere, so a lost connection
//! can't stop it either. The app meanwhile starts a new relay when it connects again, which takes the new work.
//!
//! Each version is installed in its own folder, `~/.leeway/bin/VERSION/` (see [`leeway_host::install`]), and the
//! install script notes the version it last started in `~/.leeway/bin/current`. So an upgrade puts the new version
//! beside the old one, and the old relay finishes its turns from its own folder. A relay marks its folder while it
//! runs (`.relay-PID`); when it ends, it removes its folder if no other relay uses it and it isn't the current
//! version, and a relay that starts removes the folders of older versions that nothing uses (left by a relay that
//! was killed), so old versions don't pile up.

use crate::backend::{Backend, BaseRegistry, PluginInfo, Sink};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The protocol's version, in the hello. A change that an older app can't follow bumps it.
pub const PROTOCOL: u64 = 2;

/// What the relay says first.
pub fn hello() -> Value {
    json!({"hello": {
        "protocol": PROTOCOL,
        "version": leeway_core::VERSION,
        "home": leeway_host::home_dir().display().to_string(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
    }})
}

/// Where answers and events are written.
pub type Out = Arc<Mutex<Box<dyn Write + Send>>>;

pub(crate) fn send(out: &Out, v: &Value) {
    if let Ok(mut w) = out.lock() {
        let _ = writeln!(w, "{v}");
        let _ = w.flush();
    }
}

/// Run the relay: a backend with `registry` and `plugins`, requests read from `input` and everything written to
/// `output`, until `input` ends.
pub fn serve(
    registry: BaseRegistry,
    plugins: Vec<PluginInfo>,
    input: Box<dyn BufRead + Send>,
    output: Box<dyn Write + Send>,
) {
    #[cfg(unix)]
    // SAFETY: setting a signal's disposition to "ignore" at startup, before other threads exist.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    let folder = Installed::here();
    if let Some(f) = &folder {
        f.claim();
        f.sweep();
    }
    let out: Out = Arc::new(Mutex::new(output));
    let o = out.clone();
    let sink: Sink = Arc::new(move |v: Value| send(&o, &json!({ "event": v })));
    let backend = Arc::new(Backend::new(registry, plugins, sink));
    serve_with(backend.clone(), input, out);
    detach();
    drain(&backend, Duration::from_millis(250));
    if let Some(f) = folder {
        f.release();
    }
}

/// Remove what older versions kept for "Keep running when this computer is off": copies of bots' routines that the
/// host ran by itself. The host never starts work by itself now; the app runs those routines as any other host
/// routine. Removing the runner mark also makes an older relay still running them stop claiming runs and end.
pub(crate) fn forget_kept_routines() {
    let home = leeway_core::config::home();
    for name in ["kept-routines.json", "kept-routines.json.lock", "kept-runner"] {
        let _ = std::fs::remove_file(home.join(name));
    }
}

/// Wait until no turn runs in this relay, checking every `every`: the relay's input has ended, so nobody takes new
/// work here, but what runs finishes. A turn waiting for the person's yes is stopped (answered no), since nobody is
/// left to answer it. A turn may start another (a thread's report wakes the session that started it), so the relay
/// ends only after a second look, a moment later, still finds none.
pub fn drain(backend: &Backend, every: Duration) {
    let mut quiet = 0;
    loop {
        backend.stop_waiting_turns();
        if backend.turns_running_here() == 0 {
            quiet += 1;
            if quiet >= 4 {
                return;
            }
        } else {
            quiet = 0;
        }
        std::thread::sleep(every);
    }
}

/// Point standard input, output and error at nowhere: they led to the `ssh` connection, which has ended, and a write
/// to a closed connection mustn't stop the relay or the commands it runs.
fn detach() {
    #[cfg(unix)]
    // SAFETY: plain file-descriptor calls on a descriptor this function opened.
    unsafe {
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
        if null >= 0 {
            for fd in 0..3 {
                libc::dup2(null, fd);
            }
            if null > 2 {
                libc::close(null);
            }
        }
    }
}

/// How long a version folder that nothing uses is left alone after it changed, in case it was installed just now and
/// its relay is starting.
const FRESH: Duration = Duration::from_secs(600);

/// The version folder this relay runs from, `~/.leeway/bin/VERSION/`, when it was installed there (not for a
/// `leeway relay` run from elsewhere, such as a build from source).
pub struct Installed {
    bin: PathBuf,
    version: String,
    mark: PathBuf,
}

impl Installed {
    /// This program's version folder, when it runs from one.
    pub fn here() -> Option<Installed> {
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        let bin = leeway_host::home_dir().join(".leeway").join("bin").canonicalize().ok()?;
        Installed::at(&bin, &exe, std::process::id())
    }

    /// The version folder of the program `exe`, run as process `pid`, when it is in `bin`.
    pub fn at(bin: &Path, exe: &Path, pid: u32) -> Option<Installed> {
        let dir = exe.parent()?;
        if dir.parent()? != bin {
            return None;
        }
        let version = dir.file_name()?.to_str()?.to_string();
        Some(Installed { bin: bin.to_path_buf(), mark: dir.join(format!(".relay-{pid}")), version })
    }

    fn dir(&self) -> PathBuf {
        self.bin.join(&self.version)
    }

    /// The version the install script started last.
    fn current(&self) -> Option<String> {
        let v = std::fs::read_to_string(self.bin.join("current")).ok()?;
        let v = v.trim();
        (!v.is_empty()).then(|| v.to_string())
    }

    /// Mark the folder as used by this relay.
    pub fn claim(&self) {
        let _ = std::fs::write(&self.mark, "");
    }

    /// Remove the folders of other versions that no relay uses, that aren't the current version and that haven't
    /// changed for a while. Marks left by relays that are gone are cleared on the way.
    pub fn sweep(&self) {
        let Some(current) = self.current() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&self.bin) else {
            return;
        };
        for e in entries.flatten() {
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            if name == self.version || name == current || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let dir = e.path();
            let fresh = std::fs::metadata(&dir)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().map_or(true, |age| age < FRESH));
            if !fresh && !in_use(&dir) {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    /// The install script has started another version since this one.
    pub fn superseded(&self) -> bool {
        self.current().is_some_and(|c| c != self.version)
    }

    /// This relay is done: clear its mark, and remove its folder when the install script has started another
    /// version since and no other relay uses this one.
    pub fn release(&self) {
        let _ = std::fs::remove_file(&self.mark);
        if self.current().is_some_and(|c| c != self.version) && !in_use(&self.dir()) {
            let _ = std::fs::remove_dir_all(self.dir());
        }
    }
}

/// A relay still runs from `dir`: one of its `.relay-PID` marks names a live process. Marks of processes that are
/// gone are removed.
fn in_use(dir: &Path) -> bool {
    let mut used = false;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.strip_prefix(".relay-")).and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        if alive(pid) {
            used = true;
        } else {
            let _ = std::fs::remove_file(e.path());
        }
    }
    used
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

#[cfg(not(unix))]
fn alive(_pid: u32) -> bool {
    true
}

/// [`serve`] with a backend already made (tests): reads requests until the input ends and returns once each has been
/// answered. Turns those requests started may still run; [`drain`] waits for them.
pub fn serve_with(backend: Arc<Backend>, input: Box<dyn BufRead + Send>, out: Out) {
    forget_kept_routines();
    send(&out, &hello());
    serve_lines(backend, input, out, "", None);
}

/// A daemon's own handling of a request, before the backend's: `Some` answers it, `None` leaves it to the backend.
/// It runs on the thread that reads the requests, so each is handled before the next is read.
pub type Hook<'a> = &'a (dyn Fn(&str, &Value) -> Option<Handled> + Sync);

/// How a daemon handles a request itself: answered at once, before the next request is read, or on a thread of its
/// own like the backend's requests.
pub enum Handled {
    Now(Result<Value, String>),
    Later(Box<dyn FnOnce() -> Result<Value, String> + Send>),
}

/// The window a request on connection `conn` comes from: the connection itself, or the request's `view` when it names
/// one (a client that carries several windows over one connection, such as a web server's tabs, or that keeps its
/// windows through a dropped connection, such as an app daemon's on a host). A program with one connection names it
/// with an empty `conn`. A client names its windows so that they can't be taken for another client's.
pub fn view_of(conn: &str, view: Option<&str>) -> String {
    match view.filter(|v| !v.is_empty()) {
        Some(v) => v.to_string(),
        None => conn.to_string(),
    }
}

/// How long a window a client named waits, once no connection uses it, before its open session is let go (as when
/// it closes): a connection that drops and comes back finds it as it was.
pub const VIEW_KEPT: Duration = Duration::from_secs(600);

/// No connection uses window `view` any more: let it go now when it was the connection's own, else after
/// [`VIEW_KEPT`] unless a connection uses it again meanwhile.
fn view_left(backend: &Arc<Backend>, view: String, now: bool) {
    if backend.leave_view(&view) > 0 {
        return;
    }
    if now {
        backend.forget_view(&view);
        return;
    }
    let b = backend.clone();
    let _ = std::thread::Builder::new().name("leeway-view".into()).spawn(move || {
        std::thread::sleep(VIEW_KEPT);
        if b.view_users(&view) == 0 {
            b.forget_view(&view);
        }
    });
}

/// Run each request read from `input` and write its answer to `out`, until `input` ends; returns once each request
/// has been answered. The daemons ([`crate::hostd`], [`crate::daemon`]) run this for each app connected to them,
/// named `conn`, with `hook` for the requests they answer themselves. Each request runs as one from its window (see
/// [`view_of`] and [`crate::pool::with_view`]); `view_closed {view}` says a window the client named went. When the
/// connection ends, so do its windows (see [`view_left`]).
pub fn serve_lines(backend: Arc<Backend>, input: Box<dyn BufRead + Send>, out: Out, conn: &str, hook: Option<Hook>) {
    let mut running: Vec<std::thread::JoinHandle<()>> = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for line in input.lines() {
        running.retain(|h| !h.is_finished());
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                send(&out, &json!({"id": null, "error": format!("not JSON: {e}")}));
                continue;
            }
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let Some(cmd) = req.get("cmd").and_then(Value::as_str).map(str::to_string) else {
            send(&out, &json!({"id": id, "error": "no cmd"}));
            continue;
        };
        let args = req.get("args").cloned().unwrap_or(Value::Null);
        let view = view_of(conn, req.get("view").and_then(Value::as_str));
        if cmd == "view_closed" {
            backend.forget_view(&view_of(conn, args.get("view").and_then(Value::as_str)));
            send(&out, &json!({"id": id, "ok": null}));
            continue;
        }
        if !used.contains(&view) {
            backend.use_view(&view);
            used.push(view.clone());
        }
        let mut own = None;
        match hook.and_then(|h| crate::pool::with_view(&view, || h(&cmd, &args))) {
            Some(Handled::Now(answer)) => {
                match answer {
                    Ok(v) => send(&out, &json!({"id": id, "ok": v})),
                    Err(e) => send(&out, &json!({"id": id, "error": e})),
                }
                continue;
            }
            Some(Handled::Later(f)) => own = Some(f),
            None => {}
        }
        let (b, o) = (backend.clone(), out.clone());
        let spawned = std::thread::Builder::new().name("leeway-relay".into()).spawn(move || {
            let answer = crate::pool::with_view(&view, || match own {
                Some(f) => f(),
                None => match cmd.as_str() {
                    "ping" => Ok(json!("pong")),
                    "use_settings" => {
                        let done = crate::backend::on_host::use_settings(&b, &args);
                        if done.is_ok() {
                            b.settings_came();
                        }
                        done
                    }
                    crate::skill_copy::CMD => crate::skill_copy::serve(&args),
                    "scheduled_start" | "scheduled_status" | "scheduled_answer" | "scheduled_stop" => {
                        crate::host_runs::serve(&b, &cmd, &args)
                    }
                    _ => b.call(&cmd, args),
                },
            });
            match answer {
                Ok(v) => send(&o, &json!({"id": id, "ok": v})),
                Err(e) => send(&o, &json!({"id": id, "error": e})),
            }
        });
        if let Ok(h) = spawned {
            running.push(h);
        }
    }
    // Answer what was asked before the input ended.
    for h in running {
        let _ = h.join();
    }
    for view in used {
        let now = view == conn;
        view_left(&backend, view, now);
    }
}

/// Make the output handle [`serve_with`] takes.
pub fn output(w: Box<dyn Write + Send>) -> Out {
    Arc::new(Mutex::new(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_version_folder_goes_once_nothing_uses_it() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        for v in ["0.1.1", "0.1.2", "0.1.3"] {
            std::fs::create_dir_all(bin.join(v)).unwrap();
            std::fs::write(bin.join(v).join("leeway"), "").unwrap();
        }
        assert!(Installed::at(&bin, &tmp.path().join("leeway"), 1).is_none(), "a program outside bin has no folder");
        let old = Installed::at(&bin, &bin.join("0.1.1/leeway"), std::process::id()).unwrap();
        old.claim();
        // Nothing is current yet: nothing goes.
        old.release();
        assert!(bin.join("0.1.1").exists());
        old.claim();

        // 0.1.3 is started while 0.1.1 still runs, and a mark of a process that is gone sits in 0.1.2.
        std::fs::write(bin.join("current"), "0.1.3\n").unwrap();
        std::fs::write(bin.join("0.1.2/.relay-999999999"), "").unwrap();
        let new = Installed::at(&bin, &bin.join("0.1.3/leeway"), 4).unwrap();
        new.sweep();
        // Folders that changed just now are left alone.
        assert!(bin.join("0.1.1").exists() && bin.join("0.1.2").exists());
        assert!(!in_use(&bin.join("0.1.2")) && !bin.join("0.1.2/.relay-999999999").exists());
        assert!(in_use(&bin.join("0.1.1")));

        // The old relay finishes: its folder goes, the current one stays.
        old.release();
        assert!(!bin.join("0.1.1").exists());
        assert!(bin.join("0.1.3/leeway").exists());
        // The current version's relay never removes its own folder.
        new.claim();
        new.release();
        assert!(bin.join("0.1.3/leeway").exists());
    }
}
