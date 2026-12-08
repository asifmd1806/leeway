//! PATH for an app started outside a terminal. On macOS, an app opened from Finder or the Dock inherits launchd's
//! bare PATH instead of the one the person's shell sets up, so commands such as `brew`, `cargo` or `node` would not
//! be found by the agent's bash. Only PATH is taken from the shell: keys and other variables are left alone.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MARK: &str = "__LEEWAY_PATH__";

/// PATH as `shell` sets it up for a login, interactive session, or None if the shell fails or takes over 3 seconds.
pub fn login_shell_path(shell: &str) -> Option<String> {
    let mut child = Command::new(shell)
        .args(["-ilc", &format!("printf '{MARK}%s{MARK}' \"$PATH\"")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    extract(&out)
}

/// The PATH between the markers, ignoring anything the shell's startup files print.
fn extract(out: &str) -> Option<String> {
    let start = out.find(MARK)? + MARK.len();
    let len = out[start..].find(MARK)?;
    let path = out[start..start + len].trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// Replace PATH with the login shell's PATH. Call before any other thread starts.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn adopt_login_shell_path() {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    if let Some(path) = login_shell_path(&shell) {
        std::env::set_var("PATH", path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_path_among_shell_noise() {
        assert_eq!(extract("welcome!\n__LEEWAY_PATH__/a:/b__LEEWAY_PATH__"), Some("/a:/b".into()));
        assert_eq!(extract("no markers"), None);
        assert_eq!(extract("__LEEWAY_PATH____LEEWAY_PATH__"), None);
    }

    #[test]
    fn reads_path_from_a_real_shell() {
        let p = login_shell_path("/bin/sh").or_else(|| login_shell_path("bash"));
        assert!(p.is_some_and(|p| p.contains("/bin")));
    }
}
