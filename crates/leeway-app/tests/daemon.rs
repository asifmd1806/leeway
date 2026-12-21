//! The app daemon (see leeway_app::daemon): the app starts it, quits, and finds it again.
#![allow(clippy::unwrap_used)]

use leeway_app::backend::{BaseRegistry, PluginInfo, Sink};
use leeway_app::daemon::{self, Client, Launch};
use leeway_app::endpoint::Endpoint;
use leeway_core::Registry;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn home() -> &'static std::path::Path {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
    std::env::set_var("LEEWAY_HOME", home.path());
    home.path()
}

fn collect() -> (Sink, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    (Arc::new(move |v: Value| s.lock().unwrap().push(v)), seen)
}

fn registry() -> (BaseRegistry, Vec<PluginInfo>) {
    let base: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    (base, Vec::new())
}

fn eventually(what: &str, ok: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A launcher that runs the daemon of `build` on a thread of this test, as the app would start one.
fn launcher(at: &Endpoint, build: &'static str, started: Arc<AtomicU64>) -> Launch {
    let at = at.clone();
    Arc::new(move || {
        started.fetch_add(1, Ordering::SeqCst);
        let at = at.clone();
        std::thread::spawn(move || daemon::serve(&at, build, registry));
        Ok(())
    })
}

#[test]
fn the_app_starts_the_daemon_and_finds_it_again_after_quitting() {
    let run = home().join("run-a");
    let at = Endpoint::at(&run, "daemon-a");
    let started = Arc::new(AtomicU64::new(0));
    let (sink, _) = collect();
    let app = Client::new(at.clone(), launcher(&at, "a", started.clone()), sink);
    assert_eq!(app.call("ping", Value::Null).unwrap(), json!("pong"));
    assert_eq!(started.load(Ordering::SeqCst), 1);
    let projects = app.call("list_projects", json!({})).unwrap();
    assert!(projects.is_array());

    // The app quits; the next one finds the same daemon running and starts none.
    drop(app);
    let (sink, _) = collect();
    let again = Client::new(at.clone(), launcher(&at, "a", started.clone()), sink);
    assert_eq!(again.call("ping", Value::Null).unwrap(), json!("pong"));
    assert_eq!(started.load(Ordering::SeqCst), 1);
}

#[test]
fn a_daemon_another_build_took_over_from_ends_once_idle() {
    let run = home().join("run-b");
    let at = Endpoint::at(&run, "daemon-old");
    let started = Arc::new(AtomicU64::new(0));
    let (sink, _) = collect();
    let app = Client::new(at.clone(), launcher(&at, "old", started), sink);
    assert_eq!(app.call("ping", Value::Null).unwrap(), json!("pong"));
    assert!(at.file().exists());
    // The app of the old build quits and a new build's app opens.
    drop(app);
    daemon::take_over(&run, "new").unwrap();
    eventually("the old daemon to end", || !at.file().exists());
    assert!(at.lock().unwrap().is_some());
}

fn roots(c: &Client) -> String {
    c.call("files", json!({"action": "roots"})).map(|v| v.to_string()).unwrap_or_default()
}

#[test]
fn each_app_has_its_own_open_session() {
    let run = home().join("run-c");
    let at = Endpoint::at(&run, "daemon-c");
    let started = Arc::new(AtomicU64::new(0));
    let (a_dir, b_dir) = (home().join("work-alpha"), home().join("work-beta"));
    std::fs::create_dir_all(&a_dir).unwrap();
    std::fs::create_dir_all(&b_dir).unwrap();
    let (sink, _) = collect();
    let a = Client::new(at.clone(), launcher(&at, "c", started.clone()), sink);
    let (sink, _) = collect();
    let b = Client::new(at.clone(), launcher(&at, "c", started.clone()), sink);
    a.call("new_session", json!({"workdir": a_dir.display().to_string()})).unwrap();
    b.call("new_session", json!({"workdir": b_dir.display().to_string()})).unwrap();
    // Opening a session in one app leaves the other's as it was.
    assert!(roots(&a).contains("work-alpha") && !roots(&a).contains("work-beta"), "{}", roots(&a));
    assert!(roots(&b).contains("work-beta") && !roots(&b).contains("work-alpha"), "{}", roots(&b));
    // One app quits; the other's session stays open, and a new app starts with none.
    drop(a);
    assert!(roots(&b).contains("work-beta"));
    let (sink, _) = collect();
    let c = Client::new(at.clone(), launcher(&at, "c", started.clone()), sink);
    assert!(c.call("files", json!({"action": "roots"})).is_err());
    assert_eq!(started.load(Ordering::SeqCst), 1);
}

#[test]
fn windows_carried_over_one_connection_each_have_their_own_session() {
    use leeway_app::pool::with_view;
    let run = home().join("run-d");
    let at = Endpoint::at(&run, "daemon-d");
    let (sink, _) = collect();
    let app = Client::new(at.clone(), launcher(&at, "d", Arc::new(AtomicU64::new(0))), sink);
    let (one, two) = (home().join("work-one"), home().join("work-two"));
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    // A web server, say, carrying two tabs: each request names its tab.
    with_view("tab-1", || app.call("new_session", json!({"workdir": one.display().to_string()}))).unwrap();
    with_view("tab-2", || app.call("new_session", json!({"workdir": two.display().to_string()}))).unwrap();
    assert!(with_view("tab-1", || roots(&app)).contains("work-one"));
    assert!(with_view("tab-2", || roots(&app)).contains("work-two"));
    // A tab that closes says so; the other keeps its session.
    app.call("view_closed", json!({"view": "tab-1"})).unwrap();
    assert!(with_view("tab-1", || app.call("files", json!({"action": "roots"}))).is_err());
    assert!(with_view("tab-2", || roots(&app)).contains("work-two"));
}
