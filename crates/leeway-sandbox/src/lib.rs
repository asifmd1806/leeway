//! Leeway's sandbox: the operating system itself limits what the model's commands can touch.
//!
//! The permission mode decides *whether* a tool call runs; the sandbox decides *what a running command can reach*:
//! which files it may change, which secrets it can't read, and whether it reaches the network. It holds whatever
//! the model was talked into, because the limits are enforced by the kernel, not by Leeway reading the command.
//!
//! * [`Policy`]: the `sandbox` object of `config.json`, with presets (see [`policy`]).
//! * [`Vars`]: one session's folders; [`Vars::resolve`] turns a policy into absolute paths ([`Resolved`]).
//! * [`backend`]: what enforces it here: macOS Seatbelt (`sandbox-exec`) or Linux bubblewrap (`bwrap`).
//! * [`Resolved::command`]: the one way to start a sandboxed program.
//! * [`report`]: short notes for the model and the person when a command ran into the sandbox.
//!
//! Not covered: what Leeway does itself (model providers, HTTP MCP servers, git snapshots), programs the person
//! runs (terminals, hooks, panels), and, for now, stdio MCP servers.

pub mod bwrap;
pub mod net;
pub mod policy;
pub mod report;
pub mod seatbelt;

pub use policy::{Escape, Files, NetMode, Network, Policy, Preset, Unavailable, DEFAULT_SITES};

use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// One session's folders, which fill in a policy's placeholders.
#[derive(Clone, Debug, Default)]
pub struct Vars {
    pub home: PathBuf,
    /// Leeway's own folder (`~/.leeway` or `$LEEWAY_HOME`).
    pub leeway: PathBuf,
    pub workdir: PathBuf,
    pub source_dirs: Vec<PathBuf>,
    /// The session's temporary folder (created when resolved); commands get it as `TMPDIR`.
    pub session_tmp: PathBuf,
    /// The memory folder, when memory is on (created when resolved).
    pub memory: Option<PathBuf>,
    /// Ports on 127.0.0.1 commands may reach with the network off (Leeway's MCP code-mode endpoint).
    pub loopback_ports: Vec<u16>,
}

/// A policy turned into absolute paths for one session.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub write: Vec<PathBuf>,
    pub deny_write: Vec<PathBuf>,
    pub deny_read: Vec<PathBuf>,
    pub network: NetMode,
    /// With [`NetMode::Allowlist`]: the sites commands may reach.
    pub allow: Vec<String>,
    pub loopback_ports: Vec<u16>,
    /// The port of the command's proxy on 127.0.0.1, once started ([`Resolved::start_net`]).
    pub proxy_port: Option<u16>,
    /// Linux: ports the relay inside the command's network namespace carries out, each to a unix socket.
    pub relay: Vec<(u16, PathBuf)>,
    pub session_tmp: PathBuf,
    pub escape: Escape,
    /// The home folder, to show paths as `~/...`.
    pub home: PathBuf,
}

/// The system's temporary folders.
fn system_tmp() -> Vec<PathBuf> {
    let t = std::env::temp_dir();
    // On macOS the per-user temporary folder (`/var/folders/../T`) sits beside the per-user cache folder (`C`) that
    // compilers and Xcode's tools write to: take their parent.
    let t = match t.parent() {
        Some(parent) if cfg!(target_os = "macos") && t.file_name().is_some_and(|n| n == "T") => parent.to_path_buf(),
        _ => t,
    };
    let mut v = vec![t];
    if cfg!(unix) {
        v.push(PathBuf::from("/tmp"));
    }
    v
}

/// `p` without `.` and `..` parts, as written (no file system access).
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `p` with its longest existing part resolved through symlinks (`/tmp` is `/private/tmp` on macOS), so it matches
/// the paths the kernel checks.
pub fn real_path(p: &Path) -> PathBuf {
    let p = lexical(p);
    let mut tail: Vec<OsString> = Vec::new();
    let mut head = p.clone();
    loop {
        if let Ok(r) = std::fs::canonicalize(&head) {
            let mut out = r;
            for t in tail.iter().rev() {
                out.push(t);
            }
            return out;
        }
        match (head.file_name().map(OsStr::to_os_string), head.parent().map(Path::to_path_buf)) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                head = parent;
            }
            _ => return p,
        }
    }
}

