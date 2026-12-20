//! The browsers installed on this computer, and the one the browser runs: Leeway ships no browser of its own and
//! downloads none, it starts whichever it finds.
//!
//! It looks where each system puts Google Chrome, Chromium, Microsoft Edge, Brave and Firefox, in that order, and
//! takes the first it can run. Chrome, Chromium, Edge and Brave are driven over the Chrome DevTools Protocol; Firefox
//! over WebDriver BiDi (see [`crate::bidi`]). Either way the agent's tools and the side panel work the same.
//!
//! A browser older than its [`Kind::min_major`], or one installed as a Snap (which can't open a profile folder under
//! `~/.leeway`), is found but not used. Leeway never starts a browser on the person's own profile: every one gets a
//! profile folder in `~/.leeway/browsers/profiles/` (see [`crate::chrome`] and [`crate::firefox`]), so the person's
//! own browser, its sign-ins and its windows are left alone, and one the person has open keeps running beside it.
//!
//! When nothing usable is installed, the tools say so and the agent asks the person whether to install a browser
//! (the browser skill says how); nothing is installed without their yes. `LEEWAY_BROWSER` (or `LEEWAY_CHROME`)
//! names a program to run instead of looking.

use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What the browser says while the person has it turned off.
pub const OFF: &str = "The browser is turned off (Settings > Browser).";

/// The protocol a browser is driven with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// The Chrome DevTools Protocol: Chrome, Chromium, Edge, Brave.
    Cdp,
    /// WebDriver BiDi: Firefox.
    Bidi,
}

/// A browser Leeway knows how to find and run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Chrome,
    Chromium,
    Edge,
    Brave,
    Firefox,
}

impl Kind {
    /// In the order the browser prefers them.
    pub const ALL: [Kind; 5] = [Kind::Chrome, Kind::Chromium, Kind::Edge, Kind::Brave, Kind::Firefox];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Chrome => "Chrome",
            Kind::Chromium => "Chromium",
            Kind::Edge => "Edge",
            Kind::Brave => "Brave",
            Kind::Firefox => "Firefox",
        }
    }

    pub fn engine(self) -> Engine {
        if self == Kind::Firefox {
            Engine::Bidi
        } else {
            Engine::Cdp
        }
    }

    /// The oldest major version the browser runs: Chromium's headless mode settled in 120, and Firefox speaks enough
    /// WebDriver BiDi from 128 (its extended-support release).
    pub fn min_major(self) -> u32 {
        if self == Kind::Firefox {
            128
        } else {
            120
        }
    }

    /// Which browser a program is, by its file name (for one named by `LEEWAY_BROWSER`).
    pub fn of_path(path: &Path) -> Kind {
        let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if name.contains("firefox") {
            Kind::Firefox
        } else if name.contains("edge") {
            Kind::Edge
        } else if name.contains("brave") {
            Kind::Brave
        } else if name.contains("chromium") {
            Kind::Chromium
        } else {
            Kind::Chrome
        }
    }
}

/// A browser found on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub kind: Kind,
    pub path: PathBuf,
    /// Its version, when Leeway could read it.
    pub version: Option<String>,
    /// Why the browser can't use it, in a few words; None when it can.
    pub problem: Option<String>,
}

impl Installed {
    pub fn usable(&self) -> bool {
        self.problem.is_none()
    }

    /// Its name and version, as the panel and the agent read it ("Firefox 133.0").
    pub fn label(&self) -> String {
        match &self.version {
            Some(v) => format!("{} {v}", self.kind.name()),
            None => self.kind.name().to_string(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"name": self.kind.name(), "path": self.path.display().to_string(), "version": self.version, "problem": self.problem})
    }
}

