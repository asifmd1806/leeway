//! SSH hosts the person added in Leeway (Settings > SSH hosts), and the hosts their own `~/.ssh/config` names.
//!
//! Leeway's hosts are kept in `~/.leeway/hosts.json`:
//!
//! ```json
//! {
//!   "hosts": [
//!     {"name": "gpu", "hostname": "10.0.0.5", "user": "me", "port": 2222, "identity_file": "~/.ssh/id_ed25519"},
//!     {"name": "build", "hostname": "build.example.com", "user": "ci", "auth": "password"}
//!   ],
//!   "downloads": "https://example.com/leeway/v{version}"
//! }
//! ```
//!
//! Every save also writes `~/.leeway/ssh/config`, an OpenSSH config file that `ssh` is given with `-F` (see
//! [`crate::ssh::options`]): a `Host` block for each of Leeway's hosts first, then the person's own `~/.ssh/config`
//! and the system's `/etc/ssh/ssh_config`, included whole. OpenSSH takes the first value it finds for each option, so a
//! field set in Leeway wins and everything else (keys, the agent, `ProxyJump`, known hosts) comes from the person's
//! own files, as it would without Leeway. A host from `~/.ssh/config` that is edited in Leeway gets a block of the same
//! name holding only the changed fields.
//!
//! A password is never in these files: it is kept in the system's keyring by the app, and `ssh` gets it from the app
//! itself, run as its `SSH_ASKPASS` program (see [`crate::ssh::options`]).

use crate::sshconfig::{self, ConfigHost};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// How `ssh` signs in to a host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    /// Keys: the identity file when one is set, else the agent and the default keys, as `ssh` decides.
    #[default]
    Key,
    /// A password kept in the system's keyring.
    Password,
}

/// One host as Leeway keeps it. Fields left out come from `~/.ssh/config`, or are `ssh`'s defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEntry {
    /// The name Leeway and `ssh` know it by: a `Host` alias (`gpu`), or the address itself.
    pub name: String,
    /// The address `ssh` connects to; None: the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// The private key file, as a path on this computer (`~` allowed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    /// Hosts to go through first, as `ssh -J` takes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_jump: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub auth: Auth,
}

fn is_default(a: &Auth) -> bool {
    *a == Auth::Key
}

/// `~/.leeway/hosts.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HostsFile {
    #[serde(default)]
    pub hosts: Vec<HostEntry>,
    /// Where SSH hosts download Leeway from, with `{version}` for the version; None: the release on GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<String>,
    /// Keys written by a newer Leeway, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Leeway's own folder: `LEEWAY_HOME`, or `~/.leeway`.
pub fn leeway_home() -> PathBuf {
    match std::env::var_os("LEEWAY_HOME") {
        Some(h) if !h.is_empty() => PathBuf::from(h),
        _ => crate::home_dir().join(".leeway"),
    }
}

/// Where Leeway's hosts are kept.
pub fn path() -> PathBuf {
    leeway_home().join("hosts.json")
}

/// The OpenSSH config file written from them, which `ssh` is given with `-F`.
pub fn config_path() -> PathBuf {
    leeway_home().join("ssh").join("config")
}

/// A host as a row in Settings: what Leeway keeps for it, what `~/.ssh/config` says, and what `ssh` will use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HostRow {
    pub name: String,
    /// Leeway keeps an entry for it (added here, or a `~/.ssh/config` host edited here).
    pub leeway: bool,
    /// `~/.ssh/config` names it.
    pub ssh_config: bool,
    /// What `ssh` will use: Leeway's fields first, then `~/.ssh/config`'s.
    pub hostname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_jump: Option<String>,
    pub auth: Auth,
    /// Leeway's own fields, for the edit form (empty for a host only in `~/.ssh/config`).
    pub entry: HostEntry,
}

