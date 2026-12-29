//! Where Leeway runs things: this computer, or another computer reached over SSH.
//!
//! A [`Host`] is a computer; a [`Place`] is a folder on one. Everything that works "in a project's folder" (a
//! terminal, a file tree, a diff) asks a `Place`, so the same code serves a project on this computer and a project on
//! a build box:
//!
//! * [`Place::exec`]: run a program with arguments in the folder and collect its output (no shell in between, so
//!   arguments need no quoting).
//! * [`Place::read`], [`Place::write`], [`Place::list`]: files and folders under the folder, by a relative path
//!   (`..` and absolute paths are refused, so a caller can't leave the folder by accident).
//! * [`pty::spawn`] (feature `pty`, on by default): an interactive shell in a pseudo-terminal, for a terminal view.
//! * [`install`]: put the Leeway command-line program on an SSH host (a script there downloads the matching build,
//!   or this computer copies one over), so Leeway itself can run where a remote project lives.
//!
//! An SSH host is reached with the `ssh` program that is already on the computer, so the person's `~/.ssh/config`,
//! keys, agent, `ProxyJump` and known hosts all apply, and Leeway never sees or stores a password. Commands run with
//! `BatchMode=yes`, so they fail rather than wait for a password; a terminal is interactive, so a password or
//! passphrase prompt shows in the terminal itself. On macOS and Linux connections are shared (`ControlMaster`, sockets
//! in `~/.leeway/ssh`), so once a terminal has signed in, commands reuse its connection for a few minutes. The other
//! computer must have a POSIX shell (`sh`); its login shell may be bash, zsh or another POSIX-like shell.
//!
//! The design is described for people in docs/hosts.md.

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub mod hosts;
pub mod install;
pub mod persistence;
pub mod ssh;
pub mod sshconfig;

#[cfg(feature = "pty")]
pub mod pty;

/// The SHA-256 of bytes as 64 lowercase hexadecimal characters. The host installer and
/// downstream crates use the same digest encoding for persisted checksums and identifiers.
pub fn sha256_hex(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// A computer things run on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Host {
    /// The computer Leeway runs on.
    Local,
    /// Another computer, by an `ssh` destination: `host`, `user@host`, a `Host` alias from `~/.ssh/config`, or
    /// `ssh://user@host:port`.
    Ssh { target: String },
}

impl Host {
    /// An SSH host, after checking `target` is a destination and not an option (see [`ssh::check_target`]).
    pub fn ssh(target: &str) -> Result<Host, String> {
        ssh::check_target(target)?;
        Ok(Host::Ssh { target: target.to_string() })
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Host::Local)
    }

    /// How the host reads to a person.
    pub fn label(&self) -> String {
        match self {
            Host::Local => "this computer".into(),
            Host::Ssh { target } => target.clone(),
        }
    }
}

/// A folder on a host. `path` is the host's own path: on this computer a path as the OS takes it, on an SSH host an
/// absolute path (`/srv/app`) or one in the home folder (`~`, `~/src/app`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub host: Host,
    pub path: String,
}

/// What [`Place::exec_with`] gives the program and how long it may take.
#[derive(Clone, Debug, Default)]
pub struct Exec<'a> {
    /// Bytes for the program's standard input; None: no input (stdin is empty).
    pub stdin: Option<&'a [u8]>,
    /// Stop the program after this long; None: [`DEFAULT_TIMEOUT`].
    pub timeout: Option<Duration>,
}

/// How long [`Place::exec`] lets a program run.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// What a program did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// Its exit code; None when it was stopped by a signal or by the timeout.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Whether it ran out of time and was stopped.
    pub timed_out: bool,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// Standard output as text (invalid UTF-8 replaced).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// Why it failed, for an error message: the last lines of standard error, or the exit code.
    pub fn failure(&self) -> String {
        if self.timed_out {
            return "it took too long and was stopped".into();
        }
        let err = String::from_utf8_lossy(&self.stderr);
        let lines: Vec<&str> = err.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let tail = lines[lines.len().saturating_sub(3)..].join(" ");
        match (tail.is_empty(), self.code) {
            (false, _) => tail,
            (true, Some(c)) => format!("it exited with code {c}"),
            (true, None) => "it was stopped".into(),
        }
    }
}

/// What a folder entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Dir,
    /// A symbolic link (not followed).
    Link,
}

