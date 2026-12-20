//! Getting the Leeway command-line program onto another computer, so a project whose folder lives there can run Leeway
//! there too.
//!
//! The usual way is [`download`]: a fixed script ([`SCRIPT`], the file `install.sh` beside this one) runs on the other
//! computer over SSH, works out its system and processor, downloads the matching build
//! (`leeway-VERSION-TARGET.tar.gz`) and its `.sha256` from the download address, checks the checksum and installs it
//! as `~/.leeway/bin/VERSION/leeway`. That computer needs `curl` or `wget`, `tar`, and `sha256sum` or `shasum`.
//!
//! When that computer can't download (no internet, or the address needs a sign-in), [`copy`] sends a program from
//! this computer over the same SSH connection instead; the script checks its checksum the same way. That only works
//! when this computer has a build for the other one's system, such as a static Linux build for a Linux server
//! ([`copyable`] says whether the running program is one).
//!
//! [`ensure`] does both in order: nothing when the version is already there, else download, else copy. [`start`]
//! downloads when needed and starts the program in the same SSH connection (for `leeway acp` there). Each version has
//! its own folder, so the remote program always matches the Leeway that uses it.

use crate::ssh;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

/// The script that runs on the other computer. See the comment at its top for its modes and exit codes.
pub const SCRIPT: &str = include_str!("install.sh");

/// Where releases are downloaded from: `{version}` is replaced by the version. Releases carry
/// `leeway-VERSION-TARGET.tar.gz` and `leeway-VERSION-TARGET.tar.gz.sha256` for each target the script knows.
pub const DEFAULT_DOWNLOADS: &str = "https://github.com/asifmd1806/leeway/releases/download/v{version}";

/// How long an install may take, a download included.
pub const TIMEOUT: Duration = Duration::from_secs(300);

/// The release this program was built as (`LEEWAY_RELEASE` at build time, set by the release workflow), or `None`
/// for a build from source, which has no matching download.
pub fn release() -> Option<&'static str> {
    option_env!("LEEWAY_RELEASE").filter(|v| !v.is_empty())
}

/// The download address for `version`, from a template with `{version}` in it.
pub fn download_url(template: &str, version: &str) -> String {
    template.replace("{version}", version).trim_end_matches('/').to_string()
}

/// What the other computer is, and where the program is when it is installed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    /// `linux`, `macos`, or what `uname -s` said.
    pub os: String,
    /// `x86_64`, `aarch64`, or what `uname -m` said.
    pub arch: String,
    /// The build that fits, such as `x86_64-unknown-linux-musl`; `None` when there is none.
    pub target: Option<String>,
    /// The installed program's path on that computer.
    pub path: Option<String>,
}

