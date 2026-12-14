//! The browser's Chrome: the one installed on the computer, or Chrome for Testing (Stable channel) downloaded after
//! Leeway is installed rather than shipped inside it, and kept up to date in the background. The person picks which
//! the first time the browser is needed, and can change it in Settings > Browser > Chrome (`browser.chrome` in
//! `~/.leeway/config.json`: `system` or `download`).
//!
//! - Until they pick, nothing is downloaded. The first tab or browser tool asks the window (a `browser_choose`
//!   event) and waits up to two minutes for the answer. Where no window can be asked (the relay on an SSH host),
//!   the browser takes the installed Chrome when it can, else the downloaded one, else downloads it.
//! - With `system`, the installed Chrome is found as [`crate::system`] says. When it's missing or too old, a
//!   downloaded Chrome that's already here is used instead; otherwise the browser says why and points to Settings.
//! - The download lives in `~/.leeway/browsers/chrome/<version>/`, with `state.json` naming the current and
//!   previous version. A running Chrome keeps its version; the next one Leeway starts uses the newest. Two versions
//!   are kept, so an update never deletes the files of a Chrome that is still open.
//! - The download goes through the system proxy, resumes where it stopped, and is checked against the hash Google's
//!   storage sends with it before it is unpacked.
//! - On Linux Leeway starts the new Chrome once to check it runs, and names the missing library (and its package)
//!   when it doesn't. On macOS it clears the download quarantine flag.
//! - Leeway looks for a newer version once a day, and at once when the person presses Download.
//! - `LEEWAY_CHROME` names a Chrome to use instead of either (for tests and screenshots), and
//!   `LEEWAY_BROWSER_NO_DOWNLOAD=1` stops the background download.

use crate::sites::ChromeChoice;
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
    /// The last attempt failed; Leeway tries again at the next check or on Download.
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
    /// Woken when the person picks a Chrome.
    picked: Mutex<()>,
    picked_cv: Condvar,
}

