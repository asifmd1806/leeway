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

/// A change a terminal makes to the environment the app itself runs with, before its shell starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvChange {
    Set(String, String),
    Remove(String),
}

/// PATH as a Mac gives it to every app it opens (launchd's), and so to the login shell a Mac's Terminal starts. The
/// login shell builds the rest from it: /etc/paths and /etc/paths.d, then ~/.zprofile (Homebrew), ~/.zshrc.
const MAC_LAUNCH_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// Variables that describe another terminal or the shell session the app was started from. A new terminal is neither,
/// and a shell's startup files read them to decide what to do (iTerm's shell integration, tmux auto-attach, a prompt
/// theme's "same terminal" state), so they go.
const NOT_THIS_TERMINAL: &[&str] = &[
    "TERM_PROGRAM_VERSION",
    "TERM_SESSION_ID",
    "LC_TERMINAL",
    "LC_TERMINAL_VERSION",
    "COLORTERM",
    "COLORFGBG",
    "VTE_VERSION",
    "WINDOWID",
    "WT_SESSION",
    "WT_PROFILE_ID",
    "TERMINAL_EMULATOR",
    "INSIDE_EMACS",
    "ZED_TERM",
    "TMUX",
    "TMUX_PANE",
    "STY",
    "SHLVL",
    "OLDPWD",
    "PWD",
    "_",
    "STARSHIP_SESSION_KEY",
    // An activated Python or conda environment, direnv's loaded folder, nvm's current node: the shell activates its
    // own, and these would no longer match its PATH.
    "VIRTUAL_ENV",
    "VIRTUAL_ENV_PROMPT",
    "CONDA_SHLVL",
    "CONDA_PREFIX",
    "CONDA_DEFAULT_ENV",
    "CONDA_PROMPT_MODIFIER",
    "POETRY_ACTIVE",
    "PIPENV_ACTIVE",
    "DIRENV_DIFF",
    "DIRENV_DIR",
    "DIRENV_FILE",
    "DIRENV_WATCHES",
    "NVM_BIN",
    "NVM_INC",
    // `npm run` and `cargo run`, when the app was started that way while being built.
    "INIT_CWD",
    "CARGO",
    "CARGO_MANIFEST_DIR",
    "CARGO_MANIFEST_PATH",
    "CARGO_CRATE_NAME",
    "CARGO_BIN_NAME",
    "CARGO_PRIMARY_PACKAGE",
    "CARGO_RUSTC_CURRENT_DIR",
];

/// The same, by how their names start.
const NOT_THIS_TERMINAL_PREFIXES: &[&str] = &[
    "ITERM_",
    "KITTY_",
    "ALACRITTY_",
    "WEZTERM_",
    "GHOSTTY_",
    "KONSOLE_",
    "TERMINATOR_",
    "TILIX_",
    "WARP_",
    "VSCODE_",
    "P9K_",
    "_P9K_",
    "CONDA_PREFIX_",
    "npm_",
    "CARGO_PKG_",
];

