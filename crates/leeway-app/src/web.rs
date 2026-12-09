//! `leeway serve`: the desktop app's window as a web page, served from this computer.
//!
//! The server listens on 127.0.0.1 only and every API call needs a random token that is printed with the address,
//! so other people on the network, and web pages open in the same browser, cannot drive the agent. It also refuses
//! requests whose `Host` or `Origin` is not this server, which stops a site from reaching it through DNS rebinding.
//!
//! * `GET /`, `/app.js`, `/projects.js`, `/activity.js`, `/workbenches.js`, `/plugins.js`, `/replies.js`, `/style.css`: the window,
//!   the same files the desktop app shows.
//! * `POST /api/<command>`: run a command (see [`Backend::call`]); the body is its arguments as JSON.
//! * `POST /api/events`: the session's events as a stream (`text/event-stream`), one JSON object per `data:` line.

use crate::backend::{Backend, BaseRegistry, PluginInfo, Sink};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const INDEX: &str = include_str!("../../../apps/desktop/ui/index.html");
const APP_JS: &str = include_str!("../../../apps/desktop/ui/app.js");
const STYLE: &str = include_str!("../../../apps/desktop/ui/style.css");
const PROJECTS_JS: &str = include_str!("../../../apps/desktop/ui/projects.js");
const ACTIVITY_JS: &str = include_str!("../../../apps/desktop/ui/activity.js");
const WORKBENCHES_JS: &str = include_str!("../../../apps/desktop/ui/workbenches.js");
const PLUGINS_JS: &str = include_str!("../../../apps/desktop/ui/plugins.js");
const REPLIES_JS: &str = include_str!("../../../apps/desktop/ui/replies.js");

/// The fonts the window offers, served from the binary like the page itself.
macro_rules! fonts {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../../../apps/desktop/ui/fonts/", $name)) as &[u8])),*]
    };
}
const FONTS: &[(&str, &[u8])] = fonts![
    "inter-latin-wght-normal.woff2",
    "inter-latin-wght-italic.woff2",
    "ibm-plex-sans-latin-wght-normal.woff2",
    "ibm-plex-sans-latin-wght-italic.woff2",
    "source-serif-4-latin-wght-normal.woff2",
    "source-serif-4-latin-wght-italic.woff2",
    "jetbrains-mono-latin-wght-normal.woff2",
    "ibm-plex-mono-latin-400-normal.woff2",
    "ibm-plex-mono-latin-600-normal.woff2",
];

/// The largest request body accepted.
const MAX_BODY: usize = 4 << 20;

/// Fans the backend's events out to every open event stream.
#[derive(Default)]
pub struct Hub {
    subs: Mutex<Vec<Sender<String>>>,
}

impl Hub {
    pub fn publish(&self, v: &Value) {
        let line = v.to_string();
        self.subs.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| s.send(line.clone()).is_ok());
    }

    fn subscribe(&self) -> Receiver<String> {
        let (tx, rx) = mpsc::channel();
        self.subs.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
        rx
    }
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
    listener: TcpListener,
    addr: SocketAddr,
    token: String,
    backend: Arc<Backend>,
    hub: Arc<Hub>,
}

impl Server {
    /// Bind `127.0.0.1:port` (0 picks a free port) and set up a backend whose sessions use `registry`.
    pub fn bind(port: u16, registry: BaseRegistry, plugins: Vec<PluginInfo>) -> std::io::Result<Server> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let addr = listener.local_addr()?;
        let hub = Arc::new(Hub::default());
        let h = hub.clone();
        let sink: Sink = Arc::new(move |v: Value| h.publish(&v));
        let backend = Arc::new(Backend::new(registry, plugins, sink));
        Ok(Server { listener, addr, token: new_token(), backend, hub })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// The address to open: the page, with the token after `#` so it never reaches a server log or a `Referer`.
    pub fn url(&self) -> String {
        format!("http://{}/#token={}", self.addr, self.token)
    }

    /// Serve until the process ends.
    pub fn run(self) {
        let shared = Arc::new(self);
        for conn in shared.listener.incoming() {
            let Ok(stream) = conn else { continue };
            let s = shared.clone();
            let _ = std::thread::Builder::new().name("leeway-http".into()).spawn(move || {
                let _ = s.handle(stream);
            });
        }
    }

