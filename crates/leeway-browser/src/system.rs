//! The Chrome already installed on this computer: the browser runs it when the person picks it in Settings > Browser >
//! Chrome, or by default when they haven't picked and it can be used.
//!
//! Leeway looks where each system puts Google Chrome and Chromium, takes the first it finds that it can run, and
//! reads its version without starting a window. A Chrome older than [`MIN_MAJOR`], or Ubuntu's Snap Chromium (which
//! can't open a profile folder under `~/.leeway`), is found but not used. Leeway never starts it on the person's own
//! profile: every Chrome the browser starts gets `--user-data-dir` in `~/.leeway/browsers/profiles/` (see
//! [`crate::chrome`]), so the person's own Chrome, its sign-ins and its windows are left alone, and a Chrome the person
//! has open keeps running beside it.

use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The oldest Chrome the browser runs: the headless mode it opens pages in settled in Chrome 120.
pub const MIN_MAJOR: u32 = 120;

/// A Chrome found on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemChrome {
    pub path: PathBuf,
    /// Its version, when Leeway could read it.
    pub version: Option<String>,
    /// Why the browser can't use it, in a few words; None when it can.
    pub problem: Option<String>,
}

impl SystemChrome {
    pub fn usable(&self) -> bool {
        self.problem.is_none()
    }

    pub fn to_json(&self) -> Value {
        json!({"path": self.path.display().to_string(), "version": self.version, "problem": self.problem})
    }
}

/// Where Chrome and Chromium are installed on `os`, best first. `home` is the person's home folder and `env` reads
/// an environment variable (both passed in so tests can say what they are).
pub fn candidates(os: &str, home: Option<&Path>, env: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    match os {
        "macos" => {
            let apps = [("Google Chrome.app", "Google Chrome"), ("Chromium.app", "Chromium")];
            for (app, exe) in apps {
                out.push(Path::new("/Applications").join(app).join("Contents/MacOS").join(exe));
                if let Some(h) = home {
                    out.push(h.join("Applications").join(app).join("Contents/MacOS").join(exe));
                }
            }
        }
        "windows" => {
            for var in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
                if let Some(base) = env(var) {
                    out.push(PathBuf::from(base).join("Google").join("Chrome").join("Application").join("chrome.exe"));
                }
            }
            if let Some(base) = env("LOCALAPPDATA") {
                out.push(PathBuf::from(base).join("Chromium").join("Application").join("chrome.exe"));
            }
        }
        _ => {
            const NAMES: [&str; 4] = ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser"];
            out.extend(["/opt/google/chrome/chrome", "/usr/bin/google-chrome-stable", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"].map(PathBuf::from));
            if let Some(path) = env("PATH") {
                for dir in std::env::split_paths(&path) {
                    out.extend(NAMES.iter().map(|n| dir.join(n)));
                }
            }
            out.push(PathBuf::from("/snap/bin/chromium"));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// The Chrome installed on this computer: the first one the browser can use, else the first one found (with why it
/// can't be used). Read again at most every 30 seconds.
pub fn find() -> Option<SystemChrome> {
    static CACHE: Mutex<Option<(Instant, Option<SystemChrome>)>> = Mutex::new(None);
    if let Ok(c) = CACHE.lock() {
        if let Some((at, found)) = c.as_ref() {
            if at.elapsed() < Duration::from_secs(30) {
                return found.clone();
            }
        }
    }
    let found = find_now();
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), found.clone()));
    }
    found
}

fn find_now() -> Option<SystemChrome> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let mut paths = registered();
    paths.extend(candidates(std::env::consts::OS, home.as_deref(), &|v| std::env::var_os(v)));
    let mut first = None;
    let mut seen = std::collections::HashSet::new();
    for p in paths.into_iter().filter(|p| p.is_file()) {
        let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if !seen.insert(key) {
            continue;
        }
        let c = inspect(&p);
        if c.usable() {
            return Some(c);
        }
        first.get_or_insert(c);
    }
    first
}