/// What a terminal changes in the app's environment (`app_env`), so its shell starts the way it does in the person's
/// own terminal app: their startup files set PATH, prompt, colors and the rest, and nothing the app was started with
/// stands in their way.
///
/// * It says it is a 256-color, true-color xterm (what the terminal view draws) called Leeway.
/// * What describes another terminal or the session the app came from goes (see [`NOT_THIS_TERMINAL`]).
/// * On a Mac, a shell on this computer starts from the PATH a Mac's Terminal starts from. The app's own PATH is the
///   login shell's, read when the app opened (for the agent's commands); handed to a new login shell, macOS's
///   path_helper would move its folders behind the system's, so `/usr/bin/python3` and `/usr/bin/git` would win over
///   Homebrew's and version managers' own.
/// * In an AppImage, the folders the AppImage added to the app's own search paths go, as do its own variables.
/// * `locale` (see [`Shell::locale`]) fills in `LANG` when the app's environment names no locale.
pub fn terminal_env(app_env: &[(String, String)], local: bool, locale: Option<&str>) -> Vec<EnvChange> {
    let get = |key: &str| app_env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let mut out = Vec::new();
    for (k, _) in app_env {
        if NOT_THIS_TERMINAL.contains(&k.as_str()) || NOT_THIS_TERMINAL_PREFIXES.iter().any(|p| k.starts_with(p)) {
            out.push(EnvChange::Remove(k.clone()));
        }
    }
    // `cargo run` (through rustup) pins its toolchain for what it starts; a folder's own rust-toolchain.toml should win.
    if get("CARGO_MANIFEST_DIR").is_some() && get("RUSTUP_TOOLCHAIN").is_some() {
        out.push(EnvChange::Remove("RUSTUP_TOOLCHAIN".into()));
    }
    // An AppImage's runtime puts its own folder in front of library and data paths; the person's programs shouldn't
    // look there.
    if let Some(appdir) = get("APPIMAGE").and(get("APPDIR")).map(|d| d.trim_end_matches('/')).filter(|d| !d.is_empty())
    {
        for key in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
            if get(key).is_some() {
                out.push(EnvChange::Remove(key.into()));
            }
        }
        let inside = |part: &str| part == appdir || part.starts_with(&format!("{appdir}/"));
        for (k, v) in app_env {
            if ["APPIMAGE", "APPDIR"].contains(&k.as_str()) || !v.split(':').any(inside) {
                continue;
            }
            let kept: Vec<&str> = v.split(':').filter(|p| !inside(p)).collect();
            out.push(if kept.iter().all(|p| p.is_empty()) {
                EnvChange::Remove(k.clone())
            } else {
                EnvChange::Set(k.clone(), kept.join(":"))
            });
        }
    }
    // `npm run` puts the project's node_modules/.bin first.
    if get("npm_lifecycle_event").is_some() && !(cfg!(target_os = "macos") && local) {
        if let Some(path) = out
            .iter()
            .rev()
            .find_map(|c| match c {
                EnvChange::Set(k, v) if k == "PATH" => Some(v.clone()),
                _ => None,
            })
            .or_else(|| get("PATH").map(str::to_string))
        {
            let kept: Vec<&str> =
                path.split(':').filter(|p| !p.trim_end_matches('/').ends_with("node_modules/.bin")).collect();
            out.push(EnvChange::Set("PATH".into(), kept.join(":")));
        }
    }
    if cfg!(target_os = "macos") && local {
        out.push(EnvChange::Set("PATH".into(), MAC_LAUNCH_PATH.into()));
    }
    out.push(EnvChange::Set("TERM".into(), "xterm-256color".into()));
    out.push(EnvChange::Set("COLORTERM".into(), "truecolor".into()));
    out.push(EnvChange::Set("TERM_PROGRAM".into(), "Leeway".into()));
    out.push(EnvChange::Set(
        "TERM_PROGRAM_VERSION".into(),
        crate::install::release().unwrap_or(env!("CARGO_PKG_VERSION")).into(),
    ));
    if let Some(lang) = locale.map(str::trim).filter(|l| !l.is_empty()) {
        if !has_locale(|k| get(k).map(str::to_string)) {
            out.push(EnvChange::Set("LANG".into(), lang.into()));
        }
    }
    out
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
    let app_env: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().unwrap_or_default())))
        .collect();
    for change in terminal_env(&app_env, place.host.is_local(), shell.locale.as_deref()) {
        match change {
            EnvChange::Set(k, v) => cmd.env(k, v),
            EnvChange::Remove(k) => cmd.env_remove(k),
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
        let args = if lower.ends_with("powershell.exe")
            || lower.ends_with("pwsh.exe")
            || lower == "powershell"
            || lower == "pwsh"
        {
            vec!["-NoLogo".to_string()]
        } else {
            vec![]
        };
        (program, args)
    } else {
        let program = chosen
            .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.trim().is_empty()))
            .or_else(account_shell)
            .unwrap_or_else(|| "/bin/sh".into());
        // Found on the app's PATH: on a Mac the shell itself starts with a shorter one (see [`terminal_env`]).
        let program = if program.contains('/') { program } else { on_path(&program).unwrap_or(program) };
        // A Mac's terminals start login shells, so ~/.zprofile (Homebrew's PATH) is read.
        let args = if cfg!(target_os = "macos") { vec!["-l".to_string()] } else { vec![] };
        (program, args)
    }
}

