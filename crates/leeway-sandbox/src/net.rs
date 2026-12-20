//! The network when only some sites are allowed ([`crate::NetMode::Allowlist`]).
//!
//! * [`Proxy`]: a small HTTP proxy on this computer, one per command. It takes `CONNECT host:port` (HTTPS) and plain
//!   `GET http://host/...` requests, lets through the hosts on the list, and answers the rest with 403, keeping a
//!   note of each refused host for the `[sandbox]` lines after the command's output. It looks a host up only after
//!   it is allowed, and refuses one that points to this computer or the local network unless the list names that
//!   host exactly. Commands find it through `HTTPS_PROXY` and friends ([`proxy_env`]); the operating system keeps
//!   them from reaching anything else.
//! * On macOS, Seatbelt lets commands connect only to the proxy's port (and Leeway's code-mode port) on 127.0.0.1.
//! * On Linux, the command gets its own network namespace, where nothing outside can be reached. Leeway's own
//!   program starts inside it first, as a relay ([`relay_if_asked`]): it listens on the proxy's (and code mode's)
//!   ports on the namespace's 127.0.0.1 and carries each connection to a unix socket outside, where the proxy (or a
//!   [`Forward`] to code mode) takes it.
//!
//! Programs that don't use the proxy variables (ssh, plain sockets) reach nothing.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The first argument that makes Leeway's program run as the relay inside a command's network namespace.
pub const RELAY_ARG: &str = "__leeway-sandbox-relay";

/// Why the proxy refused a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not in the allowed sites.
    NotAllowed,
    /// It points to this computer or the local network, and the list doesn't name it exactly.
    Local,
}

/// `host` as the proxy compares it: lower case, without a trailing dot or IPv6 brackets.
fn clean_host(host: &str) -> String {
    host.trim().trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase()
}

/// An IPv4 address or range as written in the list (`10.20.0.5`, `10.20.0.0/24`): its first address and mask.
fn ipv4_range(s: &str) -> Option<(u32, u32)> {
    let (a, prefix) = match s.split_once('/') {
        Some((a, p)) => (a, p.parse::<u32>().ok().filter(|p| *p <= 32)?),
        None => (s, 32),
    };
    let ip: std::net::Ipv4Addr = a.trim().parse().ok()?;
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    Some((u32::from(ip) & mask, mask))
}

fn in_range(range: (u32, u32), ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => u32::from(a) & range.1 == range.0,
        IpAddr::V6(a) => a.to_ipv4_mapped().is_some_and(|v4| u32::from(v4) & range.1 == range.0),
    }
}

/// One entry of the list as written, forgiving a scheme, a path or a port: `https://github.com/x` is `github.com`.
/// An IPv4 range keeps its `/prefix`.
fn clean_entry(entry: &str) -> String {
    let e = entry.trim();
    if ipv4_range(e).is_some() {
        return e.to_string();
    }
    let e = e.split_once("://").map(|(_, r)| r).unwrap_or(e);
    let e = e.split('/').next().unwrap_or("");
    let e = match e.rsplit_once(':') {
        Some((h, port)) if !h.contains(':') && port.chars().all(|c| c.is_ascii_digit()) => h,
        _ => e,
    };
    clean_host(e)
}

/// Whether `entry` (as cleaned) covers `host`: `Some(true)` when it names it exactly (an IPv4 range counts as naming
/// the addresses in it), `Some(false)` under a wildcard.
fn covers(e: &str, host: &str) -> Option<bool> {
    if e == host {
        return Some(true);
    }
    if let (Some(range), Ok(ip)) = (ipv4_range(e), host.parse::<IpAddr>()) {
        return in_range(range, ip).then_some(true);
    }
    let base = e.strip_prefix("*.")?;
    (!base.is_empty()
        && host.ends_with(base)
        && host.len() > base.len()
        && host.as_bytes()[host.len() - base.len() - 1] == b'.')
        .then_some(false)
}

/// The list's entries that keep hosts out: written with a leading `!` (`!payments.example.com`, `!*.example.com`,
/// `!10.20.0.0/28`). They win over every other entry.
fn excluded(list: &[String]) -> impl Iterator<Item = String> + '_ {
    list.iter().filter_map(|e| e.trim().strip_prefix('!')).map(clean_entry).filter(|e| !e.is_empty())
}

/// Whether one of the list's `!` entries covers this address.
pub fn excluded_ip(list: &[String], ip: IpAddr) -> bool {
    excluded(list).any(|e| ipv4_range(&e).is_some_and(|r| in_range(r, ip)))
}