/// One entry of a folder, from [`Place::list`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    /// The size in bytes, for a file on this computer; None otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

impl Place {
    /// A folder on this computer.
    pub fn local(path: impl AsRef<Path>) -> Place {
        Place { host: Host::Local, path: path.as_ref().display().to_string() }
    }

    /// A folder on an SSH host, after checking the destination and the path (see [`ssh::check_path`]).
    pub fn ssh(target: &str, path: &str) -> Result<Place, String> {
        let host = Host::ssh(target)?;
        ssh::check_path(path)?;
        Ok(Place { host, path: path.to_string() })
    }

    /// How the folder reads to a person: a path, or `host:path`.
    pub fn label(&self) -> String {
        match &self.host {
            Host::Local => self.path.clone(),
            Host::Ssh { target } => format!("{target}:{}", self.path),
        }
    }

    /// The folder's last name, for a short title (`~` for a home folder).
    pub fn name(&self) -> String {
        let p = self.path.trim_end_matches(['/', '\\']);
        let last = p.rsplit(['/', '\\']).next().unwrap_or("");
        if last.is_empty() {
            self.path.clone()
        } else {
            last.to_string()
        }
    }

    /// A folder inside this one, by a relative path.
    pub fn join(&self, rel: &str) -> io::Result<Place> {
        let rel = relative(rel)?;
        if rel.is_empty() {
            return Ok(self.clone());
        }
        let path = match self.host {
            Host::Local => Path::new(&self.path).join(&rel).display().to_string(),
            Host::Ssh { .. } => format!("{}/{rel}", self.path.trim_end_matches('/')),
        };
        Ok(Place { host: self.host.clone(), path })
    }

    /// Run `argv` (a program and its arguments) in the folder, with no input, for at most [`DEFAULT_TIMEOUT`].
    pub fn exec(&self, argv: &[&str]) -> io::Result<Output> {
        self.exec_with(argv, &Exec::default())
    }

    /// Run `argv` in the folder with the given input and time limit. On an SSH host the program is started by `sh`
    /// in the folder; an exit code of 255 there usually means `ssh` couldn't connect (see [`Output::failure`]).
    pub fn exec_with(&self, argv: &[&str], opts: &Exec) -> io::Result<Output> {
        run(self.command(argv)?, opts)
    }

    /// A [`Command`] that runs `argv` in the folder, for a caller that wants to stream its output itself.
    pub fn command(&self, argv: &[&str]) -> io::Result<Command> {
        let Some((program, args)) = argv.split_first() else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "no program to run"));
        };
        let mut cmd = match &self.host {
            Host::Local => {
                let mut c = Command::new(program);
                c.args(args).current_dir(&self.path);
                c
            }
            Host::Ssh { target } => {
                let mut c = ssh::command(target, false);
                c.arg(target).arg(ssh::remote_exec(&self.path, argv));
                c
            }
        };
        no_window(&mut cmd);
        Ok(cmd)
    }

    /// A file's bytes, by its path relative to the folder.
    pub fn read(&self, rel: &str) -> io::Result<Vec<u8>> {
        let rel = relative(rel)?;
        if rel.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "that is the folder itself, not a file"));
        }
        match self.host {
            Host::Local => std::fs::read(Path::new(&self.path).join(&rel)),
            Host::Ssh { .. } => {
                let out = self.exec(&["cat", "--", &rel])?;
                checked(out, &rel).map(|o| o.stdout)
            }
        }
    }

    /// Write a file, by its path relative to the folder: made if missing, replaced if there. Its folder must exist.
    pub fn write(&self, rel: &str, bytes: &[u8]) -> io::Result<()> {
        let rel = relative(rel)?;
        if rel.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "that is the folder itself, not a file"));
        }
        match self.host {
            Host::Local => std::fs::write(Path::new(&self.path).join(&rel), bytes),
            Host::Ssh { .. } => {
                let out = self.exec_with(
                    &["sh", "-c", "cat > \"$1\"", "sh", &rel],
                    &Exec { stdin: Some(bytes), timeout: None },
                )?;
                checked(out, &rel).map(|_| ())
            }
        }
    }

    /// A folder's entries, by its path relative to this folder (`""` for this folder), sorted by name. Hidden
    /// entries are included; `.` and `..` are not.
    pub fn list(&self, rel: &str) -> io::Result<Vec<Entry>> {
        let rel = relative(rel)?;
        let mut entries = match self.host {
            Host::Local => {
                let mut v = Vec::new();
                for e in std::fs::read_dir(Path::new(&self.path).join(&rel))? {
                    let e = e?;
                    let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
                    let kind = if meta.file_type().is_symlink() {
                        EntryKind::Link
                    } else if meta.is_dir() {
                        EntryKind::Dir
                    } else {
                        EntryKind::File
                    };
                    let size = (kind == EntryKind::File).then_some(meta.len());
                    v.push(Entry { name: e.file_name().to_string_lossy().into_owned(), kind, size });
                }
                v
            }
            Host::Ssh { .. } => {
                let dir = if rel.is_empty() { "." } else { rel.as_str() };
                let out = self.exec(&["sh", "-c", ssh::LIST_SCRIPT, "sh", dir])?;
                let out = checked(out, dir)?;
                out.stdout
                    .split(|b| *b == 0)
                    .filter_map(|rec| {
                        let rec = String::from_utf8_lossy(rec);
                        let (kind, name) = rec.split_once(' ')?;
                        let kind = match kind {
                            "d" => EntryKind::Dir,
                            "l" => EntryKind::Link,
                            "f" => EntryKind::File,
                            _ => return None,
                        };
                        Some(Entry { name: name.to_string(), kind, size: None })
                    })
                    .collect()
            }
        };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(entries)
    }
}