/// Where each browser is installed on `os`, best first. `home` is the person's home folder and `env` reads an
/// environment variable (both passed in so tests can say what they are).
pub fn candidates(os: &str, home: Option<&Path>, env: &dyn Fn(&str) -> Option<OsString>) -> Vec<(Kind, PathBuf)> {
    let mut out: Vec<(Kind, PathBuf)> = Vec::new();
    match os {
        "macos" => {
            let apps = [
                (Kind::Chrome, "Google Chrome.app", "Google Chrome"),
                (Kind::Chromium, "Chromium.app", "Chromium"),
                (Kind::Edge, "Microsoft Edge.app", "Microsoft Edge"),
                (Kind::Brave, "Brave Browser.app", "Brave Browser"),
                (Kind::Firefox, "Firefox.app", "firefox"),
            ];
            for (kind, app, exe) in apps {
                out.push((kind, Path::new("/Applications").join(app).join("Contents/MacOS").join(exe)));
                if let Some(h) = home {
                    out.push((kind, h.join("Applications").join(app).join("Contents/MacOS").join(exe)));
                }
            }
        }
        "windows" => {
            let bases: Vec<PathBuf> = ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
                .iter()
                .filter_map(|v| env(v))
                .map(PathBuf::from)
                .collect();
            let apps: [(Kind, &[&str]); 5] = [
                (Kind::Chrome, &["Google", "Chrome", "Application", "chrome.exe"]),
                (Kind::Chromium, &["Chromium", "Application", "chrome.exe"]),
                (Kind::Edge, &["Microsoft", "Edge", "Application", "msedge.exe"]),
                (Kind::Brave, &["BraveSoftware", "Brave-Browser", "Application", "brave.exe"]),
                (Kind::Firefox, &["Mozilla Firefox", "firefox.exe"]),
            ];
            for (kind, parts) in apps {
                for base in &bases {
                    out.push((kind, parts.iter().fold(base.clone(), |p, s| p.join(s))));
                }
            }
        }
        _ => {
            let fixed: [(Kind, &str); 8] = [
                (Kind::Chrome, "/opt/google/chrome/chrome"),
                (Kind::Chrome, "/usr/bin/google-chrome-stable"),
                (Kind::Chrome, "/usr/bin/google-chrome"),
                (Kind::Chromium, "/usr/bin/chromium"),
                (Kind::Chromium, "/usr/bin/chromium-browser"),
                (Kind::Edge, "/opt/microsoft/msedge/msedge"),
                (Kind::Brave, "/opt/brave.com/brave/brave"),
                (Kind::Firefox, "/usr/lib/firefox/firefox"),
            ];
            let names: [(Kind, &str); 10] = [
                (Kind::Chrome, "google-chrome-stable"),
                (Kind::Chrome, "google-chrome"),
                (Kind::Chromium, "chromium"),
                (Kind::Chromium, "chromium-browser"),
                (Kind::Edge, "microsoft-edge-stable"),
                (Kind::Edge, "microsoft-edge"),
                (Kind::Brave, "brave-browser"),
                (Kind::Brave, "brave"),
                (Kind::Firefox, "firefox"),
                (Kind::Firefox, "firefox-esr"),
            ];
            let path_dirs: Vec<PathBuf> = env("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
            for kind in Kind::ALL {
                out.extend(fixed.iter().filter(|(k, _)| *k == kind).map(|(k, p)| (*k, PathBuf::from(p))));
                if kind == Kind::Firefox {
                    out.push((kind, PathBuf::from("/opt/firefox/firefox")));
                }
                for dir in &path_dirs {
                    out.extend(names.iter().filter(|(k, _)| *k == kind).map(|(k, n)| (*k, dir.join(n))));
                }
            }
            out.push((Kind::Chromium, PathBuf::from("/snap/bin/chromium")));
            out.push((Kind::Firefox, PathBuf::from("/snap/bin/firefox")));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|(_, p)| seen.insert(p.clone()));
    out
}

/// Every browser installed on this computer, best first (each program once).
pub fn all() -> Vec<Installed> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let mut paths = registered();
    paths.extend(candidates(std::env::consts::OS, home.as_deref(), &|v| std::env::var_os(v)));
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for (kind, p) in paths.into_iter().filter(|(_, p)| p.is_file()) {
        let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if seen.insert(key) {
            out.push(inspect(kind, &p));
        }
    }
    out
}

/// The browser installed on this computer: the first one the browser can use, else the first one found (with why
/// it can't be used). Read again at most every 30 seconds.
pub fn find() -> Option<Installed> {
    static CACHE: Mutex<Option<(Instant, Option<Installed>)>> = Mutex::new(None);
    if let Ok(c) = CACHE.lock() {
        if let Some((at, found)) = c.as_ref() {
            if at.elapsed() < Duration::from_secs(30) {
                return found.clone();
            }
        }
    }
    let found = pick(all());
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), found.clone()));
    }
    found
}

/// The first usable browser of `found`, else the first one.
pub fn pick(found: Vec<Installed>) -> Option<Installed> {
    let first = found.first().cloned();
    found.into_iter().find(Installed::usable).or(first)
}