/// Whether the list lets `host` through: `None` when it doesn't, `Some(true)` when an entry names it exactly (or an
/// IPv4 range holds it). A `!` entry that covers it keeps it out, whatever else the list says.
pub fn allowed(list: &[String], host: &str) -> Option<bool> {
    let host = clean_host(host);
    if host.is_empty() {
        return None;
    }
    if excluded(list).any(|e| covers(&e, &host).is_some()) {
        return None;
    }
    let mut found = None;
    for e in list.iter().filter(|e| !e.trim().starts_with('!')).map(|e| clean_entry(e)) {
        if let Some(exact) = covers(&e, &host) {
            if exact {
                return Some(true);
            }
            found = Some(false);
        }
    }
    found
}

/// Whether `ip` is on this computer or the local network (or otherwise not a public address).
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_broadcast()
                || a.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || a.to_ipv4_mapped().is_some_and(|v4| is_local(IpAddr::V4(v4)))
        }
    }
}

/// A connection the proxy or the relays read and write: TCP or (on Unix) a unix socket.
trait Conn: Read + Write + Send + 'static {
    fn clone_conn(&self) -> io::Result<Box<dyn Conn>>;
    fn shut(&self, how: Shutdown);
    fn timeout(&self, d: Option<Duration>);
}

impl Conn for TcpStream {
    fn clone_conn(&self) -> io::Result<Box<dyn Conn>> {
        Ok(Box::new(self.try_clone()?))
    }
    fn shut(&self, how: Shutdown) {
        let _ = self.shutdown(how);
    }
    fn timeout(&self, d: Option<Duration>) {
        let _ = self.set_read_timeout(d);
    }
}

#[cfg(unix)]
impl Conn for std::os::unix::net::UnixStream {
    fn clone_conn(&self) -> io::Result<Box<dyn Conn>> {
        Ok(Box::new(self.try_clone()?))
    }
    fn shut(&self, how: Shutdown) {
        let _ = self.shutdown(how);
    }
    fn timeout(&self, d: Option<Duration>) {
        let _ = self.set_read_timeout(d);
    }
}

/// Copy both ways between `a` and `b` until both sides are done.
fn pipe(a: Box<dyn Conn>, b: Box<dyn Conn>) {
    let (Ok(mut a2), Ok(mut b2)) = (a.clone_conn(), b.clone_conn()) else { return };
    let (mut a, mut b) = (a, b);
    let t = std::thread::spawn(move || {
        let _ = io::copy(&mut a2, &mut b2);
        b2.shut(Shutdown::Write);
    });
    let _ = io::copy(&mut b, &mut a);
    a.shut(Shutdown::Write);
    let _ = t.join();
}

#[cfg_attr(not(unix), allow(dead_code))]
/// A path for a unix socket: short enough for the system's limit, and visible inside the sandbox.
fn socket_path(kind: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let name = format!("leeway-{kind}-{}-{}.sock", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let t = std::env::temp_dir();
    if t.join(&name).as_os_str().len() < 100 {
        t.join(name)
    } else {
        PathBuf::from("/tmp").join(name)
    }
}

/// Where a listener takes connections: 127.0.0.1 or a unix socket.
enum Listen {
    Tcp(TcpListener),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener, PathBuf),
}

impl Listen {
    fn accept(&self) -> io::Result<Box<dyn Conn>> {
        match self {
            Listen::Tcp(l) => Ok(Box::new(l.accept()?.0)),
            #[cfg(unix)]
            Listen::Unix(l, _) => Ok(Box::new(l.accept()?.0)),
        }
    }
}

/// Listeners that hand each connection to `handle` on its own thread, until dropped.
struct Server {
    stop: Arc<AtomicBool>,
    wake: Vec<Wake>,
}

enum Wake {
    Tcp(SocketAddr),
    #[cfg(unix)]
    Unix(PathBuf),
}

