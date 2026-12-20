//! macOS: a Seatbelt profile for `sandbox-exec`.
//!
//! The profile allows by default and then denies what the policy keeps from commands, so the many system services a
//! program may need (and that a deny-by-default profile has to list one by one) keep working. Each deny rule names
//! its exceptions inside itself, so the order of rules doesn't matter:
//!
//! * writes anywhere but the writable folders (each minus the protected paths inside it) and `/dev`;
//! * reads of the secret paths;
//! * with the network off or limited to some sites, connections to any address but Leeway's own ports on this
//!   computer (code mode, and the command's proxy, which lets through only the allowed sites).
//!
//! The keychain is left alone: git and curl reach the Security framework for TLS, and macOS asks before a command
//! reads a saved password.

use crate::{NetMode, Resolved};
use std::path::Path;

/// `path` as an SBPL string.
fn quote(path: &Path) -> String {
    let s = path.display().to_string();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The writable folders, each without the protected paths inside it (a writable folder inside a protected one,
/// such as the memory folder inside `~/.leeway`, has its own entry, so it stays writable).
fn writable(r: &Resolved) -> String {
    let mut parts = vec!["(subpath \"/dev\")".to_string()];
    for w in &r.write {
        let inside: Vec<String> = r
            .deny_write
            .iter()
            .filter(|d| d.starts_with(w) && *d != w)
            .map(|d| format!("(require-not (subpath {}))", quote(d)))
            .collect();
        if r.deny_write.contains(w) {
            continue;
        }
        if inside.is_empty() {
            parts.push(format!("(subpath {})", quote(w)));
        } else {
            parts.push(format!("(require-all (subpath {}) {})", quote(w), inside.join(" ")));
        }
    }
    parts.join("\n    ")
}

/// The profile for `r`.
pub fn profile(r: &Resolved) -> String {
    let mut p = String::from("(version 1)\n(allow default)\n");
    p.push_str(&format!("(deny file-write*\n  (require-not (require-any\n    {})))\n", writable(r)));
    if !r.deny_read.is_empty() {
        let secrets: Vec<String> = r.deny_read.iter().map(|d| format!("(subpath {})", quote(d))).collect();
        p.push_str(&format!("(deny file-read*\n  {})\n", secrets.join("\n  ")));
        // Hidden paths can't be changed either, even inside a writable folder.
        p.push_str(&format!("(deny file-write*\n  {})\n", secrets.join("\n  ")));
    }
    if r.network != NetMode::All {
        let mut allowed: Vec<String> = r
            .loopback_ports
            .iter()
            .chain(r.proxy_port.iter())
            .map(|port| format!("(remote ip \"localhost:{port}\")"))
            .collect();
        if allowed.is_empty() {
            p.push_str("(deny network-outbound (remote ip \"*:*\"))\n");
        } else {
            allowed.sort();
            p.push_str(&format!(
                "(deny network-outbound\n  (require-all (remote ip \"*:*\") (require-not (require-any {}))))\n",
                allowed.join(" ")
            ));
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Escape, NetMode};
    use std::path::PathBuf;

    fn resolved(net: NetMode) -> Resolved {
        Resolved {
            write: vec![PathBuf::from("/Users/a/proj"), PathBuf::from("/Users/a/.leeway/memory")],
            deny_write: vec![PathBuf::from("/Users/a/proj/.git/hooks"), PathBuf::from("/Users/a/.leeway")],
            deny_read: vec![PathBuf::from("/Users/a/.ssh"), PathBuf::from("/Users/a/we\"ird")],
            network: net,
            allow: vec![],
            loopback_ports: vec![5555],
            proxy_port: None,
            relay: vec![],
            session_tmp: PathBuf::from("/Users/a/.leeway/sessions/s/tmp"),
            escape: Escape::Ask,
            home: PathBuf::from("/Users/a"),
        }
    }

    #[test]
    fn profile_denies_writes_outside_and_reads_of_secrets() {
        let p = profile(&resolved(NetMode::All));
        assert!(p.starts_with("(version 1)\n(allow default)\n"), "{p}");
        assert!(
            p.contains(
                "(require-all (subpath \"/Users/a/proj\") (require-not (subpath \"/Users/a/proj/.git/hooks\")))"
            ),
            "{p}"
        );
        assert!(p.contains("(subpath \"/Users/a/.leeway/memory\")"), "{p}");
        assert!(p.contains("(deny file-read*\n  (subpath \"/Users/a/.ssh\")"), "{p}");
        assert!(p.contains("\"/Users/a/we\\\"ird\""), "quotes are escaped: {p}");
        assert!(!p.contains("network-outbound"), "{p}");
        assert_eq!(p.matches('(').count(), p.matches(')').count(), "balanced: {p}");
    }

    #[test]
    fn network_off_keeps_leeways_own_port() {
        let p = profile(&resolved(NetMode::Off));
        assert!(p.contains("(deny network-outbound\n  (require-all (remote ip \"*:*\") (require-not (require-any (remote ip \"localhost:5555\")))))"), "{p}");
        let mut r = resolved(NetMode::Off);
        r.loopback_ports.clear();
        assert!(profile(&r).contains("(deny network-outbound (remote ip \"*:*\"))"));
        assert_eq!(p.matches('(').count(), p.matches(')').count());
    }

    #[test]
    fn allowed_sites_go_through_the_proxy_port_only() {
        let mut r = resolved(NetMode::Allowlist);
        r.proxy_port = Some(6000);
        let p = profile(&r);
        assert!(
            p.contains("(require-not (require-any (remote ip \"localhost:5555\") (remote ip \"localhost:6000\")))"),
            "{p}"
        );
        assert_eq!(p.matches('(').count(), p.matches(')').count());
    }
}
