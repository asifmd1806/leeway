//! The browsers Leeway runs: one per profile (each project's, or one shared), the tabs open in them, and what the
//! side panel and the agent's tools do with those tabs.
//!
//! Each runs whichever browser is installed (see [`crate::system`]). Everything here speaks CDP to it: to Chrome,
//! Chromium, Edge and Brave directly, and to Firefox through the BiDi bridge (see [`crate::bidi`]).
//!
//! A tab belongs to one chat. The person sees that chat's tabs in the side panel and the agent works in the same
//! ones, so either can pick up where the other left off. A browser with no tabs left closes after ten minutes.
//!
//! Events for the app (`browser_tab`, `browser_closed`, `browser_frame`) go to the sink [`Browsers::set_sink`] set.

use crate::cdp::{Conn, Event};
use crate::sites::{self, Verdict};
use crate::snapshot::{self, Ref};
use crate::system::Engine;
use crate::Sink;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Child;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

mod act;
mod files;
mod logs;
mod profiles;

pub use act::{Busy, Emulation, Rect, CONTROL_WAIT};
pub use files::{chat_downloads as files_folder, Download, MAX_DOWNLOAD};
pub use profiles::{data_size, profile_key};

/// A Chrome with no tabs closes after this long.
pub const IDLE_CLOSE: Duration = Duration::from_secs(10 * 60);
/// How long the tools wait for a page to load before reading it anyway.
pub const LOAD_WAIT: Duration = Duration::from_secs(20);
/// At most this many tabs per chat.
pub const MAX_TABS: usize = 12;
/// How long a new tab waits for Chrome to attach it before Leeway attaches it itself.
const ATTACH_WAIT: Duration = Duration::from_secs(3);

/// Who a tab is for: the chat, its project (whose profile it uses) and the folders `file://` may read.
#[derive(Clone, Debug, Default)]
pub struct Owner {
    pub session: String,
    pub project: Option<String>,
    pub folders: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: String,
    chrome: String,
    target: String,
    cdp: String,
    pub owner: Owner,
    pub title: String,
    pub url: String,
    pub loading: bool,
    /// The site the list blocked, while the tab shows the blocked page.
    pub blocked: Option<String>,
    /// The last message a page showed in a dialog Leeway answered itself (alerts, leaving the page).
    pub dialog: Option<String>,
    /// A confirm or prompt the page is waiting on, for the agent (`browser_dialog`) or the person to answer.
    pub pending: Option<Dialog>,
    pub refs: Vec<Ref>,
    /// What the agent is doing in the tab, while it works in it.
    pub busy: Option<String>,
    /// The person took control of the tab: the agent's actions wait until they hand it back.
    pub person: bool,
    /// The element the agent acts on now, outlined in the panel: where it is and its name.
    pub mark: Option<(Rect, String)>,
    /// The size the agent asked the page to have (a phone, a tablet), instead of the panel's.
    pub emulate: Option<Emulation>,
    /// Its Chrome shows in a window of its own (Open in a window), not only in the panel.
    pub window: bool,
    /// A file picker the page opened: Leeway catches it, and the agent (`browser_upload`) or the person fills it.
    chooser: Option<files::Chooser>,
    /// The panel's size for the tab, while it is shown: width, height, pixel scale.
    panel: Option<(u32, u32, f64)>,
    visible: bool,
}

/// A confirm or prompt a page shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    pub kind: String,
    pub message: String,
    pub default: String,
}

impl Tab {
    fn new(id: String, chrome: &str, target: String, cdp: String, owner: Owner) -> Tab {
        Tab {
            id,
            chrome: chrome.to_string(),
            target,
            cdp,
            owner,
            title: String::new(),
            url: "about:blank".into(),
            loading: false,
            blocked: None,
            dialog: None,
            pending: None,
            refs: vec![],
            busy: None,
            person: false,
            mark: None,
            emulate: None,
            window: false,
            chooser: None,
            panel: None,
            visible: false,
        }
    }

    pub fn info(&self) -> Value {
        json!({
            "id": self.id,
            "session": self.owner.session,
            "title": self.title,
            "url": self.url,
            "loading": self.loading,
            "blocked": self.blocked,
            "busy": self.busy,
            "person": self.person,
            "mark": self.mark.as_ref().map(|(r, name)| json!({"x": r.x, "y": r.y, "w": r.w, "h": r.h, "label": name})),
            "dialog": self.pending.as_ref().map(|d| json!({"kind": d.kind, "message": d.message, "default": d.default})),
            "window": self.window,
            // A picker the person opened in the panel; one the agent opened is the agent's to fill.
            "chooser": self.chooser.as_ref().filter(|_| self.busy.is_none()).map(|c| json!({"multiple": c.multiple})),
        })
    }
}

/// A browser Leeway started for one profile (Chrome, Edge, Brave or Firefox), and its connection.
struct Running {
    /// Which start of this profile's Chrome it is, so a late "closed" from one that was restarted is ignored.
    gen: u64,
    conn: Conn,
    child: Mutex<Child>,
    /// The pages Chrome opened by itself at start, closed once Leeway's first tab is open.
    initial: Mutex<Vec<String>>,
    idle_since: Mutex<Option<Instant>>,
}

#[derive(Default)]
struct State {
    chromes: HashMap<String, Arc<Running>>,
    tabs: HashMap<String, Tab>,
    /// Page targets Chrome attached that no tab has claimed yet: target id -> (chrome, CDP session).
    pending: HashMap<String, (String, String)>,
    /// CDP sessions of frames and workers inside a tab -> the tab.
    inner: HashMap<String, String>,
    /// Each chat's tab the agent works in.
    current: HashMap<String, String>,
    launching: HashSet<String>,
    next: u64,
    /// Each tab's console messages and requests (see `logs`).
    logs: HashMap<String, logs::Logs>,
    /// Counts each tab's spells of agent work, so a finished one clears `busy` only if no other started.
    busy_gen: HashMap<String, u64>,
    /// Profiles whose Chrome shows in a window (Open in a window).
    windowed: HashSet<String>,
    /// Profiles whose Chrome is being restarted: their tabs stay and move to the new one.
    restarting: HashSet<String>,
    /// Counts the Chromes started.
    gens: u64,
    /// Files the pages downloaded, newest last.
    downloads: Vec<Download>,
}

