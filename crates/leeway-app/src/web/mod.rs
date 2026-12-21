//! `leeway serve`: the desktop app's window as a web page, served from this computer.
//!
//! The server listens on 127.0.0.1 unless told to listen on a Tailscale or Cloudflare Mesh address as well (see
//! [`access`]). Every API call needs the key printed with the address, or the cookie of a browser that signed in with
//! it ([`devices`]), so other people on the network, and web pages open in the same browser, cannot drive the agent.
//! It also refuses requests whose `Host` or `Origin` is not this server or a name it was told to answer to, which stops
//! a site from reaching it through DNS rebinding.
//!
//! A call signed by the cookie must also carry the header `X-Leeway-Request`: a page on another site can't send that
//! header here without the server first agreeing to it, which it never does, so it can't ride the cookie. Wrong keys
//! are slowed down ([`Limiter`]).
//!
//! * `GET /` and the files beside it (`/assets/…`, `/fonts/…`): the window, the same build of apps/desktop/ui the desktop
//!   app shows, embedded in the binary (see build.rs).
//! * `POST /api/<command>`: run a command (see [`Backend::call`]); the body is its arguments as JSON.
//! * `POST /api/events`: the session's events as a stream (`text/event-stream`), one JSON object per `data:` line.
//! * `POST /api/view_closed`: the tab closed (see [`engine`]).
//!
//! The commands run in Leeway's daemon ([`engine`]). Each tab names itself in `X-Leeway-View` (and, for a file, in
//! the address's `view`), and is a window of its own there.
//! * `GET /media/<session>/<artifact>`: an artifact's file, for the window's images and players (see
//!   [`crate::media`]), for a signed-in browser.
//! * `GET /auth/status`: whether this browser is signed in. `POST /auth/sign-in` with `{"key": …}` signs it in and
//!   sets its cookie; `POST /auth/sign-out` signs it out.

pub mod access;
pub mod devices;
pub mod engine;

use crate::backend::{Backend, BaseRegistry, PluginInfo, Sink};
use access::Hosts;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// The window's built front end (apps/desktop/ui/dist), embedded by build.rs.
include!(concat!(env!("OUT_DIR"), "/ui_assets.rs"));

/// A built file by the path it is served at; `/` is the page itself. Only exact paths match, so `..` finds nothing.
fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    let path = if path == "/" { "/index.html" } else { path };
    let bytes = UI_ASSETS.binary_search_by(|(p, _)| (*p).cmp(path)).ok().map(|i| UI_ASSETS[i].1)?;
    Some((content_type(path), bytes))
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The value of cookie `name` in a `Cookie` header.
fn cookie<'a>(header: Option<&'a str>, name: &str) -> Option<&'a str> {
    header?.split(';').filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v)
}

/// Wrong keys allowed before each next try has to wait.
const FREE_TRIES: u32 = 5;

/// The longest wait between tries, in seconds.
const MAX_WAIT: u64 = 15 * 60;

/// Slows down guessing the key: after [`FREE_TRIES`] wrong keys, each next try waits twice as long as the one before,
/// up to [`MAX_WAIT`]. One count for the whole server, since behind a proxy every request comes from this computer.
#[derive(Default)]
struct Limiter {
    wrong: u32,
    until: Option<std::time::Instant>,
}

impl Limiter {
    /// Seconds left before a key may be tried again.
    fn wait(&self) -> Option<u64> {
        let left = self.until?.checked_duration_since(std::time::Instant::now())?;
        Some(left.as_secs().max(1))
    }

    fn failed(&mut self) {
        self.wrong += 1;
        if self.wrong >= FREE_TRIES {
            let secs = 1u64.checked_shl(self.wrong - FREE_TRIES).unwrap_or(MAX_WAIT).min(MAX_WAIT);
            self.until = Some(std::time::Instant::now() + Duration::from_secs(secs));
        }
    }

    fn passed(&mut self) {
        *self = Limiter::default();
    }
}

/// Who a request comes from.
#[derive(Debug, PartialEq, Eq)]
enum Caller {
    /// It carried the key in `X-Leeway-Token`.
    Key,
    /// A signed-in browser, by its id.
    Device(String),
}

/// The largest request body accepted.
const MAX_BODY: usize = 4 << 20;

