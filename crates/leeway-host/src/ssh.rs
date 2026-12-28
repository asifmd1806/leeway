//! Reaching another computer with the `ssh` program: checking a destination, the options Leeway adds, and the
//! command lines the other computer's shell runs.
//!
//! The other computer's login shell reads the command line, so everything in it is single-quoted, and the work is
//! done by `sh -c` with a fixed script that takes the folder and the program as arguments. That keeps the quoting to
//! one rule, whatever the login shell.

#[cfg(unix)]
use std::path::PathBuf;

/// Check `target` can be given to `ssh` as the destination: not empty, no spaces or control characters, and not
/// starting with `-` (which `ssh` would take as an option, such as `-oProxyCommand=…`).
pub fn check_target(target: &str) -> Result<(), String> {
    if target.is_empty() {
        return Err("the host is empty".into());
    }
    if target.len() > 255 {
        return Err("the host is too long".into());
    }
    if target.starts_with('-') {
        return Err(format!("{target:?} is not a host: it starts with -"));
    }
    if let Some(c) = target.chars().find(|c| !(c.is_ascii_alphanumeric() || "._-@:%[]/".contains(*c))) {
        return Err(format!("{target:?} is not a host: it has {c:?} in it"));
    }
    Ok(())
}

/// Check `path` is a folder path on the other computer: absolute (`/srv/app`) or in the home folder (`~`,
/// `~/src/app`), on one line.
pub fn check_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("the folder is empty".into());
    }
    if path.chars().any(|c| c.is_control()) {
        return Err("the folder has a control character in it".into());
    }
    if !(path.starts_with('/') || path == "~" || path.starts_with("~/")) {
        return Err(format!("{path} is not an absolute path (start it with / or ~/)"));
    }
    Ok(())
}

/// Quote `s` for a POSIX shell: in single quotes, with each `'` written as `'\''`.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Quote one POSIX argument, leaving simple non-empty ASCII words unquoted. Use only for
/// an argument in an already fixed command (not arbitrary shell syntax or a command position).
/// The allowlist preserves the compact spelling of Git's remote command line.
pub fn quote_if_needed(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@,+%".contains(c)) {
        s.to_string()
    } else {
        quote(s)
    }
}

/// The folder handling both scripts share: `$1` is the folder, with `~` and `~/…` taken as the home folder.
const ENTER: &str = r#"d=$1; shift; case $d in "~") d=$HOME;; "~/"*) d=$HOME/${d#"~/"};; esac; "#;

/// Runs a program in a folder: `sh -c EXEC leeway FOLDER PROGRAM ARGS…`. Exits with 125 when the folder is missing.
const EXEC: &str = r#"cd -- "$d" || exit 125; exec "$@""#;

/// Starts the person's login shell in a folder, or in their home folder (with a line saying so) when it is missing.
const TERMINAL: &str = r#"cd -- "$d" 2>/dev/null || { printf "leeway: %s is missing on this computer, so this terminal starts in %s\r\n" "$d" "$HOME"; cd; }; exec "${SHELL:-/bin/sh}" -l"#;

/// Lists the folder `$1`, one `KIND NAME` record per entry ended by a NUL: `d` folder, `l` link, `f` anything else.
pub const LIST_SCRIPT: &str = r#"cd -- "$1" || exit 1; for f in * .*; do case $f in .|..) continue;; esac; if [ -L "$f" ]; then t=l; elif [ -d "$f" ]; then t=d; elif [ -e "$f" ]; then t=f; else continue; fi; printf "%s %s\0" "$t" "$f"; done"#;

/// The command line that runs `argv` in `dir` on the other computer.
pub fn remote_exec(dir: &str, argv: &[&str]) -> String {
    let mut line = format!("exec sh -c {} leeway {}", quote(&format!("{ENTER}{EXEC}")), quote(dir));
    for a in argv {
        line.push(' ');
        line.push_str(&quote(a));
    }
    line
}

/// The command line that starts an interactive login shell in `dir` on the other computer.
pub fn remote_terminal(dir: &str) -> String {
    format!("exec sh -c {} leeway {}", quote(&format!("{ENTER}{TERMINAL}")), quote(dir))
}

/// The options Leeway gives `ssh`. A terminal (`interactive`) gets a pseudo-terminal on the other side and may ask
/// for a password; a command never asks (`BatchMode`) and gives up connecting after 15 seconds.
///
/// Prefer [`options`] or [`command`], which add what Settings > SSH hosts keeps for the host.
pub fn args(interactive: bool) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    if interactive {
        a.push("-tt".into());
    } else {
        a.extend(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15"].map(String::from));
    }
    a.extend(["-o", "ServerAliveInterval=30"].map(String::from));
    #[cfg(unix)]
    if let Some(dir) = control_dir() {
        a.extend([
            "-o".into(),
            "ControlMaster=auto".into(),
            "-o".into(),
            format!("ControlPath={}/%C", dir.display()),
            "-o".into(),
            "ControlPersist=300".into(),
        ]);
    }
    a
}

/// What Leeway gives `ssh` to reach `target`: the arguments that go before the destination, and environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// The environment variable that tells the app, started by `ssh` as its `SSH_ASKPASS` program, which host's password
/// to give (see [`crate::hosts`]).
pub const ASKPASS_HOST: &str = "LEEWAY_ASKPASS_HOST";

