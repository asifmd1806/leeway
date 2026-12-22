//! Starting one Firefox for one profile, connected over WebDriver BiDi (see [`crate::bidi`]).
//!
//! Firefox listens on a port on loopback (`--remote-debugging-port=0`: it picks a free one and prints it). It takes
//! one BiDi session at a time, and Leeway's is the one, so nothing else on the computer can drive this Firefox once
//! it's connected.

use crate::cdp::{Conn, Event};
use crate::chrome::{Launched, DEFAULT_SIZE};
use anyhow::{anyhow, Context, Result};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// The folder Firefox keeps a profile key's sign-ins and cookies in: beside Chrome's, inside the key's folder, so
/// clearing the key's data clears both.
pub fn profile_dir(key: &str) -> PathBuf {
    crate::chrome::profile_dir(key).join("firefox")
}

/// The command line Firefox gets: its own profile folder, headless unless it opens a window, and BiDi on a free port.
pub fn args(profile: &Path, window: bool) -> Vec<String> {
    let mut a = vec![
        "--profile".into(),
        profile.display().to_string(),
        "--no-remote".into(),
        "--new-instance".into(),
        "--remote-debugging-port=0".into(),
    ];
    if !window {
        a.push("--headless".into());
    }
    a.push(format!("--window-size={},{}", DEFAULT_SIZE.0, DEFAULT_SIZE.1));
    a.push("about:blank".into());
    a
}

/// Firefox's settings for Leeway's profile, written to its `user.js` before each start: nothing the agent types is
/// kept (no saved passwords, form history or autofill), no first-run pages, updates or reports, downloads go to
/// `downloads` without asking, and closing the last tab leaves the window open.
pub fn prefs(downloads: &Path) -> String {
    let dir = downloads.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    let prefs: &[(&str, &str)] = &[
        ("remote.active-protocols", "1"),
        ("signon.rememberSignons", "false"),
        ("signon.autofillForms", "false"),
        ("browser.formfill.enable", "false"),
        ("extensions.formautofill.addresses.enabled", "false"),
        ("extensions.formautofill.creditCards.enabled", "false"),
        ("browser.shell.checkDefaultBrowser", "false"),
        ("browser.startup.page", "0"),
        ("browser.startup.homepage_override.mstone", "\"ignore\""),
        ("startup.homepage_welcome_url", "\"\""),
        ("browser.aboutwelcome.enabled", "false"),
        ("datareporting.policy.dataSubmissionEnabled", "false"),
        ("toolkit.telemetry.reportingpolicy.firstRun", "false"),
        ("app.update.checkInstallTime", "false"),
        ("app.update.disabledForTesting", "true"),
        ("browser.sessionstore.resume_from_crash", "false"),
        ("browser.tabs.warnOnClose", "false"),
        ("browser.warnOnQuit", "false"),
        ("browser.tabs.closeWindowWithLastTab", "false"),
        ("browser.download.folderList", "2"),
        ("browser.download.useDownloadDir", "true"),
        ("browser.download.always_ask_before_handling_new_types", "false"),
        ("browser.download.alwaysOpenPanel", "false"),
    ];
    let mut out: String = prefs.iter().map(|(k, v)| format!("user_pref(\"{k}\", {v});\n")).collect();
    out.push_str(&format!("user_pref(\"browser.download.dir\", \"{dir}\");\n"));
    out
}

/// How long Firefox gets to say where it listens.
const START_WAIT: Duration = Duration::from_secs(30);

/// Start Firefox at `exe` on `profile` (in a window if `window`), with downloads going to `downloads`, and connect.
pub fn launch(
    exe: &Path,
    profile: &Path,
    downloads: &Path,
    window: bool,
    on_event: Box<dyn Fn(Event) + Send>,
    on_close: Box<dyn FnOnce() + Send>,
) -> Result<Launched> {
    std::fs::create_dir_all(profile)?;
    std::fs::create_dir_all(downloads)?;
    std::fs::write(profile.join("user.js"), prefs(downloads))?;
    let mut cmd = Command::new(exe);
    cmd.args(args(profile, window)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().with_context(|| format!("starting Firefox ({})", exe.display()))?;
    let stderr = child.stderr.take().ok_or_else(|| anyhow!("Firefox has no output to read"))?;
    // Firefox says where it listens on its error output; the rest of that output is read and dropped, so it never
    // fills up and stalls Firefox.
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("leeway-firefox-output".into()).spawn(move || {
        let mut tx = Some(tx);
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(port) = listening_port(&line) {
                if let Some(t) = tx.take() {
                    let _ = t.send(port);
                }
            }
        }
    });
    let start = std::time::Instant::now();
    let port = loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(p) => break p,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if start.elapsed() > START_WAIT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(anyhow!("Firefox didn't start within {} s", START_WAIT.as_secs()));
                }
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(anyhow!(
                        "Firefox stopped as it started ({status}); is this profile open in another Leeway?"
                    ));
                }
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(anyhow!("Firefox didn't say where it listens"));
            }
        }
    };
    let connected =
        crate::bidi::connect(port).map(|(tx, rx)| Conn::start(Box::new(tx), Box::new(rx), on_event, on_close));
    match connected {
        Ok(conn) => Ok(Launched { child, conn }),
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

/// The port in Firefox's "WebDriver BiDi listening on ws://127.0.0.1:PORT" line.
pub fn listening_port(line: &str) -> Option<u16> {
    let rest = line.split("WebDriver BiDi listening on ws://").nth(1)?;
    let hostport = rest.split(['/', ' ']).next()?;
    hostport.rsplit_once(':')?.1.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_keeps_firefox_to_itself() {
        let a = args(Path::new("/p/firefox"), false);
        assert_eq!(a[..2], ["--profile".to_string(), "/p/firefox".to_string()]);
        assert!(a.contains(&"--no-remote".to_string()));
        assert!(a.contains(&"--remote-debugging-port=0".to_string()));
        assert!(a.contains(&"--headless".to_string()));
        assert!(!args(Path::new("/p"), true).contains(&"--headless".to_string()));
    }

    #[test]
    fn the_profile_keeps_no_passwords_and_downloads_without_asking() {
        let p = prefs(Path::new("/home/me/.leeway/browsers/downloads/p-x"));
        assert!(p.contains("user_pref(\"signon.rememberSignons\", false);"));
        assert!(p.contains("user_pref(\"browser.formfill.enable\", false);"));
        assert!(p.contains("user_pref(\"browser.download.dir\", \"/home/me/.leeway/browsers/downloads/p-x\");"));
        assert!(prefs(Path::new(r#"C:\a "b""#)).contains(r#""C:\\a \"b\"""#));
    }

    #[test]
    fn reads_the_port_firefox_listens_on() {
        assert_eq!(listening_port("WebDriver BiDi listening on ws://127.0.0.1:41753"), Some(41753));
        assert_eq!(
            listening_port("1700000000000\tRemoteAgent\tINFO\tWebDriver BiDi listening on ws://localhost:9222/"),
            Some(9222)
        );
        assert_eq!(listening_port("console.log: hello"), None);
    }

    #[test]
    fn firefox_keeps_its_profile_inside_the_keys_folder() {
        assert_eq!(profile_dir("p-x").parent(), Some(crate::chrome::profile_dir("p-x").as_path()));
    }
}
