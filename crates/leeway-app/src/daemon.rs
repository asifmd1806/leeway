//! The app daemon: the backend of the desktop app on this computer, in a process of its own, so sessions, terminals,
//! scheduled runs and connections to SSH hosts keep running when the app quits, and the app finds them again when it
//! opens. It is the same backend the host daemon runs on an SSH host ([`crate::hostd`]), spoken to the same way.
//!
//! * The daemon is the desktop program started again with [`ARG`]. The app starts one when it opens and none of its
//!   build runs; it runs in a session of its own (macOS, Linux) or with no console (Windows), so the app's quitting
//!   doesn't reach it. Its output goes to `~/.leeway/logs/daemon.log`.
//! * One daemon per user and build: it serves `daemon-BUILD` ([`crate::endpoint`]) in `~/.leeway/run`, holding the
//!   lock on `daemon-BUILD.lock`. The build ([`build`]) is the version and the program file's size and time, so a
//!   rebuilt or updated app gets a daemon running its own code.
//! * The protocol is the relay's ([`crate::relay`]): the daemon's hello (with `daemon_id`, new on each start, and
//!   `build`), then `{"id", "cmd", "args"}` requests (any command of [`Backend::call`]) answered with `{"id", "ok"}` or
//!   `{"id", "error"}`, and the backend's events as `{"event", "seq"}` to every connected app. An app's first request
//!   is `attach {client, last_seq, daemon_id}`: when it reaches the same daemon again and that daemon still has every
//!   event after `last_seq`, those are sent first ([`crate::hub`]).
//! * Besides the backend's commands it answers the desktop app's own: `open_folder`, `open_project_folder`,
//!   `open_artifact` (the file manager), `media` (a file for the window's pictures and players, as
//!   `{status, headers, body}` with the body in base64) and `browser_choose_files`.
//! * Several apps may be connected at once, and none need be: a turn waiting for a yes keeps waiting for the next app.
//!   Each connection is a window with its own open session, or several, each named by a request's `view` (see
//!   [`crate::relay::view_of`]); a session open in two windows has one worker, whose events both get. A window that
//!   goes leaves its session running in the background while a turn runs.
//!   When the last app goes, voice mode ends, and once no turn runs either, its browsers close.
//! * The app notes its build in `daemon-current` there. A daemon of another build starts no new scheduled runs, and
//!   ends once no app is connected and its turns and runs have finished; a turn of it that waits for a yes with no app
//!   to answer is answered no.

use crate::backend::{Backend, BaseRegistry, PluginInfo, Res, Sink};
use crate::endpoint::{Endpoint, Stream};
use crate::hub::Hub;
use crate::relay::{self, Handled};
use crate::remote::Relay;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The argument the desktop program is started with to be the daemon.
pub const ARG: &str = "--leeway-daemon";

/// How often a daemon looks whether another build took over and it may end.
const CHECK: Duration = Duration::from_secs(5);

/// How long the app waits for a daemon it started to accept.
const STARTING: Duration = Duration::from_secs(20);

/// How long the app waits for the daemon's hello once connected.
const HELLO: Duration = Duration::from_secs(20);

/// How long the app waits for an answer: some commands reach SSH hosts or providers.
const WAIT: Duration = Duration::from_secs(600);

/// How long the daemon waits for an app that doesn't read what it sends before it stops sending it events.
const STALLED: Duration = Duration::from_secs(5);

/// The pause before the app tries the daemon again after it couldn't reach it.
const RETRY: Duration = Duration::from_secs(2);

/// This build of the program: its version, and its file's size and time, so each build gets its own daemon.
pub fn build() -> String {
    let file = crate::endpoint::this_program().ok().and_then(|p| std::fs::metadata(p).ok());
    let (len, time) = file.map_or((0, 0), |m| {
        let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        (m.len(), time.map_or(0, |t| t.as_nanos()))
    });
    // FNV-1a over the two numbers: short and the same each time.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in len.to_le_bytes().iter().chain(time.to_le_bytes().iter()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{}-{:08x}", leeway_core::VERSION, h as u32)
}

/// Where the daemon of `build` serves.
pub fn endpoint(build: &str) -> Endpoint {
    Endpoint::standard(&format!("daemon-{build}"))
}

fn current_file(dir: &Path) -> PathBuf {
    dir.join("daemon-current")
}

/// Note that the app of `build` is the one running: daemons of other builds wind down.
pub fn take_over(dir: &Path, build: &str) -> io::Result<()> {
    let file = current_file(dir);
    let partial = file.with_extension("new");
    std::fs::write(&partial, build)?;
    std::fs::rename(&partial, &file)
}

/// Whether an app of another build than `build` has taken over.
fn taken_over(dir: &Path, build: &str) -> bool {
    std::fs::read_to_string(current_file(dir)).is_ok_and(|c| !c.trim().is_empty() && c.trim() != build)
}