/// What Windows says is the path of chrome.exe (its App Paths entry), when it says.
fn registered() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let mut out = Vec::new();
        for root in ["HKLM", "HKCU"] {
            let key = format!(r"{root}\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe");
            if let Ok(o) = std::process::Command::new("reg").args(["query", &key, "/ve"]).creation_flags(NO_WINDOW).output() {
                if let Some(p) = reg_default_value(&String::from_utf8_lossy(&o.stdout)) {
                    out.push(PathBuf::from(p));
                }
            }
        }
        out
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// The value of `reg query KEY /ve`'s output: `    (Default)    REG_SZ    C:\...\chrome.exe`.
#[allow(dead_code)]
pub fn reg_default_value(out: &str) -> Option<String> {
    out.lines().find_map(|l| l.split_once("REG_SZ").map(|(_, v)| v.trim().trim_matches('"').to_string())).filter(|v| !v.is_empty())
}

/// What Leeway knows about the Chrome at `path`.
pub fn inspect(path: &Path) -> SystemChrome {
    let mut c = SystemChrome { path: path.to_path_buf(), version: None, problem: None };
    if is_snap(path) {
        c.problem = Some("Snap Chromium can't be used".into());
        return c;
    }
    c.version = version_of(path);
    if let Some(v) = &c.version {
        c.problem = too_old(v);
    }
    c
}

/// Why Chrome `version` is too old for the browser, or None when it's new enough (or the version can't be read).
pub fn too_old(version: &str) -> Option<String> {
    let major: u32 = version.split('.').next()?.parse().ok()?;
    (major < MIN_MAJOR).then(|| format!("Chrome {version} is older than {MIN_MAJOR}"))
}

/// Ubuntu's Chromium, a Snap (or the script in /usr/bin that starts it): its confinement keeps it out of hidden
/// folders in the home folder, so it can't open Leeway's profile folder.
fn is_snap(path: &Path) -> bool {
    if cfg!(not(target_os = "linux")) {
        return false;
    }
    if std::fs::canonicalize(path).map(|p| p.starts_with("/snap/")).unwrap_or(false) || path.starts_with("/snap/") {
        return true;
    }
    // A small script that hands over to the Snap.
    match std::fs::read(path) {
        Ok(b) if b.len() < 64 * 1024 && b.starts_with(b"#!") => String::from_utf8_lossy(&b).contains("/snap/"),
        _ => false,
    }
}

/// Chrome's version, read without opening a window: from the app bundle's Info.plist on macOS, from the version
/// folder beside chrome.exe on Windows, and from `--version` elsewhere.
fn version_of(path: &Path) -> Option<String> {
    if cfg!(target_os = "macos") {
        let plist = path.parent()?.parent()?.join("Info.plist");
        if let Some(v) = std::fs::read_to_string(plist).ok().and_then(|t| plist_version(&t)) {
            return Some(v);
        }
    }
    if cfg!(windows) {
        return windows_version(path.parent()?);
    }
    let out = run_with_timeout(path, Duration::from_secs(5))?;
    version_in(&out)
}

/// `CFBundleShortVersionString` from an Info.plist.
pub fn plist_version(plist: &str) -> Option<String> {
    let after = plist.split("<key>CFBundleShortVersionString</key>").nth(1)?;
    let v = after.split("<string>").nth(1)?.split("</string>").next()?.trim();
    looks_like_version(v).then(|| v.to_string())
}

/// The newest version folder beside chrome.exe (`Application\131.0.6778.86\`).
pub fn windows_version(app_dir: &Path) -> Option<String> {
    std::fs::read_dir(app_dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| looks_like_version(n))
        .max_by_key(|n| n.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>())
}

/// The version in `chrome --version`'s output ("Google Chrome 131.0.6778.85", "Chromium 131.0.6778.85 snap").
pub fn version_in(out: &str) -> Option<String> {
    out.split_whitespace().find(|w| looks_like_version(w)).map(str::to_string)
}