impl HostsFile {
    /// Read `path`; a missing file is no hosts.
    pub fn load_from(path: &Path) -> Result<HostsFile, String> {
        match std::fs::read_to_string(path) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HostsFile::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn load() -> Result<HostsFile, String> {
        Self::load_from(&path())
    }

    /// Write the hosts file and the ssh config file beside it (see the module's comment).
    pub fn save(&self) -> Result<(), String> {
        self.save_to(&path(), &config_path())
    }

    pub fn save_to(&self, hosts: &Path, config: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_private(hosts, text.as_bytes())?;
        write_private(config, self.ssh_config().as_bytes())
    }

    pub fn get(&self, name: &str) -> Option<&HostEntry> {
        self.hosts
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
    }

    /// Add a host, or change the one named `original` (renaming it when the name differs). Returns it as kept.
    pub fn upsert(
        &mut self,
        entry: &HostEntry,
        original: Option<&str>,
    ) -> Result<HostEntry, String> {
        let e = checked(entry)?;
        let taken = self
            .hosts
            .iter()
            .position(|h| h.name.eq_ignore_ascii_case(&e.name));
        let at = original.and_then(|o| {
            self.hosts
                .iter()
                .position(|h| h.name.eq_ignore_ascii_case(o))
        });
        match (at, taken) {
            (Some(i), Some(j)) if i != j => {
                return Err(format!("there is already a host named {}", e.name))
            }
            (None, Some(_)) if original.is_none_or(|o| !o.eq_ignore_ascii_case(&e.name)) => {
                return Err(format!("there is already a host named {}", e.name))
            }
            _ => {}
        }
        match at.or(taken) {
            Some(i) => self.hosts[i] = e.clone(),
            None => self.hosts.push(e.clone()),
        }
        Ok(e)
    }

    /// Take a host off Leeway's list. Returns whether it was there.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.hosts.len();
        self.hosts.retain(|h| !h.name.eq_ignore_ascii_case(name));
        self.hosts.len() != before
    }

    /// The rows for Settings: Leeway's hosts in their order, each with what `config` gives for the fields it leaves
    /// empty. A host only in `config` isn't one of them until it is added (see [`HostsFile::importable`]).
    pub fn rows(&self, config: &[ConfigHost]) -> Vec<HostRow> {
        self.hosts
            .iter()
            .map(|e| {
                let c = config.iter().find(|c| c.name.eq_ignore_ascii_case(&e.name));
                row(Some(e), c, &e.name)
            })
            .collect()
    }

    /// The hosts `config` names that Leeway doesn't keep yet: Settings' Import from SSH config.
    pub fn importable<'a>(&self, config: &'a [ConfigHost]) -> Vec<&'a ConfigHost> {
        config
            .iter()
            .filter(|c| self.get(&c.name).is_none())
            .collect()
    }

    /// The OpenSSH config text for `-F` (see the module's comment).
    pub fn ssh_config(&self) -> String {
        let mut s = String::from(
            "# Written by Leeway from hosts.json beside this folder. Edits here are replaced.\n\n",
        );
        for h in &self.hosts {
            let fields = [
                ("HostName", h.hostname.clone()),
                ("User", h.user.clone()),
                ("Port", h.port.map(|p| p.to_string())),
                ("IdentityFile", h.identity_file.clone()),
                ("ProxyJump", h.proxy_jump.clone()),
            ];
            s.push_str(&format!("Host {}\n", h.name));
            for (k, v) in fields {
                if let Some(v) = v {
                    s.push_str(&format!("  {k} {}\n", config_value(&v)));
                }
            }
            if h.identity_file.is_some() {
                s.push_str("  IdentitiesOnly yes\n");
            }
            if h.auth == Auth::Password {
                s.push_str("  PreferredAuthentications password,keyboard-interactive\n");
            }
            s.push('\n');
        }
        s.push_str("# The person's own settings, then the system's, for everything not set above.\nMatch all\n");
        s.push_str("Include ~/.ssh/config\n");
        if Path::new("/etc/ssh/ssh_config").exists() {
            s.push_str("Include /etc/ssh/ssh_config\n");
        }
        s
    }
}

fn row(e: Option<&HostEntry>, c: Option<&ConfigHost>, name: &str) -> HostRow {
    let pick = |a: Option<String>, b: Option<String>| a.or(b);
    let hostname = pick(
        e.and_then(|e| e.hostname.clone()),
        c.and_then(|c| c.hostname.clone()),
    )
    .unwrap_or_else(|| name.to_string());
    HostRow {
        name: e
            .map(|e| e.name.clone())
            .or_else(|| c.map(|c| c.name.clone()))
            .unwrap_or_else(|| name.to_string()),
        leeway: e.is_some(),
        ssh_config: c.is_some(),
        hostname,
        user: pick(
            e.and_then(|e| e.user.clone()),
            c.and_then(|c| c.user.clone()),
        ),
        port: e.and_then(|e| e.port).or(c.and_then(|c| c.port)),
        identity_file: pick(
            e.and_then(|e| e.identity_file.clone()),
            c.and_then(|c| c.identity_file.clone()),
        ),
        proxy_jump: pick(
            e.and_then(|e| e.proxy_jump.clone()),
            c.and_then(|c| c.proxy_jump.clone()),
        ),
        auth: e.map(|e| e.auth).unwrap_or_default(),
        entry: e.cloned().unwrap_or_else(|| HostEntry {
            name: name.to_string(),
            ..Default::default()
        }),
    }
}