/// When this program was started as the daemon: serve, then exit. `make` gives the backend's registry and plugins.
pub fn run_if_asked(make: impl FnOnce() -> (BaseRegistry, Vec<PluginInfo>)) {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return;
    }
    #[cfg(unix)]
    // SAFETY: setting signal dispositions and the file mask at startup, before other threads exist.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::umask(0o077);
    }
    let build = build();
    let at = endpoint(&build);
    {
        let (dir, build) = (at.dir.clone(), build.clone());
        std::thread::spawn(move || keep_login_item(&dir, &build));
    }
    let code = match serve(&at, &build, make) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("leeway daemon: {e}");
            1
        }
    };
    std::process::exit(code);
}

/// While this build is the current one, start this program as the daemon at login, or not, as Settings › Session ›
/// Start at login says (see [`crate::login`]).
fn keep_login_item(dir: &Path, build: &str) {
    let mut failed = false;
    while !taken_over(dir, build) {
        let on = crate::settings::DesktopSettings::load(&leeway_core::config::home()).session.start_at_login;
        let program = crate::endpoint::this_program();
        let kept = match (&program, on) {
            (Ok(p), true) => crate::login::keep(Some((p, &[ARG]))),
            _ => crate::login::keep(None),
        };
        match kept {
            Ok(()) => failed = false,
            Err(e) if !failed => {
                tracing::warn!(target: "daemon", "couldn't set what starts at login: {e}");
                failed = true;
            }
            Err(_) => {}
        }
        std::thread::sleep(CHECK);
    }
}

/// Serve as the daemon of `build` at `at` until another build takes over and nothing runs here. Returns at once when
/// another daemon serves there.
pub fn serve(at: &Endpoint, build: &str, make: impl FnOnce() -> (BaseRegistry, Vec<PluginInfo>)) -> io::Result<()> {
    at.make()?;
    let Some(lock) = at.lock()? else { return Ok(()) };
    let (registry, plugins) = make();
    let hub = Hub::new();
    hub.tell("build", json!(build));
    let backend = Arc::new(Backend::new(registry, plugins, hub.sink()));
    // Turns a daemon was running when it ended (the computer restarted) go on, here, before anything else starts.
    backend.carry_on_left_over("app", |name| name != build && endpoint(name).connect().is_some(), false);
    backend.record_turns(crate::turns::file("app", build));
    backend.start_scheduler("app");
    backend.start_hosts();
    backend.keep_terminals();
    tracing::info!(target: "daemon", "serving build {build}");
    let file = {
        let (hub, backend) = (hub.clone(), backend.clone());
        at.listen("leeway-daemon", move |stream| serve_client(&hub, &backend, stream))?
    };
    loop {
        std::thread::sleep(CHECK);
        if !taken_over(&at.dir, build) {
            // Turns an older build handed over once it ended go on here.
            backend.carry_on_left_over("app", |name| name == build || endpoint(name).connect().is_some(), false);
            continue;
        }
        // Another build took over: its daemon carries on the turns running here once this one ends.
        backend.stop_starting_runs();
        let handed = backend.hand_over();
        if handed > 0 {
            tracing::info!(target: "daemon", "handing {handed} more turn(s) to the build that took over");
        }
        if hub.close_if(|| busy(&backend) == 0) {
            break;
        }
    }
    backend.last_record();
    tracing::info!(target: "daemon", "another build took over; ending");
    // An app of this build that connects from here on starts a new daemon.
    let _ = std::fs::remove_file(file);
    crate::browsers::shutdown();
    drop(lock);
    Ok(())
}

/// Turns and scheduled runs running here.
fn busy(backend: &Backend) -> usize {
    backend.turns_running_here() + backend.scheduled_runs_here()
}

/// Serve one app until it goes. What it started carries on.
fn serve_client(hub: &Hub, backend: &Arc<Backend>, stream: Stream) {
    let _ = stream.set_write_timeout(Some(STALLED));
    let (Ok(writer), Ok(reader)) = (stream.try_clone(), stream.try_clone()) else { return };
    let own = |_: u64, cmd: &str, args: &Value| own(backend, cmd, args);
    crate::hub::serve(hub, backend, Box::new(BufReader::new(reader)), relay::output(Box::new(writer)), Some(&own));
    let _ = stream.shutdown(std::net::Shutdown::Both);
    if hub.connected() == 0 {
        // Nobody is at the window: voice mode ends, and the browsers close unless a turn may still use them.
        backend.voice_stop();
        if backend.turns_running_here() == 0 {
            crate::browsers::close_all();
        }
    }
}

#[derive(Deserialize)]
struct PathArg {
    path: String,
}

#[derive(Deserialize)]
struct ProjectFolder {
    id: String,
    path: String,
}

