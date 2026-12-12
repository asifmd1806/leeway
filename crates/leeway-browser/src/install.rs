//! Leeway's own Chrome: Chrome for Testing, Stable channel, downloaded after Leeway is installed rather than shipped
//! inside it, and kept up to date in the background.
//!
//! - It lives in `~/.leeway/browsers/chrome/<version>/`, with `state.json` naming the current and previous version.
//!   A running Chrome keeps its version; the next one Leeway starts uses the newest. Two versions are kept, so an
//!   update never deletes the files of a Chrome that is still open.
//! - The download goes through the system proxy, resumes where it stopped, and is checked against the hash Google's
//!   storage sends with it before it is unpacked.
//! - On Linux Leeway starts the new Chrome once to check it runs, and names the missing library (and its package)
//!   when it doesn't. On macOS it clears the download quarantine flag.
//! - Leeway looks for a newer version once a day, and at once when the person presses Download now.
//! - Installed Chrome stays usable: the person can pick it in Settings, and Leeway falls back to it while its own
//!   isn't there yet. `LEEWAY_CHROME` names a Chrome to use instead of both (for tests and screenshots), and
//!   `LEEWAY_BROWSER_NO_DOWNLOAD=1` stops the background download.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const VERSIONS_URL: &str = "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json";
const DAY: u64 = 24 * 60 * 60;

/// Where the download stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Not downloaded yet (and no download running).
    Missing,
    Downloading { version: String, done: u64, total: u64 },
    Ready { version: String },
    /// The last attempt failed; Leeway tries again at the next check or on Download now.
    Failed { message: String, version: Option<String> },
    /// Chrome for Testing has no build for this computer.
    Unsupported,
}

impl Status {
    pub fn to_json(&self) -> Value {
        match self {
            Status::Missing => json!({"state": "missing"}),
            Status::Downloading { version, done, total } => json!({"state": "downloading", "version": version, "done": done, "total": total}),
            Status::Ready { version } => json!({"state": "ready", "version": version}),
            Status::Failed { message, version } => json!({"state": "failed", "message": message, "version": version}),
            Status::Unsupported => json!({"state": "unsupported"}),
        }
    }
}

/// Chrome for Testing's name for this computer, if it has a build for it.
pub fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux64"),
        ("macos", "aarch64") => Some("mac-arm64"),
        ("macos", "x86_64") => Some("mac-x64"),
        ("windows", "x86_64") => Some("win64"),
        ("windows", "x86") => Some("win32"),
        _ => None,
    }
}

/// The program inside an unpacked download.
pub fn exe_in(version_dir: &Path, platform: &str) -> PathBuf {
    let top = version_dir.join(format!("chrome-{platform}"));
    if platform.starts_with("mac") {
        top.join("Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing")
    } else if platform.starts_with("win") {
        top.join("chrome.exe")
    } else {
        top.join("chrome")
    }
}

pub fn root() -> PathBuf {
    leeway_core::config::home().join("browsers").join("chrome")
}

#[derive(Clone, Debug, Default, PartialEq)]
struct State {
    current: Option<String>,
    previous: Option<String>,
    checked: u64,
}