impl Server {
    fn start(listeners: Vec<Listen>, handle: Arc<dyn Fn(Box<dyn Conn>) + Send + Sync>) -> Server {
        let stop = Arc::new(AtomicBool::new(false));
        let mut wake = Vec::new();
        for l in listeners {
            match &l {
                Listen::Tcp(t) => {
                    if let Ok(a) = t.local_addr() {
                        wake.push(Wake::Tcp(a));
                    }
                }
                #[cfg(unix)]
                Listen::Unix(_, p) => wake.push(Wake::Unix(p.clone())),
            }
            let (stop, handle) = (stop.clone(), handle.clone());
            std::thread::spawn(move || loop {
                let c = l.accept();
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(c) = c {
                    let handle = handle.clone();
                    std::thread::spawn(move || handle(c));
                }
            });
        }
        Server { stop, wake }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for w in &self.wake {
            match w {
                Wake::Tcp(a) => {
                    let _ = TcpStream::connect_timeout(a, Duration::from_millis(200));
                }
                #[cfg(unix)]
                Wake::Unix(p) => {
                    let _ = std::os::unix::net::UnixStream::connect(p);
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}

struct State {
    allow: Vec<String>,
    refused: Mutex<Vec<(String, Refused)>>,
}

impl State {
    fn refuse(&self, host: &str, why: Refused) {
        let mut r = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        if !r.iter().any(|(h, _)| h == host) && r.len() < 50 {
            r.push((host.to_string(), why));
        }
    }
}

/// The proxy for one command's allowed sites.
pub struct Proxy {
    /// Its port on 127.0.0.1.
    pub port: u16,
    /// Its unix socket, where the Linux relay reaches it.
    pub socket: Option<PathBuf>,
    state: Arc<State>,
    _server: Server,
}

impl Proxy {
    /// Start a proxy that lets through the hosts in `allow`; `unix` adds a unix socket for the Linux relay.
    pub fn start(allow: Vec<String>, unix: bool) -> io::Result<Proxy> {
        let tcp = TcpListener::bind("127.0.0.1:0")?;
        let port = tcp.local_addr()?.port();
        let mut listeners = vec![Listen::Tcp(tcp)];
        let mut socket = None;
        #[cfg(unix)]
        if unix {
            let p = socket_path("net");
            let _ = std::fs::remove_file(&p);
            listeners.push(Listen::Unix(std::os::unix::net::UnixListener::bind(&p)?, p.clone()));
            socket = Some(p);
        }
        #[cfg(not(unix))]
        let _ = unix;
        let state = Arc::new(State { allow, refused: Mutex::new(Vec::new()) });
        let s = state.clone();
        let server = Server::start(listeners, Arc::new(move |c| handle(&s, c)));
        Ok(Proxy { port, socket, state, _server: server })
    }

    /// The hosts it refused so far, and why.
    pub fn refused(&self) -> Vec<(String, Refused)> {
        self.state.refused.lock().map(|r| r.clone()).unwrap_or_default()
    }
}

/// The variables that send a command's HTTP and HTTPS through the proxy on `port`.
pub fn proxy_env(port: u16) -> Vec<(String, String)> {
    let url = format!("http://127.0.0.1:{port}");
    let mut v = Vec::new();
    for k in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
        v.push((k.to_string(), url.clone()));
    }
    for k in ["NO_PROXY", "no_proxy"] {
        v.push((k.to_string(), "localhost,127.0.0.1,::1".to_string()));
    }
    v
}

/// Read a request's head (up to the blank line); returns it and whatever came after it.
fn read_head(c: &mut dyn Conn) -> io::Result<(String, Vec<u8>)> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Ok((String::from_utf8_lossy(&buf).into_owned(), rest));
        }
        if buf.len() > 64 * 1024 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "request head too long"));
        }
        let n = c.read(&mut chunk)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn answer(c: &mut dyn Conn, status: &str, text: &str) {
    let _ = write!(
        c,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = c.flush();
}

/// Split `host:port` (with brackets around an IPv6 address), using `default` when there is no port.
fn host_port(s: &str, default: u16) -> Option<(String, u16)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if after.is_empty() => default,
            None => return None,
        };
        return Some((h.to_string(), port));
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h.to_string(), p.parse().ok()?)),
        _ => Some((s.to_string(), default)),
    }
}

/// Connect to an allowed host, keeping away from local addresses unless the list names the host exactly, and from
/// addresses in the list's `!` ranges always.
fn connect(list: &[String], host: &str, port: u16, exact: bool) -> Result<TcpStream, (Refused, String)> {
    let addrs: Vec<SocketAddr> = match clean_host(host).parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => (host, port).to_socket_addrs().map_err(|e| (Refused::NotAllowed, e.to_string()))?.collect(),
    };
    let addrs: Vec<SocketAddr> = addrs.into_iter().filter(|a| !excluded_ip(list, a.ip())).collect();
    if addrs.is_empty() {
        return Err((Refused::NotAllowed, String::new()));
    }
    let usable: Vec<SocketAddr> = addrs.iter().copied().filter(|a| exact || !is_local(a.ip())).collect();
    if usable.is_empty() {
        return Err((Refused::Local, String::new()));
    }
    let mut last = String::from("no address");
    for a in usable {
        match TcpStream::connect_timeout(&a, Duration::from_secs(15)) {
            Ok(s) => return Ok(s),
            Err(e) => last = e.to_string(),
        }
    }
    Err((Refused::NotAllowed, last))
}

