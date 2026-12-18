//! Browsing in the person's own Chrome, through Leeway's Chrome extension.
//!
//! Three parts meet here:
//!
//! - **The extension** (`extension/` beside this crate): written into `~/.leeway/chrome-extension/`, loaded into
//!   Chrome by the person. It answers the browser-wide CDP commands Leeway sends (open a tab, close one) itself, and
//!   passes each tab's commands to the tab through `chrome.debugger`, so Leeway works in that Chrome as in its own.
//! - **The native messaging host**: the Leeway program itself, which Chrome starts when the extension connects, with
//!   the extension's origin as an argument ([`host_if_asked`]). It speaks Chrome's native messaging on stdin and
//!   stdout (a 4-byte length, then JSON), and listens on a loopback port for Leeway, the port and a token written in
//!   `~/.leeway/run/chrome-extension.json` (readable by the person only). Each Leeway that connects (the desktop
//!   app, a `leeway` in a terminal) is a client of its own: its messages carry its number to the extension and back.
//! - **The client** ([`connect`]): a [`Conn`] over that port, one JSON message a line, which the browser uses as it
//!   uses the Chrome it starts.
//!
//! [`install`] writes the extension's files and registers the host with Chrome, Chromium, Edge and Brave.

use crate::cdp::{self, Conn, Event};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The native messaging host's name, as Chrome knows it.
pub const HOST_NAME: &str = "dev.leeway.chrome";
/// The extension's id, fixed by the public key in its manifest.
pub const EXTENSION_ID: &str = "olhojceihdidiejhlkngmfmnbealadnh";
/// The browser key the person's own Chrome goes by, in place of a profile.
pub const KEY: &str = "_yours";
/// Chrome takes messages of at most 1 MB from a host.
pub const MAX_TO_EXTENSION: usize = 1024 * 1024;

/// What the browser says when the person's Chrome isn't there to use.
pub const NOT_CONNECTED: &str =
    "Leeway's extension isn't connected. Open Chrome with the Leeway extension turned on (Settings > Browser > Chrome > Your Chrome shows how), or pick another Chrome there.";

/// The extension's files, as they're written into its folder.
pub const FILES: &[(&str, &[u8])] = &[
    ("manifest.json", include_bytes!("../extension/manifest.json")),
    ("background.js", include_bytes!("../extension/background.js")),
    ("icon-32.png", include_bytes!("../extension/icon-32.png")),
    ("icon-128.png", include_bytes!("../extension/icon-128.png")),
];

/// Whether the browser runs in the person's own Chrome: picked in Settings > Browser, with the browser on and no
/// `LEEWAY_CHROME` naming another.
pub fn in_use() -> bool {
    if std::env::var_os("LEEWAY_CHROME").is_some_and(|p| !p.is_empty()) {
        return false;
    }
    let s = crate::sites::current();
    s.enabled && s.chrome == Some(crate::sites::ChromeChoice::Extension)
}

/// The folder the extension is written to, for Chrome's Load unpacked.
pub fn folder(home: &Path) -> PathBuf {
    home.join("chrome-extension")
}

fn endpoint_file(home: &Path) -> PathBuf {
    home.join("run").join("chrome-extension.json")
}

// ---- install ------------------------------------------------------------------------------------------------------

/// The native messaging host's manifest, naming `exe` (the Leeway program) and only Leeway's extension.
pub fn host_manifest(exe: &Path) -> Value {
    json!({
        "name": HOST_NAME,
        "description": "Leeway",
        "path": exe.display().to_string(),
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{EXTENSION_ID}/")],
    })
}

/// The browsers the host is registered with, each as its folder under the person's config (macOS and Linux) or its
/// key under `HKEY_CURRENT_USER\Software` (Windows). Chrome's own comes first and is always registered.
pub fn browser_dirs() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &[
            "Library/Application Support/Google/Chrome",
            "Library/Application Support/Google/Chrome Beta",
            "Library/Application Support/Google/Chrome Canary",
            "Library/Application Support/Chromium",
            "Library/Application Support/Microsoft Edge",
            "Library/Application Support/BraveSoftware/Brave-Browser",
        ]
    } else if cfg!(windows) {
        &[r"Google\Chrome", r"Chromium", r"Microsoft\Edge", r"BraveSoftware\Brave-Browser"]
    } else {
        &[".config/google-chrome", ".config/google-chrome-beta", ".config/google-chrome-unstable", ".config/chromium", ".config/microsoft-edge", ".config/BraveSoftware/Brave-Browser"]
    }
}