fn looks_like_version(s: &str) -> bool {
    s.contains('.') && s.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn run_with_timeout(path: &Path, limit: Duration) -> Option<String> {
    use std::io::Read;
    let mut child = std::process::Command::new(path)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut s = String::new();
    child.stdout.take()?.read_to_string(&mut s).ok()?;
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn looks_where_each_system_installs_chrome() {
        let mac = candidates("macos", Some(Path::new("/Users/me")), &env_of(&[]));
        assert_eq!(mac[0], Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"));
        assert!(mac.contains(&PathBuf::from("/Users/me/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")));
        assert!(mac.contains(&PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium")));

        let win = candidates("windows", None, &env_of(&[("PROGRAMFILES", r"C:\Program Files"), ("LOCALAPPDATA", r"C:\Users\me\AppData\Local")]));
        assert_eq!(win[0], PathBuf::from(r"C:\Program Files").join("Google").join("Chrome").join("Application").join("chrome.exe"));
        assert!(win.iter().any(|p| p.starts_with(r"C:\Users\me\AppData\Local") && p.to_string_lossy().contains("Chromium")));

        let linux = candidates("linux", None, &env_of(&[("PATH", "/usr/local/bin:/usr/bin")]));
        assert_eq!(linux[0], Path::new("/opt/google/chrome/chrome"));
        assert!(linux.contains(&PathBuf::from("/usr/local/bin/google-chrome")));
        assert_eq!(linux.iter().filter(|p| **p == Path::new("/usr/bin/chromium")).count(), 1, "no path twice");
        assert_eq!(linux.last().map(PathBuf::as_path), Some(Path::new("/snap/bin/chromium")), "Snap Chromium last");
    }

    #[test]
    fn reads_the_version_each_way() {
        assert_eq!(version_in("Google Chrome 131.0.6778.85 \n").as_deref(), Some("131.0.6778.85"));
        assert_eq!(version_in("Chromium 120.0.6099.71 built on Debian").as_deref(), Some("120.0.6099.71"));
        assert_eq!(version_in("nothing here"), None);
        let plist = "<dict>\n\t<key>CFBundleName</key>\n\t<string>Chrome</string>\n\t<key>CFBundleShortVersionString</key>\n\t<string>131.0.6778.86</string>\n</dict>";
        assert_eq!(plist_version(plist).as_deref(), Some("131.0.6778.86"));
        assert_eq!(reg_default_value("\r\nHKEY_LOCAL_MACHINE\\...\\chrome.exe\r\n    (Default)    REG_SZ    C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe\r\n").as_deref(), Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert_eq!(reg_default_value("ERROR: The system was unable to find the specified registry key"), None);
    }

    #[test]
    fn picks_the_newest_version_folder_beside_chrome_exe() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["130.0.6723.117", "131.0.6778.86", "SetupMetrics", "Dictionaries"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        std::fs::write(dir.path().join("chrome.exe"), b"").unwrap();
        assert_eq!(windows_version(dir.path()).as_deref(), Some("131.0.6778.86"));
    }

    #[test]
    fn an_old_chrome_is_found_but_not_used() {
        assert_eq!(too_old("119.0.6045.105").as_deref(), Some("Chrome 119.0.6045.105 is older than 120"));
        assert_eq!(too_old("120.0.6099.71"), None);
        assert_eq!(too_old("131.0.6778.85"), None);
        assert_eq!(too_old("odd"), None);
    }

    #[cfg(unix)]
    #[test]
    fn inspects_a_chrome_by_running_it_for_its_version() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fake = |name: &str, body: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let new = fake("new-chrome", "#!/bin/sh\necho 'Google Chrome 131.0.6778.85'\n");
        let old = fake("old-chrome", "#!/bin/sh\necho 'Chromium 109.0.5414.74'\n");
        let c = inspect(&new);
        assert_eq!(c.version.as_deref(), Some("131.0.6778.85"));
        assert!(c.usable());
        let c = inspect(&old);
        assert!(!c.usable());
        assert!(c.problem.unwrap().contains("older than 120"));
        if cfg!(target_os = "linux") {
            let snap = fake("chromium-browser", "#!/bin/sh\nexec /snap/bin/chromium \"$@\"\n");
            let c = inspect(&snap);
            assert_eq!(c.problem.as_deref(), Some("Snap Chromium can't be used"));
        }
    }
}
