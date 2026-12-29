//! Actual CLI entry-point tests with isolated catalog and local synthetic metadata feeds only.
#![allow(clippy::unwrap_used)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn configure(mut c: Command, home: &Path) -> Command {
    c.env("LEEWAY_HOME", home)
        .env("HOME", home)
        .env_remove("LEEWAY_SESSION")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_TOKEN");
    c
}

fn cli(home: &Path) -> Command {
    configure(Command::new(env!("CARGO_BIN_EXE_leeway")), home)
}

fn helper(home: &Path) -> Command {
    let exe = Path::new(env!("CARGO_BIN_EXE_leeway"));
    #[cfg(unix)]
    let exe = {
        let app = home.join("Leeway's app");
        std::fs::create_dir_all(&app).unwrap();
        let linked = app.join("leeway");
        if !linked.exists() {
            std::os::unix::fs::symlink(exe, &linked).unwrap();
        }
        linked
    };
    #[cfg(unix)]
    let exe = exe.as_path();
    let dir = leeway_workbench_security::cli::Shim::write_for(home, exe).unwrap();
    #[cfg(unix)]
    let command = Command::new(dir.join("leeway-security"));
    #[cfg(windows)]
    let command = {
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(dir.join("leeway-security.cmd"));
        c
    };
    configure(command, home)
}