fn read_state(root: &Path) -> State {
    let v: Value = std::fs::read_to_string(root.join("state.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    State { current: s("current"), previous: s("previous"), checked: v.get("checked").and_then(Value::as_u64).unwrap_or(0) }
}

fn write_state(root: &Path, s: &State) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let tmp = root.join("state.json.tmp");
    std::fs::write(&tmp, json!({"current": s.current, "previous": s.previous, "checked": s.checked}).to_string())?;
    std::fs::rename(tmp, root.join("state.json"))?;
    Ok(())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

struct Shared {
    status: Mutex<Status>,
    wake: Mutex<bool>,
    cv: Condvar,
    listener: Mutex<Option<crate::Sink>>,
    started: Mutex<bool>,
}

fn shared() -> &'static Shared {
    static S: OnceLock<Shared> = OnceLock::new();
    S.get_or_init(|| Shared {
        status: Mutex::new(initial_status()),
        wake: Mutex::new(false),
        cv: Condvar::new(),
        listener: Mutex::new(None),
        started: Mutex::new(false),
    })
}

fn initial_status() -> Status {
    if platform().is_none() {
        return Status::Unsupported;
    }
    let st = read_state(&root());
    match st.current {
        Some(v) if exe_in(&root().join(&v), platform().unwrap_or("")).exists() => Status::Ready { version: v },
        _ => Status::Missing,
    }
}

/// Where Leeway's Chrome download stands now.
pub fn status() -> Status {
    shared().status.lock().map(|s| s.clone()).unwrap_or(Status::Missing)
}

fn set_status(s: Status) {
    let sh = shared();
    if let Ok(mut cur) = sh.status.lock() {
        if *cur == s {
            return;
        }
        *cur = s.clone();
    }
    let listener = sh.listener.lock().ok().and_then(|l| l.clone());
    if let Some(l) = listener {
        let mut v = s.to_json();
        v["kind"] = json!("browser_install");
        l(v);
    }
}

/// Start the background download and the daily update check (once per process). `on_change` hears each change of
/// [`status`] as a `browser_install` event.
pub fn start(on_change: crate::Sink) {
    let sh = shared();
    if let Ok(mut l) = sh.listener.lock() {
        *l = Some(on_change);
    }
    {
        let Ok(mut started) = sh.started.lock() else { return };
        if *started || platform().is_none() || std::env::var("LEEWAY_BROWSER_NO_DOWNLOAD").is_ok_and(|v| v == "1") {
            return;
        }
        *started = true;
    }
    let _ = std::thread::Builder::new().name("leeway-chrome-update".into()).spawn(|| loop {
        let st = read_state(&root());
        let due = st.current.is_none() || now().saturating_sub(st.checked) >= DAY || matches!(status(), Status::Failed { .. });
        if due {
            if let Err(e) = update(false) {
                tracing::warn!("Chrome download: {e:#}");
                set_status(Status::Failed { message: short(&e), version: read_state(&root()).current });
            }
        }
        // Sleep until the next daily check, an hour after a failure, or until Download now.
        let wait = if matches!(status(), Status::Failed { .. }) { 3600 } else { DAY.saturating_sub(now().saturating_sub(read_state(&root()).checked)).max(60) };
        let sh = shared();
        let Ok(woken) = sh.wake.lock() else { return };
        let (mut woken, _) = sh.cv.wait_timeout_while(woken, Duration::from_secs(wait), |w| !*w).unwrap_or_else(|e| e.into_inner());
        if *woken {
            *woken = false;
            drop(woken);
            if let Err(e) = update(true) {
                tracing::warn!("Chrome download: {e:#}");
                set_status(Status::Failed { message: short(&e), version: read_state(&root()).current });
            }
        }
    });
}

/// Download now: check for a newer Chrome (and fetch it, or finish a stopped download) without waiting for the
/// daily check. Starts the background thread if nothing has yet.
pub fn download_now() {
    let sh = shared();
    let started = sh.started.lock().map(|s| *s).unwrap_or(false);
    if !started {
        // Download now is the person's word, so it runs even where the background download was turned off.
        let _ = std::thread::Builder::new().name("leeway-chrome-download".into()).spawn(|| {
            if let Err(e) = update(true) {
                set_status(Status::Failed { message: short(&e), version: read_state(&root()).current });
            }
        });
        return;
    }
    if let Ok(mut w) = sh.wake.lock() {
        *w = true;
        sh.cv.notify_all();
    }
}

fn short(e: &anyhow::Error) -> String {
    let s = format!("{e:#}");
    s.chars().take(200).collect()
}

/// Ask which Stable version is newest, fetch it if Leeway doesn't have it, check it runs, and make it current.
fn update(forced: bool) -> Result<()> {
    static BUSY: Mutex<()> = Mutex::new(());
    let _busy = BUSY.lock().map_err(|_| anyhow!("busy"))?;
    let platform = platform().ok_or_else(|| anyhow!("no Chrome for Testing build for this computer"))?;
    let root = root();
    let mut st = read_state(&root);
    let (version, url) = match latest(platform) {
        Ok(v) => v,
        // Offline with a Chrome already here: keep it, and say nothing went wrong.
        Err(e) if st.current.as_ref().is_some_and(|c| exe_in(&root.join(c), platform).exists()) && !forced => {
            tracing::info!("couldn't check for a newer Chrome: {e:#}");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let dir = root.join(&version);
    let exe = exe_in(&dir, platform);
    if !exe.exists() {
        set_status(Status::Downloading { version: version.clone(), done: 0, total: 0 });
        let zip = root.join(format!("{version}-{platform}.zip"));
        download(&url, &zip, |done, total| set_status(Status::Downloading { version: version.clone(), done, total }))?;
        let tmp = root.join(format!("{version}.unpacking"));
        let _ = std::fs::remove_dir_all(&tmp);
        crate::zip::extract(&zip, &tmp).context("unpacking Chrome")?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&tmp, &dir)?;
        let _ = std::fs::remove_file(&zip);
        let _ = std::fs::remove_file(zip.with_extension("zip.hash"));
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("xattr").arg("-dr").arg("com.apple.quarantine").arg(&dir).output();
    }
    check_runs(&exe)?;
    if st.current.as_deref() != Some(version.as_str()) {
        st.previous = st.current.take();
        st.current = Some(version.clone());
    }
    st.checked = now();
    write_state(&root, &st)?;
    prune(&root, &st);
    set_status(Status::Ready { version });
    Ok(())
}

/// The newest Stable version and its download address for `platform`.
fn latest(platform: &str) -> Result<(String, String)> {
    let agent = leeway_providers::http::agent_for(VERSIONS_URL, Some(60), None);
    let v: Value = agent.get(VERSIONS_URL).call().map_err(|e| anyhow!("couldn't check for Chrome updates: {e}"))?.into_json()?;
    pick(&v, platform)
}

fn pick(v: &Value, platform: &str) -> Result<(String, String)> {
    let stable = &v["channels"]["Stable"];
    let version = stable["version"].as_str().ok_or_else(|| anyhow!("the Chrome version list has no Stable version"))?;
    let url = stable["downloads"]["chrome"]
        .as_array()
        .and_then(|a| a.iter().find(|d| d["platform"] == platform))
        .and_then(|d| d["url"].as_str())
        .ok_or_else(|| anyhow!("Chrome {version} has no download for {platform}"))?;
    // Only from Google's own storage, over HTTPS.
    let parsed = url::Url::parse(url)?;
    if parsed.scheme() != "https" || !parsed.host_str().is_some_and(|h| h == "storage.googleapis.com" || h.ends_with(".storage.googleapis.com")) {
        bail!("the Chrome download address isn't Google's storage: {url}");
    }
    if !version.chars().all(|c| c.is_ascii_digit() || c == '.') {
        bail!("an odd Chrome version: {version}");
    }
    Ok((version.to_string(), url.to_string()))
}

/// Download `url` to `dest`, resuming a `.part` file left by an earlier try, and check the whole file against the
/// CRC32C hash Google's storage sends (`x-goog-hash`).
fn download(url: &str, dest: &Path, progress: impl Fn(u64, u64)) -> Result<()> {
    let part = dest.with_extension("zip.part");
    let hash_file = dest.with_extension("zip.hash");
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let agent = leeway_providers::http::agent_for(url, None, Some(120));
    let mut req = agent.get(url);
    if have > 0 {
        req = req.set("Range", &format!("bytes={have}-"));
    }
    let resp = req.call().map_err(|e| anyhow!("the Chrome download failed: {e}"))?;
    let resumed = resp.status() == 206 && have > 0;
    let expected = resp.header("x-goog-hash").and_then(crc32c_of_header);
    let length: u64 = resp.header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
    let total = if resumed { have + length } else { length };
    if let Some(h) = expected {
        std::fs::write(&hash_file, format!("{h} {total}"))?;
    }
    let mut out = std::fs::OpenOptions::new().create(true).write(true).append(resumed).truncate(!resumed).open(&part)?;
    let mut done = if resumed { have } else { 0 };
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 1 << 16];
    let mut last = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        if done - last >= 1 << 20 {
            last = done;
            progress(done, total);
        }
    }
    out.flush()?;
    drop(out);
    progress(done, total);
    if total > 0 && done != total {
        bail!("the Chrome download stopped early; it will carry on from {} MB", done >> 20);
    }
    let saved = std::fs::read_to_string(&hash_file).ok();
    let want = expected.or_else(|| saved.as_deref().and_then(|s| s.split_whitespace().next()?.parse().ok()));
    if let Some(want) = want {
        let got = crc32c_file(&part)?;
        if got != want {
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_file(&hash_file);
            bail!("the Chrome download was damaged on the way; it will download again");
        }
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// The `crc32c=` value of an `x-goog-hash` header (base64 of the big-endian checksum).
pub fn crc32c_of_header(h: &str) -> Option<u32> {
    use base64::Engine;
    let b64 = h.split(',').map(str::trim).find_map(|p| p.strip_prefix("crc32c="))?;
    let b = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    Some(u32::from_be_bytes(b.try_into().ok()?))
}

fn crc32c_table() -> &'static [u32; 256] {
    static T: OnceLock<[u32; 256]> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0x82F6_3B78 ^ (c >> 1) } else { c >> 1 };
            }
            *e = c;
        }
        t
    })
}

