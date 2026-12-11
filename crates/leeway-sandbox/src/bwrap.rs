//! Linux: the arguments for bubblewrap (`bwrap`).
//!
//! The whole file system is mounted read-only, then the writable folders are mounted writable over it, the protected
//! paths read-only again, and the secrets hidden (an empty folder, or `/dev/null` for a file), from the shortest
//! path to the longest, so the more specific entry wins. The command gets its own process, IPC and (unless the
//! network is fully on) network namespaces, and dies with Leeway. With only some sites allowed, the relay in
//! [`crate::net`] carries the command's connections to the proxy outside.
//!
//! Paths that don't exist when the command starts can't be mounted over, so a protected or secret file made later
//! isn't covered; writable folders that don't exist are left out.

use crate::{NetMode, Resolved};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Op {
    Write,
    ReadOnly,
    Hide,
}

/// The mounts for `r`, in the order bwrap applies them.
fn mounts(r: &Resolved) -> Vec<(PathBuf, Op)> {
    let mut ops: Vec<(PathBuf, Op)> = Vec::new();
    for p in &r.write {
        ops.push((p.clone(), Op::Write));
    }
    for p in &r.deny_write {
        // Only inside a writable folder: everywhere else is read-only already.
        if r.write.iter().any(|w| p.starts_with(w)) {
            ops.push((p.clone(), Op::ReadOnly));
        }
    }
    for p in &r.deny_read {
        ops.push((p.clone(), Op::Hide));
    }
    ops.retain(|(p, _)| p.symlink_metadata().is_ok() && p != Path::new("/"));
    ops.sort_by_key(|(p, op)| (p.components().count(), *op));
    ops
}

/// bwrap's arguments for `r`, up to (not including) the `--` before the program.
pub fn args(r: &Resolved, disable_userns: bool) -> Vec<OsString> {
    let mut a: Vec<OsString> = Vec::new();
    let mut push = |s: &str| a.push(OsString::from(s));
    push("--die-with-parent");
    push("--new-session");
    push("--unshare-pid");
    push("--unshare-ipc");
    if r.network != NetMode::All {
        push("--unshare-net");
    }
    if disable_userns {
        push("--unshare-user");
        push("--disable-userns");
    }
    push("--ro-bind");
    push("/");
    push("/");
    push("--dev");
    push("/dev");
    push("--proc");
    push("/proc");
    for (p, op) in mounts(r) {
        let path = p.clone().into_os_string();
        match op {
            Op::Write => {
                a.extend(["--bind".into(), path.clone(), path]);
            }
            Op::ReadOnly => {
                a.extend(["--ro-bind".into(), path.clone(), path]);
            }
            Op::Hide if p.is_dir() => {
                a.extend(["--tmpfs".into(), path.clone(), "--remount-ro".into(), path]);
            }
            Op::Hide => {
                a.extend(["--ro-bind".into(), "/dev/null".into(), path]);
            }
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Escape, NetMode};

    #[test]
    fn mounts_go_from_short_paths_to_long_and_skip_missing_ones() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let home = root.join("home");
        for p in ["proj/.git/hooks", ".leeway/memory", ".leeway/auth", ".ssh"] {
            std::fs::create_dir_all(home.join(p)).unwrap();
        }
        std::fs::write(home.join(".netrc"), "x").unwrap();
        let r = Resolved {
            write: vec![home.join(".leeway/memory"), home.clone(), home.join("missing")],
            deny_write: vec![home.join(".leeway"), home.join("proj/.git/hooks"), PathBuf::from("/etc/elsewhere")],
            deny_read: vec![home.join(".ssh"), home.join(".netrc"), home.join(".leeway/auth")],
            network: NetMode::Off,
            allow: vec![],
            loopback_ports: vec![],
            proxy_port: None,
            relay: vec![],
            session_tmp: root.join("tmp"),
            escape: Escape::Ask,
            home: home.clone(),
        };
        let a: Vec<String> = args(&r, true).iter().map(|s| s.to_string_lossy().into_owned()).collect();
        let s = a.join(" ");
        let h = home.display().to_string();
        let order = [
            format!("--bind {h} {h}"),
            format!("--ro-bind {h}/.leeway {h}/.leeway"),
            format!("--tmpfs {h}/.ssh --remount-ro {h}/.ssh"),
            format!("--ro-bind /dev/null {h}/.netrc"),
            format!("--bind {h}/.leeway/memory {h}/.leeway/memory"),
            format!("--tmpfs {h}/.leeway/auth --remount-ro {h}/.leeway/auth"),
            format!("--ro-bind {h}/proj/.git/hooks {h}/proj/.git/hooks"),
        ];
        let mut at = 0;
        for o in &order {
            let i = s[at..].find(o.as_str()).unwrap_or_else(|| panic!("{o} missing or out of order in {s}"));
            at += i + o.len();
        }
        assert!(!s.contains("missing"), "{s}");
        assert!(!s.contains("elsewhere"), "{s}");
        assert!(s.starts_with("--die-with-parent --new-session --unshare-pid --unshare-ipc --unshare-net --unshare-user --disable-userns --ro-bind / / --dev /dev --proc /proc"), "{s}");
    }
}
