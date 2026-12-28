//! The browsers signed in to `leeway serve`: each typed the key once and keeps a cookie that names it.
//!
//! The cookie holds the browser's id and a random secret (`ID.SECRET`); `~/.leeway/web-devices.json` (readable by its
//! owner only) keeps each browser's id, a name from its user agent, when it signed in and was last used, and a SHA-256
//! of its secret, never the secret itself. A browser unused for [`IDLE_DAYS`] days is signed out. The file is read on
//! every check, so signing a browser out from the desktop app's Settings takes effect at once in a running server.

use leeway_core::util::sha256_hex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The cookie that names a signed-in browser.
pub const COOKIE: &str = "leeway_device";

/// How long the cookie lasts, in seconds (a year; [`IDLE_DAYS`] signs out a browser that goes unused before that).
pub const COOKIE_MAX_AGE: u64 = 365 * 24 * 3600;

/// A browser unused this many days is signed out.
pub const IDLE_DAYS: i64 = 90;

/// Last use is written at most this often, in seconds, so a busy page doesn't rewrite the file on every request.
const TOUCH_EVERY: i64 = 3600;

/// One signed-in browser, as kept in the file.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    signed_in: i64,
    last_used: i64,
    secret_sha256: String,
}

/// One signed-in browser, as Settings lists it.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub signed_in: i64,
    pub last_used: i64,
}

// One process changes the file at a time from here; `write_private` replaces it whole, so a reader never sees half.
static LOCK: Mutex<()> = Mutex::new(());

fn path(home: &Path) -> PathBuf {
    home.join("web-devices.json")
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// The browsers in the file, without those unused for [`IDLE_DAYS`] days.
fn load(home: &Path) -> Vec<Device> {
    let list: Vec<Device> =
        std::fs::read_to_string(path(home)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let cutoff = now() - IDLE_DAYS * 86400;
    list.into_iter().filter(|d| d.last_used >= cutoff).collect()
}

fn save(home: &Path, list: &[Device]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    leeway_secrets::write_private(&path(home), &text)
}

/// Sign in a browser called `name`: returns the cookie's value.
pub fn add(home: &Path, name: &str) -> Result<String, String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load(home);
    let id = super::new_token()[..16].to_string();
    let secret = super::new_token();
    let t = now();
    list.push(Device {
        id: id.clone(),
        name: name.to_string(),
        signed_in: t,
        last_used: t,
        secret_sha256: sha256_hex(secret.as_bytes()),
    });
    save(home, &list)?;
    Ok(format!("{id}.{secret}"))
}

/// The id of the browser whose cookie holds `value`, when it is signed in; notes its use.
pub fn check(home: &Path, value: &str) -> Option<String> {
    let (id, secret) = value.split_once('.')?;
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load(home);
    let d = list.iter_mut().find(|d| d.id == id && super::same(&d.secret_sha256, &sha256_hex(secret.as_bytes())))?;
    let id = d.id.clone();
    let t = now();
    if t - d.last_used >= TOUCH_EVERY {
        d.last_used = t;
        let _ = save(home, &list);
    }
    Some(id)
}

/// The signed-in browsers, most recently used first.
pub fn list(home: &Path) -> Vec<DeviceInfo> {
    let mut v: Vec<DeviceInfo> = load(home)
        .into_iter()
        .map(|d| DeviceInfo { id: d.id, name: d.name, signed_in: d.signed_in, last_used: d.last_used })
        .collect();
    v.sort_by_key(|d| std::cmp::Reverse(d.last_used));
    v
}

/// Sign out one browser, or every browser when `id` is `None`.
pub fn remove(home: &Path, id: Option<&str>) -> Result<(), String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let list: Vec<Device> = match id {
        Some(id) => load(home).into_iter().filter(|d| d.id != id).collect(),
        None => Vec::new(),
    };
    if list.is_empty() && !path(home).exists() {
        return Ok(());
    }
    save(home, &list)
}

/// A browser's name from its `User-Agent`: "Chrome on Android", "Safari on iPhone", "Firefox on Linux".
pub fn name_from_agent(agent: Option<&str>) -> String {
    let a = agent.unwrap_or("");
    let browser = if a.contains("Firefox/") || a.contains("FxiOS/") {
        "Firefox"
    } else if a.contains("Edg/") || a.contains("EdgiOS/") || a.contains("EdgA/") {
        "Edge"
    } else if a.contains("OPR/") {
        "Opera"
    } else if a.contains("Chrome/") || a.contains("CriOS/") {
        "Chrome"
    } else if a.contains("Safari/") {
        "Safari"
    } else {
        "A browser"
    };
    let os = if a.contains("iPhone") {
        "iPhone"
    } else if a.contains("iPad") {
        "iPad"
    } else if a.contains("Android") {
        "Android"
    } else if a.contains("Mac OS X") || a.contains("Macintosh") {
        "Mac"
    } else if a.contains("Windows") {
        "Windows"
    } else if a.contains("CrOS") {
        "ChromeOS"
    } else if a.contains("Linux") {
        "Linux"
    } else {
        return browser.to_string();
    };
    format!("{browser} on {os}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_check_and_sign_out() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        assert!(list(h).is_empty());
        let a = add(h, "Chrome on Android").unwrap();
        let b = add(h, "Safari on iPhone").unwrap();
        let ida = check(h, &a).unwrap();
        assert_eq!(check(h, &b).map(|i| i.len()), Some(16));
        assert_eq!(list(h).len(), 2);
        // The file keeps no secret, and a wrong secret or id finds nothing.
        let text = std::fs::read_to_string(path(h)).unwrap();
        assert!(!text.contains(a.split_once('.').unwrap().1));
        assert_eq!(check(h, &format!("{ida}.nope")), None);
        assert_eq!(check(h, "nope"), None);
        assert_eq!(check(h, ""), None);
        remove(h, Some(&ida)).unwrap();
        assert_eq!(check(h, &a), None);
        assert!(check(h, &b).is_some());
        remove(h, None).unwrap();
        assert!(list(h).is_empty() && check(h, &b).is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(path(h)).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn persisted_sha256_device_secret_remains_compatible() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        save(
            h,
            &[Device {
                id: "existing".into(),
                name: "Existing browser".into(),
                signed_in: now(),
                last_used: now(),
                secret_sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            }],
        )
        .unwrap();
        assert_eq!(check(h, "existing.abc").as_deref(), Some("existing"));
        assert_eq!(check(h, "existing.abd"), None);
    }

    #[test]
    fn unused_browsers_are_signed_out() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let a = add(h, "x").unwrap();
        let mut l = load(h);
        l[0].last_used = now() - (IDLE_DAYS + 1) * 86400;
        save(h, &l).unwrap();
        assert_eq!(check(h, &a), None);
        assert!(list(h).is_empty());
    }

    #[test]
    fn names_from_agents() {
        let android = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36";
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
        let firefox = "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Edg/131.0";
        assert_eq!(name_from_agent(Some(android)), "Chrome on Android");
        assert_eq!(name_from_agent(Some(iphone)), "Safari on iPhone");
        assert_eq!(name_from_agent(Some(firefox)), "Firefox on Linux");
        assert_eq!(name_from_agent(Some(edge)), "Edge on Windows");
        assert_eq!(name_from_agent(None), "A browser");
    }
}