/// Write the extension into `home` and register the host, run as `exe`, with the browsers under `user_home`.
/// Returns the extension's folder. Run again after Leeway moves or updates: it writes everything afresh.
pub fn install(home: &Path, user_home: &Path, exe: &Path) -> io::Result<PathBuf> {
    let dir = folder(home);
    std::fs::create_dir_all(&dir)?;
    for (name, bytes) in FILES {
        std::fs::write(dir.join(name), bytes)?;
    }
    let manifest = serde_json::to_string_pretty(&host_manifest(exe)).unwrap_or_default();
    if cfg!(windows) {
        let file = dir.join("host").join(format!("{HOST_NAME}.json"));
        std::fs::create_dir_all(file.parent().unwrap_or(&dir))?;
        std::fs::write(&file, &manifest)?;
        for b in browser_dirs() {
            let key = format!(r"HKCU\Software\{b}\NativeMessagingHosts\{HOST_NAME}");
            let ok = std::process::Command::new("reg").args(["add", &key, "/ve", "/t", "REG_SZ", "/d", &file.display().to_string(), "/f"]).output().is_ok_and(|o| o.status.success());
            if !ok && b == &browser_dirs()[0] {
                return Err(io::Error::other(format!("couldn't register Leeway with Chrome ({key})")));
            }
        }
    } else {
        for (i, b) in browser_dirs().iter().enumerate() {
            let browser = user_home.join(b);
            // Chrome's own always; the others only where they're installed.
            if i > 0 && !browser.is_dir() {
                continue;
            }
            let hosts = browser.join("NativeMessagingHosts");
            std::fs::create_dir_all(&hosts)?;
            std::fs::write(hosts.join(format!("{HOST_NAME}.json")), &manifest)?;
        }
    }
    Ok(dir)
}

/// The person's home folder, where the browsers keep their settings.
pub fn user_home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Install for this program, into Leeway's home: what Settings and `leeway browser extension` run.
pub fn install_here() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    install(&leeway_core::config::home(), &user_home(), &exe)
}

/// Install for this program unless the extension's files and Chrome's registration are already as this program
/// would write them (Leeway was updated or moved since: they're written again).
pub fn ensure_installed() -> io::Result<PathBuf> {
    let home = leeway_core::config::home();
    let exe = std::env::current_exe()?;
    let dir = folder(&home);
    let files_current = FILES.iter().all(|(name, bytes)| std::fs::read(dir.join(name)).is_ok_and(|b| &b == bytes));
    let registered = if cfg!(windows) {
        dir.join("host").join(format!("{HOST_NAME}.json"))
    } else {
        user_home().join(browser_dirs()[0]).join("NativeMessagingHosts").join(format!("{HOST_NAME}.json"))
    };
    let host_current = std::fs::read_to_string(registered).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| v == host_manifest(&exe));
    if files_current && host_current {
        return Ok(dir);
    }
    install(&home, &user_home(), &exe)
}

/// Where the extension stands, for Settings and the CLI: its folder, whether a Chrome has it connected, and that
/// Chrome's version.
pub fn status(home: &Path) -> Value {
    let hello = ping(home).ok();
    json!({
        "folder": folder(home).display().to_string(),
        "installed": folder(home).join("manifest.json").is_file(),
        "connected": hello.is_some(),
        "browser": hello.as_ref().and_then(|h| h["browser"].as_str().map(str::to_string)),
        "id": EXTENSION_ID,
    })
}

// ---- the host ------------------------------------------------------------------------------------------------------

/// Read one native message: a 4-byte length in the computer's byte order, then that much JSON. `Ok(None)` at the
/// end of the stream.
pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Value>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_ne_bytes(len) as usize;
    if n > 64 * 1024 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too long"));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    serde_json::from_slice(&buf).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Write one native message.
pub fn write_frame(w: &mut impl Write, v: &Value) -> io::Result<()> {
    let text = v.to_string();
    w.write_all(&(text.len() as u32).to_ne_bytes())?;
    w.write_all(text.as_bytes())?;
    w.flush()
}

/// When Chrome started this program as the extension's host (it passes the extension's origin), be the host until
/// Chrome closes the connection, then exit.
pub fn host_if_asked() {
    if !std::env::args().skip(1).any(|a| a.starts_with("chrome-extension://")) {
        return;
    }
    let code = match run_host(&leeway_core::config::home(), io::stdin(), io::stdout()) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("leeway: {e}");
            1
        }
    };
    std::process::exit(code);
}

struct Hub {
    out: Mutex<Box<dyn Write + Send>>,
    clients: Mutex<HashMap<u64, TcpStream>>,
    next: AtomicU64,
    hello: Mutex<Value>,
    token: String,
}

impl Hub {
    fn to_extension(&self, v: &Value) -> io::Result<()> {
        let mut out = self.out.lock().map_err(|_| io::Error::other("host stopped"))?;
        write_frame(&mut *out, v)
    }
}