/// Why an install did not finish.
#[derive(Debug)]
pub enum InstallError {
    /// No Leeway build fits that computer.
    Unsupported { os: String, arch: String },
    /// That computer lacks a tool the script needs (curl or wget, sha256sum or shasum).
    MissingTool(String),
    /// The download failed: no internet there, the address is wrong, or it needs a sign-in.
    Download(String),
    /// The file did not match its checksum.
    Checksum(String),
    /// SSH could not connect (exit 255), or the install took too long.
    Connection(String),
    /// Anything else, with the script's message.
    Failed(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Unsupported { os, arch } => write!(f, "there is no Leeway build for {os} on {arch}"),
            InstallError::MissingTool(m)
            | InstallError::Download(m)
            | InstallError::Checksum(m)
            | InstallError::Connection(m)
            | InstallError::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for InstallError {}

/// Read the script's `leeway-…` lines.
pub fn parse(stdout: &str) -> Probe {
    let mut p = Probe::default();
    for line in stdout.lines() {
        let Some((key, value)) = line.split_once(' ') else { continue };
        let value = value.to_string();
        match key {
            "leeway-os" => p.os = value,
            "leeway-arch" => p.arch = value,
            "leeway-target" => p.target = Some(value),
            "leeway-path" => p.path = Some(value),
            _ => {}
        }
    }
    p
}

/// The shell command that runs the script with its arguments, for `ssh TARGET COMMAND`.
pub fn remote_command(args: &[&str]) -> String {
    let mut s = format!("exec sh -c {} leeway-install", ssh::quote(SCRIPT));
    for a in args {
        s.push(' ');
        s.push_str(&ssh::quote(a));
    }
    s
}

fn run(target: &str, args: &[&str], stdin: Option<&[u8]>) -> Result<(Probe, i32, String), InstallError> {
    ssh::check_target(target).map_err(InstallError::Failed)?;
    let mut cmd = ssh::command(target, false);
    cmd.arg(target).arg(remote_command(args));
    run_command(cmd, stdin)
}

/// Run a prepared command that runs the script, and read what it said. Split out so tests can run the script with a
/// local `sh`.
pub fn run_command(mut cmd: Command, stdin: Option<&[u8]>) -> Result<(Probe, i32, String), InstallError> {
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| InstallError::Connection(format!("could not start ssh: {e}")))?;
    let feeder = match (stdin, child.stdin.take()) {
        (Some(bytes), Some(mut pipe)) => {
            let bytes = bytes.to_vec();
            Some(std::thread::spawn(move || {
                let _ = pipe.write_all(&bytes);
            }))
        }
        _ => None,
    };
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(InstallError::Connection("installing Leeway took more than five minutes".into()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(InstallError::Connection(e.to_string())),
        }
    };
    if let Some(f) = feeder {
        let _ = f.join();
    }
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut r) = child.stdout.take() {
        let _ = r.read_to_string(&mut stdout);
    }
    if let Some(mut r) = child.stderr.take() {
        let _ = r.read_to_string(&mut stderr);
    }
    Ok((parse(&stdout), status.code().unwrap_or(-1), stderr.trim().to_string()))
}

fn outcome(probe: Probe, code: i32, stderr: String) -> Result<Probe, InstallError> {
    let message = || {
        stderr
            .lines()
            .rev()
            .find(|l| l.starts_with("leeway-install: "))
            .map(|l| l.trim_start_matches("leeway-install: ").to_string())
            .unwrap_or_else(|| {
                if stderr.is_empty() {
                    format!("the install script ended with code {code}")
                } else {
                    stderr.clone()
                }
            })
    };
    match code {
        0 if probe.path.is_some() => Ok(probe),
        3 => Err(InstallError::Unsupported { os: probe.os, arch: probe.arch }),
        4 => Err(InstallError::MissingTool(message())),
        5 => Err(InstallError::Download(message())),
        6 => Err(InstallError::Checksum(message())),
        255 => Err(InstallError::Connection(if stderr.is_empty() { "ssh could not connect".into() } else { stderr })),
        _ => Err(InstallError::Failed(message())),
    }
}

/// What the other computer is, and whether `version` is installed there (`path` is set when it is).
pub fn check(target: &str, version: &str) -> Result<Probe, InstallError> {
    let (probe, code, stderr) = run(target, &["check", version], None)?;
    match code {
        0 | 10 => Ok(probe),
        _ => outcome(probe, code, stderr),
    }
}

/// Have the other computer download and install `version` from `url` (a download address, not a template).
pub fn download(target: &str, version: &str, url: &str) -> Result<Probe, InstallError> {
    let (probe, code, stderr) = run(target, &["download", version, url], None)?;
    outcome(probe, code, stderr)
}

/// Copy `program` (the bytes of a Leeway build for the other computer) over SSH and install it as `version`.
pub fn copy(target: &str, version: &str, program: &[u8]) -> Result<Probe, InstallError> {
    let sum = sha256_hex(program);
    let (probe, code, stderr) = run(target, &["stdin", version, &sum], Some(program))?;
    outcome(probe, code, stderr)
}

