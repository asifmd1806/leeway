//! Starting one Chromium-family browser (Chrome, Chromium, Edge, Brave) for one profile, connected over CDP. Where
//! the browser opens a window and where its profiles and downloads live holds for Firefox too (see [`crate::firefox`]).

use crate::cdp::{Conn, Event};
use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The width and height a page gets until the side panel says how big it is.
pub const DEFAULT_SIZE: (u32, u32) = (1280, 800);

/// Whether the browser starts in a window of its own (see [`wants_window`]), from this process's environment.
pub fn opens_window() -> bool {
    wants_window(|k| std::env::var(k).ok().filter(|v| !v.is_empty()), cfg!(target_os = "macos") || cfg!(windows))
}

/// Whether the browser starts in a window: wherever there's a screen to show one, which on Linux is a display named by
/// `DISPLAY` or `WAYLAND_DISPLAY`. Not when Leeway runs from an SSH login (an SSH host's browser, `leeway serve` on a
/// server: the window would open on a screen nobody there sees), nor with `LEEWAY_BROWSER_HEADLESS` set.
pub fn wants_window(env: impl Fn(&str) -> Option<String>, desktop: bool) -> bool {
    if env("LEEWAY_BROWSER_HEADLESS").is_some() || env("SSH_CONNECTION").is_some() || env("SSH_CLIENT").is_some() {
        return false;
    }
    desktop || env("DISPLAY").is_some() || env("WAYLAND_DISPLAY").is_some()
}

/// The command line Chrome gets: headless (or in a window, for Open in a window), its own profile folder, nothing
/// that syncs, signs in to Google or saves passwords, and CDP over the pipe (or a port on loopback where there's no
/// pipe).
pub fn args(profile: &Path, pipe: bool, window: bool) -> Vec<String> {
    let mut a = vec![format!("--user-data-dir={}", profile.display())];
    if !window {
        a.push("--headless=new".into());
        a.push("--mute-audio".into());
    }
    a.extend([
        // Leeway closes Chrome itself when it's done: no offer to restore pages on the next start.
        "--hide-crash-restore-bubble".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-sync".into(),
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-default-apps".into(),
        "--disable-features=Translate,MediaRouter,OptimizationHints,AutofillServerCommunication".into(),
        "--password-store=basic".into(),
        "--use-mock-keychain".into(),
        format!("--window-size={},{}", DEFAULT_SIZE.0, DEFAULT_SIZE.1),
    ]);
    a.push(if pipe { "--remote-debugging-pipe".into() } else { "--remote-debugging-port=0".into() });
    if cfg!(target_os = "linux") {
        a.push("--disable-dev-shm-usage".into());
        // Chrome's own sandbox refuses to start as root (containers); the site list still applies.
        #[cfg(unix)]
        if unsafe { libc::geteuid() } == 0 {
            a.push("--no-sandbox".into());
        }
    }
    a.push("about:blank".into());
    a
}

/// Turn off the password manager and form autofill in the profile before Chrome starts, so nothing the agent types
/// is kept by Chrome.
pub fn prepare_profile(profile: &Path) -> Result<()> {
    let dir = profile.join("Default");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("Preferences");
    let mut prefs: Value =
        std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}));
    if !prefs.is_object() {
        prefs = json!({});
    }
    // Leeway closed this Chrome itself last time: it starts without asking to restore pages.
    if !prefs["profile"].is_object() {
        prefs["profile"] = json!({});
    }
    prefs["profile"]["exit_type"] = json!("Normal");
    prefs["profile"]["exited_cleanly"] = json!(true);
    prefs["credentials_enable_service"] = json!(false);
    prefs["credentials_enable_autosignin"] = json!(false);
    for (k, v) in [
        ("profile", json!({"password_manager_enabled": false})),
        ("autofill", json!({"profile_enabled": false, "credit_card_enabled": false})),
    ] {
        if !prefs[k].is_object() {
            prefs[k] = json!({});
        }
        for (kk, vv) in v.as_object().into_iter().flatten() {
            prefs[k][kk] = vv.clone();
        }
    }
    std::fs::write(&path, prefs.to_string())?;
    Ok(())
}

pub struct Launched {
    pub child: Child,
    pub conn: Conn,
}

/// Start Chrome at `exe` on `profile` (in a window if `window`) and connect to it.
pub fn launch(
    exe: &Path,
    profile: &Path,
    window: bool,
    on_event: Box<dyn Fn(Event) + Send>,
    on_close: Box<dyn FnOnce() + Send>,
) -> Result<Launched> {
    std::fs::create_dir_all(profile)?;
    prepare_profile(profile)?;
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        cmd.args(args(profile, true, window));
        let (child, writer, reader) =
            crate::pipe::spawn(&mut cmd).with_context(|| format!("starting Chrome ({})", exe.display()))?;
        let conn = Conn::start(
            Box::new(crate::pipe::PipeSender::new(writer)),
            Box::new(crate::pipe::PipeReceiver::new(reader)),
            on_event,
            on_close,
        );
        Ok(Launched { child, conn })
    }
    #[cfg(not(unix))]
    {
        cmd.args(args(profile, false, window));
        let port_file = profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&port_file);
        let mut child = cmd.spawn().with_context(|| format!("starting Chrome ({})", exe.display()))?;
        let (port, path) = wait_for_port(&port_file, &mut child)?;
        let (tx, rx) = crate::ws::connect("127.0.0.1", port, &path)?;
        let conn = Conn::start(Box::new(tx), Box::new(rx), on_event, on_close);
        Ok(Launched { child, conn })
    }
}