/// Be the host: carry messages between the extension (on `input` and `output`) and every Leeway that connects on the
/// loopback port named in `home`'s endpoint file, until the extension's side closes.
pub fn run_host(home: &Path, input: impl Read + Send + 'static, output: impl Write + Send + 'static) -> io::Result<()> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
    let port = listener.local_addr()?.port();
    let token = new_token()?;
    let file = endpoint_file(home);
    write_private(&file, &json!({"port": port, "token": token, "pid": std::process::id()}).to_string())?;
    let hub = Arc::new(Hub { out: Mutex::new(Box::new(output)), clients: Mutex::new(HashMap::new()), next: AtomicU64::new(0), hello: Mutex::new(Value::Null), token: token.clone() });

    let h = hub.clone();
    let _ = std::thread::Builder::new().name("leeway-extension-accept".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let h = h.clone();
            let _ = std::thread::Builder::new().name("leeway-extension-client".into()).spawn(move || serve_client(&h, stream));
        }
    });

    let mut input = BufReader::new(input);
    let result = loop {
        match read_frame(&mut input) {
            Ok(Some(msg)) => {
                if let Some(hello) = msg.get("hello") {
                    if let Ok(mut h) = hub.hello.lock() {
                        *h = hello.clone();
                    }
                    continue;
                }
                let (Some(c), Some(m)) = (msg["c"].as_u64(), msg.get("m")) else { continue };
                let stream = hub.clients.lock().ok().and_then(|cl| cl.get(&c).and_then(|s| s.try_clone().ok()));
                if let Some(mut s) = stream {
                    let mut line = m.to_string();
                    line.push('\n');
                    if s.write_all(line.as_bytes()).is_err() {
                        let _ = s.shutdown(std::net::Shutdown::Both);
                    }
                }
            }
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    // Chrome closed the connection: let every Leeway know, and take the endpoint away if it's still this host's.
    if let Ok(clients) = hub.clients.lock() {
        for s in clients.values() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
    let ours = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| v["token"] == token);
    if ours {
        let _ = std::fs::remove_file(&file);
    }
    result
}

fn serve_client(hub: &Hub, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(writer) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let hello: Value = serde_json::from_str(first.trim()).unwrap_or(Value::Null);
    let mut w = writer;
    if !same(hello["token"].as_str().unwrap_or(""), &hub.token) {
        let _ = w.write_all(b"{\"ok\":false}\n");
        return;
    }
    let ext = hub.hello.lock().map(|h| h.clone()).unwrap_or(Value::Null);
    let reply = json!({"ok": true, "browser": ext["browser"], "version": ext["version"]});
    if w.write_all(format!("{reply}\n").as_bytes()).is_err() || hello["ping"] == true {
        return;
    }
    let _ = reader.get_ref().set_read_timeout(None);
    let c = hub.next.fetch_add(1, Ordering::SeqCst) + 1;
    let Ok(copy) = w.try_clone() else { return };
    if let Ok(mut cl) = hub.clients.lock() {
        cl.insert(c, copy);
    }
    if hub.to_extension(&json!({"c": c, "open": true})).is_ok() {
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let Ok(m) = serde_json::from_str::<Value>(line.trim()) else { continue };
            if line.len() > MAX_TO_EXTENSION - 64 {
                // Chrome would drop the whole connection for it: refuse this one command instead.
                if let Some(id) = m["id"].as_u64() {
                    let refusal = json!({"id": id, "error": {"message": "The command is too big to send to your Chrome (1 MB at most)."}});
                    let _ = w.write_all(format!("{refusal}\n").as_bytes());
                }
                continue;
            }
            if hub.to_extension(&json!({"c": c, "m": m})).is_err() {
                break;
            }
        }
    }
    if let Ok(mut cl) = hub.clients.lock() {
        cl.remove(&c);
    }
    let _ = hub.to_extension(&json!({"c": c, "close": true}));
}

/// Compare two tokens without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn new_token() -> io::Result<String> {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; 24];
    ring::rand::SystemRandom::new().fill(&mut bytes).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Write a file only the person can read, in place (a reader never sees half of it).
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("f"), std::process::id()));
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(text.as_bytes())?;
    }
    std::fs::rename(&tmp, path)
}

// ---- the client ----------------------------------------------------------------------------------------------------

fn open_stream(home: &Path, ping: bool) -> Result<(TcpStream, Value), String> {
    let text = std::fs::read_to_string(endpoint_file(home)).map_err(|_| NOT_CONNECTED.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|_| NOT_CONNECTED.to_string())?;
    let port = v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).ok_or_else(|| NOT_CONNECTED.to_string())?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|_| NOT_CONNECTED.to_string())?;
    let _ = s.set_nodelay(true);
    s.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    let hello = json!({"token": v["token"], "ping": ping});
    s.write_all(format!("{hello}\n").as_bytes()).map_err(|_| NOT_CONNECTED.to_string())?;
    let mut reader = BufReader::new(s.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|_| NOT_CONNECTED.to_string())?;
    let reply: Value = serde_json::from_str(line.trim()).map_err(|_| NOT_CONNECTED.to_string())?;
    if reply["ok"] != true {
        return Err(NOT_CONNECTED.into());
    }
    s.set_read_timeout(None).map_err(|e| e.to_string())?;
    Ok((s, reply))
}

