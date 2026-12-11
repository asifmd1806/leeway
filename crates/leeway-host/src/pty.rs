//! Interactive shells in a pseudo-terminal, for a terminal view: the person's shell on this computer (a PTY on
//! macOS and Linux, ConPTY on Windows), or their login shell on an SSH host through `ssh -tt`, inside a local PTY so
//! resizing reaches the other side.

use crate::{ssh, Host, Place};
use portable_pty::{native_pty_system, Child, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::io::{self, Read, Write};
use std::path::Path;

/// A terminal's size in character cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Size {
    /// The size, kept within what a terminal can sensibly be (2×1 to 1000×500 cells).
    pub fn clamped(self) -> Size {
        Size { cols: self.cols.clamp(2, 1000), rows: self.rows.clamp(1, 500) }
    }

    fn pty(self) -> PtySize {
        let s = self.clamped();
        PtySize { cols: s.cols, rows: s.rows, pixel_width: 0, pixel_height: 0 }
    }
}

/// Which shell to start on this computer; None: the person's own (`$SHELL` on macOS and Linux, PowerShell on
/// Windows). An SSH host always starts the person's login shell there.
#[derive(Clone, Debug, Default)]
pub struct Shell {
    pub program: Option<String>,
    /// `LANG` for the shell when the app's own environment names no locale (none of `LC_ALL`, `LC_CTYPE` or `LANG`
    /// set), as a Mac's Terminal does: an app opened from Finder or the Dock gets no locale, and its shell would then
    /// print anything past ASCII as escapes. See [`utf8_locale`].
    pub locale: Option<String>,
}

/// A UTF-8 locale every computer of the kind has: `en_US.UTF-8` on a Mac, `C.UTF-8` elsewhere. None on Windows,
/// where shells don't read it.
pub fn utf8_locale() -> Option<String> {
    if cfg!(windows) {
        None
    } else if cfg!(target_os = "macos") {
        Some("en_US.UTF-8".into())
    } else {
        Some("C.UTF-8".into())
    }
}

/// Whether the environment names a locale already.
fn has_locale(var: impl Fn(&str) -> Option<String>) -> bool {
    ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|k| var(k).is_some_and(|v| !v.trim().is_empty()))
}

/// A running shell: what it prints comes out of `reader`, what is typed goes into `writer`.
pub struct Terminal {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub resizer: Resizer,
    pub process: Process,
}

/// Changes the terminal's size. Dropping it closes the terminal's side of the PTY.
pub struct Resizer(Box<dyn MasterPty + Send>);

impl Resizer {
    pub fn resize(&self, size: Size) -> io::Result<()> {
        self.0.resize(size.pty()).map_err(other)
    }
}

/// The shell's process (on an SSH host, the local `ssh`).
pub struct Process(Box<dyn Child + Send + Sync>);

impl Process {
    /// Something that can stop the process from another thread.
    pub fn killer(&self) -> Killer {
        Killer(self.0.clone_killer())
    }

    /// Wait for the process to end; its exit code.
    pub fn wait(&mut self) -> io::Result<u32> {
        self.0.wait().map(|s| s.exit_code())
    }

    pub fn id(&self) -> Option<u32> {
        self.0.process_id()
    }
}

pub struct Killer(Box<dyn ChildKiller + Send + Sync>);

impl Killer {
    pub fn kill(&mut self) -> io::Result<()> {
        self.0.kill()
    }
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// Start a shell in `place` at `size`.
pub fn spawn(place: &Place, size: Size, shell: &Shell) -> io::Result<Terminal> {
    let pair = native_pty_system().openpty(size.pty()).map_err(other)?;
    let mut cmd = command(place, shell);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Leeway");
    if let Some(lang) = shell.locale.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        if !has_locale(|k| std::env::var(k).ok()) {
            cmd.env("LANG", lang);
        }
    }
    let child = pair.slave.spawn_command(cmd).map_err(|e| match &place.host {
        Host::Ssh { .. } => other(format!("couldn't start ssh ({e}); is the OpenSSH client installed?")),
        Host::Local => other(e),
    })?;
    // Only the shell holds the other side now, so the reader ends when the shell does.
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().map_err(other)?;
    let writer = pair.master.take_writer().map_err(other)?;
    Ok(Terminal { reader, writer, resizer: Resizer(pair.master), process: Process(child) })
}

