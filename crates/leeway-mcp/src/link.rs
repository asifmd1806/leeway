//! A server that stays connected: when its process ends or its address stops answering, Leeway starts or reaches it
//! again, a few times with a growing wait, and says so. Every [`crate::McpTool`] calls its server through a [`Link`].
//!
//! What each server's connection is doing is kept in one table for the whole program ([`health`]), and whoever wants
//! to hear about changes (the app, to show a server's state and notify when one stays down) adds a listener with
//! [`on_health`].

use crate::client::{CallError, Client, ServerSpec};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How many times a lost server is started or reached again before it is reported disconnected.
pub const RETRIES: u32 = 3;

/// The wait before each retry; doubles each time.
fn backoff(attempt: u32) -> Duration {
    let base = BASE_BACKOFF_MS.load(Ordering::SeqCst);
    Duration::from_millis(base.saturating_mul(1 << attempt.saturating_sub(1).min(6)))
}

static BASE_BACKOFF_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);

/// Wait less between retries (tests).
pub fn set_backoff_base(ms: u64) {
    BASE_BACKOFF_MS.store(ms, Ordering::SeqCst);
}

/// A server's connection as Leeway sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Connected,
    /// Being started or reached again; `attempt` of [`RETRIES`].
    Reconnecting,
    /// Gave up after [`RETRIES`] tries; tried again on the next call to one of its tools.
    Disconnected,
}

/// One server's connection, for the app and `leeway tools`.
#[derive(Clone, Debug, Serialize)]
pub struct Health {
    pub server: String,
    pub state: State,
    /// The try under way while reconnecting.
    pub attempt: u32,
    /// Why it was lost or why reconnecting failed.
    pub error: Option<String>,
    /// When it last changed, in seconds since 1970.
    pub since: f64,
}

type Listener = Box<dyn Fn(&Health) + Send + Sync>;

fn table() -> &'static Mutex<BTreeMap<String, (Health, usize)>> {
    static T: OnceLock<Mutex<BTreeMap<String, (Health, usize)>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

fn listeners() -> &'static RwLock<Vec<Listener>> {
    static L: OnceLock<RwLock<Vec<Listener>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Hear each change of any server's connection.
pub fn on_health(f: impl Fn(&Health) + Send + Sync + 'static) {
    if let Ok(mut l) = listeners().write() {
        l.push(Box::new(f));
    }
}