pub struct Browsers {
    state: Mutex<State>,
    changed: Condvar,
    sink: Mutex<Option<Sink>>,
}

/// The one set of browsers in this process.
pub fn global() -> &'static Browsers {
    static B: OnceLock<Browsers> = OnceLock::new();
    B.get_or_init(|| {
        let _ = std::thread::Builder::new().name("leeway-browser-idle".into()).spawn(|| loop {
            std::thread::sleep(Duration::from_secs(30));
            global().close_idle();
        });
        Browsers { state: Mutex::new(State::default()), changed: Condvar::new(), sink: Mutex::new(None) }
    })
}

/// What a person types in an address bar, as an address: a scheme where none is given (http for localhost).
pub fn normalize_url(input: &str) -> String {
    let s = input.trim();
    if s.contains("://") || s.starts_with("about:") || s.starts_with("data:") || s.starts_with("file:") {
        return s.to_string();
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    let bare = host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host);
    if bare == "localhost"
        || bare.ends_with(".localhost")
        || bare.starts_with("127.")
        || bare == "[::1]"
        || bare.parse::<std::net::IpAddr>().is_ok_and(sites::is_local_network)
    {
        format!("http://{s}")
    } else {
        format!("https://{s}")
    }
}

/// The message the agent and the person get when the site list stops an address.
pub fn blocked_message(site: &str) -> String {
    format!("Leeway's site list blocks {site}. The person can change the list in Settings > Browser.")
}

impl Browsers {
    pub fn set_sink(&self, sink: Sink) {
        if let Ok(mut s) = self.sink.lock() {
            *s = Some(sink);
        }
    }