/// A relative path made plain: `/`-separated, without `.` or empty parts. Absolute paths and `..` are refused.
pub fn relative(rel: &str) -> io::Result<String> {
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, format!("{rel:?} is not a path inside the folder"));
    if rel.contains('\0') || rel.starts_with('/') || rel.starts_with('\\') || Path::new(rel).is_absolute() {
        return Err(bad());
    }
    let mut parts = Vec::new();
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return Err(bad()),
            p => {
                // A drive or prefix (C:) inside a path.
                if Path::new(p).components().any(|c| matches!(c, Component::Prefix(_) | Component::RootDir)) {
                    return Err(bad());
                }
                parts.push(p);
            }
        }
    }
    Ok(parts.join("/"))
}

fn checked(out: Output, what: &str) -> io::Result<Output> {
    if out.ok() {
        return Ok(out);
    }
    let kind = if out.code == Some(255) { io::ErrorKind::ConnectionRefused } else { io::ErrorKind::Other };
    Err(io::Error::new(kind, format!("{what}: {}", out.failure())))
}

/// Windows: start console programs without flashing a console window (the desktop app has none of its own).
#[cfg(windows)]
pub fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub fn no_window(_cmd: &mut Command) {}

/// Run a prepared command to the end (or the time limit), collecting its output.
fn run(mut cmd: Command, opts: &Exec) -> io::Result<Output> {
    cmd.stdin(if opts.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let (Some(bytes), Some(mut w)) = (opts.stdin, child.stdin.take()) {
        let bytes = bytes.to_vec();
        std::thread::spawn(move || {
            let _ = w.write_all(&bytes);
        });
    }
    let (tx, rx) = mpsc::channel::<(bool, Vec<u8>)>();
    for (is_err, pipe) in [
        (false, child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>)),
        (true, child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>)),
    ] {
        let Some(mut pipe) = pipe else { continue };
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            let _ = tx.send((is_err, buf));
        });
    }
    drop(tx);
    let limit = opts.timeout.unwrap_or(DEFAULT_TIMEOUT);
    let start = Instant::now();
    let mut out = Output::default();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break Some(st);
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            out.timed_out = true;
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    out.code = status.and_then(|s| s.code());
    // A program's own children can keep its pipes open after it ends; don't wait on them for long.
    let wait = if out.timed_out { Duration::from_millis(200) } else { Duration::from_secs(5) };
    let until = Instant::now() + wait;
    for _ in 0..2 {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok((false, b)) => out.stdout = b,
            Ok((true, b)) => out.stderr = b,
            Err(_) => break,
        }
    }
    Ok(out)
}