/// The program named by `LEEWAY_BROWSER` (or `LEEWAY_CHROME`), if one is.
pub fn named() -> Option<Installed> {
    let p =
        std::env::var_os("LEEWAY_BROWSER").or_else(|| std::env::var_os("LEEWAY_CHROME")).filter(|p| !p.is_empty())?;
    let path = PathBuf::from(p);
    Some(Installed { kind: Kind::of_path(&path), path, version: None, problem: None })
}

/// The browser to start: the one `LEEWAY_BROWSER` names, else the one found; none while the browser is turned off,
/// and none when nothing usable is installed, with an error that says why in words for the agent and the panel.
pub fn to_use() -> Result<Installed, String> {
    if !crate::sites::current().enabled {
        return Err(OFF.into());
    }
    if let Some(b) = named() {
        return Ok(b);
    }
    choose(find())
}

/// `found` when it can be used; otherwise why not.
pub fn choose(found: Option<Installed>) -> Result<Installed, String> {
    match found {
        Some(b) if b.usable() => Ok(b),
        Some(b) => Err(format!("{UNUSABLE}{} ({}).", b.problem.unwrap_or_default(), b.path.display())),
        None => Err(NONE.into()),
    }
}

/// What the browser says when no browser is installed.
pub const NONE: &str =
    "No browser is installed on this computer. Leeway works with Chrome, Chromium, Edge, Brave or Firefox.";
/// How it starts when the only browser installed can't be used.
const UNUSABLE: &str = "The only browser on this computer can't be used: ";
/// What the agent hears after either: ask first.
pub const ASK_FIRST: &str = "Ask the person whether to install a browser here, and install nothing without their yes; the browser skill says how.";

/// An error starting the browser, for the agent: when there's no browser to start, with [`ASK_FIRST`].
pub fn for_agent(e: String) -> String {
    if e.starts_with(NONE) || e.starts_with(UNUSABLE) {
        format!("{e} {ASK_FIRST}")
    } else {
        e
    }
}