fn handle(state: &State, mut c: Box<dyn Conn>) {
    c.timeout(Some(Duration::from_secs(30)));
    let Ok((head, rest)) = read_head(c.as_mut()) else { return };
    c.timeout(None);
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let (method, target, version) =
        (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or("HTTP/1.1"));
    let connect_method = method.eq_ignore_ascii_case("CONNECT");
    let (host, port, path) = if connect_method {
        match host_port(target, 443) {
            Some((h, p)) => (h, p, String::new()),
            None => {
                return answer(c.as_mut(), "400 Bad Request", "Leeway's sandbox proxy couldn't read that address.\n")
            }
        }
    } else if let Some(after) = target.strip_prefix("http://").or_else(|| target.strip_prefix("HTTP://")) {
        let (authority, path) = match after.find('/') {
            Some(i) => (&after[..i], after[i..].to_string()),
            None => (after, "/".to_string()),
        };
        let authority = authority.rsplit_once('@').map(|(_, a)| a).unwrap_or(authority);
        match host_port(authority, 80) {
            Some((h, p)) => (h, p, path),
            None => {
                return answer(c.as_mut(), "400 Bad Request", "Leeway's sandbox proxy couldn't read that address.\n")
            }
        }
    } else {
        return answer(
            c.as_mut(),
            "400 Bad Request",
            "Leeway's sandbox proxy takes CONNECT and http:// requests only.\n",
        );
    };
    let host = clean_host(&host);
    let Some(exact) = allowed(&state.allow, &host) else {
        state.refuse(&host, Refused::NotAllowed);
        return answer(
            c.as_mut(),
            "403 Forbidden",
            &format!("Leeway's sandbox blocked {host}: it isn't in the allowed sites.\n"),
        );
    };
    let up = match connect(&state.allow, &host, port, exact) {
        Ok(s) => s,
        Err((Refused::NotAllowed, e)) if e.is_empty() => {
            state.refuse(&host, Refused::NotAllowed);
            return answer(
                c.as_mut(),
                "403 Forbidden",
                &format!("Leeway's sandbox blocked {host}: its address is in a range the allowed sites keep out.\n"),
            );
        }
        Err((Refused::Local, _)) => {
            state.refuse(&host, Refused::Local);
            return answer(
                c.as_mut(),
                "403 Forbidden",
                &format!("Leeway's sandbox blocked {host}: it points to this computer or the local network.\n"),
            );
        }
        Err((_, e)) => return answer(c.as_mut(), "502 Bad Gateway", &format!("Couldn't reach {host}: {e}\n")),
    };
    let mut up: Box<dyn Conn> = Box::new(up);
    if connect_method {
        if c.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").is_err() {
            return;
        }
    } else {
        let mut out = format!("{method} {path} {version}\r\n");
        for l in lines.filter(|l| !l.is_empty()) {
            let name = l.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
            if name.starts_with("proxy-") {
                continue;
            }
            out.push_str(l);
            out.push_str("\r\n");
        }
        out.push_str("\r\n");
        if up.write_all(out.as_bytes()).is_err() {
            return;
        }
    }
    if !rest.is_empty() && up.write_all(&rest).is_err() {
        return;
    }
    pipe(c, up);
}

/// Carries connections from a unix socket to a port on this computer's 127.0.0.1 (Leeway's code-mode endpoint),
/// for the Linux relay.
pub struct Forward {
    pub socket: PathBuf,
    _server: Server,
}

impl Forward {
    #[cfg(unix)]
    pub fn start(port: u16) -> io::Result<Forward> {
        let p = socket_path("fwd");
        let _ = std::fs::remove_file(&p);
        let l = std::os::unix::net::UnixListener::bind(&p)?;
        let server = Server::start(
            vec![Listen::Unix(l, p.clone())],
            Arc::new(move |c| {
                if let Ok(up) = TcpStream::connect(("127.0.0.1", port)) {
                    pipe(c, Box::new(up));
                }
            }),
        );
        Ok(Forward { socket: p, _server: server })
    }