fn shared() -> &'static Shared {
    static S: OnceLock<Shared> = OnceLock::new();
    S.get_or_init(|| Shared {
        status: Mutex::new(initial_status()),
        wake: Mutex::new(false),
        cv: Condvar::new(),
        listener: Mutex::new(None),
        started: Mutex::new(false),
        picked: Mutex::new(()),
        picked_cv: Condvar::new(),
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

/// Where the Chrome download stands now.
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

/// Send each change of [`status`] to `on_change` as a `browser_install` event, and the question which Chrome to use
/// as a `browser_choose` event. Only a program with a window to ask listens (the app and `leeway serve`).
pub fn listen(on_change: crate::Sink) {
    if let Ok(mut l) = shared().listener.lock() {
        *l = Some(on_change);
    }
}

/// Whether a window listens, so the person can be asked which Chrome to use.
fn attended() -> bool {
    shared().listener.lock().map(|l| l.is_some()).unwrap_or(false)
}

/// Whether the browser runs the downloaded Chrome: the person picked it, or nobody can be asked and the computer has
/// no Chrome of its own that the browser can use.
pub fn wants_download() -> bool {
    match crate::sites::current().chrome {
        Some(ChromeChoice::Download) => true,
        Some(ChromeChoice::System) => false,
        None => !attended() && !crate::system::find().is_some_and(|c| c.usable()),
    }
}

/// Start the background download and the daily update check (once per process; it only downloads while
/// [`wants_download`]).
pub fn start() {
    let sh = shared();
    {
        let Ok(mut started) = sh.started.lock() else { return };
        if *started || platform().is_none() || std::env::var("LEEWAY_BROWSER_NO_DOWNLOAD").is_ok_and(|v| v == "1") {
            return;
        }
        *started = true;
    }
    let _ = std::thread::Builder::new().name("leeway-chrome-update".into()).spawn(|| loop {
        let st = read_state(&root());
        let wanted = wants_download();
        let due = st.current.is_none() || now().saturating_sub(st.checked) >= DAY || matches!(status(), Status::Failed { .. });
        if wanted && due {
            if let Err(e) = update(false) {
                tracing::warn!("Chrome download: {e:#}");
                set_status(Status::Failed { message: short(&e), version: read_state(&root()).current });
            }
        }
        // Sleep until the next daily check, an hour after a failure, or until Download is pressed (or the person
        // picks the download).
        let wait = if !wanted {
            DAY
        } else if matches!(status(), Status::Failed { .. }) {
            3600
        } else {
            DAY.saturating_sub(now().saturating_sub(read_state(&root()).checked)).max(60)
        };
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

/// The person picked which Chrome to use (and it is saved in config.json): a browser call waiting on the answer goes
/// on, and picking the download starts it.
pub fn picked(choice: ChromeChoice) {
    let sh = shared();
    if let Ok(_g) = sh.picked.lock() {
        sh.picked_cv.notify_all();
    }
    if choice != ChromeChoice::Download {
        return;
    }
    // A thread that slept while the installed Chrome was picked looks again at once; a new one starts looking.
    let running = sh.started.lock().map(|s| *s).unwrap_or(false);
    start();
    if running {
        if let Ok(mut w) = sh.wake.lock() {
            *w = true;
            sh.cv.notify_all();
        }
    }
}

/// Download: check for a newer Chrome (and fetch it, or finish a stopped download) without waiting for the
/// daily check. Starts the background thread if nothing has yet.
pub fn download_now() {
    let sh = shared();
    let started = sh.started.lock().map(|s| *s).unwrap_or(false);
    if !started {
        // Download is the person's word, so it runs even where the background download was turned off.
        let _ = std::thread::Builder::new().name("leeway-chrome-download".into()).spawn(|| {
            if let Err(e) = update(true) {
                set_status(Status::Failed { message: short(&e), version: read_state(&root()).current });
            }
            start();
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
        std::fs::create_dir_all(&root).with_context(|| format!("making {}", root.display()))?;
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
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("making {}", parent.display()))?;
    }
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

/// The downloaded Chrome program, when it's there.
pub fn leeway_chrome() -> Option<PathBuf> {
    let platform = platform()?;
    let st = read_state(&root());
    [st.current, st.previous].into_iter().flatten().map(|v| exe_in(&root().join(v), platform)).find(|p| p.exists())
}

/// The Chrome to start: `LEEWAY_CHROME`, else the one the person picked (asking them first when they haven't).
pub fn chrome_to_use() -> std::result::Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("LEEWAY_CHROME").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let mut choice = crate::sites::current().chrome;
    if choice.is_none() && attended() {
        choice = Some(ask_which(Duration::from_secs(120))?);
    }
    pick_chrome(choice, crate::system::find(), leeway_chrome(), &status())
}

/// The Chrome to start for `choice`, given the installed Chrome `system` and the downloaded one; None for `choice`
/// means nobody could be asked. An error says why there's none, in words for the agent and the panel.
pub fn pick_chrome(choice: Option<ChromeChoice>, system: Option<crate::system::SystemChrome>, downloaded: Option<PathBuf>, status: &Status) -> std::result::Result<PathBuf, String> {
    let usable = system.as_ref().filter(|c| c.usable()).map(|c| c.path.clone());
    match choice {
        Some(ChromeChoice::System) => usable.or(downloaded).ok_or_else(|| match system {
            Some(c) => format!("Can't use the Chrome on this computer: {}. Pick Download in Settings > Browser > Chrome.", c.problem.unwrap_or_default()),
            None => "There's no Chrome installed on this computer. Install it, or pick Download in Settings > Browser > Chrome.".into(),
        }),
        Some(ChromeChoice::Download) => downloaded.ok_or_else(|| not_downloaded(status)),
        None => usable.or(downloaded).ok_or_else(|| {
            start();
            not_downloaded(status)
        }),
    }
}

fn not_downloaded(status: &Status) -> String {
    match status {
        Status::Downloading { .. } => "Chrome is still downloading; try again in a minute.".into(),
        Status::Failed { message, .. } => format!("Chrome isn't ready: {message}"),
        Status::Unsupported => "There's no Chrome download for this computer.".into(),
        _ => "Chrome isn't downloaded yet. The person can start it with Download in Settings > Browser.".into(),
    }
}

/// Ask the window which Chrome to use and wait up to `limit` for the person's pick.
fn ask_which(limit: Duration) -> std::result::Result<ChromeChoice, String> {
    let listener = shared().listener.lock().ok().and_then(|l| l.clone());
    if let Some(l) = listener {
        l(json!({"kind": "browser_choose"}));
    }
    let sh = shared();
    let start = std::time::Instant::now();
    loop {
        if let Some(c) = crate::sites::current().chrome {
            return Ok(c);
        }
        if start.elapsed() >= limit {
            return Err("The person hasn't picked which Chrome the browser uses yet (the one on this computer, or a download). Try again once they have.".into());
        }
        let Ok(g) = sh.picked.lock() else { return Err("busy".into()) };
        let _ = sh.picked_cv.wait_timeout(g, Duration::from_millis(500));
    }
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
    fn downloads_into_a_folder_that_isnt_there_yet() {
        use std::io::BufRead;
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let mut r = std::io::BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello").unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("browsers/chrome/1.0-linux64.zip");
        download(&format!("http://127.0.0.1:{port}/chrome.zip"), &dest, |_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello");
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

    fn found(problem: Option<&str>) -> Option<crate::system::SystemChrome> {
        Some(crate::system::SystemChrome { path: "/usr/bin/google-chrome".into(), version: Some("131.0.6778.85".into()), problem: problem.map(str::to_string) })
    }

    #[test]
    fn system_chrome_is_used_when_picked_and_usable() {
        let dl = Some(PathBuf::from("/l/chrome"));
        let ready = Status::Ready { version: "131".into() };
        assert_eq!(pick_chrome(Some(ChromeChoice::System), found(None), dl.clone(), &ready), Ok("/usr/bin/google-chrome".into()));
        assert_eq!(pick_chrome(Some(ChromeChoice::Download), found(None), dl.clone(), &ready), Ok("/l/chrome".into()));
    }

    #[test]
    fn a_missing_or_old_system_chrome_falls_back_or_says_why() {
        let missing = Status::Missing;
        // The downloaded Chrome stands in when it's already here.
        assert_eq!(pick_chrome(Some(ChromeChoice::System), found(Some("Chrome 109 is older than 120")), Some("/l/chrome".into()), &missing), Ok("/l/chrome".into()));
        assert_eq!(pick_chrome(Some(ChromeChoice::System), None, Some("/l/chrome".into()), &missing), Ok("/l/chrome".into()));
        // Otherwise the error names the trouble and the way out.
        let e = pick_chrome(Some(ChromeChoice::System), found(Some("Chrome 109 is older than 120")), None, &missing).unwrap_err();
        assert!(e.contains("older than 120") && e.contains("Settings > Browser > Chrome"), "{e}");
        let e = pick_chrome(Some(ChromeChoice::System), None, None, &missing).unwrap_err();
        assert!(e.contains("no Chrome installed"), "{e}");
        let e = pick_chrome(Some(ChromeChoice::Download), found(None), None, &Status::Downloading { version: "131".into(), done: 1, total: 2 }).unwrap_err();
        assert!(e.contains("still downloading"), "{e}");
    }

    #[test]
    fn with_nobody_to_ask_the_installed_chrome_comes_first() {
        std::env::set_var("LEEWAY_BROWSER_NO_DOWNLOAD", "1");
        assert_eq!(pick_chrome(None, found(None), Some("/l/chrome".into()), &Status::Missing), Ok("/usr/bin/google-chrome".into()));
        assert_eq!(pick_chrome(None, found(Some("old")), Some("/l/chrome".into()), &Status::Missing), Ok("/l/chrome".into()));
        assert!(pick_chrome(None, None, None, &Status::Missing).is_err());
    }

    #[test]
    fn exe_paths_per_platform() {
        let d = Path::new("/v");
        assert_eq!(exe_in(d, "linux64"), Path::new("/v/chrome-linux64/chrome"));
        assert!(exe_in(d, "mac-arm64").ends_with("Contents/MacOS/Google Chrome for Testing"));
        assert_eq!(exe_in(d, "win64"), Path::new("/v/chrome-win64/chrome.exe"));
    }
}