impl Vars {
    /// Fill in one entry of a list: placeholders, `~`, and (for `{source_dirs}` and `{tmp}`) one path each.
    pub fn expand(&self, entry: &str) -> Vec<PathBuf> {
        let entry = entry.trim();
        if entry.is_empty() {
            return vec![];
        }
        let (head, rest) = match entry.find('}') {
            Some(i) if entry.starts_with('{') => (&entry[..=i], &entry[i + 1..]),
            _ => ("", entry),
        };
        let bases: Vec<PathBuf> = match head {
            "" => {
                if rest == "~" {
                    return vec![self.home.clone()];
                } else if let Some(r) = rest.strip_prefix("~/") {
                    return vec![self.home.join(r)];
                } else if Path::new(rest).is_absolute() {
                    return vec![PathBuf::from(rest)];
                }
                // A relative path is taken in the working folder.
                return vec![self.workdir.join(rest)];
            }
            "{home}" => vec![self.home.clone()],
            "{leeway}" => vec![self.leeway.clone()],
            "{workdir}" => vec![self.workdir.clone()],
            "{source_dirs}" => self.source_dirs.clone(),
            "{session_tmp}" => vec![self.session_tmp.clone()],
            "{memory}" => self.memory.iter().cloned().collect(),
            "{tmp}" => system_tmp(),
            _ => vec![],
        };
        let rest = rest.trim_start_matches('/');
        bases.into_iter().map(|b| if rest.is_empty() { b } else { b.join(rest) }).collect()
    }

    fn expand_all(&self, list: &[String]) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for e in list {
            for p in self.expand(e) {
                let p = real_path(&p);
                if p.is_absolute() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        out
    }

    /// The policy (presets filled in) as absolute paths for this session. Creates the session's temporary folder
    /// and the memory folder, so they can be made writable.
    pub fn resolve(&self, policy: &Policy) -> Resolved {
        let p = policy.effective();
        let _ = std::fs::create_dir_all(&self.session_tmp);
        if let Some(m) = &self.memory {
            let _ = std::fs::create_dir_all(m);
        }
        Resolved {
            write: self.expand_all(&p.filesystem.write),
            deny_write: self.expand_all(&p.filesystem.deny_write),
            deny_read: self.expand_all(&p.filesystem.deny_read),
            network: p.network.mode,
            allow: p.network.allow.clone(),
            loopback_ports: self.loopback_ports.clone(),
            proxy_port: None,
            relay: vec![],
            session_tmp: real_path(&self.session_tmp),
            escape: p.escape,
            home: self.home.clone(),
        }
    }
}

fn depth(p: &Path) -> usize {
    p.components().count()
}

impl Resolved {
    /// Whether a command may change `path`: the most specific entry of `write` and `deny_write` that holds it
    /// decides (a tie goes to `deny_write`), and nothing outside `write` is writable.
    pub fn can_write(&self, path: &Path) -> bool {
        let path = real_path(path);
        let best_write = self.write.iter().filter(|w| path.starts_with(w)).map(|w| depth(w)).max();
        let best_deny = self.deny_write.iter().filter(|d| path.starts_with(d)).map(|d| depth(d)).max();
        match (best_write, best_deny) {
            (Some(w), Some(d)) => w > d,
            (Some(_), None) => true,
            _ => false,
        }
    }

    /// Whether `path` is kept from commands (a secret).
    pub fn hidden(&self, path: &Path) -> bool {
        let path = real_path(path);
        self.deny_read.iter().any(|d| path.starts_with(d))
    }

