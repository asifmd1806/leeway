//! Runs real commands with only some sites allowed, where this computer can sandbox them (skipped otherwise). The
//! test program is also the relay inside the sandbox on Linux, as Leeway's own program is in the apps.
#![allow(clippy::unwrap_used)]

use leeway_sandbox::net::{relay_if_asked, Refused};
use leeway_sandbox::{backend, NetMode, Network, Policy, Preset, Vars};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;

fn main() {
    relay_if_asked();
    let Ok(b) = backend() else {
        eprintln!("skipped: {:?}", leeway_sandbox::status());
        return;
    };
    if Command::new("curl").arg("--version").output().is_err() {
        eprintln!("skipped: no curl");
        return;
    }
    // A site on this computer, at an address the proxy variables don't exempt (Linux answers on all of 127/8).
    let host = if cfg!(target_os = "linux") { "127.0.0.2" } else { "127.0.0.1" };
    let site = TcpListener::bind((host, 0)).unwrap();
    let port = site.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in site.incoming().flatten() {
            let mut c = c;
            let mut buf = [0u8; 2048];
            let _ = c.read(&mut buf);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello");
        }
    });
    let d = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    let home = root.join("home");
    let workdir = home.join("proj");
    std::fs::create_dir_all(&workdir).unwrap();
    let v = Vars {
        leeway: home.join(".leeway"),
        session_tmp: home.join(".leeway/sessions/s/tmp"),
        memory: None,
        source_dirs: vec![],
        loopback_ports: vec![],
        workdir: workdir.clone(),
        home,
    };
    let mut p = Policy { enabled: true, preset: Preset::Custom, ..Default::default() };
    p.network = Network { mode: NetMode::Allowlist, allow: vec![host.into()] };
    let mut r = v.resolve(&p);
    let net = r.start_net(b).unwrap().expect("the proxy starts");
    let run = |script: &str| {
        let mut c = r.command(b, "/bin/sh", ["-c", script]);
        c.current_dir(&workdir).envs(r.net_env());
        let o = c.output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
    };
    let (ok, out) = run(&format!("curl -sS --max-time 10 http://{host}:{port}/"));
    assert!(ok && out.contains("hello"), "an allowed site is reached through the proxy: {out}");
    let (ok, out) = run("curl -sS --max-time 10 -o /dev/null -w '%{http_code}' http://blocked.example/");
    assert!(out.contains("403"), "another site is refused ({ok}): {out}");
    let (ok, out) = run(&format!("curl -sS --max-time 5 --noproxy '*' http://{host}:{port}/"));
    assert!(!ok, "going around the proxy fails: {out}");
    let refused = net.proxy.as_ref().unwrap().refused();
    assert_eq!(refused, vec![("blocked.example".to_string(), Refused::NotAllowed)]);
    println!("net: ok ({})", b.label());
}
