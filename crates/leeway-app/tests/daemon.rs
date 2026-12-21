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