fn data(out: Output, code: i32) -> Value {
    assert_eq!(out.status.code(), Some(code), "stdout: {}\nstderr: {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

fn input(c: &mut Command, v: &Value) -> Output {
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(v.to_string().as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn cli_search_lookup_and_local_edits_share_one_catalog() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let help = cli(home).args(["security", "--help"]).output().unwrap();
    assert!(help.status.success());
    let help = String::from_utf8_lossy(&help.stdout);
    for action in ["status", "update", "search", "get", "add", "edit"] {
        assert!(help.contains(action), "{help}");
    }
    let state = data(cli(home).args(["security", "status", "--json"]).output().unwrap(), 0);
    assert_eq!(state["sources"].as_array().unwrap().len(), 4);
    // The bundled desktop-style shim reaches the same parser and catalog, through an executable path containing spaces.
    assert_eq!(data(helper(home).args(["status", "--json"]).output().unwrap(), 0), state);
    assert!(helper(home).arg("--help").output().unwrap().status.success());
    let empty = data(cli(home).args(["security", "search", "fixture-widget", "--json"]).output().unwrap(), 0);
    assert_eq!(empty["catalog_empty"], true);

    let entry = data(input(cli(home).args(["security", "add", "--input", "-", "--json"]), &json!({
        "title": "Synthetic reference entry", "summary": "Fixture metadata only",
        "severity": "low", "affected": [{"product": "fixture-widget", "version": "1.2"}],
        "notes": "Original local note"
    })), 0);
    let id = entry["id"].as_str().unwrap();
    assert!(id.starts_with("V-"), "{entry}");
    assert_eq!(entry["by"], "you");
    let found = data(cli(home).args(["security", "search", "fixture-widget", "--version", "1.2", "--severity", "low", "--limit", "1", "--json"]).output().unwrap(), 0);
    assert_eq!(found["total"], 1);
    assert_eq!(found["entries"][0]["id"], id);
    assert!(found["status"]["sources"].is_array());

    let got = data(cli(home).args(["security", "get", id, "--json"]).output().unwrap(), 0);
    assert_eq!(got["notes"], "Original local note");
    assert_eq!(data(helper(home).args(["get", id, "--json"]).output().unwrap(), 0), got);
    let change = home.join("change.json");
    std::fs::write(&change, json!({"id": id, "severity": "medium"}).to_string()).unwrap();
    let edited = data(helper(home).env("LEEWAY_SESSION", home.join("sessions/fixture-session")).args([
        "edit", "--input", change.to_str().unwrap(), "--json"
    ]).output().unwrap(), 0);
    assert_eq!(edited["severity"], "medium");
    assert_eq!(edited["by"], "fixture-session");
    assert_eq!(edited["notes"], "Original local note");
    assert!(edited["chats"].as_array().unwrap().iter().any(|c| c == "fixture-session"));

    let missing = data(cli(home).args(["security", "get", "V-NOTFOUND", "--json"]).output().unwrap(), 1);
    assert!(missing["error"].is_string());
    assert_eq!(data(helper(home).args(["get", "V-NOTFOUND", "--json"]).output().unwrap(), 1), missing);
    let invalid = data(input(cli(home).args(["security", "edit", "--input", "-", "--json"]), &json!({"notes":"missing id"})), 1);
    assert!(invalid["error"].is_string());
    assert_eq!(cli(home).args(["security", "search", "--limit", "101"]).output().unwrap().status.code(), Some(2));
}

// gzip of {"vulnerabilities":[]} (zero synthetic NVD records).
const EMPTY_NVD: &[u8] = &[31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 1, 22, 0, 233, 255, 123, 34, 118, 117, 108, 110, 101, 114, 97, 98, 105, 108, 105, 116, 105, 101, 115, 34, 58, 91, 93, 125, 213, 232, 26, 119, 22, 0, 0, 0];

struct Feeds {
    url: String,
    stop: Arc<AtomicBool>,
    block: Arc<AtomicBool>,
    incomplete: Arc<AtomicBool>,
    paths: Arc<Mutex<Vec<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Feeds {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let block = Arc::new(AtomicBool::new(true));
        let incomplete = Arc::new(AtomicBool::new(false));
        let paths = Arc::new(Mutex::new(Vec::new()));
        let (s, b, i, p) = (stop.clone(), block.clone(), incomplete.clone(), paths.clone());
        let thread = std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                let mut stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                }
                p.lock().unwrap().push(path.clone());
                while b.load(Ordering::SeqCst) && !s.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let incomplete = i.load(Ordering::SeqCst);
                let (code, kind, body): (&str, &str, &[u8]) = if path.starts_with("/nvd/") {
                    ("200 OK", "application/gzip", EMPTY_NVD)
                } else if path.starts_with("/advisories") {
                    if incomplete { ("429 Too Many Requests", "application/json", b"{}") } else { ("200 OK", "application/json", b"[]") }
                } else if path == "/kev" {
                    if incomplete { ("503 Service Unavailable", "application/json", b"{}") } else { ("200 OK", "application/json", br#"{"vulnerabilities":[]}"#) }
                } else if path == "/edb" {
                    ("200 OK", "text/csv", b"id,description\n")
                } else {
                    ("404 Not Found", "text/plain", b"unexpected fixture path")
                };
                let _ = write!(stream, "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(body);
            }
        });
        Self { url, stop, block, incomplete, paths, thread: Some(thread) }
    }

    fn configure(&self, mut c: Command) -> Command {
        c.env("LEEWAY_NVD_FEEDS_URL", format!("{}/nvd", self.url))
            .env("LEEWAY_GITHUB_ADVISORIES_URL", format!("{}/advisories", self.url))
            .env("LEEWAY_KEV_URL", format!("{}/kev", self.url))
            .env("LEEWAY_EXPLOITDB_URL", format!("{}/edb", self.url));
        c
    }

    fn cli(&self, home: &Path) -> Command { self.configure(cli(home)) }
    fn helper(&self, home: &Path) -> Command { self.configure(helper(home)) }
}

impl Drop for Feeds {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.block.store(false, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn cli_refresh_waits_and_rejects_overlap_then_reports_partial_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let feeds = Feeds::new();
    let mut first = feeds.helper(home).args(["update", "--json"])
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // The first process holds its durable lease while the synthetic NVD response is blocked.
    let deadline = Instant::now() + Duration::from_secs(10);
    while feeds.paths.lock().unwrap().is_empty() {
        if Instant::now() >= deadline || first.try_wait().unwrap().is_some() {
            feeds.block.store(false, Ordering::SeqCst);
            let _ = first.kill();
            let out = first.wait_with_output().unwrap();
            panic!("refresh never reached the local fixture: {}", String::from_utf8_lossy(&out.stderr));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let running = data(feeds.cli(home).args(["security", "status", "--json"]).output().unwrap(), 0);
    assert_eq!(running["running"], true);
    let busy = data(feeds.cli(home).args(["security", "refresh", "--json"]).output().unwrap(), 1);
    assert!(busy["error"].as_str().unwrap().contains("already being updated"), "{busy}");
    feeds.block.store(false, Ordering::SeqCst);
    let complete = data(first.wait_with_output().unwrap(), 0);
    assert_eq!(complete["running"], false);
    assert!(complete["sources"].as_array().unwrap().iter().all(|s| s["updated"].as_f64().unwrap() > 0.0));
    let paths = feeds.paths.lock().unwrap().clone();
    assert!(paths.iter().any(|p| p.starts_with("/nvd/")));
    assert!(paths.iter().any(|p| p.starts_with("/advisories")));
    assert!(paths.iter().any(|p| p == "/kev"));
    assert!(paths.iter().any(|p| p == "/edb"));

    feeds.incomplete.store(true, Ordering::SeqCst);
    let partial = data(feeds.cli(home).args(["security", "update", "--json"]).output().unwrap(), 1);
    let sources = partial["sources"].as_array().unwrap();
    let github = sources.iter().find(|s| s["name"] == "github").unwrap();
    let kev = sources.iter().find(|s| s["name"] == "kev").unwrap();
    assert_eq!(github["partial"], true);
    assert!(kev["error"].as_str().unwrap().contains("503"));
    assert!(kev["updated"].as_f64().unwrap() > 0.0, "previous successful freshness was lost");
    assert_eq!(partial["running"], false);
}
