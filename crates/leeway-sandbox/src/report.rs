//! Notes for the model (and, through the tool result, the person) when a command ran into the sandbox.
//!
//! Each note is one line starting `[sandbox]`, added after the command's output. The kernel only tells the command
//! that a write failed ("Read-only file system", "Operation not permitted"), so the notes come from the error text:
//! a path in the error that the policy keeps read-only is named; a failed network lookup with the network off is
//! named as such; a secret path the command mentions is said to be hidden (reading one gives nothing, not an error).
//! With only some sites allowed, the proxy knows exactly which hosts it refused, and each is named.

use crate::net::Refused;
use crate::{Escape, NetMode, Resolved};
use std::path::{Path, PathBuf};

/// The prefix of every note; the app shows a tool call whose result has a `blocked` note as blocked by the sandbox.
pub const BLOCKED: &str = "[sandbox] blocked:";

const WRITE_ERRORS: &[&str] =
    &["Read-only file system", "Operation not permitted", "Permission denied", "EROFS", "EPERM", "EACCES"];
const NET_ERRORS: &[&str] = &[
    "Could not resolve host",
    "Temporary failure in name resolution",
    "Name or service not known",
    "nodename nor servname provided",
    "Network is unreachable",
    "getaddrinfo",
    "ENOTFOUND",
    "EAI_AGAIN",
    "Failed to connect to",
    "Couldn't connect to server",
    "failed to lookup address",
    "Could not resolve",
];

/// Paths named in one line of error text: quoted ones first, then words that start with `/` or `~/`.
fn paths_in(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (open, close) in [('\'', '\''), ('"', '"'), ('‘', '’'), ('`', '\'')] {
        let mut rest = line;
        while let Some(i) = rest.find(open) {
            let after = &rest[i + open.len_utf8()..];
            let Some(j) = after.find(close) else { break };
            let s = &after[..j];
            if s.starts_with('/') || s.starts_with("~/") {
                out.push(s.to_string());
            }
            rest = &after[j + close.len_utf8()..];
        }
    }
    for w in line.split_whitespace() {
        let w = w.trim_matches(|c: char| matches!(c, ':' | ',' | ';' | '(' | ')' | '\'' | '"' | '‘' | '’' | '`'));
        if (w.starts_with('/') || w.starts_with("~/")) && w.len() > 1 && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}

fn expand(r: &Resolved, p: &str, cwd: &Path) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => r.home.join(rest),
        None if Path::new(p).is_absolute() => PathBuf::from(p),
        None => cwd.join(p),
    }
}