/// Every server some live session is connected to, or was until it gave up.
pub fn health() -> Vec<Health> {
    table().lock().map(|t| t.values().map(|(h, _)| h.clone()).collect()).unwrap_or_default()
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Record a server's state and tell the listeners. Several sessions may each hold a link to the same server: the
/// table keeps the newest report, and forgets the server when the last link goes.
fn report(server: &str, state: State, attempt: u32, error: Option<String>) {
    let h = Health { server: server.to_string(), state, attempt, error, since: now() };
    let changed = match table().lock() {
        Ok(mut t) => {
            let e = t.entry(server.to_string()).or_insert_with(|| (h.clone(), 0));
            let changed = e.0.state != h.state || e.0.attempt != h.attempt || e.1 == 0;
            e.0 = h.clone();
            changed
        }
        Err(_) => false,
    };
    if changed {
        if let Ok(l) = listeners().read() {
            for f in l.iter() {
                f(&h);
            }
        }
    }
}

fn hold(server: &str) {
    if let Ok(mut t) = table().lock() {
        if let Some(e) = t.get_mut(server) {
            e.1 += 1;
        }
    }
}

fn release(server: &str) {
    if let Ok(mut t) = table().lock() {
        if let Some(e) = t.get_mut(server) {
            e.1 = e.1.saturating_sub(1);
            if e.1 == 0 {
                t.remove(server);
            }
        }
    }
}

/// One configured server and its current connection.
pub struct Link {
    spec: ServerSpec,
    cwd: PathBuf,
    client: RwLock<Arc<Client>>,
    /// Held while reconnecting, so callers that find it lost at the same time reconnect once.
    reconnecting: Mutex<()>,
    down: AtomicBool,
    /// An explicit later call can request a fresh reconnect without claiming the server is reachable.
    retry_requested: AtomicBool,
    catalog_error: RwLock<Option<String>>,
}

impl Link {
    /// Wrap a started client. A thread reconnects a lost transport, independently of calls waiting for results.
    pub fn new(spec: ServerSpec, cwd: &Path, client: Client) -> Arc<Link> {
        let name = spec.name.clone();
        let link = Arc::new(Link {
            spec,
            cwd: cwd.to_path_buf(),
            client: RwLock::new(Arc::new(client)),
            reconnecting: Mutex::new(()),
            down: AtomicBool::new(false),
            retry_requested: AtomicBool::new(false),
            catalog_error: RwLock::new(None),
        });
        report(&name, State::Connected, 0, None);
        hold(&name);
        if let Ok(mut all) = all_links().lock() {
            all.retain(|w| w.strong_count() > 0);
            all.push(Arc::downgrade(&link));
        }
        let weak = Arc::downgrade(&link);
        std::thread::spawn(move || watch(weak));
        link
    }

    pub fn name(&self) -> &str {
        &self.spec.name
    }

    pub fn spec(&self) -> &ServerSpec {
        &self.spec
    }

    /// The connection now in use.
    pub fn client(&self) -> Arc<Client> {
        self.client.read().map(|c| c.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Whether the last reconnect gave up.
    pub fn is_down(&self) -> bool {
        self.down.load(Ordering::SeqCst)
            || self.catalog_error.read().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Do not call a server whose refreshed catalog has become ambiguous.
    pub(crate) fn check_catalog(&self) -> Result<(), CallError> {
        if let Some(error) = self.catalog_error.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return Err(CallError::Failed(format!("MCP catalog rejected: {error}")));
        }
        Ok(())
    }

    /// Send a request once. Lost responses may follow successful external side effects, so
    /// reconnect in the background rather than replaying a potentially executed tool call.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Value, CallError> {
        self.check_catalog()?;
        let first = self.client();
        if first.is_closed() {
            let down = self.down.load(Ordering::SeqCst);
            if down {
                self.retry_requested.store(true, Ordering::SeqCst);
            }
            return Err(CallError::NotSent(if down {
                format!("{} is disconnected; reconnecting", self.name())
            } else {
                format!("{} is reconnecting", self.name())
            }));
        }
        let r = first.request(method, params, timeout, cancel);
        if matches!(&r, Err(CallError::Lost(_))) {
            first.mark_closed();
        }
        if method == "tools/call" {
            match r {
                Err(e @ (CallError::Lost(_) | CallError::Timeout | CallError::Cancelled)) => {
                    Err(CallError::OutcomeUnknown(e.to_string()))
                }
                other => other,
            }
        } else {
            r
        }
    }

    /// Start or reach the server again, up to [`RETRIES`] times with a growing wait. `lost` is the connection found
    /// gone; when another caller has already replaced it, nothing is done. Errors say why it stayed down.
    pub fn reconnect(&self, lost: &Arc<Client>, why: &str) -> Result<(), String> {
        let _one = self.reconnecting.lock().unwrap_or_else(|e| e.into_inner());
        if !Arc::ptr_eq(&self.client(), lost) {
            return if self.is_down() { Err(format!("{} is disconnected", self.name())) } else { Ok(()) };
        }
        let mut last = why.to_string();
        for attempt in 1..=RETRIES {
            report(self.name(), State::Reconnecting, attempt, Some(last.clone()));
            std::thread::sleep(backoff(attempt));
            match Client::start(&self.spec, &self.cwd) {
                Ok(c) => {
                    if let Ok(mut slot) = self.client.write() {
                        *slot = Arc::new(c);
                    }
                    self.retry_requested.store(false, Ordering::SeqCst);
                    self.down.store(false, Ordering::SeqCst);
                    report(self.name(), State::Connected, 0, None);
                    self.relist();
                    self.check_catalog().map_err(|e| e.to_string())?;
                    return Ok(());
                }
                Err(e) => last = format!("{e:#}"),
            }
        }
        // Keep the lost connection; the next call finds it lost and tries again.
        self.down.store(true, Ordering::SeqCst);
        report(self.name(), State::Disconnected, RETRIES, Some(last.clone()));
        Err(format!("{} is disconnected after {RETRIES} tries to reconnect: {last}", self.name()))
    }
}

impl Link {
    /// List the server's tools again and save them in the tool index (after a reconnect, or when the server says
    /// its list changed). The session's own tools stay as they were when it started.
    pub fn relist(&self) {
        let timeout = Duration::from_secs(self.spec.startup_timeout_s);
        if let Ok(defs) = self.client().list_tools(timeout) {
            match crate::tool::valid_definitions(self.name(), defs, self.spec.tools.as_deref()) {
                Ok(kept) => {
                    let had_error = self.catalog_error.write().unwrap_or_else(|e| e.into_inner()).take().is_some();
                    crate::search::index::listed(self.name(), &kept);
                    if had_error {
                        report(self.name(), State::Connected, 0, None);
                    }
                }
                Err(error) => {
                    let error = error.to_string();
                    *self.catalog_error.write().unwrap_or_else(|e| e.into_inner()) = Some(error.clone());
                    crate::search::index::failed(self.name(), &error);
                    report(self.name(), State::Disconnected, 0, Some(error));
                }
            }
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        release(&self.spec.name);
    }
}

fn all_links() -> &'static Mutex<Vec<Weak<Link>>> {
    static A: OnceLock<Mutex<Vec<Weak<Link>>>> = OnceLock::new();
    A.get_or_init(Default::default)
}

/// Try again now to reach `server` wherever a session gave up on it (the app's Retry). Errors say why it is still
/// down; a server no session holds is an error too.
pub fn retry(server: &str) -> Result<(), String> {
    let links: Vec<Arc<Link>> = all_links()
        .lock()
        .map(|a| a.iter().filter_map(Weak::upgrade).filter(|l| l.name() == server).collect())
        .unwrap_or_default();
    if links.is_empty() {
        return Err(format!("no open session uses {server}; new sessions start it again"));
    }
    let mut err = None;
    for l in links {
        let c = l.client();
        if l.is_down() || c.is_closed() {
            if let Err(e) = l.reconnect(&c, "retry") {
                err = Some(e);
            }
        }
    }
    err.map_or(Ok(()), Err)
}

/// Reconnect a lost transport without keeping the original caller waiting.
fn watch(link: Weak<Link>) {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let Some(l) = link.upgrade() else { return };
        let c = l.client();
        if c.is_closed() {
            let requested = l.retry_requested.swap(false, Ordering::SeqCst);
            if requested || !l.is_down() {
                let _ = l.reconnect(&c, "the MCP connection was lost");
            }
        } else if c.take_tools_changed() {
            l.relist();
        }
    }
}