/// What Windows says are the paths of the browsers (their App Paths entries), when it says.
fn registered() -> Vec<(Kind, PathBuf)> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let mut out = Vec::new();
        for (kind, exe) in [
            (Kind::Chrome, "chrome.exe"),
            (Kind::Edge, "msedge.exe"),
            (Kind::Brave, "brave.exe"),
            (Kind::Firefox, "firefox.exe"),
        ] {
            for root in ["HKLM", "HKCU"] {
                let key = format!(r"{root}\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
                if let Ok(o) =
                    std::process::Command::new("reg").args(["query", &key, "/ve"]).creation_flags(NO_WINDOW).output()
                {
                    if let Some(p) = reg_default_value(&String::from_utf8_lossy(&o.stdout)) {
                        out.push((kind, PathBuf::from(p)));
                    }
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
    out.lines()
        .find_map(|l| l.split_once("REG_SZ").map(|(_, v)| v.trim().trim_matches('"').to_string()))
        .filter(|v| !v.is_empty())
}

/// What Leeway knows about the `kind` browser at `path`.
pub fn inspect(kind: Kind, path: &Path) -> Installed {
    let mut b = Installed { kind, path: path.to_path_buf(), version: None, problem: None };
    if is_snap(path) {
        b.problem = Some(format!("Snap {} can't be used", kind.name()));
        return b;
    }
    b.version = version_of(kind, path);
    if let Some(v) = &b.version {
        b.problem = too_old(kind, v);
    }
    b
}

/// Why `version` of `kind` is too old for the browser, or None when it's new enough (or the version can't be read).
pub fn too_old(kind: Kind, version: &str) -> Option<String> {
    let major: u32 = version.split('.').next()?.parse().ok()?;
    (major < kind.min_major()).then(|| format!("{} {version} is older than {}", kind.name(), kind.min_major()))
}

/// Ubuntu's Snap packages (or the script in /usr/bin that starts one): their confinement keeps them out of hidden
/// folders in the home folder, so they can't open Leeway's profile folder.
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

/// A browser's version, read without opening a window: from the app bundle's Info.plist on macOS, from the version
/// folder beside the program (or Firefox's application.ini) on Windows, and from `--version` elsewhere.
fn version_of(kind: Kind, path: &Path) -> Option<String> {
    if cfg!(target_os = "macos") {
        let plist = path.parent()?.parent()?.join("Info.plist");
        if let Some(v) = std::fs::read_to_string(plist).ok().and_then(|t| plist_version(&t)) {
            return Some(v);
        }
    }
    if cfg!(windows) {
        return if kind == Kind::Firefox {
            ini_version(&std::fs::read_to_string(path.parent()?.join("application.ini")).ok()?)
        } else {
            windows_version(path.parent()?)
        };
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

/// `Version=` from Firefox's application.ini.
pub fn ini_version(ini: &str) -> Option<String> {
    ini.lines()
        .find_map(|l| l.trim().strip_prefix("Version="))
        .map(str::trim)
        .filter(|v| looks_like_version(v))
        .map(str::to_string)
}

/// The newest version folder beside the program (`Application\131.0.6778.86\`).
pub fn windows_version(app_dir: &Path) -> Option<String> {
    std::fs::read_dir(app_dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| looks_like_version(n))
        .max_by_key(|n| n.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>())
}

/// The version in `--version`'s output ("Google Chrome 131.0.6778.85", "Mozilla Firefox 133.0").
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

    fn paths(c: &[(Kind, PathBuf)]) -> Vec<PathBuf> {
        c.iter().map(|(_, p)| p.clone()).collect()
    }

    #[test]
    fn looks_where_each_system_installs_each_browser() {
        let mac = candidates("macos", Some(Path::new("/Users/me")), &env_of(&[]));
        assert_eq!(
            mac[0],
            (Kind::Chrome, PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"))
        );
        let mp = paths(&mac);
        assert!(mp.contains(&PathBuf::from("/Users/me/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")));
        assert!(mp.contains(&PathBuf::from("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge")));
        assert!(mp.contains(&PathBuf::from("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser")));
        assert_eq!(mac.last().map(|(k, _)| *k), Some(Kind::Firefox));

        let win = candidates(
            "windows",
            None,
            &env_of(&[("PROGRAMFILES", r"C:\Program Files"), ("LOCALAPPDATA", r"C:\Users\me\AppData\Local")]),
        );
        assert_eq!(
            win[0].1,
            PathBuf::from(r"C:\Program Files").join("Google").join("Chrome").join("Application").join("chrome.exe")
        );
        assert!(win.contains(&(
            Kind::Edge,
            PathBuf::from(r"C:\Program Files").join("Microsoft").join("Edge").join("Application").join("msedge.exe")
        )));
        assert!(win.contains(&(
            Kind::Firefox,
            PathBuf::from(r"C:\Program Files").join("Mozilla Firefox").join("firefox.exe")
        )));

        let linux = candidates("linux", None, &env_of(&[("PATH", "/usr/local/bin:/usr/bin")]));
        assert_eq!(linux[0], (Kind::Chrome, PathBuf::from("/opt/google/chrome/chrome")));
        let lp = paths(&linux);
        assert!(lp.contains(&PathBuf::from("/usr/local/bin/google-chrome")));
        assert!(lp.contains(&PathBuf::from("/usr/local/bin/brave-browser")));
        assert!(linux.contains(&(Kind::Firefox, PathBuf::from("/usr/bin/firefox"))));
        assert_eq!(lp.iter().filter(|p| **p == Path::new("/usr/bin/chromium")).count(), 1, "no path twice");
        // Chromium-family browsers before Firefox, Snaps last.
        let first_firefox = linux.iter().position(|(k, _)| *k == Kind::Firefox).unwrap();
        assert!(linux[..first_firefox].iter().all(|(k, _)| k.engine() == Engine::Cdp));
        assert_eq!(lp.last().map(PathBuf::as_path), Some(Path::new("/snap/bin/firefox")));
    }

    #[test]
    fn programs_are_known_by_their_names() {
        assert_eq!(Kind::of_path(Path::new("/usr/bin/firefox-esr")), Kind::Firefox);
        assert_eq!(Kind::of_path(Path::new(r"C:\x\msedge.exe")), Kind::Edge);
        assert_eq!(Kind::of_path(Path::new("/opt/brave.com/brave/brave")), Kind::Brave);
        assert_eq!(Kind::of_path(Path::new("/usr/bin/chromium-browser")), Kind::Chromium);
        assert_eq!(Kind::of_path(Path::new("/opt/google/chrome/chrome")), Kind::Chrome);
        assert_eq!(Kind::Firefox.engine(), Engine::Bidi);
        assert_eq!(Kind::Brave.engine(), Engine::Cdp);
    }

    #[test]
    fn reads_the_version_each_way() {
        assert_eq!(version_in("Google Chrome 131.0.6778.85 \n").as_deref(), Some("131.0.6778.85"));
        assert_eq!(version_in("Mozilla Firefox 133.0").as_deref(), Some("133.0"));
        assert_eq!(version_in("Brave Browser 131.1.73.97").as_deref(), Some("131.1.73.97"));
        assert_eq!(version_in("nothing here"), None);
        let plist = "<dict>\n\t<key>CFBundleName</key>\n\t<string>Chrome</string>\n\t<key>CFBundleShortVersionString</key>\n\t<string>131.0.6778.86</string>\n</dict>";
        assert_eq!(plist_version(plist).as_deref(), Some("131.0.6778.86"));
        assert_eq!(ini_version("[App]\nVendor=Mozilla\nName=Firefox\nVersion=133.0.3\n").as_deref(), Some("133.0.3"));
        assert_eq!(reg_default_value("\r\nHKEY_LOCAL_MACHINE\\...\\chrome.exe\r\n    (Default)    REG_SZ    C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe\r\n").as_deref(), Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert_eq!(reg_default_value("ERROR: The system was unable to find the specified registry key"), None);
    }

    #[test]
    fn picks_the_newest_version_folder_beside_the_program() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["130.0.6723.117", "131.0.6778.86", "SetupMetrics", "Dictionaries"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        std::fs::write(dir.path().join("chrome.exe"), b"").unwrap();
        assert_eq!(windows_version(dir.path()).as_deref(), Some("131.0.6778.86"));
    }

    #[test]
    fn an_old_browser_is_found_but_not_used() {
        assert_eq!(too_old(Kind::Chrome, "119.0.6045.105").as_deref(), Some("Chrome 119.0.6045.105 is older than 120"));
        assert_eq!(too_old(Kind::Chrome, "120.0.6099.71"), None);
        assert_eq!(too_old(Kind::Firefox, "115.18.0").as_deref(), Some("Firefox 115.18.0 is older than 128"));
        assert_eq!(too_old(Kind::Firefox, "128.5.1"), None);
        assert_eq!(too_old(Kind::Edge, "odd"), None);
    }

    #[test]
    fn the_first_usable_browser_is_picked_and_none_asks_the_person() {
        let b = |kind, problem: Option<&str>| Installed {
            kind,
            path: PathBuf::from("/x"),
            version: None,
            problem: problem.map(str::to_string),
        };
        assert_eq!(pick(vec![b(Kind::Chrome, Some("old")), b(Kind::Firefox, None)]).unwrap().kind, Kind::Firefox);
        assert_eq!(pick(vec![b(Kind::Chromium, Some("Snap Chromium can't be used"))]).unwrap().kind, Kind::Chromium);
        assert_eq!(pick(vec![]), None);
        let e = choose(None).unwrap_err();
        assert!(e.contains("No browser is installed"), "{e}");
        assert!(for_agent(e).ends_with(ASK_FIRST));
        let e = choose(Some(b(Kind::Chromium, Some("Snap Chromium can't be used")))).unwrap_err();
        assert!(e.contains("Snap Chromium can't be used"), "{e}");
        assert!(for_agent(e).contains("without their yes"));
        assert_eq!(for_agent("The page didn't load".into()), "The page didn't load");
        assert_eq!(choose(Some(b(Kind::Brave, None))).unwrap().kind, Kind::Brave);
    }

    #[cfg(unix)]
    #[test]
    fn inspects_a_browser_by_running_it_for_its_version() {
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
        let fx = fake("firefox", "#!/bin/sh\necho 'Mozilla Firefox 133.0'\n");
        let c = inspect(Kind::Chrome, &new);
        assert_eq!(c.version.as_deref(), Some("131.0.6778.85"));
        assert!(c.usable());
        assert_eq!(c.label(), "Chrome 131.0.6778.85");
        let c = inspect(Kind::Chromium, &old);
        assert!(!c.usable());
        assert!(c.problem.unwrap().contains("older than 120"));
        assert!(inspect(Kind::Firefox, &fx).usable());
        if cfg!(target_os = "linux") {
            let snap = fake("firefox-snap", "#!/bin/sh\nexec /snap/bin/firefox \"$@\"\n");
            let c = inspect(Kind::Firefox, &snap);
            assert_eq!(c.problem.as_deref(), Some("Snap Firefox can't be used"));
        }
    }
}