    #[cfg(not(unix))]
    pub fn start(_port: u16) -> io::Result<Forward> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// What runs beside one command for its network: the proxy and the forwards to code mode.
pub struct Net {
    pub proxy: Option<Proxy>,
    pub forwards: Vec<Forward>,
}

/// The program to run as the relay inside a command's sandbox: `$LEEWAY_SANDBOX_HELPER`, else Leeway's own.
pub fn helper() -> Option<PathBuf> {
    std::env::var_os("LEEWAY_SANDBOX_HELPER").map(PathBuf::from).or_else(|| std::env::current_exe().ok())
}

/// The relay's arguments, between the helper program and the command: [`RELAY_ARG`], `PORT=SOCKET` for each
/// connection to carry, and `--`.
pub fn relay_args(relay: &[(u16, PathBuf)]) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec![RELAY_ARG.into()];
    for (port, socket) in relay {
        let mut s = OsString::from(format!("{port}="));
        s.push(socket.as_os_str());
        a.push(s);
    }
    a.push("--".into());
    a
}

/// Call first thing in `main`: when Leeway's program was started as a sandbox relay, run it and exit.
pub fn relay_if_asked() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.get(1).is_some_and(|a| a == RELAY_ARG) {
        std::process::exit(relay(&args[2..]));
    }
}

