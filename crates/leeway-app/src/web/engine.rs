//! What runs the commands `leeway serve` takes: Leeway's daemon ([`crate::daemon`]), so the web app shows the same
//! sessions as the desktop app, live, and they keep running when the web server stops; or, in tests, a backend in
//! this process.
//!
//! Each browser tab is a window of its own (a `view`, see [`crate::relay::view_of`]): its own open session, kept
//! through a reload, and let go when the tab closes.
//!
//! The daemon it attaches to is the one the desktop app runs (named in `~/.leeway/run/daemon-current`) when that one
//! answers; otherwise it starts one of its own build, as the desktop app does. When the desktop app starts or is
//! updated, its daemon becomes the current one, and the web server moves over to it, so the two never run apart.

use crate::backend::{Backend, Res, Sink};
use crate::daemon::{self, Client, Launch};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often the web server checks that its daemon is there (and which one is current).
const KEEP: Duration = Duration::from_secs(2);

/// A file for the window, as the server sends it.
pub struct Media {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Media {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// What runs the web app's commands.
pub enum Engine {
    /// A backend in this process.
    Local(Arc<Backend>),
    /// Leeway's daemon.
    Daemon(Arc<DaemonLink>),
}

impl Engine {
    /// Start what runs in the background: a local backend's scheduled runs and SSH hosts, or the link to the daemon.
    pub fn start(&self) {
        match self {
            Engine::Local(b) => {
                b.start_scheduler("serve");
                b.start_hosts();
            }
            Engine::Daemon(d) => {
                let d = d.clone();
                let _ = std::thread::Builder::new().name("leeway-web-daemon".into()).spawn(move || d.keep());
            }
        }
    }

    /// Run `cmd` for window `view`.
    pub fn call(&self, view: &str, cmd: &str, args: Value) -> Res<Value> {
        crate::pool::with_view(view, || match self {
            Engine::Local(b) => b.call(cmd, args),
            Engine::Daemon(d) => d.call(cmd, args),
        })
    }

    /// Window `view` closed (its tab went): its open session is let go, and keeps running while a turn runs.
    pub fn close_view(&self, view: &str) {
        match self {
            Engine::Local(b) => b.forget_view(view),
            Engine::Daemon(d) => {
                let _ = d.call("view_closed", json!({ "view": view }));
            }
        }
    }

    /// A file for window `view`: `/file/...` from its open session's folders, anything else an artifact.
    pub fn media(&self, view: &str, path: &str, range: Option<&str>) -> Media {
        crate::pool::with_view(view, || match self {
            Engine::Local(b) => {
                let r = daemon::media(b, path, range);
                Media {
                    status: r.status,
                    headers: r.headers.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
                    body: r.body,
                }
            }
            Engine::Daemon(d) => match d.call("media", json!({ "path": path, "range": range })) {
                Ok(v) => {
                    let (status, headers, body) = daemon::media_from(&v);
                    Media { status, headers, body }
                }
                Err(e) => Media {
                    status: 500,
                    headers: vec![("Content-Type".into(), "text/plain; charset=utf-8".into())],
                    body: e.into_bytes(),
                },
            },
        })
    }
}

/// The web server's way to the daemon: the current one when it answers, else one of this program's build.
pub struct DaemonLink {
    sink: Sink,
    /// This program's build.
    own: String,
    /// The daemon connected to, by build.
    now: Mutex<Option<(String, Arc<Client>)>>,
}

impl DaemonLink {
    /// Events from the daemon go to `sink`.
    pub fn new(sink: Sink) -> Arc<DaemonLink> {
        Arc::new(DaemonLink { sink, own: daemon::build(), now: Mutex::new(None) })
    }

    /// The build the desktop app (or another program) noted as the one running.
    fn current() -> Option<String> {
        let dir = daemon::endpoint("").dir;
        let c = std::fs::read_to_string(dir.join("daemon-current")).ok()?;
        Some(c.trim().to_string()).filter(|c| !c.is_empty())
    }

    /// The daemon to use: the current one when it is connected or answers; else this program's own, which then
    /// becomes the current one. `failed` says the last call to the connected one failed.
    fn pick(&self, connected: Option<&str>, failed: bool) -> String {
        let current = DaemonLink::current();
        match current {
            Some(c) if connected == Some(c.as_str()) && !failed => c,
            Some(c) if c != self.own && daemon::endpoint(&c).connect().is_some() => c,
            _ => self.own.clone(),
        }
    }

    /// The client for daemon `build`: started as this program when it is this program's own.
    fn client_for(&self, build: &str) -> Arc<Client> {
        let at = daemon::endpoint(build);
        let launch: Launch = if build == self.own {
            let _ = at.make().and_then(|_| daemon::take_over(&at.dir, build));
            let dir = at.dir.clone();
            Arc::new(move || crate::endpoint::start_this_program(&[daemon::ARG.as_ref()], &dir, "daemon.log"))
        } else {
            Arc::new(|| Err(std::io::Error::other("the desktop app's daemon stopped")))
        };
        Client::new(at, launch, self.sink.clone())
    }

    /// The client to use now, moving to another daemon when the current one changed or this one failed.
    fn client(&self, failed: bool) -> Arc<Client> {
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        let connected = now.as_ref().map(|(b, _)| b.clone());
        let want = self.pick(connected.as_deref(), failed);
        if let Some((b, c)) = now.as_ref() {
            if *b == want {
                return c.clone();
            }
        }
        let c = self.client_for(&want);
        let moved = now.replace((want.clone(), c.clone())).is_some();
        drop(now);
        if moved {
            // Another daemon numbers its events anew: the tabs read their terminals and open sessions again.
            tracing::info!(target: "web", "moved to the daemon of build {want}");
            (self.sink)(json!({"kind": "terminals_reload"}));
            (self.sink)(json!({"kind": "reload_session"}));
        }
        c
    }

    pub fn call(&self, cmd: &str, args: Value) -> Res<Value> {
        let r = self.client(false).call(cmd, args.clone());
        match r {
            Err(_) => self.client(true).call(cmd, args),
            ok => ok,
        }
    }

    /// Stay connected, so the tabs get the daemon's events, and follow the current daemon.
    fn keep(self: Arc<Self>) {
        loop {
            if let Err(e) = self.call("ping", Value::Null) {
                tracing::warn!(target: "web", "{e}");
            }
            std::thread::sleep(KEEP);
        }
    }
}