    fn emit(&self, v: Value) {
        let sink = self.sink.lock().ok().and_then(|s| s.clone());
        if let Some(s) = sink {
            s(v);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The tabs open for a chat, oldest first.
    pub fn tabs(&self, session: &str) -> Vec<Value> {
        let st = self.lock();
        let mut tabs: Vec<&Tab> = st.tabs.values().filter(|t| t.owner.session == session).collect();
        tabs.sort_by_key(|t| t.id[1..].parse::<u64>().unwrap_or(0));
        tabs.iter().map(|t| t.info()).collect()
    }

    /// Hand the tabs of `from` to the chat `to` (a new chat's tabs, opened before the chat had an id).
    pub fn adopt(&self, from: &str, to: &str) {
        let changed: Vec<String> = {
            let mut st = self.lock();
            let ids: Vec<String> = st.tabs.values().filter(|t| t.owner.session == from).map(|t| t.id.clone()).collect();
            for id in &ids {
                if let Some(t) = st.tabs.get_mut(id) {
                    t.owner.session = to.to_string();
                }
            }
            if let Some(cur) = st.current.remove(from) {
                st.current.insert(to.to_string(), cur);
            }
            ids
        };
        for id in changed {
            if let Some(t) = self.tab(&id) {
                self.emit(json!({"kind": "browser_tab", "tab": t.info()}));
            }
        }
    }

    pub fn tab(&self, id: &str) -> Option<Tab> {
        self.lock().tabs.get(id).cloned()
    }

    fn conn_of(&self, tab: &str) -> Result<(Conn, String)> {
        let st = self.lock();
        let t = st.tabs.get(tab).ok_or_else(|| anyhow!("That browser tab is closed."))?;
        let c = st.chromes.get(&t.chrome).ok_or_else(|| anyhow!("That browser tab's browser closed."))?;
        Ok((c.conn.clone(), t.cdp.clone()))
    }

    /// The Chrome for a profile, started if it isn't running.
    fn chrome(&'static self, key: &str) -> Result<Arc<Running>> {
        loop {
            {
                let mut st = self.lock();
                if let Some(c) = st.chromes.get(key) {
                    if !c.conn.is_closed() {
                        return Ok(c.clone());
                    }
                    st.chromes.remove(key);
                }
                if !st.launching.contains(key) {
                    st.launching.insert(key.to_string());
                    break;
                }
                let _ = self.changed.wait_timeout(st, Duration::from_millis(200));
            }
        }
        // In a window of its own where there's a screen for one; without one when it can't open.
        let want = crate::chrome::opens_window();
        let (started, window) = match self.launch(key, want) {
            Err(_) if want => (self.launch(key, false), false),
            r => (r, want),
        };
        let mut st = self.lock();
        st.launching.remove(key);
        if let Ok(c) = &started {
            st.chromes.insert(key.to_string(), c.clone());
            if window {
                st.windowed.insert(key.to_string());
            } else {
                st.windowed.remove(key);
            }
        }
        self.changed.notify_all();
        started
    }

    fn launch(&'static self, key: &str, window: bool) -> Result<Arc<Running>> {
        let browser = crate::system::to_use().map_err(|e| anyhow!(e))?;
        let gen = {
            let mut st = self.lock();
            st.gens += 1;
            st.gens
        };
        let k1 = key.to_string();
        let k2 = key.to_string();
        let downloads = crate::chrome::downloads_dir(key);
        let on_event: Box<dyn Fn(Event) + Send> = Box::new(move |ev| self.on_event(&k1, ev));
        let on_close: Box<dyn FnOnce() + Send> = Box::new(move || self.on_close(&k2, gen));
        let launched = match browser.kind.engine() {
            Engine::Cdp => {
                crate::chrome::launch(&browser.path, &crate::chrome::profile_dir(key), window, on_event, on_close)?
            }
            Engine::Bidi => crate::firefox::launch(
                &browser.path,
                &crate::firefox::profile_dir(key),
                &downloads,
                window,
                on_event,
                on_close,
            )?,
        };
        let conn = launched.conn;
        let ready = (|| -> Result<Vec<String>> {
            conn.call(None, "Browser.getVersion", json!({})).map_err(|e| anyhow!("The browser didn't answer: {e}"))?;
            // Downloads land in a folder of the profile's own, then move to the chat's folder (see `files`).
            std::fs::create_dir_all(&downloads)?;
            conn.call(None, "Browser.setDownloadBehavior", json!({"behavior": "allowAndName", "downloadPath": downloads.display().to_string(), "eventsEnabled": true}))
                .map_err(|e| anyhow!("The browser didn't take the downloads folder: {e}"))?;
            let targets = conn.call(None, "Target.getTargets", json!({})).map_err(|e| anyhow!(e))?;
            let initial = targets["targetInfos"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|t| t["type"] == "page")
                .filter_map(|t| t["targetId"].as_str().map(str::to_string))
                .collect();
            conn.call(None, "Target.setDiscoverTargets", json!({"discover": true})).map_err(|e| anyhow!(e))?;
            conn.call(
                None,
                "Target.setAutoAttach",
                json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
            )
            .map_err(|e| anyhow!(e))?;
            Ok(initial)
        })();
        let mut child = launched.child;
        match ready {
            Ok(initial) => Ok(Arc::new(Running {
                gen,
                conn,
                child: Mutex::new(child),
                initial: Mutex::new(initial),
                idle_since: Mutex::new(Some(Instant::now())),
            })),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(e)
            }
        }
    }

    /// Open a tab for `owner`, at `url` if given (without waiting for it to load).
    pub fn open(&'static self, owner: &Owner, url: Option<&str>) -> Result<Tab> {
        if self.lock().tabs.values().filter(|t| t.owner.session == owner.session).count() >= MAX_TABS {
            bail!("This chat has {MAX_TABS} browser tabs open; close one first.");
        }
        let key = profile_key(owner.project.as_deref())?;
        let chrome = self.chrome(&key)?;
        let (target, cdp) = self.new_target(&chrome)?;
        let mut st = self.lock();
        st.next += 1;
        let mut tab = Tab::new(format!("t{}", st.next), &key, target, cdp, owner.clone());
        tab.window = st.windowed.contains(&key);
        st.tabs.insert(tab.id.clone(), tab.clone());
        st.current.insert(owner.session.clone(), tab.id.clone());
        drop(st);
        if let Ok(mut idle) = chrome.idle_since.lock() {
            *idle = None;
        }
        let initial = chrome.initial.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for t in initial {
            chrome.conn.post(None, "Target.closeTarget", json!({"targetId": t}));
        }
        self.emit(json!({"kind": "browser_tab", "tab": tab.info(), "opened": true}));
        if let Some(u) = url.filter(|u| !u.trim().is_empty()) {
            self.go(&tab.id, u)?;
        }
        Ok(self.tab(&tab.id).unwrap_or(tab))
    }

    /// Open a blank page in `chrome` and get its target and CDP session: the one Chrome attaches on its own, or, if
    /// that doesn't come soon, one Leeway attaches itself.
    fn new_target(&self, chrome: &Running) -> Result<(String, String)> {
        let created =
            chrome.conn.call(None, "Target.createTarget", json!({"url": "about:blank"})).map_err(|e| anyhow!(e))?;
        let target = created["targetId"].as_str().ok_or_else(|| anyhow!("The browser didn't open a tab"))?.to_string();
        if let Some(cdp) = self.wait_pending(&target, ATTACH_WAIT) {
            return Ok((target, cdp));
        }
        let attached = chrome.conn.call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true}));
        // Chrome's own attach may have landed meanwhile: use that one and let the other go.
        if let Some(cdp) = self.wait_pending(&target, Duration::ZERO) {
            if let Some(extra) = attached.as_ref().ok().and_then(|a| a["sessionId"].as_str()) {
                chrome.conn.post(None, "Target.detachFromTarget", json!({"sessionId": extra}));
            }
            return Ok((target, cdp));
        }
        let cdp = match attached {
            Ok(a) => a["sessionId"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| anyhow!("The browser opened a tab but Leeway couldn't connect to it"))?,
            Err(e) => bail!("The browser opened a tab but Leeway couldn't connect to it: {e}"),
        };
        prepare(&chrome.conn, &cdp, "page");
        Ok((target, cdp))
    }

    /// The CDP session Chrome attached to `target` on its own, waiting up to `wait` for it.
    fn wait_pending(&self, target: &str, wait: Duration) -> Option<String> {
        let deadline = Instant::now() + wait;
        let mut st = self.lock();
        loop {
            if let Some((_, cdp)) = st.pending.remove(target) {
                return Some(cdp);
            }
            if Instant::now() >= deadline {
                return None;
            }
            st = self
                .changed
                .wait_timeout(st, Duration::from_millis(50))
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
    }

    pub fn close(&self, tab: &str) -> Result<()> {
        let (target, conn) = {
            let st = self.lock();
            let t = st.tabs.get(tab).ok_or_else(|| anyhow!("That browser tab is already closed."))?;
            (t.target.clone(), st.chromes.get(&t.chrome).map(|c| c.conn.clone()))
        };
        if let Some(c) = conn {
            let _ = c.call(None, "Target.closeTarget", json!({"targetId": target}));
        }
        self.forget(tab);
        Ok(())
    }

    fn forget(&self, tab: &str) {
        let removed = {
            let mut st = self.lock();
            let t = st.tabs.remove(tab);
            if let Some(t) = &t {
                st.inner.retain(|_, v| v != tab);
                st.logs.remove(tab);
                st.busy_gen.remove(tab);
                if st.current.get(&t.owner.session).is_some_and(|c| c == tab) {
                    st.current.remove(&t.owner.session);
                }
                if !st.tabs.values().any(|o| o.chrome == t.chrome) {
                    if let Some(c) = st.chromes.get(&t.chrome) {
                        if let Ok(mut idle) = c.idle_since.lock() {
                            *idle = Some(Instant::now());
                        }
                    }
                }
            }
            t
        };
        if let Some(t) = removed {
            self.emit(json!({"kind": "browser_closed", "tab": t.id, "session": t.owner.session}));
        }
        self.changed.notify_all();
    }

    /// Start loading an address in a tab (checked against the site list first). Doesn't wait for the page.
    pub fn go(&self, tab: &str, input: &str) -> Result<()> {
        let url = normalize_url(input);
        let folders = self.tab(tab).map(|t| t.owner.folders).unwrap_or_default();
        match sites::check(&url, &sites::current(), &folders) {
            Verdict::Block(site) => bail!(blocked_message(&site)),
            Verdict::Resolve(host) => {
                let port = url::Url::parse(&url).ok().and_then(|u| u.port_or_known_default()).unwrap_or(443);
                if !sites::resolves_outside(&host, port) {
                    bail!(blocked_message(&host));
                }
            }
            Verdict::Allow => {}
        }
        let (conn, cdp) = self.conn_of(tab)?;
        self.update(tab, |t| {
            t.loading = true;
            t.blocked = None;
            t.dialog = None;
            t.pending = None;
        });
        let r = conn.call(Some(&cdp), "Page.navigate", json!({"url": url})).map_err(|e| anyhow!(e))?;
        if let Some(err) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
            self.update(tab, |t| t.loading = false);
            // An address that downloads a file "aborts" the page: the download is what came of it.
            if err.contains("ERR_ABORTED") && self.downloading(tab) {
                return Ok(());
            }
            if err.contains("BLOCKED_BY_CLIENT") {
                let site = self.tab(tab).and_then(|t| t.blocked).unwrap_or_else(|| url.clone());
                bail!(blocked_message(&site));
            }
            bail!("Couldn't open {url}: {err}");
        }
        if r["loaderId"].as_str().is_none() {
            // A jump within the same page: nothing to load.
            self.update(tab, |t| t.loading = false);
        }
        Ok(())
    }

    /// Back, forward or reload, without waiting.
    pub fn history(&self, tab: &str, action: &str) -> Result<()> {
        let (conn, cdp) = self.conn_of(tab)?;
        if action == "reload" {
            self.update(tab, |t| t.loading = true);
            conn.call(Some(&cdp), "Page.reload", json!({})).map_err(|e| anyhow!(e))?;
            return Ok(());
        }
        let h = conn.call(Some(&cdp), "Page.getNavigationHistory", json!({})).map_err(|e| anyhow!(e))?;
        let i = h["currentIndex"].as_i64().unwrap_or(0) + if action == "back" { -1 } else { 1 };
        let Some(entry) = h["entries"].as_array().and_then(|e| e.get(usize::try_from(i).ok()?)) else {
            bail!("There's no page to go {action} to.");
        };
        self.update(tab, |t| t.loading = true);
        conn.call(Some(&cdp), "Page.navigateToHistoryEntry", json!({"entryId": entry["id"]}))
            .map_err(|e| anyhow!(e))?;
        Ok(())
    }

    /// Wait until the tab's page has loaded (or `max` passes), then a moment more for scripts to draw it.
    pub fn wait_loaded(&self, tab: &str, max: Duration, cancel: &std::sync::atomic::AtomicBool) {
        let deadline = Instant::now() + max;
        let mut st = self.lock();
        loop {
            match st.tabs.get(tab) {
                Some(t) if t.loading => {}
                _ => break,
            }
            if Instant::now() > deadline || cancel.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            st = self
                .changed
                .wait_timeout(st, Duration::from_millis(100))
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
        drop(st);
        std::thread::sleep(Duration::from_millis(300));
        self.refresh(tab);
    }

    /// Read the tab's title and address from Chrome, since its change events can come after the load ends.
    fn refresh(&self, tab: &str) {
        let Some(t) = self.tab(tab) else { return };
        let Some(conn) = self.lock().chromes.get(&t.chrome).map(|c| c.conn.clone()) else { return };
        if let Ok(info) = conn.call(None, "Target.getTargetInfo", json!({"targetId": t.target})) {
            let info = &info["targetInfo"];
            let (title, url) =
                (info["title"].as_str().unwrap_or("").to_string(), info["url"].as_str().unwrap_or("").to_string());
            self.update(tab, |t| {
                t.title = title;
                if !url.is_empty() {
                    t.url = url;
                }
            });
        }
    }

    /// The page as the agent reads it: an outline with refs (kept on the tab for the acting tools).
    pub fn snapshot(&self, tab: &str) -> Result<String> {
        let t = self.tab(tab).ok_or_else(|| anyhow!("That browser tab is closed."))?;
        if let Some(site) = &t.blocked {
            return Ok(blocked_message(site));
        }
        // Chrome reads nothing from a page while it shows a confirm or prompt: say so, keeping the last refs.
        if let Some(d) = &t.pending {
            let body = format!(
                "(the page is waiting on a {}: \"{}\"; answer it with browser_dialog before anything else)\n",
                d.kind, d.message
            );
            return Ok(snapshot::wrap(&t.url, &t.title, &body));
        }
        let (conn, cdp) = self.conn_of(tab)?;
        let tree = conn.call(Some(&cdp), "Accessibility.getFullAXTree", json!({})).map_err(|e| anyhow!(e))?;
        let nodes = tree["nodes"].as_array().cloned().unwrap_or_default();
        let (outline, refs) = snapshot::render(&nodes);
        self.update(tab, |t| t.refs = refs.clone());
        let t = self.tab(tab).unwrap_or(t);
        let mut body = outline;
        if body.trim().is_empty() {
            body = "(the page shows nothing yet)\n".into();
        }
        if let Some(d) = &t.dialog {
            body.push_str(&format!("(the page showed a dialog: {d})\n"));
        }
        if let Some(d) = &t.pending {
            body.push_str(&format!(
                "(the page is waiting on a {}: \"{}\"; answer it with browser_dialog)\n",
                d.kind, d.message
            ));
        }
        Ok(snapshot::wrap(&t.url, &t.title, &body))
    }

    /// Run a script in the page and return its value.
    pub fn eval(&self, tab: &str, expression: &str) -> Result<Value> {
        if let Some(d) = self.tab(tab).and_then(|t| t.pending) {
            bail!("The page is waiting on a {}: \"{}\". Answer it with browser_dialog first.", d.kind, d.message);
        }
        let (conn, cdp) = self.conn_of(tab)?;
        let r = conn
            .call(
                Some(&cdp),
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": true, "timeout": 10_000}),
            )
            .map_err(|e| anyhow!(e))?;
        if let Some(ex) = r.get("exceptionDetails") {
            let msg = ex["exception"]["description"].as_str().or(ex["text"].as_str()).unwrap_or("the script failed");
            bail!("{}", msg.lines().next().unwrap_or(msg));
        }
        Ok(r["result"]["value"].clone())
    }

    /// All the page's visible text.
    pub fn text(&self, tab: &str) -> Result<String> {
        let t = self.tab(tab).ok_or_else(|| anyhow!("That browser tab is closed."))?;
        if let Some(site) = &t.blocked {
            return Ok(blocked_message(site));
        }
        let v = self.eval(tab, "document.body ? document.body.innerText : ''")?;
        let mut s = v.as_str().unwrap_or("").to_string();
        if s.len() > 100_000 {
            let mut cut = 100_000;
            while !s.is_char_boundary(cut) {
                cut -= 1;
            }
            s.truncate(cut);
            s.push_str("\n… (cut at 100,000 characters)");
        }
        Ok(snapshot::wrap(&t.url, &t.title, &format!("{s}\n")))
    }

    /// The chat's tab the agent works in, if one is open.
    pub fn current(&self, session: &str) -> Option<String> {
        let st = self.lock();
        if let Some(id) = st.current.get(session).filter(|id| st.tabs.contains_key(*id)) {
            return Some(id.clone());
        }
        st.tabs
            .values()
            .filter(|t| t.owner.session == session)
            .max_by_key(|t| t.id[1..].parse::<u64>().unwrap_or(0))
            .map(|t| t.id.clone())
    }

    pub fn select(&self, session: &str, tab: &str) -> Result<()> {
        let mut st = self.lock();
        if !st.tabs.get(tab).is_some_and(|t| t.owner.session == session) {
            bail!("This chat has no browser tab {tab}.");
        }
        st.current.insert(session.to_string(), tab.to_string());
        Ok(())
    }

    /// Show a tab in the side panel at `width` × `height` CSS pixels: the page takes that size and its frames start.
    pub fn show(&self, tab: &str, width: u32, height: u32, scale: f64) -> Result<()> {
        let (conn, cdp) = self.conn_of(tab)?;
        let (pw, ph) = (width.clamp(200, 4000), height.clamp(150, 4000));
        let scale = if scale.is_finite() { scale.clamp(1.0, 2.0) } else { 1.0 };
        self.update(tab, |t| t.panel = Some((pw, ph, scale)));
        // A tab the agent made a phone or a tablet keeps that size; the panel shows it scaled down.
        let (w, h, metrics) = match self.tab(tab).and_then(|t| t.emulate) {
            Some(e) => (
                e.width,
                e.height,
                json!({"width": e.width, "height": e.height, "deviceScaleFactor": e.scale, "mobile": e.mobile, "screenWidth": e.width, "screenHeight": e.height}),
            ),
            None => (pw, ph, json!({"width": pw, "height": ph, "deviceScaleFactor": scale, "mobile": false})),
        };
        // In a window the page keeps the window's size; the panel shows it scaled.
        if self.tab(tab).is_some_and(|t| t.window && t.emulate.is_none()) {
            let _ = conn.call(Some(&cdp), "Emulation.clearDeviceMetricsOverride", json!({}));
        } else {
            conn.call(Some(&cdp), "Emulation.setDeviceMetricsOverride", metrics).map_err(|e| anyhow!(e))?;
            // The panel scrolls with the wheel; Chrome's classic scrollbars would only take room from the page.
            let _ = conn.call(Some(&cdp), "Emulation.setScrollbarsHidden", json!({"hidden": true}));
        }
        let _ = conn.call(Some(&cdp), "Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        let was_visible = self.tab(tab).is_some_and(|t| t.visible);
        if was_visible {
            let _ = conn.call(Some(&cdp), "Page.stopScreencast", json!({}));
        }
        conn.call(
            Some(&cdp),
            "Page.startScreencast",
            json!({"format": "jpeg", "quality": 80, "maxWidth": (w as f64 * scale) as u32, "maxHeight": (h as f64 * scale) as u32, "everyNthFrame": 1}),
        )
        .map_err(|e| anyhow!(e))?;
        self.update(tab, |t| t.visible = true);
        Ok(())
    }

    pub fn hide(&self, tab: &str) -> Result<()> {
        let (conn, cdp) = self.conn_of(tab)?;
        self.update(tab, |t| {
            t.visible = false;
            t.panel = None;
        });
        conn.post(Some(&cdp), "Page.stopScreencast", json!({}));
        Ok(())
    }

    /// The person's mouse, keys and typing in the side panel, passed to the page as they come.
    pub fn input(&self, tab: &str, kind: &str, params: Value) -> Result<()> {
        let method = match kind {
            "mouse" => "Input.dispatchMouseEvent",
            "key" => "Input.dispatchKeyEvent",
            "text" => "Input.insertText",
            other => bail!("unknown input {other}"),
        };
        let (conn, cdp) = self.conn_of(tab)?;
        // A press or a key while the agent works in the tab takes control of it: the agent waits until they hand
        // it back.
        let takes = kind != "mouse" || params["type"] == "mousePressed";
        if takes && self.tab(tab).is_some_and(|t| t.busy.is_some() && !t.person) {
            self.update(tab, |t| t.person = true);
        }
        conn.post(Some(&cdp), method, params);
        Ok(())
    }

    fn update(&self, tab: &str, f: impl FnOnce(&mut Tab)) {
        let info = {
            let mut st = self.lock();
            let Some(t) = st.tabs.get_mut(tab) else { return };
            let before = t.info();
            f(t);
            let after = t.info();
            (before != after).then_some(after)
        };
        self.changed.notify_all();
        if let Some(info) = info {
            self.emit(json!({"kind": "browser_tab", "tab": info}));
        }
    }

    fn tab_of_cdp(&self, cdp: &str) -> Option<String> {
        let st = self.lock();
        st.tabs.values().find(|t| t.cdp == cdp).map(|t| t.id.clone()).or_else(|| st.inner.get(cdp).cloned())
    }

    fn tab_of_target(&self, target: &str) -> Option<String> {
        self.lock().tabs.values().find(|t| t.target == target).map(|t| t.id.clone())
    }

    fn on_event(&'static self, chrome: &str, ev: Event) {
        let p = &ev.params;
        match ev.method.as_str() {
            "Target.attachedToTarget" => self.on_attached(chrome, ev.session.as_deref(), p),
            "Target.detachedFromTarget" => {
                if let Some(s) = p["sessionId"].as_str() {
                    self.lock().inner.remove(s);
                }
            }
            "Target.targetDestroyed" | "Target.targetCrashed" => {
                if let Some(id) = p["targetId"].as_str().and_then(|t| self.tab_of_target(t)) {
                    self.on_target_gone(chrome, &id);
                }
            }
            "Page.fileChooserOpened" => {
                if let Some(id) = ev.session.as_deref().and_then(|c| self.tab_of_cdp(c)) {
                    self.on_chooser(&id, p);
                }
            }
            "Browser.downloadWillBegin" => self.on_download_begin(chrome, p),
            "Browser.downloadProgress" => self.on_download_progress(chrome, p),
            "Target.targetInfoChanged" => {
                let info = &p["targetInfo"];
                if let Some(id) = info["targetId"].as_str().and_then(|t| self.tab_of_target(t)) {
                    let (title, url) = (
                        info["title"].as_str().unwrap_or("").to_string(),
                        info["url"].as_str().unwrap_or("").to_string(),
                    );
                    self.update(&id, |t| {
                        t.title = title;
                        if !url.is_empty() {
                            t.url = url;
                        }
                    });
                }
            }
            "Page.frameStartedLoading" | "Page.frameStoppedLoading" => {
                let Some(cdp) = ev.session.as_deref() else { return };
                let Some(id) = self.tab_of_cdp(cdp) else { return };
                let main = self.tab(&id).is_some_and(|t| p["frameId"].as_str() == Some(t.target.as_str()));
                if main {
                    let loading = ev.method == "Page.frameStartedLoading";
                    self.update(&id, |t| t.loading = loading);
                    if !loading {
                        // Chrome's title change can come after the load ends, or not at all: read it.
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(150));
                            self.refresh(&id);
                        });
                    }
                }
            }
            "Page.screencastFrame" => {
                let Some(cdp) = ev.session.as_deref() else { return };
                let conn = self.lock().chromes.get(chrome).map(|c| c.conn.clone());
                if let (Some(id), Some(conn)) = (self.tab_of_cdp(cdp), conn) {
                    let meta = &p["metadata"];
                    self.emit(json!({"kind": "browser_frame", "tab": id, "data": p["data"], "width": meta["deviceWidth"], "height": meta["deviceHeight"]}));
                    conn.post(Some(cdp), "Page.screencastFrameAck", json!({"sessionId": p["sessionId"]}));
                }
            }
            "Page.javascriptDialogOpening" => {
                let Some(cdp) = ev.session.clone() else { return };
                let kind = p["type"].as_str().unwrap_or("alert").to_string();
                let message: String = p["message"].as_str().unwrap_or("").chars().take(300).collect();
                let Some(id) = self.tab_of_cdp(&cdp) else { return };
                // Alerts are read and leaving a page goes ahead; a confirm or a prompt waits for the agent or the
                // person to answer it.
                if kind == "alert" || kind == "beforeunload" {
                    if let Some(conn) = self.lock().chromes.get(chrome).map(|c| c.conn.clone()) {
                        conn.post(Some(&cdp), "Page.handleJavaScriptDialog", json!({"accept": true}));
                    }
                    self.update(&id, |t| t.dialog = Some(format!("{kind}: {message}")));
                } else {
                    let default = p["defaultPrompt"].as_str().unwrap_or("").to_string();
                    self.update(&id, |t| t.pending = Some(Dialog { kind, message, default }));
                }
            }
            "Page.javascriptDialogClosed" => {
                if let Some(id) = ev.session.as_deref().and_then(|c| self.tab_of_cdp(c)) {
                    self.update(&id, |t| t.pending = None);
                }
            }
            "Fetch.requestPaused" => self.on_request(chrome, ev.session, p.clone()),
            m if m.starts_with("Runtime.") || m.starts_with("Log.") || m.starts_with("Network.") => {
                if let Some(cdp) = ev.session.as_deref() {
                    self.on_log(cdp, m, p);
                }
            }
            _ => {}
        }
    }

    fn on_attached(&'static self, chrome: &str, parent: Option<&str>, p: &Value) {
        let Some(cdp) = p["sessionId"].as_str().map(str::to_string) else { return };
        let info = &p["targetInfo"];
        let kind = info["type"].as_str().unwrap_or("");
        let target = info["targetId"].as_str().unwrap_or("").to_string();
        let Some(conn) = self.lock().chromes.get(chrome).map(|c| c.conn.clone()) else {
            // Attached while Chrome is still starting (its own first page): let it run.
            return;
        };
        // A page Leeway attached to itself already (see `new_target`): this second session isn't needed.
        if kind == "page" && self.tab_of_target(&target).and_then(|id| self.tab(&id)).is_some_and(|t| t.cdp != cdp) {
            conn.post(Some(&cdp), "Runtime.runIfWaitingForDebugger", json!({}));
            conn.post(None, "Target.detachFromTarget", json!({"sessionId": cdp}));
            return;
        }
        prepare(&conn, &cdp, kind);
        if kind != "page" {
            if let Some(owner) = parent.and_then(|ps| self.tab_of_cdp(ps)) {
                self.lock().inner.insert(cdp, owner);
            }
            return;
        }
        // A page another tab opened (a link to a new window, window.open) becomes a tab of the same chat.
        let opener = info["openerId"].as_str().and_then(|o| self.tab_of_target(o)).and_then(|id| self.tab(&id));
        let mut st = self.lock();
        match opener {
            Some(op) if st.tabs.values().filter(|t| t.owner.session == op.owner.session).count() < MAX_TABS => {
                st.next += 1;
                let mut tab = Tab::new(format!("t{}", st.next), chrome, target, cdp, op.owner.clone());
                tab.title = info["title"].as_str().unwrap_or("").into();
                tab.url = info["url"].as_str().unwrap_or("").into();
                tab.loading = true;
                tab.window = op.window;
                st.tabs.insert(tab.id.clone(), tab.clone());
                drop(st);
                self.emit(json!({"kind": "browser_tab", "tab": tab.info(), "opened": true}));
            }
            Some(_) => {
                drop(st);
                conn.post(None, "Target.closeTarget", json!({"targetId": target}));
            }
            None => {
                st.pending.insert(target, (chrome.to_string(), cdp));
            }
        }
        self.changed.notify_all();
    }

    fn on_request(&'static self, chrome: &str, session: Option<String>, p: Value) {
        let Some(cdp) = session else { return };
        let Some(conn) = self.lock().chromes.get(chrome).map(|c| c.conn.clone()) else { return };
        let tab = self.tab_of_cdp(&cdp);
        let folders = tab.as_deref().and_then(|t| self.tab(t)).map(|t| t.owner.folders).unwrap_or_default();
        let url = p["request"]["url"].as_str().unwrap_or("").to_string();
        let request = p["requestId"].clone();
        let is_page = p["resourceType"] == "Document"
            && tab
                .as_deref()
                .and_then(|t| self.tab(t))
                .is_some_and(|t| p["frameId"].as_str() == Some(t.target.as_str()));
        let decide = move |allowed: bool, site: String| {
            if allowed {
                conn.post(Some(&cdp), "Fetch.continueRequest", json!({"requestId": request}));
            } else {
                conn.post(
                    Some(&cdp),
                    "Fetch.failRequest",
                    json!({"requestId": request, "errorReason": "BlockedByClient"}),
                );
            }
            if is_page {
                if let Some(t) = &tab {
                    global().update(t, |t| t.blocked = (!allowed).then_some(site));
                }
            }
        };
        match sites::check(&url, &sites::current(), &folders) {
            Verdict::Allow => decide(true, String::new()),
            Verdict::Block(site) => decide(false, site),
            Verdict::Resolve(host) => {
                let port = url::Url::parse(&url).ok().and_then(|u| u.port_or_known_default()).unwrap_or(443);
                // Looking a name up can take a while; don't hold up the other events meanwhile.
                let _ = std::thread::Builder::new().name("leeway-browser-dns".into()).spawn(move || {
                    let ok = sites::resolves_outside(&host, port);
                    decide(ok, host);
                });
            }
        }
    }

    fn on_close(&'static self, chrome: &str, gen: u64) {
        let gone: Vec<String> = {
            let mut st = self.lock();
            // A Chrome that was restarted: the new one has the tabs now.
            if st.chromes.get(chrome).is_some_and(|c| c.gen != gen) {
                return;
            }
            st.chromes.remove(chrome);
            if st.restarting.contains(chrome) {
                self.changed.notify_all();
                return;
            }
            // The person closed the window: the tabs go back to the panel.
            if st.windowed.remove(chrome) {
                drop(st);
                let key = chrome.to_string();
                let _ = std::thread::Builder::new().name("leeway-browser-back".into()).spawn(move || {
                    let _ = global().restart(&key, false);
                });
                return;
            }
            st.pending.retain(|_, (c, _)| c != chrome);
            st.tabs.values().filter(|t| t.chrome == chrome).map(|t| t.id.clone()).collect()
        };
        for id in gone {
            self.forget(&id);
        }
        self.changed.notify_all();
    }

    fn close_idle(&self) {
        let idle: Vec<Arc<Running>> = {
            let mut st = self.lock();
            let keys: Vec<String> = st
                .chromes
                .iter()
                .filter(|(_, c)| c.idle_since.lock().ok().and_then(|i| *i).is_some_and(|i| i.elapsed() > IDLE_CLOSE))
                .map(|(k, _)| k.clone())
                .collect();
            keys.iter().filter_map(|k| st.chromes.remove(k)).collect()
        };
        for c in idle {
            stop(&c);
        }
    }

    /// Close every tab (each one's panel tab hears it) and every Chrome: the person turned the browser off.
    pub fn close_all(&self) {
        let tabs: Vec<String> = self.lock().tabs.keys().cloned().collect();
        for t in tabs {
            let _ = self.close(&t);
        }
        self.shutdown();
    }

    /// Close every Chrome (when Leeway quits).
    pub fn shutdown(&self) {
        let all: Vec<Arc<Running>> = self.lock().chromes.drain().map(|(_, c)| c).collect();
        for c in all {
            stop(&c);
        }
    }
}