/// Every host Leeway keeps, with what `~/.ssh/config` gives.
pub fn list() -> Result<Vec<HostRow>, String> {
    let file = HostsFile::load()?;
    Ok(file.rows(&sshconfig::hosts(&sshconfig::user_config())))
}

/// The entry Leeway keeps for the host `target` reaches (`gpu`, `me@gpu`, `ssh://me@gpu:2222`), if any. Reads the
/// hosts file each time; it is small.
pub fn entry_for(target: &str) -> Option<HostEntry> {
    let name = host_part(target);
    HostsFile::load().ok()?.get(name).cloned()
}

/// The host in an `ssh` destination: without `ssh://`, the user and the port.
pub fn host_part(target: &str) -> &str {
    let t = target.strip_prefix("ssh://").unwrap_or(target);
    let t = t.rsplit_once('@').map(|(_, h)| h).unwrap_or(t);
    let t = t.split('/').next().unwrap_or(t);
    if let Some(rest) = t.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    match t.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && p.chars().all(|c| c.is_ascii_digit()) => h,
        _ => t,
    }
}

/// A value for the ssh config file: quoted when it has spaces.
fn config_value(v: &str) -> String {
    if v.contains(char::is_whitespace) {
        format!("\"{v}\"")
    } else {
        v.to_string()
    }
}

fn clean(field: &str, v: &Option<String>) -> Result<Option<String>, String> {
    let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if v.chars().any(|c| c.is_control() || c == '"') {
        return Err(format!(
            "the {field} can't have quotes or control characters in it"
        ));
    }
    if v.len() > 1024 {
        return Err(format!("the {field} is too long"));
    }
    Ok(Some(v.to_string()))
}

fn plain(field: &str, v: &Option<String>, extra: &str) -> Result<Option<String>, String> {
    let v = clean(field, v)?;
    if let Some(s) = &v {
        if s.starts_with('-') {
            return Err(format!("the {field} can't start with -"));
        }
        if let Some(c) = s
            .chars()
            .find(|c| !(c.is_ascii_alphanumeric() || "._-".contains(*c) || extra.contains(*c)))
        {
            return Err(format!("the {field} can't have {c:?} in it"));
        }
    }
    Ok(v)
}

/// A host as it is kept: trimmed, every field checked so it can't break the ssh config file or reach `ssh` as an
/// option.
pub fn checked(e: &HostEntry) -> Result<HostEntry, String> {
    let name = e.name.trim();
    if name.is_empty() {
        return Err("give the host a name".into());
    }
    let name = plain("name", &Some(name.to_string()), "")?.unwrap_or_default();
    if name.len() > 100 {
        return Err("the name is too long".into());
    }
    let port = match e.port {
        Some(0) => return Err("the port must be between 1 and 65535".into()),
        p => p,
    };
    Ok(HostEntry {
        name,
        hostname: plain("host name", &e.hostname, ":%[]")?,
        user: plain("user", &e.user, "@\\$")?,
        port,
        identity_file: clean("identity file", &e.identity_file)?,
        proxy_jump: plain("jump host", &e.proxy_jump, "@:,[]%")?,
        auth: e.auth,
    })
}