    /// Whether `path` is inside a writable folder but kept read-only there.
    pub fn protected(&self, path: &Path) -> bool {
        let path = real_path(path);
        !self.can_write(&path) && self.write.iter().any(|w| path.starts_with(w))
    }

    /// `path` for display, with the home folder as `~`.
    pub fn show(&self, path: &Path) -> String {
        let home = real_path(&self.home);
        match path.strip_prefix(&home) {
            Ok(r) if r.as_os_str().is_empty() => "~".into(),
            Ok(r) => format!("~/{}", r.display()),
            Err(_) => path.display().to_string(),
        }
    }

    /// A `Command` that runs `program` with `args` inside the sandbox. Set its working folder, environment and
    /// stdio as for the program itself.
    pub fn command<I, S>(&self, backend: &Backend, program: impl AsRef<OsStr>, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        match backend {
            Backend::Seatbelt { program: exec } => {
                let mut c = Command::new(exec);
                c.arg("-p").arg(seatbelt::profile(self)).arg("--").arg(program).args(args);
                c
            }
            Backend::Bubblewrap { program: exec, disable_userns } => {
                let mut c = Command::new(exec);
                c.args(bwrap::args(self, *disable_userns)).arg("--");
                match net::helper().filter(|_| !self.relay.is_empty()) {
                    Some(helper) => c.arg(helper).args(net::relay_args(&self.relay)).arg(program).args(args),
                    None => c.arg(program).args(args),
                };
                c
            }
        }
    }

    /// Start what the command's network needs before it runs, and fill in [`Resolved::proxy_port`] and
    /// [`Resolved::relay`]: with only some sites allowed, the proxy; on Linux with the network not fully on, the
    /// forwards to Leeway's code-mode ports. Keep the result until the command is done.
    pub fn start_net(&mut self, backend: &Backend) -> std::io::Result<Option<net::Net>> {
        let linux = matches!(backend, Backend::Bubblewrap { .. });
        let mut started = net::Net { proxy: None, forwards: vec![] };
        if self.network == NetMode::Allowlist {
            let p = net::Proxy::start(self.allow.clone(), linux)?;
            self.proxy_port = Some(p.port);
            if let Some(s) = &p.socket {
                self.relay.push((p.port, s.clone()));
            }
            started.proxy = Some(p);
        }
        if linux && self.network != NetMode::All {
            for &port in &self.loopback_ports {
                let f = net::Forward::start(port)?;
                self.relay.push((port, f.socket.clone()));
                started.forwards.push(f);
            }
        }
        Ok((started.proxy.is_some() || !started.forwards.is_empty()).then_some(started))
    }

    /// The variables a command needs for its network: the proxy, when there is one.
    pub fn net_env(&self) -> Vec<(String, String)> {
        self.proxy_port.map(net::proxy_env).unwrap_or_default()
    }
}

/// What enforces the sandbox on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backend {
    /// macOS Seatbelt, through `sandbox-exec`.
    Seatbelt { program: PathBuf },
    /// Linux bubblewrap. `disable_userns` when this bwrap can stop commands making user namespaces of their own.
    Bubblewrap { program: PathBuf, disable_userns: bool },
}

impl Backend {
    pub fn label(&self) -> &'static str {
        match self {
            Backend::Seatbelt { .. } => "macOS Seatbelt",
            Backend::Bubblewrap { .. } => "bubblewrap",
        }
    }
}

/// Why the sandbox can't run here, and what would fix it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub reason: String,
    pub fix: Option<String>,
}

/// What the Settings pane and `leeway sandbox check` show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    pub available: bool,
    /// `seatbelt`, `bubblewrap` or `none`.
    pub backend: &'static str,
    /// "macOS Seatbelt", "bubblewrap", or why it can't run.
    pub label: String,
    pub fix: Option<String>,
}

/// The backend here, found once per process.
pub fn backend() -> Result<&'static Backend, &'static Problem> {
    static FOUND: OnceLock<Result<Backend, Problem>> = OnceLock::new();
    FOUND.get_or_init(detect).as_ref()
}