/// The notes for one command: its text, what it printed, whether it failed, the folder it ran in, and the hosts its
/// proxy refused.
pub fn notes(
    r: &Resolved,
    command: &str,
    output: &str,
    failed: bool,
    cwd: &Path,
    refused: &[(String, Refused)],
) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    let push = |n: String, notes: &mut Vec<String>| {
        if !notes.contains(&n) && notes.len() < 4 {
            notes.push(n);
        }
    };
    if failed {
        for line in output.lines().take(4000) {
            if !WRITE_ERRORS.iter().any(|e| line.contains(e)) {
                continue;
            }
            for p in paths_in(line) {
                let path = expand(r, &p, cwd);
                let shown = r.show(&crate::real_path(&path));
                if r.hidden(&path) {
                    push(format!("{BLOCKED} {shown} is a secret commands can't read or change here"), &mut notes);
                } else if r.protected(&path) {
                    push(format!("{BLOCKED} write to {shown} (kept read-only even inside the folders this session can change)"), &mut notes);
                } else if !r.can_write(&path) {
                    push(
                        format!("{BLOCKED} write to {shown} (outside the folders this session can change)"),
                        &mut notes,
                    );
                }
            }
        }
        if r.network == NetMode::Off && NET_ERRORS.iter().any(|e| output.contains(e)) {
            push(format!("{BLOCKED} network access (the network is off in this session's sandbox)"), &mut notes);
        }
    }
    for (host, why) in refused.iter().take(3) {
        let why = match why {
            Refused::NotAllowed => "not in the allowed sites",
            Refused::Local => "it points to this computer or the local network",
        };
        push(format!("{BLOCKED} network access to {host} ({why})"), &mut notes);
    }
    if failed && refused.is_empty() && r.network == NetMode::Allowlist && NET_ERRORS.iter().any(|e| output.contains(e))
    {
        push(
            format!("{BLOCKED} network access outside the proxy (only HTTP and HTTPS through HTTPS_PROXY reach the allowed sites)"),
            &mut notes,
        );
    }
    // Reading a hidden file gives nothing rather than an error, so say so when the command names one.
    let home = r.home.display().to_string();
    let mut said = 0;
    for d in &r.deny_read {
        let shown = r.show(d);
        let raw = d.display().to_string();
        let mentioned = command.contains(&raw)
            || (shown.starts_with("~/")
                && (command.contains(&shown)
                    || command.contains(&shown.replacen('~', "$HOME", 1))
                    || command.contains(&shown.replacen('~', "${HOME}", 1))
                    || command.contains(&shown.replacen('~', &home, 1))));
        if mentioned && said < 2 {
            said += 1;
            push(
                format!(
                    "[sandbox] note: {shown} is hidden from commands in this session (it reads as empty or missing)"
                ),
                &mut notes,
            );
        }
    }
    if notes.iter().any(|n| n.starts_with(BLOCKED)) && r.escape == Escape::Ask {
        push(
            "[sandbox] If the task needs this, ask the person, or run the one command again with outside_sandbox: true \
             (they approve it first)."
                .into(),
            &mut notes,
        );
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Escape;

    fn r(root: &Path) -> Resolved {
        let home = root.join("home");
        Resolved {
            write: vec![home.join("proj"), root.join("tmp")],
            deny_write: vec![home.join("proj/.git/hooks")],
            deny_read: vec![home.join(".ssh")],
            network: NetMode::Off,
            allow: vec![],
            loopback_ports: vec![],
            proxy_port: None,
            relay: vec![],
            session_tmp: root.join("tmp"),
            escape: Escape::Ask,
            home,
        }
    }

    #[test]
    fn names_writes_the_policy_blocks() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let r = r(&root);
        let h = r.home.display().to_string();
        let out = format!(
            "touch: cannot touch '{h}/.bashrc': Read-only file system\n\
             bash: {h}/proj/.git/hooks/pre-commit: Read-only file system\n\
             touch: cannot touch '{h}/proj/ok': Permission denied\n"
        );
        let n = notes(&r, "touch ~/.bashrc", &out, true, &r.home.join("proj"), &[]);
        assert_eq!(n[0], "[sandbox] blocked: write to ~/.bashrc (outside the folders this session can change)");
        assert_eq!(n[1], "[sandbox] blocked: write to ~/proj/.git/hooks/pre-commit (kept read-only even inside the folders this session can change)");
        assert!(n[2].contains("outside_sandbox: true"), "{n:?}");
        assert_eq!(n.len(), 3, "a writable path is not blamed on the sandbox: {n:?}");
        assert!(notes(&r, "x", &out, false, &r.home, &[]).is_empty(), "no notes when the command worked");
    }

    #[test]
    fn names_network_and_hidden_secrets() {
        let d = tempfile::tempdir().unwrap();
        let mut r = r(d.path());
        r.escape = Escape::Never;
        let n =
            notes(&r, "curl https://example.com", "curl: (6) Could not resolve host: example.com", true, &r.home, &[]);
        assert_eq!(n, vec!["[sandbox] blocked: network access (the network is off in this session's sandbox)"]);
        let n = notes(&r, "cat $HOME/.ssh/id_rsa", "", false, &r.home, &[]);
        assert_eq!(
            n,
            vec!["[sandbox] note: ~/.ssh is hidden from commands in this session (it reads as empty or missing)"]
        );
        r.network = NetMode::All;
        assert!(notes(&r, "curl x", "Could not resolve host", true, &r.home, &[]).is_empty());
        r.network = NetMode::Allowlist;
        let refused = vec![("evil.test".to_string(), Refused::NotAllowed), ("db.lan".to_string(), Refused::Local)];
        let n = notes(
            &r,
            "curl https://evil.test",
            "curl: (56) CONNECT tunnel failed, response 403",
            true,
            &r.home,
            &refused,
        );
        assert_eq!(
            n,
            vec![
                "[sandbox] blocked: network access to evil.test (not in the allowed sites)",
                "[sandbox] blocked: network access to db.lan (it points to this computer or the local network)",
            ]
        );
        let n = notes(&r, "ssh git@github.com", "ssh: Could not resolve hostname github.com", true, &r.home, &[]);
        assert!(n[0].contains("outside the proxy"), "{n:?}");
    }

    #[test]
    fn finds_paths_in_error_lines() {
        assert_eq!(paths_in("mkdir: cannot create directory ‘/etc/x’: Permission denied"), vec!["/etc/x"]);
        assert_eq!(paths_in("PermissionError: [Errno 13] Permission denied: '/usr/lib/a'"), vec!["/usr/lib/a"]);
        assert_eq!(paths_in("bash: /x/y: Read-only file system"), vec!["/x/y"]);
        assert_eq!(paths_in("error: EROFS: read-only file system, open '/a/b'"), vec!["/a/b"]);
    }
}