    fn allowed_hosts(&self) -> [String; 2] {
        [format!("127.0.0.1:{}", self.addr.port()), format!("localhost:{}", self.addr.port())]
    }

    fn handle(&self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut out = stream;
        let Some(req) = read_request(&mut reader)? else {
            return respond(&mut out, 400, "text/plain", b"bad request");
        };
        let hosts = self.allowed_hosts();
        if !req.header("host").is_some_and(|h| hosts.iter().any(|a| a == h)) {
            return respond(&mut out, 403, "text/plain", b"wrong host");
        }
        if let Some(o) = req.header("origin") {
            if !hosts.iter().any(|a| o == format!("http://{a}")) {
                return respond(&mut out, 403, "text/plain", b"wrong origin");
            }
        }
        let path = req.path.split(['?', '#']).next().unwrap_or("");
        match (req.method.as_str(), path) {
            ("GET", "/") | ("GET", "/index.html") => respond(&mut out, 200, "text/html; charset=utf-8", INDEX.as_bytes()),
            ("GET", "/app.js") => respond(&mut out, 200, "text/javascript; charset=utf-8", APP_JS.as_bytes()),
            ("GET", "/projects.js") => respond(&mut out, 200, "text/javascript; charset=utf-8", PROJECTS_JS.as_bytes()),
            ("GET", "/activity.js") => respond(&mut out, 200, "text/javascript; charset=utf-8", ACTIVITY_JS.as_bytes()),
            ("GET", "/workbenches.js") => respond(&mut out, 200, "text/javascript; charset=utf-8", WORKBENCHES_JS.as_bytes()),
            ("GET", "/plugins.js") => respond(&mut out, 200, "text/javascript; charset=utf-8", PLUGINS_JS.as_bytes()),
            ("GET", "/replies.js") => respond(&mut out, 200, "text/javascript; charset=utf-8", REPLIES_JS.as_bytes()),
            ("GET", "/style.css") => respond(&mut out, 200, "text/css; charset=utf-8", STYLE.as_bytes()),
            ("GET", p) if p.starts_with("/fonts/") => match FONTS.iter().find(|(n, _)| p["/fonts/".len()..] == **n) {
                Some((_, bytes)) => respond(&mut out, 200, "font/woff2", bytes),
                None => respond(&mut out, 404, "text/plain", b"not found"),
            },
            ("POST", p) if p.starts_with("/api/") => {
                if !req.header("x-leeway-token").is_some_and(|t| same(t, &self.token)) {
                    return respond(&mut out, 401, "application/json", br#"{"error":"missing or wrong token; open the address leeway serve printed"}"#);
                }
                let cmd = &p["/api/".len()..];
                if cmd == "events" {
                    return self.events(&mut out);
                }
                let args: Value = if req.body.is_empty() {
                    Value::Null
                } else {
                    match serde_json::from_slice(&req.body) {
                        Ok(v) => v,
                        Err(e) => return respond(&mut out, 400, "application/json", json!({"error": format!("bad JSON: {e}")}).to_string().as_bytes()),
                    }
                };
                let backend = self.backend.clone();
                let cmd = cmd.to_string();
                match backend.call(&cmd, args) {
                    Ok(v) => respond(&mut out, 200, "application/json", v.to_string().as_bytes()),
                    Err(e) => respond(&mut out, 400, "application/json", json!({ "error": e }).to_string().as_bytes()),
                }
            }
            ("GET", _) | ("POST", _) => respond(&mut out, 404, "text/plain", b"not found"),
            _ => respond(&mut out, 405, "text/plain", b"method not allowed"),
        }
    }

    fn events(&self, out: &mut TcpStream) -> std::io::Result<()> {
        let rx = self.hub.subscribe();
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
    let len = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
    if len > MAX_BODY {
        return Ok(None);
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Ok(Some(Request { method, path, headers, body }))
}

fn respond(out: &mut TcpStream, status: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Method Not Allowed",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n\
         Content-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'\r\n\
         Connection: close\r\n\r\n",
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
