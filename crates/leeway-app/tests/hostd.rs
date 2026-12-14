//! The host daemon: several bridges (one per connected app) share one daemon and its backend; a connection from
//! another user is closed before the hello; a bridge that finds no daemon starts one; the daemon closes once the last
//! app has gone.
#![cfg(unix)]

use leeway_app::hostd::{self, Hub};
use leeway_app::{Backend, BaseRegistry, PluginInfo};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// What a bridge wrote, readable while it writes.
#[derive(Clone, Default)]
struct Out(Arc<Mutex<Vec<u8>>>);

impl Write for Out {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Out {
    fn lines(&self) -> Vec<Value> {
        let raw = self.0.lock().unwrap().clone();
        BufReader::new(&raw[..]).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()).collect()
    }
}

/// A bridge's input: lines sent one at a time; it ends when the sender is dropped.
struct In {
    rx: mpsc::Receiver<String>,
    left: Vec<u8>,
}

impl Read for In {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left.is_empty() {
            match self.rx.recv() {
                Ok(line) => self.left = format!("{line}\n").into_bytes(),
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.left.len());
        buf[..n].copy_from_slice(&self.left[..n]);
        self.left.drain(..n);
        Ok(n)
    }
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

/// A daemon on `socket` that serves connections of user `owner`; `closed` counts how often it closed.
fn daemon(socket: &Path, owner: u32, closed: Arc<AtomicUsize>) -> Arc<Hub> {
    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let hub = Hub::new();
    let backend = Arc::new(Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], hub.sink()));
    let listener = UnixListener::bind(socket).unwrap();
    let h = hub.clone();
    std::thread::spawn(move || {
        hostd::accept(listener, h, backend, owner, move || {
            closed.fetch_add(1, Ordering::SeqCst);
        })
    });
    hub
}

/// A bridge to `socket` running on its own thread: its input, its output, and the thread.
fn bridge(socket: &Path, start: impl Fn() -> std::io::Result<()> + Send + 'static) -> (mpsc::Sender<String>, Out, std::thread::JoinHandle<std::io::Result<()>>) {
    let (tx, rx) = mpsc::channel::<String>();
    let out = Out::default();
    let (o, s) = (out.clone(), socket.to_path_buf());
    let running = std::thread::spawn(move || hostd::bridge(In { rx, left: Vec::new() }, o, &s, &start));
    (tx, out, running)
}

fn no_start() -> std::io::Result<()> {
    Err(std::io::Error::other("no daemon was expected to start"))
}

/// A folder for the test's socket, with Leeway's home pointed at a scratch folder shared by the tests.
fn setup() -> tempfile::TempDir {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
    std::env::set_var("LEEWAY_HOME", home.path());
    tempfile::tempdir().unwrap()
}

#[test]
fn two_apps_share_one_daemon_which_closes_after_the_last() {
    let tmp = setup();
    let socket = tmp.path().join("hostd.sock");
    let closed = Arc::new(AtomicUsize::new(0));
    let hub = daemon(&socket, uid(), closed.clone());

    let (a_in, a_out, a) = bridge(&socket, no_start);
    let (b_in, b_out, b) = bridge(&socket, no_start);
    eventually("both hellos", || !a_out.lines().is_empty() && !b_out.lines().is_empty());
    let (ha, hb) = (a_out.lines()[0].clone(), b_out.lines()[0].clone());
    assert_eq!(ha["hello"]["protocol"], 2, "{ha}");
    assert_eq!(ha["hello"]["daemon_id"], json!(hub.id()));
    assert_eq!(ha["hello"]["daemon_id"], hb["hello"]["daemon_id"], "one daemon for both");

    a_in.send(json!({"id": 1, "cmd": "ping"}).to_string()).unwrap();
    b_in.send(json!({"id": 9, "cmd": "ping"}).to_string()).unwrap();
    eventually("both answers", || {
        a_out.lines().iter().any(|l| l["id"] == 1 && l["ok"] == "pong") && b_out.lines().iter().any(|l| l["id"] == 9 && l["ok"] == "pong")
    });
    assert!(!a_out.lines().iter().any(|l| l["id"] == 9), "an answer goes only to the app that asked");
    eventually("two apps connected", || hub.connected() == 2);

    // The first app goes: the daemon stays for the other.
    drop(a_in);
    a.join().unwrap().unwrap();
    eventually("one app connected", || hub.connected() == 1);
    assert_eq!(closed.load(Ordering::SeqCst), 0);

    // The last one goes: the daemon closes, once.
    drop(b_in);
    b.join().unwrap().unwrap();
    eventually("the daemon closing", || closed.load(Ordering::SeqCst) == 1);

    // A connection after that gets no hello.
    let mut late = UnixStream::connect(&socket).unwrap();
    let mut buf = Vec::new();
    late.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let _ = late.read_to_end(&mut buf);
    assert!(buf.is_empty(), "a closing daemon takes no new app: {}", String::from_utf8_lossy(&buf));
}

#[test]
fn another_users_connection_is_refused() {
    let tmp = setup();
    let socket = tmp.path().join("hostd.sock");
    // The daemon serves only a user this test isn't.
    let _hub = daemon(&socket, uid().wrapping_add(1), Arc::new(AtomicUsize::new(0)));
    let mut s = UnixStream::connect(&socket).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    assert!(buf.is_empty(), "no hello for another user: {}", String::from_utf8_lossy(&buf));
    assert_eq!(hostd::peer_uid(&s).unwrap(), uid());
}

#[test]
fn a_bridge_starts_the_daemon_when_none_runs() {
    let tmp = setup();
    let socket = tmp.path().join("hostd.sock");
    let started = Arc::new(AtomicUsize::new(0));
    let (st, s) = (started.clone(), socket.clone());
    let (tx, out, running) = bridge(&socket, move || {
        st.fetch_add(1, Ordering::SeqCst);
        daemon(&s, uid(), Arc::new(AtomicUsize::new(0)));
        Ok(())
    });
    eventually("the hello", || !out.lines().is_empty());
    assert_eq!(started.load(Ordering::SeqCst), 1);
    tx.send(json!({"id": 1, "cmd": "ping"}).to_string()).unwrap();
    eventually("the answer", || out.lines().iter().any(|l| l["id"] == 1 && l["ok"] == "pong"));
    drop(tx);
    running.join().unwrap().unwrap();
}

#[test]
fn the_run_folder_is_closed_to_others() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = setup();
    let dir = tmp.path().join("run");
    hostd::private_dir(&dir).unwrap();
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    hostd::private_dir(&dir).unwrap();
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700, "a folder opened to others is closed again");
}