/// A command that starts `version` of Leeway on the other computer with `args`, in one SSH connection: the script
/// downloads it from `url` first when it is missing, then replaces itself with the program, so the command's standard
/// input and output are the program's own. This is how a remote project's Leeway is started, such as
/// `start(host, version, url, &["acp"])` for a session spoken to over the Agent Client Protocol. The script's
/// `leeway-` lines and any install error go to standard error; the caller sets up the pipes and runs it.
pub fn start(target: &str, version: &str, url: &str, args: &[&str]) -> Result<Command, InstallError> {
    ssh::check_target(target).map_err(InstallError::Failed)?;
    let mut all = vec!["run", version, url];
    all.extend_from_slice(args);
    let mut cmd = ssh::command(target, false);
    cmd.arg(target).arg(remote_command(&all));
    Ok(cmd)
}

/// The SHA-256 of `data` as lower-case hex.
pub fn sha256_hex(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The `(os, arch)` this program runs on, named as the script names them, when a copy of it would run on another
/// computer of the same kind: a static (musl) Linux build or a macOS build. A glibc Linux build may need a newer C
/// library than the other computer has, and Windows has no build to copy, so those give `None`.
pub fn copyable() -> Option<(&'static str, &'static str)> {
    let arch = if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        return None;
    };
    if cfg!(all(target_os = "linux", target_env = "musl")) {
        Some(("linux", arch))
    } else if cfg!(target_os = "macos") {
        Some(("macos", arch))
    } else {
        None
    }
}