/// The person's shell as their account names it, for an app started without `$SHELL`.
#[cfg(unix)]
fn account_shell() -> Option<String> {
    // SAFETY: getpwuid returns a pointer into static storage, read at once and copied; nothing else here calls it.
    let shell = unsafe {
        let ent = libc::getpwuid(libc::getuid());
        if ent.is_null() || (*ent).pw_shell.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr((*ent).pw_shell).to_str().ok()?.to_string()
    };
    (!shell.trim().is_empty() && Path::new(&shell).is_file()).then_some(shell)
}

#[cfg(not(unix))]
fn account_shell() -> Option<String> {
    None
}

/// `program` found in a folder on the app's PATH.
fn on_path(program: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(program)).find(|p| p.is_file()).map(|p| p.display().to_string())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_local_shell_runs_in_the_folder_and_ends() {
        let dir = tempfile::tempdir().unwrap();
        let place = Place::local(dir.path());
        let mut t = spawn(
            &place,
            Size { cols: 80, rows: 24 },
            &Shell { program: Some("/bin/sh".into()), ..Default::default() },
        )
        .unwrap();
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

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn removed(changes: &[EnvChange], key: &str) -> bool {
        changes.contains(&EnvChange::Remove(key.into()))
    }

    fn set<'a>(changes: &'a [EnvChange], key: &str) -> Option<&'a str> {
        changes.iter().rev().find_map(|c| match c {
            EnvChange::Set(k, v) if k == key => Some(v.as_str()),
            _ => None,
        })
    }

    #[test]
    fn what_the_app_was_started_from_stays_out_of_the_shell() {
        let app = env(&[
            ("HOME", "/home/me"),
            ("EDITOR", "vim"),
            ("ZDOTDIR", "/home/me/.config/zsh"),
            ("CARGO_HOME", "/home/me/.cargo"),
            ("NVM_DIR", "/home/me/.nvm"),
            ("TERM", "xterm-ghostty"),
            ("TERM_PROGRAM", "iTerm.app"),
            ("TERM_PROGRAM_VERSION", "3.5"),
            ("LC_TERMINAL", "iTerm2"),
            ("ITERM_SESSION_ID", "w0t0p0"),
            ("TMUX", "/tmp/tmux-501/default,1,0"),
            ("SHLVL", "2"),
            ("P9K_TTY", "old"),
            ("VIRTUAL_ENV", "/home/me/app/.venv"),
            ("VSCODE_INJECTION", "1"),
            ("npm_lifecycle_event", "dev"),
            ("CARGO_MANIFEST_DIR", "/home/me/leeway/apps/desktop"),
            ("CARGO_PKG_NAME", "leeway-desktop"),
            ("RUSTUP_TOOLCHAIN", "stable-aarch64-apple-darwin"),
            ("PATH", "/home/me/leeway/node_modules/.bin:/opt/homebrew/bin:/usr/bin:/bin"),
        ]);
        let c = terminal_env(&app, true, None);
        for gone in [
            "TERM_PROGRAM_VERSION",
            "LC_TERMINAL",
            "ITERM_SESSION_ID",
            "TMUX",
            "SHLVL",
            "P9K_TTY",
            "VIRTUAL_ENV",
            "VSCODE_INJECTION",
            "npm_lifecycle_event",
            "CARGO_MANIFEST_DIR",
            "CARGO_PKG_NAME",
            "RUSTUP_TOOLCHAIN",
        ] {
            assert!(removed(&c, gone), "{gone} should go: {c:?}");
        }
        for kept in ["HOME", "EDITOR", "ZDOTDIR", "CARGO_HOME", "NVM_DIR"] {
            assert!(!removed(&c, kept) && set(&c, kept).is_none(), "{kept} is the person's: {c:?}");
        }
        assert_eq!(set(&c, "TERM"), Some("xterm-256color"));
        assert_eq!(set(&c, "COLORTERM"), Some("truecolor"));
        assert_eq!(set(&c, "TERM_PROGRAM"), Some("Leeway"));
        assert_eq!(
            set(&c, "TERM_PROGRAM_VERSION"),
            Some(crate::install::release().unwrap_or(env!("CARGO_PKG_VERSION")))
        );
        if cfg!(target_os = "macos") {
            assert_eq!(set(&c, "PATH"), Some(MAC_LAUNCH_PATH));
        } else {
            assert_eq!(set(&c, "PATH"), Some("/opt/homebrew/bin:/usr/bin:/bin"));
        }
        // A toolchain the person chose themselves stays.
        let own = terminal_env(&env(&[("RUSTUP_TOOLCHAIN", "nightly")]), true, None);
        assert!(!removed(&own, "RUSTUP_TOOLCHAIN"));
    }

    #[test]
    fn an_ssh_terminal_keeps_the_apps_path() {
        let c = terminal_env(&env(&[("PATH", "/opt/homebrew/bin:/usr/bin"), ("LC_TERMINAL", "iTerm2")]), false, None);
        assert!(set(&c, "PATH").is_none(), "{c:?}");
        // ssh sends LC_* to the other computer.
        assert!(removed(&c, "LC_TERMINAL"));
    }

    #[test]
    fn an_appimages_own_folders_leave_the_search_paths() {
        let app = env(&[
            ("APPIMAGE", "/home/me/Leeway.AppImage"),
            ("APPDIR", "/tmp/.mount_LeewayX/"),
            ("OWD", "/home/me"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_LeewayX/usr/lib:/opt/cuda/lib64"),
            ("GSETTINGS_SCHEMA_DIR", "/tmp/.mount_LeewayX/usr/share/glib-2.0/schemas"),
            ("XDG_DATA_DIRS", "/tmp/.mount_LeewayX/usr/share:/usr/local/share:/usr/share"),
            ("PATH", "/tmp/.mount_LeewayX/usr/bin:/usr/bin"),
            ("HOME", "/home/me"),
        ]);
        let c = terminal_env(&app, true, None);
        for gone in ["APPIMAGE", "APPDIR", "OWD", "GSETTINGS_SCHEMA_DIR"] {
            assert!(removed(&c, gone), "{gone}: {c:?}");
        }
        assert_eq!(set(&c, "LD_LIBRARY_PATH"), Some("/opt/cuda/lib64"));
        assert_eq!(set(&c, "XDG_DATA_DIRS"), Some("/usr/local/share:/usr/share"));
        if !cfg!(target_os = "macos") {
            assert_eq!(set(&c, "PATH"), Some("/usr/bin"));
        }
        assert!(set(&c, "HOME").is_none());
    }

    #[test]
    fn a_locale_is_set_only_when_the_app_has_none() {
        assert_eq!(set(&terminal_env(&[], true, Some("C.UTF-8")), "LANG"), Some("C.UTF-8"));
        assert!(set(&terminal_env(&env(&[("LC_ALL", "de_DE.UTF-8")]), true, Some("C.UTF-8")), "LANG").is_none());
    }

    #[test]
    fn a_shell_starts_without_the_apps_terminal_variables() {
        std::env::set_var("ITERM_SESSION_ID", "w0t0p0");
        std::env::set_var("LEEWAY_PTY_TEST_KEEP", "kept");
        let dir = tempfile::tempdir().unwrap();
        let mut t = spawn(
            &Place::local(dir.path()),
            Size { cols: 80, rows: 24 },
            &Shell { program: Some("/bin/sh".into()), ..Default::default() },
        )
        .unwrap();
        t.writer
            .write_all(b"echo \"[${ITERM_SESSION_ID-none}][$TERM_PROGRAM][$LEEWAY_PTY_TEST_KEEP]\"; exit 0\n")
            .unwrap();
        t.writer.flush().unwrap();
        let mut reader = t.reader;
        let (tx, rx) = std::sync::mpsc::channel();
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
        t.process.wait().unwrap();
        let start = Instant::now();
        let mut seen = String::new();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(s) = rx.recv_timeout(Duration::from_millis(100)) {
                seen = s;
            }
            if seen.contains("[none][Leeway][kept]") {
                return;
            }
        }
        panic!("the shell's output was {seen:?}");
    }

    #[test]
    fn ssh_terminals_use_the_ssh_program() {
        let place = Place::ssh("me@box", "~/app").unwrap();
        let line = format!("{:?}", command(&place, &Shell::default()).get_argv());
        assert!(line.contains("ssh") && line.contains("-tt") && line.contains("me@box"), "{line}");
    }
}
