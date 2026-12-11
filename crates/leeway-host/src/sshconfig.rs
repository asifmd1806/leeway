//! Reading the hosts an OpenSSH config file names, so Settings > SSH hosts can add the person's own hosts without
//! retyping them (its Import from SSH config). Only what Settings shows is read: each `Host` alias that names one host (no `*`, `?` or `!`), with
//! the first `HostName`, `User`, `Port`, `IdentityFile` and `ProxyJump` given for it. `Include` is followed
//! (relative paths from `~/.ssh`, `*` in the file name); `Match` blocks are skipped. `ssh` itself still reads the
//! files whole when it connects, so anything not read here still applies.

use std::path::{Path, PathBuf};

/// A host named in an ssh config file.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ConfigHost {
    pub name: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

/// The person's own `~/.ssh/config`.
pub fn user_config() -> PathBuf {
    crate::home_dir().join(".ssh").join("config")
}

/// The hosts `path` names, in the order they first appear. A missing file is none.
pub fn hosts(path: &Path) -> Vec<ConfigHost> {
    let mut out = Vec::new();
    read(path, &mut out, 0);
    out
}

/// The hosts in config text (for tests and for a file already read).
pub fn parse(text: &str) -> Vec<ConfigHost> {
    let mut out = Vec::new();
    parse_into(text, &mut out, 0);
    out
}

fn read(path: &Path, out: &mut Vec<ConfigHost>, depth: usize) {
    if depth > 8 {
        return;
    }
    if let Ok(text) = std::fs::read_to_string(path) {
        parse_into(&text, out, depth);
    }
}

/// A line as keyword and arguments: `Key value`, `Key=value` or `Key = value`; arguments may be double-quoted.
fn split(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let key = line[..end].to_ascii_lowercase();
    let rest = line[end..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let mut args = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in rest.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    args.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        args.push(cur);
    }
    Some((key, args))
}

fn parse_into(text: &str, out: &mut Vec<ConfigHost>, depth: usize) {
    // The aliases the current block names; empty in a Match block or before the first Host.
    let mut current: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some((key, args)) = split(line) else {
            continue;
        };
        match key.as_str() {
            "host" => {
                current = args
                    .into_iter()
                    .filter(|a| !a.contains(['*', '?', '!']) && !a.is_empty())
                    .collect();
                for name in &current {
                    if !out.iter().any(|h| h.name == *name) {
                        out.push(ConfigHost {
                            name: name.clone(),
                            ..Default::default()
                        });
                    }
                }
            }
            "match" => current.clear(),
            "include" => {
                for pattern in args {
                    for file in expand(&pattern) {
                        read(&file, out, depth + 1);
                    }
                }
            }
            _ => {
                let Some(value) = args.into_iter().next() else {
                    continue;
                };
                for name in &current {
                    let Some(h) = out.iter_mut().find(|h| h.name == *name) else {
                        continue;
                    };
                    match key.as_str() {
                        "hostname" if h.hostname.is_none() => h.hostname = Some(value.clone()),
                        "user" if h.user.is_none() => h.user = Some(value.clone()),
                        "port" if h.port.is_none() => h.port = value.parse().ok(),
                        "identityfile" if h.identity_file.is_none() => {
                            h.identity_file = Some(value.clone())
                        }
                        "proxyjump" if h.proxy_jump.is_none() => h.proxy_jump = Some(value.clone()),
                        _ => {}
                    }
                }
            }
        }
    }
}

/// The files an `Include` pattern names: `~` is the home folder, a relative path is in `~/.ssh`, and `*` or `?` in
/// the last part matches file names there.
fn expand(pattern: &str) -> Vec<PathBuf> {
    let home = crate::home_dir();
    let p = if let Some(rest) = pattern.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(pattern).is_absolute() {
        PathBuf::from(pattern)
    } else {
        home.join(".ssh").join(pattern)
    };
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![p];
    }
    let Some(dir) = p.parent() else { return vec![] };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| glob(&name, &e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// `*` and `?` matching, as ssh uses for file names.
fn glob(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    go(&p, &n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_their_first_values() {
        let text = r#"
# comment
Host *
  User everyone
Host gpu gpu-alt *.lan
  HostName 10.0.0.5
  User=me
  Port = 2222
  IdentityFile "~/.ssh/my key"
Host gpu
  User later
  ProxyJump jump
Match host web
  User matched
Host !nope web
  hostname web.example.com
"#;
        let h = parse(text);
        assert_eq!(
            h.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
            ["gpu", "gpu-alt", "web"]
        );
        assert_eq!(h[0].hostname.as_deref(), Some("10.0.0.5"));
        assert_eq!(h[0].user.as_deref(), Some("me"));
        assert_eq!(h[0].port, Some(2222));
        assert_eq!(h[0].identity_file.as_deref(), Some("~/.ssh/my key"));
        assert_eq!(h[0].proxy_jump.as_deref(), Some("jump"));
        assert_eq!(h[1].user.as_deref(), Some("me"));
        assert_eq!(
            (h[2].hostname.as_deref(), h[2].user.as_deref()),
            (Some("web.example.com"), None)
        );
    }

    #[test]
    fn globs() {
        assert!(
            glob("*.conf", "a.conf")
                && glob("h?st", "host")
                && !glob("*.conf", "a.txt")
                && glob("*", "")
        );
    }

    #[test]
    fn includes_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("conf.d")).unwrap();
        std::fs::write(dir.path().join("conf.d/a.conf"), "Host inc\n  User x\n").unwrap();
        std::fs::write(
            dir.path().join("main"),
            format!("Include {}/conf.d/*.conf\nHost top\n", dir.path().display()),
        )
        .unwrap();
        let h = hosts(&dir.path().join("main"));
        assert_eq!(
            h.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
            ["inc", "top"]
        );
        assert!(hosts(&dir.path().join("missing")).is_empty());
    }
}