/// Fans the backend's events out to every open event stream, each a tab's (by its window), leaving out a message a
/// tab sent itself: it shows that one already.
#[derive(Default)]
pub struct Hub {
    subs: Mutex<Vec<(String, Sender<String>)>>,
}

impl Hub {
    pub fn publish(&self, v: &Value) {
        let line = v.to_string();
        let from = (v["kind"] == "sent").then(|| v["from"].as_str()).flatten();
        self.subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(view, s)| from == Some(view.as_str()) || s.send(line.clone()).is_ok());
    }

    fn subscribe(&self, view: &str) -> Receiver<String> {
        let (tx, rx) = mpsc::channel();
        self.subs.lock().unwrap_or_else(|e| e.into_inner()).push((view.to_string(), tx));
        rx
    }
}

/// The window of tab `tab` (`X-Leeway-View`, a few letters and digits the page picked): named after this server, so
/// a tab can't take another program's window.
fn tab_view(tab: Option<&str>) -> String {
    let tab = tab.filter(|t| !t.is_empty() && t.len() <= 32 && t.bytes().all(|b| b.is_ascii_alphanumeric()));
    format!("web-{}-{}", crate::pool::instance(), tab.unwrap_or("0"))
}

/// A parameter of an address's query.
fn query<'a>(path: &'a str, name: &str) -> Option<&'a str> {
    let q = path.split_once('?')?.1.split('#').next()?;
    q.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v)
}

/// A 32-byte random token, hex encoded.
pub fn new_token() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 32];
    ring::rand::SystemRandom::new().fill(&mut b).expect("system random");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Compare without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub struct Server {
    listeners: Vec<TcpListener>,
    addrs: Vec<SocketAddr>,
    hosts: Hosts,
    token: String,
    home: std::path::PathBuf,
    limiter: Mutex<Limiter>,
    engine: engine::Engine,
    hub: Arc<Hub>,
}

