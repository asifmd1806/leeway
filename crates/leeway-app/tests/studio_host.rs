//! A Studio project whose folder is on an SSH host: its panels ask the host's Leeway, its files play a range at a
//! time from there, an export downloads to this computer, and the host's Studio settings are this computer's.
//!
//! The host is this test program run again as a relay (`serve_as_studio_host`), with its own Leeway folder, so
//! nothing needs SSH.
#![allow(clippy::unwrap_used)]
#![cfg(all(unix, feature = "studio"))]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn registry() -> BaseRegistry {
    Arc::new(move |config, cwd, _| Ok(Registry::core(config, cwd)))
}

fn plugins() -> Vec<PluginInfo> {
    vec![PluginInfo { name: "none".into(), description: String::new() }]
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The host's side: a relay on standard input and output. Does nothing unless `a_studio_project_works_on_its_host`
/// started it.
#[test]
fn serve_as_studio_host() {
    let Ok(home) = std::env::var("LEEWAY_TEST_HOST_HOME") else {
        return;
    };
    std::env::set_var("LEEWAY_HOME", &home);
    println!();
    let hub = leeway_app::hostd::Hub::new();
    let backend = Arc::new(Backend::new(registry(), plugins(), hub.sink()));
    let socket = std::path::PathBuf::from(&home).join("hostd.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    std::thread::spawn(move || leeway_app::hostd::accept(listener, hub, backend, me));
    let no_start = || Err(std::io::Error::other("the daemon runs already"));
    leeway_app::hostd::bridge(std::io::stdin(), std::io::stdout(), &socket, &no_start).unwrap();
}

#[test]
fn a_studio_project_works_on_its_host() {
    let tmp = tempfile::tempdir().unwrap();
    let (here, there, work, me) =
        (tmp.path().join("here"), tmp.path().join("there"), tmp.path().join("work"), tmp.path().join("me"));
    for d in [&here, &there, &work.join("exports"), &me] {
        std::fs::create_dir_all(d).unwrap();
    }
    let sound: Vec<u8> = (0..=255u8).cycle().take(10_000).collect();
    std::fs::write(work.join("exports/cut.wav"), &sound).unwrap();
    std::env::set_var("LEEWAY_HOME", &here);
    std::env::set_var("HOME", &me);
    let sink: Sink = Arc::new(|_: Value| {});
    let backend = Backend::new(registry(), plugins(), sink);
    backend.call("install_workbench", json!({"name": "studio"})).unwrap();

    let mut host = Command::new(std::env::current_exe().unwrap());
    host.args(["serve_as_studio_host", "--exact", "--nocapture", "--test-threads=1"])
        .env("LEEWAY_TEST_HOST_HOME", &there)
        .env("LEEWAY_HOME", &there);
    backend.remote_hosts().adopt("testbox", host).unwrap();
    let project = backend
        .call(
            "create_project",
            json!({"name": "Film", "workdir": {"kind": "ssh", "host": "testbox", "path": work}, "sources": [], "workbench": "studio"}),
        )
        .unwrap();
    let pid = project["id"].as_str().unwrap().to_string();
    let studio = |action: &str, args: Value| {
        let mut args = args;
        args["project"] = json!(pid);
        backend.call("studio", json!({"action": action, "args": args}))
    };

    // The panels' questions are answered there: this computer has no copy of the folder.
    assert_eq!(studio("edits", json!({})).unwrap(), json!({"edits": []}));
    let exports = studio("exports", json!({})).unwrap();
    let row = &exports["exports"][0];
    assert_eq!((row["name"].as_str(), row["kind"].as_str()), (Some("cut.wav"), Some("sound")), "{exports}");
    let path = row["path"].as_str().unwrap().to_string();

    // The file plays from there, a range at a time.
    let enc: String = path
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let r = backend.serve_file(&format!("/p/{pid}/{enc}"), Some("bytes=100-199"));
    assert_eq!(r.status, 206);
    assert_eq!(r.body, sound[100..200].to_vec());
    assert_eq!(
        backend.serve_file(&format!("/p/{pid}/%2Fetc%2Fpasswd"), None).status,
        415,
        "only pictures, recordings and videos"
    );
    let outside = tmp.path().join("outside.wav");
    std::fs::write(&outside, b"no").unwrap();
    let enc_out: String = outside.to_string_lossy().replace('/', "%2F");
    assert_eq!(backend.serve_file(&format!("/p/{pid}/{enc_out}"), None).status, 404, "only the project's own files");

    // Download copies the export here, keeping a file of the same name.
    std::fs::create_dir_all(me.join("Downloads")).unwrap();
    std::fs::write(me.join("Downloads/cut.wav"), b"mine").unwrap();
    let saved = studio("download", json!({"path": path})).unwrap();
    let saved = std::path::PathBuf::from(saved["saved"].as_str().unwrap());
    assert_eq!(saved, me.join("Downloads/cut (2).wav"));
    assert_eq!(std::fs::read(&saved).unwrap(), sound);
    assert_eq!(std::fs::read(me.join("Downloads/cut.wav")).unwrap(), b"mine");

    // The host gets Studio, and Studio's settings are this computer's.
    let listed =
        backend.call("workbench_settings", json!({"action": "list", "args": {"workbench": "studio"}})).unwrap();
    let render = listed["choices"].as_array().unwrap().iter().find(|c| c["key"] == "render_on").unwrap().clone();
    let other = render["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| **o != render["value"])
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    backend
        .call(
            "workbench_settings",
            json!({"action": "choose", "args": {"workbench": "studio", "key": "render_on", "value": other}}),
        )
        .unwrap();
    eventually("the host to render where this computer does", || {
        backend
            .call("workbench_settings", json!({"action": "list", "args": {"workbench": "studio", "host": "testbox"}}))
            .ok()
            .and_then(|l| {
                l["choices"]
                    .as_array()
                    .and_then(|c| c.iter().find(|c| c["key"] == "render_on").map(|c| c["value"] == json!(other)))
            })
            .unwrap_or(false)
    });
    let theirs = backend
        .call("workbench_settings", json!({"action": "list", "args": {"workbench": "studio", "host": "testbox"}}))
        .unwrap();
    assert!(
        theirs["studio"]["media"]["kinds"].as_array().is_some_and(|k| !k.is_empty()),
        "the host lists its own media settings: {theirs}"
    );
    assert!(backend.call("workbench_settings", json!({"action": "choose", "args": {"workbench": "studio", "host": "testbox", "key": "render_on", "value": other}})).is_err());
}