/// The home folder of the person running Leeway.
pub fn home_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    #[test]
    fn sha256_hex_known_vectors() {
        assert_eq!(super::sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(super::sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(super::sha256_hex(&[0, 255]), "06eb7d6a69ee19e5fbdf749018d3d2abfa04bcbd1365db312eb86dc7169389b8");
    }

    use super::*;

    #[test]
    fn relative_paths_stay_inside() {
        assert_eq!(relative("").unwrap(), "");
        assert_eq!(relative("./src//main.rs").unwrap(), "src/main.rs");
        assert_eq!(relative("a\\b").unwrap(), "a/b");
        for bad in ["/etc/passwd", "../x", "a/../../b", "\\x", "a\0b"] {
            assert!(relative(bad).is_err(), "{bad}");
        }
        #[cfg(windows)]
        assert!(relative("C:\\x").is_err());
    }

    #[test]
    fn labels_and_names() {
        let p = Place::ssh("me@box", "/srv/app/").unwrap();
        assert_eq!(p.label(), "me@box:/srv/app/");
        assert_eq!(p.name(), "app");
        assert_eq!(p.join("src/./lib").unwrap().path, "/srv/app/src/lib");
        assert_eq!(Place::ssh("box", "~").unwrap().name(), "~");
        assert!(Place::ssh("-oProxyCommand=x", "/srv").is_err());
        assert!(Place::ssh("box", "srv").is_err());
        assert_eq!(Host::Local.label(), "this computer");
    }

    #[test]
    fn hosts_and_places_are_kept_as_tagged_json() {
        let p = Place::ssh("me@box", "/srv").unwrap();
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v, serde_json::json!({"host": {"kind": "ssh", "target": "me@box"}, "path": "/srv"}));
        assert_eq!(serde_json::from_value::<Place>(v).unwrap(), p);
    }

    #[test]
    fn local_files_and_folders() {
        let dir = tempfile::tempdir().unwrap();
        let p = Place::local(dir.path());
        std::fs::create_dir(dir.path().join("src")).unwrap();
        p.write("src/a.txt", b"hello").unwrap();
        p.write(".hidden", b"").unwrap();
        assert_eq!(p.read("src/a.txt").unwrap(), b"hello");
        let names: Vec<(String, EntryKind)> = p.list("").unwrap().into_iter().map(|e| (e.name, e.kind)).collect();
        assert_eq!(names, vec![(".hidden".into(), EntryKind::File), ("src".into(), EntryKind::Dir)]);
        assert_eq!(p.list("src").unwrap()[0].size, Some(5));
        assert!(p.read("../x").is_err());
        assert!(p.read("").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn local_exec_runs_in_the_folder_with_input_and_a_limit() {
        let dir = tempfile::tempdir().unwrap();
        let p = Place::local(dir.path());
        let out = p.exec(&["pwd"]).unwrap();
        assert!(out.ok());
        assert_eq!(Path::new(out.text().trim()).canonicalize().unwrap(), dir.path().canonicalize().unwrap());
        let out = p.exec_with(&["cat"], &Exec { stdin: Some(b"in"), timeout: None }).unwrap();
        assert_eq!(out.stdout, b"in");
        let out = p.exec(&["sh", "-c", "echo oops >&2; exit 3"]).unwrap();
        assert_eq!((out.code, out.failure().as_str()), (Some(3), "oops"));
        let out =
            p.exec_with(&["sleep", "5"], &Exec { stdin: None, timeout: Some(Duration::from_millis(100)) }).unwrap();
        assert!(out.timed_out && out.code.is_none());
        assert!(p.exec(&[]).is_err());
    }

    /// The scripts an SSH host runs, tried with this computer's `sh` in place of the other computer's.
    #[cfg(unix)]
    #[test]
    fn remote_scripts_work_in_sh() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub dir")).unwrap();
        std::fs::write(dir.path().join("it's.txt"), "x").unwrap();
        let d = dir.path().display().to_string();
        let run = |argv: &[&str]| {
            let line = ssh::remote_exec(&d, argv);
            let out = Command::new("sh").arg("-c").arg(&line).output().unwrap();
            (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
        };
        assert_eq!(run(&["cat", "--", "it's.txt"]), (Some(0), "x".into()));
        let (code, listing) = run(&["sh", "-c", ssh::LIST_SCRIPT, "sh", "."]);
        assert_eq!(code, Some(0));
        assert_eq!(listing, "f it's.txt\0d sub dir\0");
        let missing = ssh::remote_exec(&format!("{d}/nope"), &["true"]);
        assert_ne!(Command::new("sh").arg("-c").arg(missing).status().unwrap().code(), Some(0));
        // A home folder path.
        let home = Command::new("sh").arg("-c").arg(ssh::remote_exec("~", &["pwd"])).env("HOME", &d).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&home.stdout).trim(), d);
    }
}