/// [`backend`] as a status line.
pub fn status() -> Status {
    match backend() {
        Ok(b) => Status {
            available: true,
            backend: match b {
                Backend::Seatbelt { .. } => "seatbelt",
                Backend::Bubblewrap { .. } => "bubblewrap",
            },
            label: b.label().into(),
            fix: None,
        },
        Err(p) => Status { available: false, backend: "none", label: p.reason.clone(), fix: p.fix.clone() },
    }
}

fn find_program(name: &str, also: &[&str]) -> Option<PathBuf> {
    for a in also {
        let p = PathBuf::from(a);
        if p.is_file() {
            return Some(p);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

/// Look for what can enforce the sandbox here, and check that it starts.
pub fn detect() -> Result<Backend, Problem> {
    if cfg!(target_os = "macos") {
        let Some(program) = find_program("sandbox-exec", &["/usr/bin/sandbox-exec"]) else {
            return Err(Problem { reason: "sandbox-exec is missing from this Mac".into(), fix: None });
        };
        let ok = Command::new(&program)
            .args(["-p", "(version 1)(allow default)", "--", "/usr/bin/true"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output();
        return match ok {
            Ok(o) if o.status.success() => Ok(Backend::Seatbelt { program }),
            Ok(o) => Err(Problem {
                reason: format!("Seatbelt can't start here: {}", first_line(&o.stderr)),
                fix: Some("Leeway can't sandbox commands when it is itself running inside a sandbox.".into()),
            }),
            Err(e) => Err(Problem { reason: format!("Seatbelt can't start here: {e}"), fix: None }),
        };
    }
    if cfg!(target_os = "linux") {
        // The system's own bwrap first: on Ubuntu 23.10 and later, AppArmor lets only that one make the user
        // namespaces it needs.
        let Some(program) = find_program("bwrap", &["/usr/bin/bwrap"]) else {
            return Err(Problem {
                reason: "bubblewrap isn't installed".into(),
                fix: Some(
                    "Install it: sudo apt install bubblewrap (Debian, Ubuntu), sudo dnf install bubblewrap (Fedora) or \
                     sudo pacman -S bubblewrap (Arch), then restart Leeway."
                        .into(),
                ),
            });
        };
        let probe = |disable_userns: bool| {
            let r = Resolved {
                write: vec![],
                deny_write: vec![],
                deny_read: vec![],
                network: NetMode::Off,
                allow: vec![],
                loopback_ports: vec![],
                proxy_port: None,
                relay: vec![],
                session_tmp: PathBuf::from("/tmp"),
                escape: Escape::Never,
                home: PathBuf::from("/"),
            };
            let b = Backend::Bubblewrap { program: program.clone(), disable_userns };
            r.command(&b, "/bin/sh", ["-c", ":"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .output()
        };
        let help =
            Command::new(&program).arg("--help").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let can_disable = help.as_deref().is_ok_and(|h| h.contains("--disable-userns"));
        let mut last = String::new();
        for disable in [can_disable, false] {
            match probe(disable) {
                Ok(o) if o.status.success() => return Ok(Backend::Bubblewrap { program, disable_userns: disable }),
                Ok(o) => last = first_line(&o.stderr),
                Err(e) => last = e.to_string(),
            }
            if !disable {
                break;
            }
        }
        let fix = if last.contains("uid map") || last.contains("ermission denied") || last.contains("not permitted") {
            "This system doesn't let programs make the user namespaces bubblewrap needs. On Ubuntu 23.10 and later, \
             use the system's /usr/bin/bwrap (sudo apt install bubblewrap), which AppArmor allows; in a container, \
             run Leeway with user namespaces allowed."
        } else {
            "Check that bubblewrap works: bwrap --ro-bind / / true"
        };
        return Err(Problem { reason: format!("bubblewrap can't start here: {last}"), fix: Some(fix.into()) });
    }
    Err(Problem {
        reason: "The sandbox isn't available on Windows yet".into(),
        fix: Some("Run Leeway in WSL to use the Linux sandbox.".into()),
    })
}

fn first_line(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it exited with an error");
    line.trim_start_matches("bwrap: ").chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn vars(root: &Path) -> Vars {
        let home = root.join("home");
        Vars {
            leeway: home.join(".leeway"),
            workdir: home.join("proj"),
            source_dirs: vec![home.join("lib")],
            session_tmp: home.join(".leeway/sessions/s1/tmp"),
            memory: Some(home.join(".leeway/memory")),
            loopback_ports: vec![4321],
            home,
        }
    }

    #[test]
    fn placeholders_expand() {
        let d = tempfile::tempdir().unwrap();
        let v = vars(d.path());
        assert_eq!(v.expand("~/.ssh"), vec![v.home.join(".ssh")]);
        assert_eq!(v.expand("{workdir}/.git/hooks"), vec![v.workdir.join(".git/hooks")]);
        assert_eq!(v.expand("{source_dirs}/.git/config"), vec![v.home.join("lib/.git/config")]);
        assert_eq!(v.expand("{leeway}/auth"), vec![v.leeway.join("auth")]);
        assert_eq!(v.expand("build"), vec![v.workdir.join("build")]);
        assert_eq!(v.expand("/opt/x"), vec![PathBuf::from("/opt/x")]);
        assert!(v.expand("{nope}").is_empty());
        let no_memory = Vars { memory: None, ..v };
        assert!(no_memory.expand("{memory}").is_empty());
    }

    #[test]
    fn the_more_specific_path_wins() {
        let d = tempfile::tempdir().unwrap();
        let v = vars(d.path());
        std::fs::create_dir_all(&v.workdir).unwrap();
        let mut p = Policy { enabled: true, preset: Preset::Custom, ..Default::default() };
        p.filesystem.write = vec!["~".into(), "{memory}".into(), "{workdir}".into()];
        let r = v.resolve(&p);
        assert!(v.session_tmp.is_dir() && v.memory.as_ref().unwrap().is_dir());
        assert!(r.can_write(&v.workdir.join("src/main.rs")));
        assert!(!r.can_write(&v.workdir.join(".git/hooks/pre-commit")));
        assert!(r.protected(&v.workdir.join(".git/hooks/pre-commit")));
        assert!(!r.can_write(&v.home.join(".bashrc")));
        assert!(!r.can_write(&v.leeway.join("config.json")));
        assert!(r.can_write(&v.leeway.join("memory/MEMORY.md")), "memory inside ~/.leeway stays writable");
        assert!(r.can_write(&v.home.join("notes.txt")));
        assert!(!r.can_write(Path::new("/etc/hosts")));
        assert!(r.hidden(&v.home.join(".ssh/id_ed25519")));
        assert!(r.hidden(&v.leeway.join("auth/chatgpt.json")));
        assert!(!r.hidden(&v.workdir));
        assert_eq!(r.show(&real_path(&v.home.join(".ssh"))), "~/.ssh");
    }

    #[test]
    fn other_sessions_artifacts_are_read_only() {
        let d = tempfile::tempdir().unwrap();
        let v = vars(d.path());
        std::fs::create_dir_all(&v.workdir).unwrap();
        for preset in [Preset::Workspace, Preset::ReadOnly] {
            let r = v.resolve(&Policy { enabled: true, preset, ..Default::default() });
            let theirs = v.leeway.join("sessions/s2/artifacts/files/abc.png");
            assert!(!r.hidden(&theirs) && !r.can_write(&theirs), "{preset:?}");
            assert!(!r.can_write(&v.leeway.join("sessions/s1/artifacts/index.json")), "{preset:?}");
        }
    }

    #[test]
    fn real_path_resolves_the_existing_part() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&real, d.path().join("link")).unwrap();
            let p = real_path(&d.path().join("link/a/../b"));
            assert_eq!(p, std::fs::canonicalize(&real).unwrap().join("b"));
        }
    }
}
