//! `leeway serve`: the desktop app's window as a web page, served from this computer.
//!
//! The server listens on 127.0.0.1 unless told to listen on a Tailscale or Cloudflare Mesh address as well (see
//! [`access`]), and every API call needs a random token that is printed with the address, so other people on the
//! network, and web pages open in the same browser, cannot drive the agent. It also refuses requests whose `Host` or
//! `Origin` is not this server or a name it was told to answer to, which stops a site from reaching it through DNS
//! rebinding.
//!
//! * `GET /` and the files beside it (`/assets/…`, `/fonts/…`): the window, the same build of apps/desktop/ui the desktop
//!   app shows, embedded in the binary (see build.rs).
//! * `POST /api/<command>`: run a command (see [`Backend::call`]); the body is its arguments as JSON.
//! * `POST /api/events`: the session's events as a stream (`text/event-stream`), one JSON object per `data:` line.
//! * `GET /media/<session>/<artifact>`: an artifact's file, for the window's images and players (see
//!   [`crate::media`]). An image or a player can't send the token in a header, so the page keeps it in a cookie
//!   ([`MEDIA_COOKIE`]) that only this server's `/media/` addresses get.

pub mod access;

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

/// The cookie that carries the token to `/media/` addresses.
pub const MEDIA_COOKIE: &str = "leeway_media";

/// The token from a `Cookie` header, when it holds [`MEDIA_COOKIE`].
fn media_token(cookie: Option<&str>) -> Option<&str> {
    cookie?.split(';').filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == MEDIA_COOKIE).map(|(_, v)| v)
}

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
    listeners: Vec<TcpListener>,
    addrs: Vec<SocketAddr>,
    hosts: Hosts,
    token: String,
    backend: Arc<Backend>,
    hub: Arc<Hub>,
}

impl Server {
    /// Bind `127.0.0.1:port` (0 picks a free port) with a new token and set up a backend whose sessions use
    /// `registry`.
    pub fn bind(port: u16, registry: BaseRegistry, plugins: Vec<PluginInfo>) -> std::io::Result<Server> {
        Server::bind_on(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], port, &[], new_token(), registry, plugins)
    }

    /// Bind each of `ips` on `port` (0 picks a free port, then the same one on every address), answer to the names
    /// in `names` too (see [`Hosts`]) and require `token`.
    pub fn bind_on(
        ips: &[IpAddr],
        port: u16,
        names: &[String],
        token: String,
        registry: BaseRegistry,
        plugins: Vec<PluginInfo>,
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
        let backend = Arc::new(Backend::new(registry, plugins, sink));
        let hosts = Hosts::new(&addrs, names);
        Ok(Server { listeners, addrs, hosts, token, backend, hub })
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
        // Scheduled sessions run while the server runs.
        self.backend.start_scheduler("serve");
        self.backend.start_hosts();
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
            ("GET", p) if p.starts_with("/media/") => {
                if !media_token(req.header("cookie")).is_some_and(|t| same(t, &self.token)) {
                    return respond(&mut out, 401, "text/plain", b"missing or wrong token");
                }
                let r = match p.strip_prefix("/media/file").filter(|r| r.starts_with('/')) {
                    Some(rest) => self.backend.serve_file(rest, req.header("range")),
                    None => self.backend.serve_artifact(&p["/media".len()..], req.header("range")),
                };
                send_media(&mut out, &r)
            }
            ("GET", p) => match asset(p) {
                Some((ctype, bytes)) => respond(&mut out, 200, ctype, bytes),
                None => respond(&mut out, 404, "text/plain", b"not found"),
            },
            ("POST", p) if p.starts_with("/api/") => {
                if !req.header("x-leeway-token").is_some_and(|t| same(t, &self.token)) {
                    return respond(
                        &mut out,
                        401,
                        "application/json",
                        br#"{"error":"missing or wrong token; open the address leeway serve printed"}"#,
                    );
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
                let backend = self.backend.clone();
                let cmd = cmd.to_string();
                match backend.call(&cmd, args) {
                    Ok(v) => respond(&mut out, 200, "application/json", v.to_string().as_bytes()),
                    Err(e) => respond(&mut out, 400, "application/json", json!({ "error": e }).to_string().as_bytes()),
                }
            }
            ("POST", _) => respond(&mut out, 404, "text/plain", b"not found"),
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
fn send_media(out: &mut TcpStream, r: &crate::media::Reply) -> std::io::Result<()> {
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
         Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'\r\n\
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
    fn finds_the_media_cookie() {
        assert_eq!(media_token(Some("a=1; leeway_media=abc; b=2")), Some("abc"));
        assert_eq!(media_token(Some("leeway_mediax=abc")), None);
        assert_eq!(media_token(None), None);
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
