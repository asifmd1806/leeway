//! Runs real commands in the sandbox, where this computer can run one (skipped otherwise).
#![allow(clippy::unwrap_used)]

use leeway_sandbox::{backend, NetMode, Policy, Preset, Vars};
use std::path::Path;
use std::process::Command;

fn vars(root: &Path) -> Vars {
    let home = root.join("home");
    let workdir = home.join("proj");
    std::fs::create_dir_all(&workdir).unwrap();
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/id_test"), "secret").unwrap();
    std::fs::create_dir_all(workdir.join(".git/hooks")).unwrap();
    Vars {
        leeway: home.join(".leeway"),
        session_tmp: home.join(".leeway/sessions/s/tmp"),
        memory: Some(home.join(".leeway/memory")),
        source_dirs: vec![],
        loopback_ports: vec![],
        workdir,
        home,
    }
}

fn sh(cmd: &mut Command) -> (bool, String) {
    let o = cmd.output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
}

#[test]
fn commands_keep_to_the_policy() {
    let Ok(b) = backend() else {
        eprintln!("skipped: {:?}", leeway_sandbox::status());
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    let v = vars(&root);
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let mut p = Policy { enabled: true, preset: Preset::Custom, ..Default::default() };
    p.filesystem.write = vec!["{workdir}".into(), "{session_tmp}".into(), "{memory}".into()];
    let r = v.resolve(&p);
    let w = v.workdir.display().to_string();
    let run = |script: &str| sh(r.command(b, "/bin/sh", ["-c", script]).current_dir(&v.workdir));

    let (ok, out) = run(&format!("echo hi > {w}/made && cat {w}/made"));
    assert!(ok && out.contains("hi"), "writing in the working folder works: {out}");
    let (ok, _) = run(&format!("echo x > {}/bad", outside.display()));
    assert!(!ok, "writing outside fails");
    assert!(!outside.join("bad").exists());
    let (ok, _) = run(&format!("echo x > {w}/.git/hooks/pre-commit"));
    assert!(!ok, "a protected path inside the working folder stays read-only");
    let (ok, _) = run(&format!("echo m > {}/MEMORY.md", v.memory.as_ref().unwrap().display()));
    assert!(ok, "the memory folder inside ~/.leeway is writable");
    let (_, out) = run(&format!("cat {}/.ssh/id_test", v.home.display()));
    assert!(!out.contains("secret"), "secrets are hidden: {out}");
    let (ok, _) = run(&format!("echo t > {}/t", v.session_tmp.display()));
    assert!(ok, "the session's temporary folder is writable");
}

#[test]
fn network_off_blocks_connections_but_not_leeways_own_port() {
    let Ok(b) = backend() else { return };
    if !Path::new("/bin/bash").exists() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut v = vars(&root);
    let p = Policy { enabled: true, preset: Preset::ReadOnly, ..Default::default() };
    let r = v.resolve(&p);
    assert_eq!(r.network, NetMode::Off);
    let script = format!("exec 3<>/dev/tcp/127.0.0.1/{port} && echo connected");
    let (ok, _) = sh(r.command(b, "/bin/bash", ["-c", script.as_str()]).current_dir(&v.workdir));
    assert!(!ok, "a port that isn't Leeway's can't be reached with the network off");
    if matches!(b, leeway_sandbox::Backend::Seatbelt { .. }) {
        v.loopback_ports = vec![port];
        let r = v.resolve(&p);
        let (ok, out) = sh(r.command(b, "/bin/bash", ["-c", script.as_str()]).current_dir(&v.workdir));
        assert!(ok && out.contains("connected"), "Leeway's own port stays reachable: {out}");
    }
}