#[derive(Deserialize)]
struct ArtifactArg {
    session: String,
    id: String,
    reveal: Option<bool>,
}

#[derive(Deserialize)]
struct MediaArg {
    path: String,
    range: Option<String>,
}

#[derive(Deserialize)]
struct ChooseFiles {
    tab: String,
    files: Option<Vec<String>>,
}

fn arg<T: serde::de::DeserializeOwned>(v: &Value) -> Res<T> {
    serde_json::from_value(v.clone()).map_err(|e| format!("bad arguments: {e}"))
}

/// The desktop app's own commands, which the backend's dispatch doesn't take (the web app's server may be on another
/// computer, where opening a folder or reading the window's files means nothing).
fn own(backend: &Arc<Backend>, cmd: &str, args: &Value) -> Option<Handled> {
    let (b, args) = (backend.clone(), args.clone());
    let run: Box<dyn FnOnce() -> Res<Value> + Send> = match cmd {
        "open_folder" => Box::new(move || b.open_folder(&arg::<PathArg>(&args)?.path).map(|_| Value::Null)),
        "open_project_folder" => Box::new(move || {
            let a: ProjectFolder = arg(&args)?;
            b.open_project_folder(&a.id, &a.path).map(|_| Value::Null)
        }),
        "open_artifact" => Box::new(move || {
            let a: ArtifactArg = arg(&args)?;
            b.open_artifact(&a.session, &a.id, a.reveal.unwrap_or(false)).map(|_| Value::Null)
        }),
        "media" => Box::new(move || {
            let a: MediaArg = arg(&args)?;
            Ok(media_reply(&media(&b, &a.path, a.range.as_deref())))
        }),
        "browser_choose_files" => Box::new(move || {
            let a: ChooseFiles = arg(&args)?;
            crate::browsers::choose_files(&a.tab, a.files).map(|_| Value::Null)
        }),
        _ => return None,
    };
    Some(Handled::Later(run))
}

/// A file for the window: `/file/...` from the open session's folders, anything else an artifact.
pub fn media(backend: &Backend, path: &str, range: Option<&str>) -> crate::media::Reply {
    match path.strip_prefix("/file") {
        Some(rest) if rest.starts_with('/') => backend.serve_file(rest, range),
        _ => backend.serve_artifact(path, range),
    }
}

fn media_reply(r: &crate::media::Reply) -> Value {
    let headers: Vec<Value> = r.headers.iter().map(|(k, v)| json!([k, v])).collect();
    json!({
        "status": r.status,
        "headers": headers,
        "body": base64::engine::general_purpose::STANDARD.encode(&r.body),
    })
}

/// A `media` answer as the window's file: status, headers and body.
pub fn media_from(v: &Value) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let status = v["status"].as_u64().and_then(|s| u16::try_from(s).ok()).unwrap_or(500);
    let headers = v["headers"]
        .as_array()
        .map(|h| {
            h.iter().filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string()))).collect()
        })
        .unwrap_or_default();
    let body = v["body"].as_str().and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok());
    (status, headers, body.unwrap_or_default())
}

// ---- the app's side ------------------------------------------------------------------------------------------------

/// How the app starts a daemon.
pub type Launch = Arc<dyn Fn() -> io::Result<()> + Send + Sync>;

/// The app's way to its daemon: it starts one when none of its build runs, connects, passes the daemon's events to
/// the window, and connects again (starting a new daemon if needed) whenever the connection drops.
pub struct Client {
    at: Endpoint,
    launch: Launch,
    sink: Sink,
    link: Mutex<Option<Arc<Relay>>>,
    /// The last event passed on to the window.
    seen: Arc<AtomicU64>,
    /// The daemon of the last connection.
    daemon: Mutex<Option<String>>,
    /// The window this app is to the daemon (see [`crate::relay::view_of`]): a message typed here comes back from the
    /// daemon for the other windows, and is left out here.
    view: Arc<Mutex<String>>,
}

impl Client {
    /// The daemon of this program's build, started as this program again; events go to `sink`. Notes the build as
    /// the one running, and keeps connected from a thread of its own.
    pub fn standard(sink: Sink) -> Arc<Client> {
        let build = build();
        let at = endpoint(&build);
        let _ = at.make().and_then(|_| take_over(&at.dir, &build));
        let dir = at.dir.clone();
        let launch: Launch = Arc::new(move || crate::endpoint::start_this_program(&[ARG.as_ref()], &dir, "daemon.log"));
        let c = Client::new(at, launch, sink);
        let me = c.clone();
        let _ = std::thread::Builder::new().name("leeway-daemon-link".into()).spawn(move || me.keep_connected());
        c
    }