impl Server {
    /// Bind `127.0.0.1:port` (0 picks a free port) with a new token and set up a backend whose sessions use
    /// `registry`.
    pub fn bind(port: u16, registry: BaseRegistry, plugins: Vec<PluginInfo>) -> std::io::Result<Server> {
        Server::bind_on(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], port, &[], new_token(), registry, plugins)
    }

    /// Bind each of `ips` on `port` (0 picks a free port, then the same one on every address), answer to the names
    /// in `names` too (see [`Hosts`]) and require `token`; the commands run in a backend in this process whose
    /// sessions use `registry`.
    pub fn bind_on(
        ips: &[IpAddr],
        port: u16,
        names: &[String],
        token: String,
        registry: BaseRegistry,
        plugins: Vec<PluginInfo>,
    ) -> std::io::Result<Server> {
        Server::bind_with(ips, port, names, token, |sink| {
            engine::Engine::Local(Arc::new(Backend::new(registry, plugins, sink)))
        })
    }

    /// [`Server::bind_on`], with the commands run in Leeway's daemon (see [`engine`]).
    pub fn bind_daemon(ips: &[IpAddr], port: u16, names: &[String], token: String) -> std::io::Result<Server> {
        Server::bind_with(ips, port, names, token, |sink| engine::Engine::Daemon(engine::DaemonLink::new(sink)))
    }

    fn bind_with(
        ips: &[IpAddr],
        port: u16,
        names: &[String],
        token: String,
        make: impl FnOnce(Sink) -> engine::Engine,
    ) -> std::io::Result<Server> {
        let mut listeners = Vec::new();
        let mut addrs = Vec::new();
        let mut port = port;
        for ip in ips {
            let l = TcpListener::bind((*ip, port))?;
            let a = l.local_addr()?;
            port = a.port();
            listeners.push(l);
            addrs.push(a);
        }
        if listeners.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "no address to listen on"));
        }
        let hub = Arc::new(Hub::default());
        let h = hub.clone();
        let sink: Sink = Arc::new(move |v: Value| h.publish(&v));
        let engine = make(sink);
        let hosts = Hosts::new(&addrs, names);
        let home = leeway_core::config::home();
        Ok(Server { listeners, addrs, hosts, token, home, limiter: Mutex::default(), engine, hub })
    }

    /// Keep the signed-in browsers in `dir` instead of the Leeway folder.
    pub fn with_home(mut self, dir: std::path::PathBuf) -> Server {
        self.home = dir;
        self
    }

    /// The first address it listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addrs[0]
    }

    pub fn addrs(&self) -> &[SocketAddr] {
        &self.addrs
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// The address to open: the page, with the token after `#` so it never reaches a server log or a `Referer`.
    pub fn url(&self) -> String {
        self.url_for(self.addr())
    }

    /// The address to open on `addr`, one of the addresses it listens on.
    pub fn url_for(&self, addr: SocketAddr) -> String {
        format!("http://{addr}/#token={}", self.token)
    }

    /// Serve until the process ends.
    pub fn run(mut self) {
        self.engine.start();
        let listeners = std::mem::take(&mut self.listeners);
        let shared = Arc::new(self);
        let mut waits = Vec::new();
        for listener in listeners {
            let shared = shared.clone();
            waits.push(std::thread::spawn(move || {
                for conn in listener.incoming() {
                    let Ok(stream) = conn else { continue };
                    let s = shared.clone();
                    let _ = std::thread::Builder::new().name("leeway-http".into()).spawn(move || {
                        let _ = s.handle(stream);
                    });
                }
            }));
        }
        for w in waits {
            let _ = w.join();
        }
    }

    fn handle(&self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut out = stream;
        let Some(req) = read_request(&mut reader)? else {
            return respond(&mut out, 400, "text/plain", b"bad request");
        };
        if !req.header("host").is_some_and(|h| self.hosts.host(h)) {
            return respond(&mut out, 403, "text/plain", b"wrong host");
        }
        if req.header("origin").is_some_and(|o| !self.hosts.origin(o)) {
            return respond(&mut out, 403, "text/plain", b"wrong origin");
        }
        let path = req.path.split(['?', '#']).next().unwrap_or("");
        match (req.method.as_str(), path) {
            ("GET", "/auth/status") => {
                let signed_in = self.caller(&req, false).is_some();
                respond(&mut out, 200, "application/json", json!({ "signed_in": signed_in }).to_string().as_bytes())
            }
            ("POST", "/auth/sign-in") => self.sign_in(&req, &mut out),
            ("POST", "/auth/sign-out") => {
                if let Some(Caller::Device(id)) = self.caller(&req, true) {
                    let _ = devices::remove(&self.home, Some(&id));
                }
                respond_with(&mut out, 200, "application/json", b"{}", &[&self.device_cookie(&req, "", 0)])
            }
            ("GET", p) if p.starts_with("/media/") => {
                if self.caller(&req, false).is_none() {
                    return respond(&mut out, 401, "text/plain", b"not signed in");
                }
                let view = tab_view(query(&req.path, "view"));
                let r = self.engine.media(&view, &p["/media".len()..], req.header("range"));
                send_media(&mut out, &r)
            }
            ("GET", p) => match asset(p) {
                Some((ctype, bytes)) => respond(&mut out, 200, ctype, bytes),
                None => respond(&mut out, 404, "text/plain", b"not found"),
            },
            ("POST", p) if p.starts_with("/api/") => {
                let Some(caller) = self.caller(&req, true) else {
                    return respond(
                        &mut out,
                        401,
                        "application/json",
                        br#"{"error":"not signed in; open the address leeway serve printed"}"#,
                    );
                };
                let cmd = &p["/api/".len()..];
                let view = tab_view(req.header("x-leeway-view"));
                if cmd == "events" {
                    return self.events(&mut out, &view);
                }
                let args: Value = if req.body.is_empty() {
                    Value::Null
                } else {
                    match serde_json::from_slice(&req.body) {
                        Ok(v) => v,
                        Err(e) => {
                            return respond(
                                &mut out,
                                400,
                                "application/json",
                                json!({"error": format!("bad JSON: {e}")}).to_string().as_bytes(),
                            )
                        }
                    }
                };
                let result = match cmd {
                    // The signed-in browsers, with this one marked, which the backend can't know.
                    "web_devices" => {
                        let mut v = json!(devices::list(&self.home));
                        if let (Caller::Device(id), Some(list)) = (&caller, v.as_array_mut()) {
                            for d in list.iter_mut().filter(|d| d["id"] == id.as_str()) {
                                d["current"] = json!(true);
                            }
                        }
                        Ok(v)
                    }
                    "web_sign_out" => {
                        devices::remove(&self.home, args.get("id").and_then(Value::as_str)).map(|_| Value::Null)
                    }
                    "view_closed" => {
                        self.engine.close_view(&view);
                        Ok(Value::Null)
                    }
                    _ => self.engine.call(&view, cmd, args),
                };
                match result {
                    Ok(v) => respond(&mut out, 200, "application/json", v.to_string().as_bytes()),
                    Err(e) => respond(&mut out, 400, "application/json", json!({ "error": e }).to_string().as_bytes()),
                }
            }
            ("POST", _) => respond(&mut out, 404, "text/plain", b"not found"),
            _ => respond(&mut out, 405, "text/plain", b"method not allowed"),
        }
    }

    /// Who sent `req`: the key in its header, or a signed-in browser's cookie. With `calls`, the cookie counts only
    /// beside `X-Leeway-Request` (see the module's notes); a page's image or player sends none, and only reads.
    /// A wrong key in the header counts toward the limiter, and none is checked while it says to wait.
    fn caller(&self, req: &Request, calls: bool) -> Option<Caller> {
        if let Some(t) = req.header("x-leeway-token") {
            let mut lim = self.limiter.lock().unwrap_or_else(|e| e.into_inner());
            if lim.wait().is_some() {
                return None;
            }
            if same(t, &self.token) {
                lim.passed();
                return Some(Caller::Key);
            }
            lim.failed();
            return None;
        }
        if calls && req.header("x-leeway-request").is_none() {
            return None;
        }
        let value = cookie(req.header("cookie"), devices::COOKIE)?;
        devices::check(&self.home, value).map(Caller::Device)
    }

    /// `POST /auth/sign-in`: the key, typed once in this browser, for a cookie that names it.
    fn sign_in(&self, req: &Request, out: &mut TcpStream) -> std::io::Result<()> {
        if req.header("x-leeway-request").is_none() {
            return respond(out, 403, "application/json", br#"{"error":"missing X-Leeway-Request"}"#);
        }
        let key = serde_json::from_slice::<Value>(&req.body)
            .ok()
            .and_then(|v| v["key"].as_str().map(|k| k.trim().to_ascii_lowercase()))
            .unwrap_or_default();
        {
            let mut lim = self.limiter.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(secs) = lim.wait() {
                let msg = format!("Too many wrong keys. Try again in {secs} s.");
                return respond(out, 429, "application/json", json!({ "error": msg }).to_string().as_bytes());
            }
            if !same(&key, &self.token) {
                lim.failed();
                return respond(out, 401, "application/json", br#"{"error":"Wrong key."}"#);
            }
            lim.passed();
        }
        let name = devices::name_from_agent(req.header("user-agent"));
        match devices::add(&self.home, &name) {
            Ok(value) => {
                let set = self.device_cookie(req, &value, devices::COOKIE_MAX_AGE);
                respond_with(out, 200, "application/json", b"{}", &[&set])
            }
            Err(e) => respond(out, 400, "application/json", json!({ "error": e }).to_string().as_bytes()),
        }
    }

    /// The `Set-Cookie` header for a signed-in browser: only for this server, never for scripts or other sites, and
    /// over HTTPS only when the page came over HTTPS (behind `tailscale serve` or a Cloudflare tunnel).
    fn device_cookie(&self, req: &Request, value: &str, max_age: u64) -> String {
        let https = req.header("origin").is_some_and(|o| o.starts_with("https://"))
            || req.header("x-forwarded-proto").is_some_and(|p| p.eq_ignore_ascii_case("https"));
        let secure = if https { "; Secure" } else { "" };
        format!("Set-Cookie: {}={value}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Strict{secure}", devices::COOKIE)
    }

    fn events(&self, out: &mut TcpStream, view: &str) -> std::io::Result<()> {
        let rx = self.hub.subscribe(view);
        out.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n: ready\n\n",
        )?;
        out.flush()?;
        loop {
            match rx.recv_timeout(Duration::from_secs(15)) {
                Ok(line) => out.write_all(format!("data: {line}\n\n").as_bytes())?,
                Err(RecvTimeoutError::Timeout) => out.write_all(b": ping\n\n")?,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            out.flush()?;
        }
    }
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn read_request(r: &mut impl BufRead) -> std::io::Result<Option<Request>> {
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else { return Ok(None) };
    let (method, path) = (method.to_string(), path.to_string());
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || headers.len() > 100 {
            return Ok(None);
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let len =
        headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
    if len > MAX_BODY {
        return Ok(None);
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Ok(Some(Request { method, path, headers, body }))
}

/// An artifact's file: the media server's own headers, and the page may show it in a frame (a PDF).
fn send_media(out: &mut TcpStream, r: &engine::Media) -> std::io::Result<()> {
    let reason = match r.status {
        200 => "OK",
        206 => "Partial Content",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        _ => "Internal Server Error",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", r.status);
    for (k, v) in &r.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if r.header("content-length").is_none() {
        head.push_str(&format!("Content-Length: {}\r\n", r.body.len()));
    }
    head.push_str("Referrer-Policy: no-referrer\r\nX-Frame-Options: SAMEORIGIN\r\nConnection: close\r\n\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(&r.body)?;
    out.flush()
}

fn respond(out: &mut TcpStream, status: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    respond_with(out, status, ctype, body, &[])
}

/// [`respond`] with more header lines (`Name: value`).
fn respond_with(out: &mut TcpStream, status: u16, ctype: &str, body: &[u8], extra: &[&str]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Method Not Allowed",
    };
    let extra: String = extra.iter().map(|h| format!("{h}\r\n")).collect();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n\
         Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'\r\n\
         {extra}Connection: close\r\n\r\n",
        body.len()
    );
    out.write_all(head.as_bytes())?;
    out.write_all(body)?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_cookie() {
        assert_eq!(cookie(Some("a=1; leeway_device=abc.def; b=2"), devices::COOKIE), Some("abc.def"));
        assert_eq!(cookie(Some("leeway_devicex=abc"), devices::COOKIE), None);
        assert_eq!(cookie(None, devices::COOKIE), None);
    }

    #[test]
    fn a_tab_gets_every_event_but_its_own_message() {
        let hub = Hub::default();
        let (a, b) = (hub.subscribe("web-x-a"), hub.subscribe("web-x-b"));
        hub.publish(&json!({"kind": "sent", "text": "hi", "from": "web-x-a"}));
        hub.publish(&json!({"kind": "delta", "text": "yo"}));
        assert!(a.try_recv().unwrap().contains("delta"));
        assert!(b.try_recv().unwrap().contains("sent"));
        assert!(b.try_recv().unwrap().contains("delta"));
        assert!(a.try_recv().is_err());
    }

    #[test]
    fn tabs_and_queries() {
        let me = crate::pool::instance();
        assert_eq!(tab_view(Some("ab12")), format!("web-{me}-ab12"));
        assert_eq!(tab_view(Some("../x")), format!("web-{me}-0"));
        assert_eq!(tab_view(Some(&"a".repeat(33))), format!("web-{me}-0"));
        assert_eq!(tab_view(None), format!("web-{me}-0"));
        assert_eq!(query("/media/file/1/x.png?v=3&view=ab", "view"), Some("ab"));
        assert_eq!(query("/media/s/a?view=cd", "view"), Some("cd"));
        assert_eq!(query("/media/s/a", "view"), None);
    }

    #[test]
    fn wrong_keys_wait_longer_each_time() {
        let mut l = Limiter::default();
        for _ in 0..FREE_TRIES - 1 {
            l.failed();
            assert_eq!(l.wait(), None);
        }
        l.failed();
        assert_eq!(l.wait(), Some(1));
        l.failed();
        l.failed();
        assert!(l.wait().is_some_and(|s| (3..=4).contains(&s)));
        for _ in 0..40 {
            l.failed();
        }
        assert!(l.wait().is_some_and(|s| s <= MAX_WAIT));
        l.passed();
        assert_eq!(l.wait(), None);
    }

    #[test]
    fn tokens_compare_whole() {
        let t = new_token();
        assert_eq!(t.len(), 64);
        assert!(same(&t, &t.clone()));
        assert!(!same(&t, &new_token()));
        assert!(!same("ab", "abc"));
    }

    #[test]
    fn reads_a_request() {
        let raw = b"POST /api/x HTTP/1.1\r\nHost: 127.0.0.1:9\r\nContent-Length: 2\r\n\r\n{}";
        let r = read_request(&mut &raw[..]).unwrap().unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.body.as_slice()), ("POST", "/api/x", &b"{}"[..]));
        assert_eq!(r.header("host"), Some("127.0.0.1:9"));
    }
}
