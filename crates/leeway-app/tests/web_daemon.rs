//! `leeway serve` on Leeway's daemon (see leeway_app::web::engine): it uses the desktop app's daemon, follows it when
//! another build takes over, and gives each tab its own window.
#![allow(clippy::unwrap_used)]

use leeway_app::backend::{BaseRegistry, PluginInfo};
use leeway_app::daemon;
use leeway_app::web::Server;
use leeway_core::Registry;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn registry() -> (BaseRegistry, Vec<PluginInfo>) {
    let base: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    (base, Vec::new())
}

fn eventually(what: &str, ok: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn post(addr: SocketAddr, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut head = format!("POST {path} HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body.as_bytes()).unwrap();
    let mut raw = String::new();
    s.read_to_string(&mut raw).unwrap();
    let status = raw.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, raw.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default())
}

#[test]
fn serves_the_desktop_apps_daemon_and_follows_it() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", home.path());
    std::fs::write(home.path().join("config.json"), r#"{"provider":"anthropic","model":"m"}"#).unwrap();

    // The desktop app's daemon runs, and is the current one.
    let desk = daemon::endpoint("desk");
    desk.make().unwrap();
    daemon::take_over(&desk.dir, "desk").unwrap();
    let at = desk.clone();
    std::thread::spawn(move || daemon::serve(&at, "desk", registry));
    eventually("the desktop app's daemon", || desk.connect().is_some());

    let local = std::net::IpAddr::from([127, 0, 0, 1]);
    let server = Server::bind_daemon(&[local], 0, &[], "a".repeat(64)).unwrap();
    let addr = server.addr();
    std::thread::spawn(move || server.run());
    let host = format!("127.0.0.1:{}", addr.port());
    let key = "a".repeat(64);
    let tab =
        |t: &'static str| [("Host", host.clone()), ("X-Leeway-Token", key.clone()), ("X-Leeway-View", t.to_string())];
    let call = |t: &'static str, cmd: &str| {
        let h = tab(t);
        let h: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        post(addr, &format!("/api/{cmd}"), &h, "{}")
    };

    // Its commands run in that daemon; the web server starts none of its own.
    let (st, projects) = call("a", "list_projects");
    assert_eq!(st, 200, "{projects}");
    assert!(serde_json::from_str::<Value>(&projects).unwrap().is_array());
    assert!(daemon::endpoint(&daemon::build()).connect().is_none());
    assert_eq!(call("b", "view_closed").0, 200);

    // An updated app takes over with a daemon of its own build: the web server moves to it, and the old daemon,
    // with nobody connected, ends.
    let next = daemon::endpoint("desk2");
    let at = next.clone();
    std::thread::spawn(move || daemon::serve(&at, "desk2", registry));
    eventually("the updated app's daemon", || next.connect().is_some());
    daemon::take_over(&next.dir, "desk2").unwrap();
    eventually("the old daemon to end", || desk.connect().is_none());
    assert_eq!(call("a", "list_projects").0, 200);
}