/// Ask the host whether a Chrome has the extension connected; its answer names that Chrome.
pub fn ping(home: &Path) -> Result<Value, String> {
    open_stream(home, true).map(|(_, reply)| reply)
}

struct LineSender(TcpStream);

impl cdp::Sender for LineSender {
    fn send(&mut self, message: &str) -> io::Result<()> {
        let mut line = String::with_capacity(message.len() + 1);
        line.push_str(message);
        line.push('\n');
        self.0.write_all(line.as_bytes())
    }
    fn close(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

struct LineReceiver(BufReader<TcpStream>);

impl cdp::Receiver for LineReceiver {
    fn recv(&mut self) -> io::Result<Option<String>> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.0.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            if !line.trim().is_empty() {
                return Ok(Some(line));
            }
        }
    }
}

/// Connect to the person's Chrome through the extension's host.
pub fn connect(home: &Path, on_event: Box<dyn Fn(Event) + Send>, on_close: Box<dyn FnOnce() + Send>) -> Result<Conn, String> {
    let (s, _) = open_stream(home, false)?;
    let r = s.try_clone().map_err(|e| e.to_string())?;
    Ok(Conn::start(Box::new(LineSender(s)), Box::new(LineReceiver(BufReader::new(r))), on_event, on_close))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_comes_from_the_manifests_key() {
        use base64::Engine;
        let manifest: Value = serde_json::from_slice(FILES[0].1).unwrap();
        let der = base64::engine::general_purpose::STANDARD.decode(manifest["key"].as_str().unwrap()).unwrap();
        let hash = ring::digest::digest(&ring::digest::SHA256, &der);
        let id: String = hash.as_ref()[..16].iter().flat_map(|b| [b >> 4, b & 15]).map(|n| (b'a' + n) as char).collect();
        assert_eq!(id, EXTENSION_ID);
        assert_eq!(manifest["background"]["service_worker"], "background.js");
        for p in ["debugger", "nativeMessaging", "tabs", "downloads"] {
            assert!(manifest["permissions"].as_array().unwrap().iter().any(|x| x == p), "{p}");
        }
    }

    #[test]
    fn frames_round_trip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &json!({"a": "é"})).unwrap();
        write_frame(&mut buf, &json!([1, 2])).unwrap();
        assert_eq!(u32::from_ne_bytes(buf[..4].try_into().unwrap()) as usize, r#"{"a":"é"}"#.len());
        let mut r = io::Cursor::new(buf);
        assert_eq!(read_frame(&mut r).unwrap(), Some(json!({"a": "é"})));
        assert_eq!(read_frame(&mut r).unwrap(), Some(json!([1, 2])));
        assert_eq!(read_frame(&mut r).unwrap(), None);
    }

    #[test]
    fn the_host_manifest_names_only_leeways_extension() {
        let m = host_manifest(Path::new("/opt/leeway/leeway"));
        assert_eq!(m["name"], HOST_NAME);
        assert_eq!(m["type"], "stdio");
        assert_eq!(m["path"], "/opt/leeway/leeway");
        assert_eq!(m["allowed_origins"], json!([format!("chrome-extension://{EXTENSION_ID}/")]));
    }

    #[cfg(not(windows))]
    #[test]
    fn install_writes_the_extension_and_registers_the_host() {
        let home = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        // Chromium is installed, Edge isn't.
        std::fs::create_dir_all(user.path().join(browser_dirs()[3])).unwrap();
        let dir = install(home.path(), user.path(), Path::new("/x/leeway")).unwrap();
        for (name, bytes) in FILES {
            assert_eq!(&std::fs::read(dir.join(name)).unwrap(), bytes);
        }
        let read = |b: &str| -> Option<Value> { std::fs::read_to_string(user.path().join(b).join("NativeMessagingHosts").join(format!("{HOST_NAME}.json"))).ok().and_then(|t| serde_json::from_str(&t).ok()) };
        assert_eq!(read(browser_dirs()[0]).unwrap()["path"], "/x/leeway");
        assert!(read(browser_dirs()[3]).is_some());
        assert!(read(browser_dirs()[4]).is_none());
        // Again, from where Leeway is now: the manifests follow it.
        install(home.path(), user.path(), Path::new("/y/leeway")).unwrap();
        assert_eq!(read(browser_dirs()[0]).unwrap()["path"], "/y/leeway");
    }
}