/// Set up a page, frame or worker Chrome attached, then let it run (it waits until then): its requests pass the
/// site list, frames and workers inside a page attach too, a file picker comes to Leeway instead of a dialog nobody
/// sees, and the console and network tools hear it.
///
/// Only the two steps Chrome handles itself are waited for, so they're in place before the page runs. The rest go
/// without waiting: the page takes its commands in order, so they all apply before it runs, and a page that answers
/// late doesn't hold up the events of every other tab.
fn prepare(conn: &Conn, cdp: &str, kind: &str) {
    let s = Some(cdp);
    let wait = Duration::from_secs(5);
    match kind {
        "page" | "iframe" => {
            let _ = conn.call_timeout(s, "Fetch.enable", json!({"patterns": [{"urlPattern": "*"}]}), wait);
            let _ = conn.call_timeout(
                s,
                "Target.setAutoAttach",
                json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
                wait,
            );
            conn.post(s, "Page.enable", json!({}));
            if kind == "page" {
                conn.post(s, "Page.setInterceptFileChooserDialog", json!({"enabled": true}));
            }
            conn.post(s, "Runtime.enable", json!({}));
            conn.post(s, "Log.enable", json!({}));
            conn.post(s, "Network.enable", json!({}));
        }
        "worker" | "shared_worker" | "service_worker" => {
            let _ = conn.call_timeout(s, "Fetch.enable", json!({"patterns": [{"urlPattern": "*"}]}), wait);
        }
        _ => {}
    }
    conn.post(s, "Runtime.runIfWaitingForDebugger", json!({}));
}