/// The command a terminal starts in `place`.
pub fn command(place: &Place, shell: &Shell) -> CommandBuilder {
    match &place.host {
        Host::Local => {
            let (program, args) = local_shell(shell);
            let mut cmd = CommandBuilder::new(&program);
            cmd.args(&args);
            let dir = Path::new(&place.path);
            cmd.cwd(if dir.is_dir() { dir.to_path_buf() } else { crate::home_dir() });
            cmd
        }
        Host::Ssh { target } => {
            let o = ssh::options(target, true);
            let mut cmd = CommandBuilder::new("ssh");
            cmd.args(&o.args);
            for (k, v) in &o.env {
                cmd.env(k, v);
            }
            cmd.arg(target);
            cmd.arg(ssh::remote_terminal(&place.path));
            cmd.cwd(crate::home_dir());
            cmd
        }
    }
}

/// The shell to start on this computer, and its arguments.
pub fn local_shell(shell: &Shell) -> (String, Vec<String>) {
    let chosen = shell.program.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    if cfg!(windows) {
        let program = chosen.unwrap_or_else(|| "powershell.exe".into());
        let lower = program.to_ascii_lowercase();
        let args = if lower.ends_with("powershell.exe") || lower.ends_with("pwsh.exe") || lower == "powershell" || lower == "pwsh" {
            vec!["-NoLogo".to_string()]
        } else {
            vec![]
        };
        (program, args)
    } else {
        let program = chosen
            .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| "/bin/sh".into());
        // A Mac's terminals start login shells, so ~/.zprofile (Homebrew's PATH) is read.
        let args = if cfg!(target_os = "macos") { vec!["-l".to_string()] } else { vec![] };
        (program, args)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_local_shell_runs_in_the_folder_and_ends() {
        let dir = tempfile::tempdir().unwrap();
        let place = Place::local(dir.path());
        let mut t = spawn(&place, Size { cols: 80, rows: 24 }, &Shell { program: Some("/bin/sh".into()), ..Default::default() }).unwrap();
        t.resizer.resize(Size { cols: 100, rows: 30 }).unwrap();
        t.writer.write_all(b"pwd; stty size; exit 7\n").unwrap();
        t.writer.flush().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut reader = t.reader;
        std::thread::spawn(move || {
            let mut all = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                all.extend_from_slice(&buf[..n]);
                let _ = tx.send(String::from_utf8_lossy(&all).into_owned());
            }
        });
        let code = t.process.wait().unwrap();
        assert_eq!(code, 7);
        let want = dir.path().canonicalize().unwrap().display().to_string();
        let start = Instant::now();
        let mut seen = String::new();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(s) = rx.recv_timeout(Duration::from_millis(100)) {
                seen = s;
            }
            if seen.contains(&want) && seen.contains("30 100") {
                return;
            }
        }
        panic!("the shell's output was {seen:?}");
    }

    #[test]
    fn a_locale_is_only_filled_in_when_none_is_set() {
        assert!(!has_locale(|_| None));
        assert!(!has_locale(|k| (k == "LANG").then(|| " ".into())));
        assert!(has_locale(|k| (k == "LC_CTYPE").then(|| "UTF-8".into())));
        assert!(utf8_locale().is_some_and(|l| l.ends_with(".UTF-8")));
    }

    #[test]
    fn ssh_terminals_use_the_ssh_program() {
        let place = Place::ssh("me@box", "~/app").unwrap();
        let line = format!("{:?}", command(&place, &Shell::default()).get_argv());
        assert!(line.contains("ssh") && line.contains("-tt") && line.contains("me@box"), "{line}");
    }
}
