//! How Firefox starts for one profile, with WebDriver BiDi on a port on loopback (see [`crate::driver::Bidi`]).

use crate::chrome::DEFAULT_SIZE;
use std::path::{Path, PathBuf};

/// The folder Firefox keeps a profile key's sign-ins and cookies in: beside Chrome's, inside the key's folder.
pub fn profile_dir(key: &str) -> PathBuf {
    crate::chrome::profile_dir(key).join("firefox")
}

/// The command line Firefox gets: its own profile folder, headless unless it opens a window, and BiDi on `port`.
pub fn args(profile: &Path, window: bool, port: u16) -> Vec<String> {
    let mut a = vec![
        "--profile".into(),
        profile.display().to_string(),
        "--no-remote".into(),
        "--new-instance".into(),
        format!("--remote-debugging-port={port}"),
    ];
    if !window {
        a.push("--headless".into());
    }
    a.push(format!("--window-size={},{}", DEFAULT_SIZE.0, DEFAULT_SIZE.1));
    a.push("about:blank".into());
    a
}

/// Firefox's settings for Leeway's profile, written to its `user.js` before each start: nothing the agent types is
/// kept (no saved passwords, form history or autofill), no first-run pages, updates or reports, and closing the last
/// tab leaves the window open.
pub fn prefs() -> String {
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
    ];
    prefs.iter().map(|(k, v)| format!("user_pref(\"{k}\", {v});\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_keeps_firefox_to_itself() {
        let a = args(Path::new("/p/firefox"), false, 9333);
        assert_eq!(a[..2], ["--profile".to_string(), "/p/firefox".to_string()]);
        assert!(a.contains(&"--no-remote".to_string()));
        assert!(a.contains(&"--remote-debugging-port=9333".to_string()));
        assert!(a.contains(&"--headless".to_string()));
        assert!(!args(Path::new("/p"), true, 9333).contains(&"--headless".to_string()));
    }

    #[test]
    fn the_profile_keeps_no_passwords() {
        let p = prefs();
        assert!(p.contains("user_pref(\"signon.rememberSignons\", false);"));
        assert!(p.contains("user_pref(\"browser.formfill.enable\", false);"));
    }

    #[test]
    fn firefox_keeps_its_profile_inside_the_keys_folder() {
        assert_eq!(profile_dir("p-x").parent(), Some(crate::chrome::profile_dir("p-x").as_path()));
    }
}