/// Write a file only its owner can read, through a temporary file so a crash never leaves half a file.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        use std::io::Write;
        let mut f = opts.open(&tmp).map_err(err)?;
        f.write_all(bytes).map_err(err)?;
    }
    std::fs::rename(&tmp, path).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> HostEntry {
        HostEntry {
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn hosts_are_checked() {
        let ok = checked(&HostEntry {
            name: " gpu ".into(),
            hostname: Some("10.0.0.5".into()),
            user: Some("me".into()),
            port: Some(2222),
            identity_file: Some("~/.ssh/my key".into()),
            proxy_jump: Some("me@jump:22".into()),
            auth: Auth::Key,
        })
        .unwrap();
        assert_eq!(ok.name, "gpu");
        for bad in [
            HostEntry {
                name: "".into(),
                ..Default::default()
            },
            HostEntry {
                name: "a b".into(),
                ..Default::default()
            },
            HostEntry {
                name: "-oProxyCommand=x".into(),
                ..Default::default()
            },
            HostEntry {
                name: "*".into(),
                ..Default::default()
            },
            HostEntry {
                name: "x".into(),
                hostname: Some("h\nProxyCommand sh".into()),
                ..Default::default()
            },
            HostEntry {
                name: "x".into(),
                user: Some("-l".into()),
                ..Default::default()
            },
            HostEntry {
                name: "x".into(),
                identity_file: Some("a\"b".into()),
                ..Default::default()
            },
            HostEntry {
                name: "x".into(),
                port: Some(0),
                ..Default::default()
            },
        ] {
            assert!(checked(&bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            checked(&HostEntry {
                name: "x".into(),
                user: Some("  ".into()),
                ..Default::default()
            })
            .unwrap()
            .user,
            None
        );
    }

    #[test]
    fn adding_renaming_and_removing() {
        let mut f = HostsFile::default();
        f.upsert(&entry("a"), None).unwrap();
        assert!(f.upsert(&entry("A"), None).is_err());
        f.upsert(&entry("b"), None).unwrap();
        assert!(f.upsert(&entry("b"), Some("a")).is_err());
        f.upsert(
            &HostEntry {
                name: "c".into(),
                port: Some(22),
                ..Default::default()
            },
            Some("a"),
        )
        .unwrap();
        assert_eq!(
            f.hosts.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
            ["c", "b"]
        );
        f.upsert(
            &HostEntry {
                name: "c".into(),
                port: Some(23),
                ..Default::default()
            },
            Some("c"),
        )
        .unwrap();
        assert_eq!(f.get("C").unwrap().port, Some(23));
        assert!(f.remove("b") && !f.remove("b"));
    }

    #[test]
    fn the_ssh_config_puts_leeway_first_then_includes_the_persons_own() {
        let f = HostsFile {
            hosts: vec![
                HostEntry {
                    name: "gpu".into(),
                    hostname: Some("10.0.0.5".into()),
                    identity_file: Some("~/my key".into()),
                    ..Default::default()
                },
                HostEntry {
                    name: "pw".into(),
                    auth: Auth::Password,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let s = f.ssh_config();
        assert!(s.contains("Host gpu\n  HostName 10.0.0.5\n  IdentityFile \"~/my key\"\n  IdentitiesOnly yes\n"), "{s}");
        assert!(
            s.contains("Host pw\n  PreferredAuthentications password,keyboard-interactive\n"),
            "{s}"
        );
        let inc = s.find("Include ~/.ssh/config").unwrap();
        assert!(s.find("Match all").unwrap() < inc && s.find("Host pw").unwrap() < inc);
    }

    #[test]
    fn rows_merge_leeway_and_ssh_config() {
        let config = vec![
            ConfigHost {
                name: "gpu".into(),
                hostname: Some("gpu.lan".into()),
                user: Some("ubuntu".into()),
                port: Some(2200),
                ..Default::default()
            },
            ConfigHost {
                name: "web".into(),
                ..Default::default()
            },
        ];
        let f = HostsFile {
            hosts: vec![
                HostEntry {
                    name: "mine".into(),
                    hostname: Some("1.2.3.4".into()),
                    ..Default::default()
                },
                HostEntry {
                    name: "gpu".into(),
                    user: Some("me".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let rows = f.rows(&config);
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["mine", "gpu"]
        );
        let names: Vec<&str> = f
            .importable(&config)
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, ["web"]);
        assert_eq!(
            (
                rows[1].user.as_deref(),
                rows[1].hostname.as_str(),
                rows[1].port
            ),
            (Some("me"), "gpu.lan", Some(2200))
        );
        assert!(rows[1].leeway && rows[1].ssh_config && !rows[0].ssh_config);
    }

    #[test]
    fn the_host_in_a_destination() {
        for (t, h) in [
            ("gpu", "gpu"),
            ("me@gpu", "gpu"),
            ("ssh://me@gpu:2222", "gpu"),
            ("me@[fe80::1]", "fe80::1"),
            ("a@b@c", "c"),
        ] {
            assert_eq!(host_part(t), h, "{t}");
        }
    }

    #[test]
    fn saving_writes_both_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut f = HostsFile::default();
        f.upsert(&entry("box"), None).unwrap();
        let (h, c) = (dir.path().join("hosts.json"), dir.path().join("ssh/config"));
        f.save_to(&h, &c).unwrap();
        assert_eq!(HostsFile::load_from(&h).unwrap().hosts, f.hosts);
        assert!(std::fs::read_to_string(&c).unwrap().contains("Host box\n"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&h).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