/// The relay: listen on each port on 127.0.0.1 (inside the command's network namespace), carry each connection
/// to its unix socket, run the command and exit as it does.
fn relay(args: &[OsString]) -> i32 {
    let Some(split) = args.iter().position(|a| a == "--") else {
        eprintln!("[sandbox] relay: missing --");
        return 125;
    };
    let (routes, command) = (&args[..split], &args[split + 1..]);
    let Some((program, rest)) = command.split_first() else {
        eprintln!("[sandbox] relay: no command");
        return 125;
    };
    #[cfg(unix)]
    {
        let mut servers = Vec::new();
        for r in routes {
            let r = r.to_string_lossy();
            let Some((port, socket)) = r.split_once('=') else { continue };
            let Ok(port) = port.parse::<u16>() else { continue };
            let socket = PathBuf::from(socket);
            let l = match TcpListener::bind(("127.0.0.1", port)) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("[sandbox] relay: can't listen on 127.0.0.1:{port}: {e}");
                    return 125;
                }
            };
            servers.push(Server::start(
                vec![Listen::Tcp(l)],
                Arc::new(move |c| {
                    if let Ok(up) = std::os::unix::net::UnixStream::connect(&socket) {
                        pipe(c, Box::new(up));
                    }
                }),
            ));
        }
        let status = std::process::Command::new(program).args(rest).status();
        // Leave the listeners to the process's exit: waking them would need the network namespace's loopback.
        std::mem::forget(servers);
        match status {
            Ok(s) => {
                use std::os::unix::process::ExitStatusExt;
                s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(1))
            }
            Err(e) => {
                eprintln!("[sandbox] can't run {}: {e}", std::path::Path::new(program).display());
                127
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (routes, program, rest);
        125
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn hosts_match_exactly_or_under_a_wildcard() {
        let l = list(&[
            "github.com",
            "*.githubusercontent.com",
            "https://pypi.org/simple",
            "crates.io:443",
            " Example.COM. ",
        ]);
        assert_eq!(allowed(&l, "github.com"), Some(true));
        assert_eq!(allowed(&l, "GitHub.com."), Some(true));
        assert_eq!(allowed(&l, "api.github.com"), None);
        assert_eq!(allowed(&l, "raw.githubusercontent.com"), Some(false));
        assert_eq!(allowed(&l, "githubusercontent.com"), None);
        assert_eq!(allowed(&l, "evilgithubusercontent.com"), None);
        assert_eq!(allowed(&l, "pypi.org"), Some(true));
        assert_eq!(allowed(&l, "crates.io"), Some(true));
        assert_eq!(allowed(&l, "example.com"), Some(true));
        assert_eq!(allowed(&l, ""), None);
    }

    #[test]
    fn ranges_and_exclusions() {
        let l = list(&[
            "10.20.0.0/24",
            "app.example.com",
            "*.example.com",
            "!pay.example.com",
            "!10.20.0.128/25",
            "203.0.113.7",
        ]);
        assert_eq!(allowed(&l, "10.20.0.5"), Some(true));
        assert_eq!(allowed(&l, "10.20.0.200"), None);
        assert_eq!(allowed(&l, "10.20.1.5"), None);
        assert_eq!(allowed(&l, "203.0.113.7"), Some(true));
        assert_eq!(allowed(&l, "203.0.113.8"), None);
        assert_eq!(allowed(&l, "app.example.com"), Some(true));
        assert_eq!(allowed(&l, "api.example.com"), Some(false));
        assert_eq!(allowed(&l, "pay.example.com"), None);
        assert!(excluded_ip(&l, "10.20.0.130".parse().unwrap()));
        assert!(!excluded_ip(&l, "10.20.0.5".parse().unwrap()));
        let l = list(&["*.example.com", "!*.pay.example.com"]);
        assert_eq!(allowed(&l, "a.example.com"), Some(false));
        assert_eq!(allowed(&l, "x.pay.example.com"), None);
        // A `!` entry alone lets nothing through.
        assert_eq!(allowed(&list(&["!x.com"]), "y.com"), None);
    }

    #[test]
    fn local_addresses_are_told_apart() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "0.0.0.0",
        ] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["140.82.112.3", "8.8.8.8", "2606:4700::1111"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn addresses_split_into_host_and_port() {
        assert_eq!(host_port("github.com:443", 80), Some(("github.com".into(), 443)));
        assert_eq!(host_port("github.com", 80), Some(("github.com".into(), 80)));
        assert_eq!(host_port("[::1]:8080", 80), Some(("::1".into(), 8080)));
        assert_eq!(host_port("[::1]", 80), Some(("::1".into(), 80)));
        assert_eq!(host_port("x:y", 80), None);
    }

    fn ask(port: u16, request: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn the_proxy_lets_through_listed_hosts_and_refuses_the_rest() {
        // A web server on this computer stands in for a site; the list names it exactly, so it may be reached.
        let site = TcpListener::bind("127.0.0.1:0").unwrap();
        let site_port = site.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in site.incoming().flatten() {
                let mut c = c;
                let mut c2 = c.try_clone().unwrap();
                let (head, _) = read_head(&mut c2).unwrap();
                let first = head.lines().next().unwrap_or("").to_string();
                let body = format!("you asked: {first}");
                let _ =
                    write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let p = Proxy::start(list(&["127.0.0.1", "*.example.invalid"]), false).unwrap();
        let ok = ask(p.port, &format!("GET http://127.0.0.1:{site_port}/hello?x=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nProxy-Connection: keep-alive\r\n\r\n"));
        assert!(ok.contains("you asked: GET /hello?x=1 HTTP/1.1"), "{ok}");
        let tunnel = {
            let mut s = TcpStream::connect(("127.0.0.1", p.port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            write!(s, "CONNECT 127.0.0.1:{site_port} HTTP/1.1\r\nHost: 127.0.0.1:{site_port}\r\n\r\n").unwrap();
            let mut first = [0u8; 39];
            s.read_exact(&mut first).unwrap();
            assert_eq!(&first, b"HTTP/1.1 200 Connection Established\r\n\r\n");
            write!(s, "GET /through HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        };
        assert!(tunnel.contains("you asked: GET /through"), "{tunnel}");
        let no = ask(p.port, "CONNECT evil.test:443 HTTP/1.1\r\nHost: evil.test:443\r\n\r\n");
        assert!(no.starts_with("HTTP/1.1 403") && no.contains("evil.test"), "{no}");
        // Only an exact entry reaches this computer or the local network; a wildcard one doesn't.
        assert!(matches!(connect(&[], "127.0.0.1", site_port, false), Err((Refused::Local, _))));
        assert!(connect(&[], "127.0.0.1", site_port, true).is_ok());
        assert!(
            matches!(connect(&list(&["!127.0.0.0/8"]), "127.0.0.1", site_port, true), Err((Refused::NotAllowed, e)) if e.is_empty())
        );
        assert_eq!(p.refused(), vec![("evil.test".to_string(), Refused::NotAllowed)]);
        let bad = ask(p.port, "GET /relative HTTP/1.1\r\n\r\n");
        assert!(bad.starts_with("HTTP/1.1 400"), "{bad}");
    }

    #[test]
    fn relay_arguments_name_each_port_and_socket() {
        let a = relay_args(&[(8080, PathBuf::from("/tmp/a.sock")), (9, PathBuf::from("/tmp/b.sock"))]);
        let a: Vec<String> = a.iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert_eq!(a, vec![RELAY_ARG, "8080=/tmp/a.sock", "9=/tmp/b.sock", "--"]);
    }
}