    /// The daemon at `at`, started with `launch`; events go to `sink`. Connects on the first call.
    pub fn new(at: Endpoint, launch: Launch, sink: Sink) -> Arc<Client> {
        Arc::new(Client {
            at,
            launch,
            sink,
            link: Mutex::new(None),
            seen: Arc::new(AtomicU64::new(0)),
            daemon: Mutex::new(None),
            view: Arc::default(),
        })
    }

    /// Run `cmd` in the daemon (any command of [`Backend::call`], or one of the desktop app's own).
    pub fn call(&self, cmd: &str, args: Value) -> Res<Value> {
        self.link()?.call(cmd, args, WAIT)
    }

    /// The connection, made (and the daemon started) when there is none.
    fn link(&self) -> Res<Arc<Relay>> {
        let mut slot = self.link.lock().map_err(|e| e.to_string())?;
        if let Some(r) = slot.as_ref().filter(|r| r.is_alive()) {
            return Ok(r.clone());
        }
        let relay = match self.connect_once() {
            Some(r) => r,
            None => {
                let until = Instant::now() + STARTING;
                let mut next_start = Instant::now();
                loop {
                    if Instant::now() >= next_start {
                        (self.launch)().map_err(|e| format!("couldn't start Leeway's daemon: {e}"))?;
                        next_start = Instant::now() + Duration::from_secs(2);
                    }
                    if let Some(r) = self.connect_once() {
                        break r;
                    }
                    if Instant::now() >= until {
                        return Err("Leeway's daemon didn't start; see ~/.leeway/logs/daemon.log".into());
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        let relay = Arc::new(relay);
        self.attach(&relay);
        *slot = Some(relay.clone());
        Ok(relay)
    }

    fn connect_once(&self) -> Option<Relay> {
        let stream = self.at.connect()?;
        let reader = stream.try_clone().ok()?;
        let writer = stream.try_clone().ok()?;
        let close = Box::new(move || {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        });
        let (sink, view) = (self.sink.clone(), self.view.clone());
        let on_event = move |ev: Value| {
            let mine = ev["kind"] == "sent"
                && ev["from"].as_str().is_some_and(|f| view.lock().is_ok_and(|v| !v.is_empty() && *v == f));
            if !mine {
                sink(ev);
            }
        };
        Relay::over(Box::new(reader), Box::new(writer), close, on_event, HELLO, self.seen.clone()).ok()
    }

    /// Tell the daemon which of its events the window already has, so it sends the ones missed while the connection
    /// was down. When it is another daemon, or it couldn't send them all, the window lists its terminals again and
    /// reads its open session again.
    fn attach(&self, relay: &Relay) {
        let now = relay.daemon.clone();
        let before = self.daemon.lock().ok().and_then(|mut d| std::mem::replace(&mut *d, now.clone()));
        if before != now {
            // Another daemon numbers its events from 1 again.
            self.seen.store(0, Ordering::SeqCst);
        }
        let last = self.seen.load(Ordering::SeqCst);
        let answer = relay.call(
            "attach",
            json!({"client": "desktop", "last_seq": last, "daemon_id": before}),
            Duration::from_secs(30),
        );
        let answer = answer.unwrap_or_default();
        let replayed = answer.get("replayed").and_then(Value::as_bool).unwrap_or(false);
        if let (Some(v), Ok(mut mine)) = (answer.get("view").and_then(Value::as_str), self.view.lock()) {
            *mine = v.to_string();
        }
        if before.is_some() && !(before == now && replayed) {
            (self.sink)(json!({"kind": "terminals_reload"}));
            (self.sink)(json!({"kind": "reload_session"}));
        }
    }

    /// Stay connected: when the connection drops (the daemon ended or was ended), connect again, starting a new
    /// daemon if none runs.
    fn keep_connected(self: Arc<Self>) {
        loop {
            match self.link() {
                Ok(r) => while !r.wait(Duration::from_secs(60)) {},
                Err(e) => {
                    tracing::warn!(target: "daemon", "{e}");
                    std::thread::sleep(RETRY);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_build_is_the_same_each_time() {
        assert_eq!(build(), build());
        assert!(build().starts_with(leeway_core::VERSION));
    }

    #[test]
    fn another_build_taking_over_is_noticed() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!taken_over(tmp.path(), "a"));
        take_over(tmp.path(), "a").unwrap();
        assert!(!taken_over(tmp.path(), "a"));
        take_over(tmp.path(), "b").unwrap();
        assert!(taken_over(tmp.path(), "a"));
    }

    #[test]
    fn media_answers_come_back_whole() {
        let r =
            crate::media::Reply { status: 206, headers: vec![("Content-Type", "image/png".into())], body: vec![1, 2] };
        let (status, headers, body) = media_from(&media_reply(&r));
        assert_eq!(status, 206);
        assert_eq!(headers, vec![("Content-Type".to_string(), "image/png".to_string())]);
        assert_eq!(body, vec![1, 2]);
    }
}