pub fn crc32c(mut crc: u32, data: &[u8]) -> u32 {
    let t = crc32c_table();
    crc = !crc;
    for b in data {
        crc = t[((crc ^ *b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

fn crc32c_file(path: &Path) -> Result<u32> {
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    let mut crc = 0;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(crc);
        }
        crc = crc32c(crc, &buf[..n]);
    }
}

/// Start the new Chrome once to see it runs here; on Linux, name a missing library and the package that has it.
fn check_runs(exe: &Path) -> Result<()> {
    if cfg!(windows) {
        return Ok(()); // chrome.exe --version opens a window on Windows; the first tab shows any trouble.
    }
    let out = std::process::Command::new(exe).arg("--version").output().with_context(|| format!("starting {}", exe.display()))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    if let Some(lib) = missing_library(&err) {
        match package_for(&lib) {
            Some(pkg) => bail!("Chrome needs {lib}, which this computer doesn't have (package {pkg})"),
            None => bail!("Chrome needs {lib}, which this computer doesn't have"),
        }
    }
    bail!("Chrome didn't start: {}", err.lines().next().unwrap_or("no message"))
}

/// The library named in a Linux loader error ("error while loading shared libraries: libnss3.so: cannot open…").
pub fn missing_library(stderr: &str) -> Option<String> {
    let after = stderr.split("error while loading shared libraries:").nth(1)?;
    Some(after.trim().split(':').next()?.trim().to_string())
}

/// The Debian and Ubuntu package for a library Chrome needs.
pub fn package_for(lib: &str) -> Option<&'static str> {
    const PACKAGES: &[(&str, &str)] = &[
        ("libnss3", "libnss3"),
        ("libnssutil3", "libnss3"),
        ("libsmime3", "libnss3"),
        ("libnspr4", "libnspr4"),
        ("libatk-1.0", "libatk1.0-0"),
        ("libatk-bridge-2.0", "libatk-bridge2.0-0"),
        ("libatspi", "libatspi2.0-0"),
        ("libcups", "libcups2"),
        ("libdrm", "libdrm2"),
        ("libxkbcommon", "libxkbcommon0"),
        ("libXcomposite", "libxcomposite1"),
        ("libXdamage", "libxdamage1"),
        ("libXfixes", "libxfixes3"),
        ("libXrandr", "libxrandr2"),
        ("libXext", "libxext6"),
        ("libX11", "libx11-6"),
        ("libxcb", "libxcb1"),
        ("libxshmfence", "libxshmfence1"),
        ("libgbm", "libgbm1"),
        ("libpango-1.0", "libpango-1.0-0"),
        ("libcairo", "libcairo2"),
        ("libasound", "libasound2"),
        ("libdbus-1", "libdbus-1-3"),
        ("libexpat", "libexpat1"),
        ("libglib-2.0", "libglib2.0-0"),
        ("libgobject-2.0", "libglib2.0-0"),
        ("libgio-2.0", "libglib2.0-0"),
    ];
    let stem = lib.split(".so").next()?;
    PACKAGES.iter().find(|(l, _)| *l == stem).map(|(_, p)| *p)
}

/// Delete every version but the current and previous ones, and any download left from a version not wanted now.
fn prune(root: &Path, st: &State) {
    let keep: Vec<&str> = [st.current.as_deref(), st.previous.as_deref()].into_iter().flatten().collect();
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "state.json" || keep.iter().any(|k| name == *k) {
            continue;
        }
        let is_version = name.chars().next().is_some_and(|c| c.is_ascii_digit());
        if !is_version {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            let _ = std::fs::remove_dir_all(&p);
        } else if !name.ends_with(".part") && !name.ends_with(".hash") {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// Chrome or Chromium installed on this computer the usual way.
pub fn installed_chrome() -> Option<PathBuf> {
    let fixed: &[&str] = if cfg!(target_os = "macos") {
        &["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium"]
    } else if cfg!(windows) {
        &[]
    } else {
        &["/usr/bin/google-chrome", "/usr/bin/google-chrome-stable", "/usr/bin/chromium", "/usr/bin/chromium-browser", "/snap/bin/chromium"]
    };
    if let Some(p) = fixed.iter().map(PathBuf::from).find(|p| p.exists()) {
        return Some(p);
    }
    if cfg!(windows) {
        for var in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                let p = PathBuf::from(base).join("Google/Chrome/Application/chrome.exe");
                if p.exists() {
                    return Some(p);
                }
            }
        }
        return None;
    }
    if cfg!(target_os = "macos") {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for name in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"] {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Leeway's own Chrome program, when it's downloaded.
pub fn leeway_chrome() -> Option<PathBuf> {
    let platform = platform()?;
    let st = read_state(&root());
    [st.current, st.previous].into_iter().flatten().map(|v| exe_in(&root().join(v), platform)).find(|p| p.exists())
}

/// The Chrome to start: `LEEWAY_CHROME`, else the one Settings picks, falling back to the other while that one
/// isn't there.
pub fn chrome_to_use(installed_first: bool) -> std::result::Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("LEEWAY_CHROME").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let (first, second) = if installed_first { (installed_chrome(), leeway_chrome()) } else { (leeway_chrome(), installed_chrome()) };
    if let Some(p) = first.or(second) {
        return Ok(p);
    }
    Err(match status() {
        Status::Downloading { .. } => "Leeway's Chrome is still downloading; try again in a minute.".into(),
        Status::Failed { message, .. } => format!("Leeway's Chrome isn't ready: {message}"),
        Status::Unsupported => "There's no Chrome for this computer, and no Chrome is installed.".into(),
        _ => "Leeway's Chrome isn't downloaded yet. The person can start it with Download now in Settings > Browser.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_matches_the_standard_check_value() {
        assert_eq!(crc32c(0, b"123456789"), 0xE306_9283);
        let split = crc32c(crc32c(0, b"12345"), b"6789");
        assert_eq!(split, 0xE306_9283);
    }

    #[test]
    fn reads_the_crc32c_from_googles_hash_header() {
        // 0xE3069283 in base64 is 4waSgw==.
        assert_eq!(crc32c_of_header("crc32c=4waSgw==,md5=XrY7u+Ae7tCTyyK7j1rNww=="), Some(0xE306_9283));
        assert_eq!(crc32c_of_header("md5=XrY7u+Ae7tCTyyK7j1rNww=="), None);
    }

    #[test]
    fn picks_the_stable_download_for_this_platform() {
        let v = json!({"channels": {"Stable": {"version": "131.0.6778.85", "downloads": {"chrome": [
            {"platform": "linux64", "url": "https://storage.googleapis.com/chrome-for-testing-public/131.0.6778.85/linux64/chrome-linux64.zip"},
            {"platform": "win64", "url": "https://evil.example/chrome.zip"}
        ]}}}});
        let (ver, url) = pick(&v, "linux64").unwrap();
        assert_eq!(ver, "131.0.6778.85");
        assert!(url.ends_with("chrome-linux64.zip"));
        assert!(pick(&v, "win64").is_err());
        assert!(pick(&v, "mac-arm64").is_err());
    }

    #[test]
    fn names_the_missing_library_and_its_package() {
        let err = "/x/chrome: error while loading shared libraries: libnss3.so: cannot open shared object file: No such file or directory";
        assert_eq!(missing_library(err).as_deref(), Some("libnss3.so"));
        assert_eq!(package_for("libnss3.so"), Some("libnss3"));
        assert_eq!(package_for("libatk-bridge-2.0.so.0"), Some("libatk-bridge2.0-0"));
        assert_eq!(package_for("libunknown.so.1"), None);
    }

    #[test]
    fn keeps_two_versions() {
        let dir = tempfile::tempdir().unwrap();
        for v in ["1.0", "2.0", "3.0"] {
            std::fs::create_dir_all(dir.path().join(v)).unwrap();
        }
        std::fs::write(dir.path().join("4.0-linux64.zip.part"), b"x").unwrap();
        std::fs::write(dir.path().join("1.0-linux64.zip"), b"x").unwrap();
        let st = State { current: Some("3.0".into()), previous: Some("2.0".into()), checked: 0 };
        write_state(dir.path(), &st).unwrap();
        prune(dir.path(), &st);
        assert!(!dir.path().join("1.0").exists());
        assert!(dir.path().join("2.0").exists() && dir.path().join("3.0").exists());
        assert!(dir.path().join("4.0-linux64.zip.part").exists());
        assert!(!dir.path().join("1.0-linux64.zip").exists());
        assert_eq!(read_state(dir.path()), st);
    }

    #[test]
    fn exe_paths_per_platform() {
        let d = Path::new("/v");
        assert_eq!(exe_in(d, "linux64"), Path::new("/v/chrome-linux64/chrome"));
        assert!(exe_in(d, "mac-arm64").ends_with("Contents/MacOS/Google Chrome for Testing"));
        assert_eq!(exe_in(d, "win64"), Path::new("/v/chrome-win64/chrome.exe"));
    }
}