fn stop(c: &Running) {
    let _ = c.conn.call_timeout(None, "Browser.close", json!({}), Duration::from_secs(3));
    if let Ok(mut child) = c.child.lock() {
        for _ in 0..30 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pretend Chrome for `new_target`: it opens target T1, answers the commands Chrome handles itself, never
    /// answers the ones a page handles (as a page that's slow to answer), and attaches the new page on its own only
    /// if `attaches`. Every command sent is kept, as "method session".
    fn fake_chrome(attaches: bool) -> (&'static Browsers, Arc<Running>, Arc<Mutex<Vec<String>>>) {
        use crate::cdp::{Receiver, Sender};
        struct Out {
            tx: std::sync::mpsc::Sender<String>,
            sent: Arc<Mutex<Vec<String>>>,
            attaches: bool,
        }
        impl Sender for Out {
            fn send(&mut self, message: &str) -> std::io::Result<()> {
                let v: Value = serde_json::from_str(message).unwrap();
                let (id, method) = (v["id"].as_u64().unwrap(), v["method"].as_str().unwrap().to_string());
                self.sent.lock().unwrap().push(format!("{method} {}", v["sessionId"].as_str().unwrap_or("-")));
                let result = match method.as_str() {
                    "Target.createTarget" => {
                        if self.attaches {
                            let ev = json!({"method": "Target.attachedToTarget", "params": {"sessionId": "S1", "targetInfo": {"type": "page", "targetId": "T1"}, "waitingForDebugger": true}});
                            let _ = self.tx.send(ev.to_string());
                        }
                        json!({"targetId": "T1"})
                    }
                    "Target.attachToTarget" => json!({"sessionId": "S2"}),
                    "Fetch.enable" | "Target.setAutoAttach" | "Target.detachFromTarget" => json!({}),
                    _ => return Ok(()),
                };
                let _ = self.tx.send(json!({"id": id, "result": result}).to_string());
                Ok(())
            }
        }
        struct In(std::sync::mpsc::Receiver<String>);
        impl Receiver for In {
            fn recv(&mut self) -> std::io::Result<Option<String>> {
                Ok(self.0.recv().ok())
            }
        }
        let b: &'static Browsers = Box::leak(Box::new(Browsers {
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            sink: Mutex::new(None),
        }));
        let (tx, rx) = std::sync::mpsc::channel();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let out = Out { tx, sent: sent.clone(), attaches };
        let conn =
            Conn::start(Box::new(out), Box::new(In(rx)), Box::new(move |ev| b.on_event("k", ev)), Box::new(|| {}));
        let child = std::process::Command::new("true").spawn().unwrap();
        let chrome = Arc::new(Running {
            gen: 1,
            conn,
            child: Mutex::new(child),
            initial: Mutex::new(vec![]),
            idle_since: Mutex::new(None),
        });
        b.lock().chromes.insert("k".into(), chrome.clone());
        (b, chrome, sent)
    }

    #[test]
    fn a_new_tab_is_handed_over_even_when_the_page_answers_late() {
        let (b, chrome, sent) = fake_chrome(true);
        let start = Instant::now();
        assert_eq!(b.new_target(&chrome).unwrap(), ("T1".to_string(), "S1".to_string()));
        assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
        let sent = sent.lock().unwrap().clone();
        let at = |m: &str| sent.iter().position(|x| x == m).unwrap_or_else(|| panic!("{m} not sent: {sent:?}"));
        // The site list is in place before the page runs.
        assert!(at("Fetch.enable S1") < at("Runtime.runIfWaitingForDebugger S1"));
        assert!(at("Target.setAutoAttach S1") < at("Runtime.runIfWaitingForDebugger S1"));
        assert!(!sent.iter().any(|x| x.starts_with("Target.attachToTarget")));
    }

    #[test]
    fn a_new_tab_chrome_doesnt_attach_is_attached_by_leeway() {
        let (b, chrome, sent) = fake_chrome(false);
        assert_eq!(b.new_target(&chrome).unwrap(), ("T1".to_string(), "S2".to_string()));
        let sent = sent.lock().unwrap().clone();
        let at = |m: &str| sent.iter().position(|x| x == m).unwrap_or_else(|| panic!("{m} not sent: {sent:?}"));
        assert!(at("Target.attachToTarget -") < at("Fetch.enable S2"));
        assert!(at("Fetch.enable S2") < at("Runtime.runIfWaitingForDebugger S2"));
    }

    #[test]
    fn addresses_get_a_scheme() {
        assert_eq!(normalize_url("example.com"), "https://example.com");
        assert_eq!(normalize_url("example.com/a?b"), "https://example.com/a?b");
        assert_eq!(normalize_url("localhost:5173"), "http://localhost:5173");
        assert_eq!(normalize_url("127.0.0.1:8080/x"), "http://127.0.0.1:8080/x");
        assert_eq!(normalize_url("192.168.1.4"), "http://192.168.1.4");
        assert_eq!(normalize_url("http://example.com"), "http://example.com");
        assert_eq!(normalize_url(" about:blank "), "about:blank");
    }
}