/// Make sure `version` is on the other computer, and give its path there: nothing to do when it is installed already;
/// otherwise download it from `url`; and when that fails because the download did, copy `program` over when one is
/// given and it suits that computer (`program_kind` is its `(os, arch)`, as from [`copyable`]).
pub fn ensure(
    target: &str,
    version: &str,
    url: Option<&str>,
    program: Option<(&[u8], (&str, &str))>,
) -> Result<String, InstallError> {
    let probe = check(target, version)?;
    if let Some(path) = probe.path {
        return Ok(path);
    }
    if probe.target.is_none() {
        return Err(InstallError::Unsupported { os: probe.os, arch: probe.arch });
    }
    let fits = |kind: (&str, &str)| kind.0 == probe.os && kind.1 == probe.arch;
    let mut first = None;
    if let Some(url) = url {
        match download(target, version, url) {
            Ok(p) => return p.path.ok_or_else(|| InstallError::Failed("the install gave no path".into())),
            Err(e @ (InstallError::Download(_) | InstallError::MissingTool(_))) => first = Some(e),
            Err(e) => return Err(e),
        }
    }
    match program {
        Some((bytes, kind)) if fits(kind) => {
            copy(target, version, bytes)?.path.ok_or_else(|| InstallError::Failed("the install gave no path".into()))
        }
        _ => Err(first.unwrap_or_else(|| {
            InstallError::Failed(format!(
                "Leeway {version} is not on {target}, and there is no download address or matching program to copy"
            ))
        })),
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    // The script, run by this computer's own `sh` with HOME pointed at a temporary folder.
    fn local(home: &std::path::Path, args: &[&str], stdin: Option<&[u8]>) -> Result<Probe, InstallError> {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(SCRIPT).arg("leeway-install").args(args).env("HOME", home);
        let (probe, code, stderr) = run_command(cmd, stdin)?;
        match (args[0], code) {
            ("check", 0 | 10) => Ok(probe),
            _ => outcome(probe, code, stderr),
        }
    }

    fn supported() -> bool {
        let os = std::env::consts::OS;
        let arch = std::env::consts::ARCH;
        matches!((os, arch), ("linux" | "macos", "x86_64" | "aarch64"))
    }

    #[test]
    fn script_lines_are_read() {
        let p =
            parse("leeway-os linux\nleeway-arch x86_64\nleeway-target x86_64-unknown-linux-musl\nleeway-path /h/l\n");
        assert_eq!(p.os, "linux");
        assert_eq!(p.target.as_deref(), Some("x86_64-unknown-linux-musl"));
        assert_eq!(p.path.as_deref(), Some("/h/l"));
        assert_eq!(
            download_url(DEFAULT_DOWNLOADS, "0.1.20"),
            "https://github.com/asifmd1806/leeway/releases/download/v0.1.20"
        );
    }

    #[test]
    fn the_remote_command_is_quoted() {
        let c = remote_command(&["download", "0.1.2", "https://x/y z"]);
        assert!(c.starts_with("exec sh -c '"));
        assert!(c.ends_with(" leeway-install 'download' '0.1.2' 'https://x/y z'"));
    }

    #[test]
    fn copies_check_and_install() {
        if !supported() {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let p = local(home.path(), &["check", "0.9.1"], None).unwrap();
        assert!(p.path.is_none() && p.target.is_some());

        let program = b"#!/bin/sh\necho ok\n";
        assert!(matches!(
            local(home.path(), &["stdin", "0.9.1", &sha256_hex(b"other")], Some(program)),
            Err(InstallError::Checksum(_))
        ));
        let p = local(home.path(), &["stdin", "0.9.1", &sha256_hex(program)], Some(program)).unwrap();
        let path = p.path.unwrap();
        assert!(path.ends_with("/.leeway/bin/0.9.1/leeway"));
        let out = Command::new(&path).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ok\n");
        assert!(local(home.path(), &["check", "0.9.1"], None).unwrap().path.is_some());
        assert!(matches!(local(home.path(), &["check", "0.9;rm"], None), Err(InstallError::Failed(_))));
    }

    #[test]
    fn run_downloads_once_then_starts_the_program_with_clean_output() {
        if !supported() || Command::new("curl").arg("--version").output().is_err() {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let srv = tempfile::tempdir().unwrap();
        let pack = tempfile::tempdir().unwrap();
        std::fs::write(pack.path().join("leeway"), "#!/bin/sh\necho \"args: $*\"\n").unwrap();
        let probe = local(home.path(), &["check", "0.9.3"], None).unwrap();
        let asset = format!("leeway-0.9.3-{}.tar.gz", probe.target.unwrap());
        let ok = Command::new("tar")
            .arg("-czf")
            .arg(srv.path().join(&asset))
            .arg("-C")
            .arg(pack.path())
            .arg("leeway")
            .status()
            .unwrap();
        assert!(ok.success());
        let sum = sha256_hex(&std::fs::read(srv.path().join(&asset)).unwrap());
        std::fs::write(srv.path().join(format!("{asset}.sha256")), format!("{sum}  {asset}\n")).unwrap();
        let url = format!("file://{}", srv.path().display());
        for args in [["acp", "--allow-all"], ["two words", "x"]] {
            let out = Command::new("sh")
                .arg("-c")
                .arg(SCRIPT)
                .arg("leeway-install")
                .args(["run", "0.9.3", &url])
                .args(args)
                .env("HOME", home.path())
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(String::from_utf8_lossy(&out.stdout), format!("args: {}\n", args.join(" ")));
            assert!(String::from_utf8_lossy(&out.stderr).contains("leeway-path "));
            // The version it started is noted as current, for relays of other versions to see.
            assert_eq!(std::fs::read_to_string(home.path().join(".leeway/bin/current")).unwrap(), "0.9.3\n");
        }
        let c = start("box", "0.9.3", &url, &["acp"]).unwrap();
        let argv: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let last = argv.last().unwrap();
        assert!(last.contains(" leeway-install 'run' '0.9.3' ") && last.ends_with("'acp'"));
        assert!(start("-oProxyCommand=x", "0.9.3", &url, &[]).is_err());
    }

    #[test]
    fn a_missing_download_is_a_download_error() {
        if !supported() || Command::new("curl").arg("--version").output().is_err() {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        let url = format!("file://{}", empty.path().display());
        assert!(matches!(local(home.path(), &["download", "0.9.2", &url], None), Err(InstallError::Download(_))));
    }
}