/// Wait for Chrome to write the port it listens on (its first line) and the browser's address (its second).
#[allow(dead_code)]
pub fn wait_for_port(file: &Path, child: &mut Child) -> Result<(u16, String)> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if let Ok(t) = std::fs::read_to_string(file) {
            let mut lines = t.lines();
            if let (Some(p), Some(path)) = (lines.next(), lines.next()) {
                if let Ok(port) = p.trim().parse() {
                    return Ok((port, path.trim().to_string()));
                }
            }
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(anyhow!("Chrome stopped as it started ({status}); is this profile open in another Leeway?"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(anyhow!("Chrome didn't start within 30 s"))
}

/// Where Chrome writes a profile's downloads while they come in, before they move to the chat's folder.
pub fn downloads_dir(key: &str) -> PathBuf {
    leeway_core::config::home().join("browsers").join("downloads").join(safe_name(key))
}

fn safe_name(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

/// The folder a profile key keeps its sign-ins and cookies in.
pub fn profile_dir(key: &str) -> PathBuf {
    leeway_core::config::home().join("browsers").join("profiles").join(safe_name(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_keeps_chrome_to_itself() {
        let a = args(Path::new("/p"), true, false);
        assert!(a.contains(&"--user-data-dir=/p".to_string()));
        assert!(a.contains(&"--remote-debugging-pipe".to_string()));
        assert!(!a.iter().any(|x| x.starts_with("--remote-debugging-port")));
        assert!(a.contains(&"--headless=new".to_string()));
        assert!(a.contains(&"--disable-sync".to_string()));
        assert!(a.contains(&"--password-store=basic".to_string()));
        assert!(args(Path::new("/p"), false, false).contains(&"--remote-debugging-port=0".to_string()));
    }

    #[test]
    fn chrome_opens_a_window_where_there_is_a_screen() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        assert!(wants_window(env(&[]), true));
        assert!(!wants_window(env(&[]), false));
        assert!(wants_window(env(&[("DISPLAY", ":0")]), false));
        assert!(wants_window(env(&[("WAYLAND_DISPLAY", "wayland-0")]), false));
        // From an SSH login (a host's browser), or when asked, it runs without one.
        assert!(!wants_window(env(&[("DISPLAY", ":0"), ("SSH_CONNECTION", "1.2.3.4 5 6.7.8.9 22")]), false));
        assert!(!wants_window(env(&[("SSH_CLIENT", "1.2.3.4 5 22")]), true));
        assert!(!wants_window(env(&[("LEEWAY_BROWSER_HEADLESS", "1")]), true));
    }

    #[test]
    fn a_window_is_chrome_without_headless() {
        let a = args(Path::new("/p"), true, true);
        assert!(!a.iter().any(|x| x.starts_with("--headless")));
        assert!(a.contains(&"--user-data-dir=/p".to_string()));
        assert!(a.contains(&"--disable-sync".to_string()));
        assert_eq!(a.last().map(String::as_str), Some("about:blank"));
    }

    #[test]
    fn the_profile_keeps_no_passwords_and_keeps_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Default")).unwrap();
        std::fs::write(
            dir.path().join("Default/Preferences"),
            r#"{"profile":{"name":"x","password_manager_enabled":true},"homepage":"h"}"#,
        )
        .unwrap();
        prepare_profile(dir.path()).unwrap();
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join("Default/Preferences")).unwrap()).unwrap();
        assert_eq!(v["profile"]["password_manager_enabled"], false);
        assert_eq!(v["profile"]["name"], "x");
        assert_eq!(v["profile"]["exit_type"], "Normal");
        assert_eq!(v["homepage"], "h");
        assert_eq!(v["credentials_enable_service"], false);
        assert_eq!(v["autofill"]["profile_enabled"], false);
    }

    #[test]
    fn every_profile_is_leeways_own_folder() {
        // The person's own Chrome profile is never used, whichever Chrome runs: each profile lives under
        // ~/.leeway/browsers/profiles and is passed as --user-data-dir.
        let base = leeway_core::config::home().join("browsers").join("profiles");
        for key in ["p-abc", "_shared", "../../.config/google-chrome", "Default"] {
            let dir = profile_dir(key);
            assert_eq!(dir.parent(), Some(base.as_path()), "{key}");
            assert!(args(&dir, true, false).contains(&format!("--user-data-dir={}", dir.display())));
        }
    }

    #[test]
    fn profile_folders_have_safe_names() {
        assert!(profile_dir("proj/../x").ends_with("proj____x"));
    }
}