/// [`args`], plus Leeway's ssh config file (`-F`, see [`crate::hosts`]) when it exists, and for a host that signs in
/// with a password, the app as `ssh`'s password program in place of `BatchMode` (which would turn it off).
pub fn options(target: &str, interactive: bool) -> Options {
    let mut o = Options { args: args(interactive), env: Vec::new() };
    let config = crate::hosts::config_path();
    if config.is_file() {
        o.args.splice(0..0, ["-F".to_string(), config.display().to_string()]);
    }
    let entry = crate::hosts::entry_for(target);
    if entry.as_ref().is_some_and(|e| e.auth == crate::hosts::Auth::Password) {
        if let (Some(e), Ok(exe)) = (entry, std::env::current_exe()) {
            if let Some(i) = o.args.iter().position(|a| a == "BatchMode=yes") {
                o.args[i] = "NumberOfPasswordPrompts=1".into();
            }
            o.env.push(("SSH_ASKPASS".into(), exe.display().to_string()));
            o.env.push(("SSH_ASKPASS_REQUIRE".into(), "force".into()));
            o.env.push((ASKPASS_HOST.into(), e.name));
        }
    }
    o
}

/// An `ssh` command with [`options`] for `target`; the caller adds the destination and the remote command.
pub fn command(target: &str, interactive: bool) -> std::process::Command {
    let o = options(target, interactive);
    let mut c = std::process::Command::new("ssh");
    c.args(&o.args);
    for (k, v) in o.env {
        c.env(k, v);
    }
    crate::no_window(&mut c);
    c
}

/// Where shared connections' sockets go: `~/.leeway/ssh`, made private. None (no sharing) when it can't be made, or
/// its path is too long for a socket or has spaces in it.
#[cfg(unix)]
fn control_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let dir = crate::home_dir().join(".leeway").join("ssh");
    let s = dir.to_str()?;
    // A socket path is limited to about 104 bytes; %C is 40, and ssh adds a temporary suffix while it binds.
    if s.len() > 45 || s.contains(char::is_whitespace) {
        return None;
    }
    if !dir.is_dir() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).ok()?;
    }
    let meta = std::fs::metadata(&dir).ok()?;
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    }
    Some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        for ok in ["box", "me@box", "me@10.0.0.5", "build-box.example.com", "ssh://me@box:2222", "me@[fe80::1%eth0]"] {
            assert!(check_target(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-oProxyCommand=sh", "me@box rm", "a;b", "a$(b)", "a\nb", "a'b"] {
            assert!(check_target(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn paths() {
        for ok in ["/", "/srv/app", "~", "~/src"] {
            assert!(check_path(ok).is_ok(), "{ok}");
        }
        for bad in ["", "srv", "~me/x", "/a\nb"] {
            assert!(check_path(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), "'it'\\''s'");
        // The scripts are single-quoted whole, so they must not hold a single quote.
        for s in [ENTER, EXEC, TERMINAL, LIST_SCRIPT] {
            assert!(!s.contains('\''));
        }
        assert!(remote_exec("/srv", &["git", "log", "-1"]).ends_with("leeway '/srv' 'git' 'log' '-1'"));
        assert!(remote_terminal("~").ends_with("leeway '~'"));
    }

    #[cfg(unix)]
    #[test]
    fn quoted_arguments_round_trip_without_shell_expansion() {
        let inputs = [
            "",
            "plain-_./=:@,+%123",
            "a b",
            "it's",
            "雪",
            "line\nbreak",
            "\ttab",
            "$(printf unexpected)",
            "`printf unexpected`",
            "$HOME",
            "~",
            "*?[x]",
            "'\"; printf unexpected; #",
            "\\",
            "-n",
            "x=y",
            "!",
            "a|b",
            "a&b",
        ];
        assert_eq!(quote_if_needed("plain-_./=:@,+%123"), "plain-_./=:@,+%123");
        assert_eq!(quote_if_needed(""), "''");
        for input in inputs {
            for quoted in [quote(input), quote_if_needed(input)] {
                let out =
                    std::process::Command::new("sh").args(["-c", &format!("printf '%s' {quoted}")]).output().unwrap();
                assert!(out.status.success(), "{quoted:?}");
                assert_eq!(out.stdout, input.as_bytes(), "{quoted:?}");
                assert!(out.stderr.is_empty(), "{quoted:?}");
            }
        }
    }

    #[test]
    fn options() {
        let a = args(false);
        assert!(a.contains(&"BatchMode=yes".to_string()) && !a.contains(&"-tt".to_string()));
        let t = args(true);
        assert!(t.contains(&"-tt".to_string()) && !t.contains(&"BatchMode=yes".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn terminal_script_starts_a_shell_in_the_folder_or_home() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().canonicalize().unwrap().display().to_string();
        let run = |folder: &str| {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(remote_terminal(folder))
                .env("HOME", &d)
                .env("SHELL", "/bin/sh")
                .stdin(std::process::Stdio::piped())
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        // With empty input the shell ends at once; only a missing folder gets the line.
        assert!(!run(&d).contains("is missing"));
        assert!(run("/no/such/folder").contains("is missing on this computer"));
    }
}
