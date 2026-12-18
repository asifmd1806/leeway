//! Settings > Browser, and the site list Chrome is held to.
//!
//! The person picks one of two ways: every site opens except the ones they block, or no site opens except the ones
//! they allow. Whichever they pick, some things hold:
//!
//! - localhost (and the ports Leeway forwards from a remote computer, which arrive as localhost) always loads;
//! - Chrome's own pages (`chrome://`, `devtools://`, extensions) never load, nor files outside the chat's folders;
//! - the cloud metadata address (169.254.169.254) never loads, as it hands out a cloud computer's keys;
//! - addresses on the local network (10.x, 192.168.x and the like, checked on the address a name resolves to) load
//!   only with the Allow local network switch on, or, when no site opens but the allowed ones, for an address the
//!   person allowed by name.
//!
//! Chrome asks Leeway about every request it makes (CDP's `Fetch` domain), so the list covers pages, frames,
//! scripts and images alike, whatever opened them.

use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Every site opens except the blocked ones.
    AllowAll,
    /// No site opens except the allowed ones.
    BlockAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profiles {
    /// Each project has its own sign-ins and cookies.
    Project,
    /// One set of sign-ins for everything.
    Shared,
}

/// Which Chrome the browser runs, as the person picked it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeChoice {
    /// The Chrome (or Chromium) installed on this computer, with a profile folder of Leeway's own.
    System,
    /// Chrome for Testing, downloaded into `~/.leeway/browsers/chrome` and kept up to date.
    Download,
    /// The person's own Chrome, with its sign-ins, through Leeway's extension (see [`crate::extension`]).
    Extension,
}

impl ChromeChoice {
    pub fn parse(s: &str) -> Option<ChromeChoice> {
        match s {
            "system" => Some(ChromeChoice::System),
            "download" => Some(ChromeChoice::Download),
            "extension" => Some(ChromeChoice::Extension),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ChromeChoice::System => "system",
            ChromeChoice::Download => "download",
            ChromeChoice::Extension => "extension",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Whether the browser is on: off, the agent has no browser tools, the panel offers no browser tab, and no
    /// Chrome is downloaded.
    pub enabled: bool,
    pub mode: Mode,
    pub blocked: Vec<String>,
    pub allowed: Vec<String>,
    pub local_network: bool,
    pub profiles: Profiles,
    /// Whether the agent may run its own JavaScript in pages (`browser_eval`).
    pub javascript: bool,
    /// Which Chrome to run; None until the person picks in Settings (then this computer's Chrome when it can be used,
    /// else a download).
    pub chrome: Option<ChromeChoice>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: true,
            mode: Mode::AllowAll,
            blocked: vec![],
            allowed: vec![],
            local_network: false,
            profiles: Profiles::Project,
            javascript: true,
            chrome: None,
        }
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

impl Settings {
    /// From the `browser` object in `~/.leeway/config.json` (missing parts take their defaults).
    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let sites = &v["sites"];
        Settings {
            enabled: v["enabled"].as_bool().unwrap_or(d.enabled),
            mode: if sites["mode"] == "block_all" { Mode::BlockAll } else { Mode::AllowAll },
            blocked: strings(&sites["blocked"]),
            allowed: strings(&sites["allowed"]),
            local_network: sites["local_network"].as_bool().unwrap_or(d.local_network),
            profiles: if v["profiles"] == "shared" { Profiles::Shared } else { Profiles::Project },
            javascript: v["javascript"].as_bool().unwrap_or(d.javascript),
            chrome: v["chrome"].as_str().and_then(ChromeChoice::parse),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "sites": {
                "mode": if self.mode == Mode::BlockAll { "block_all" } else { "allow_all" },
                "blocked": self.blocked,
                "allowed": self.allowed,
                "local_network": self.local_network,
            },
            "profiles": if self.profiles == Profiles::Shared { "shared" } else { "project" },
            "javascript": self.javascript,
        });
        if let Some(c) = self.chrome {
            v["chrome"] = json!(c.as_str());
        }
        if !self.enabled {
            v["enabled"] = json!(false);
        }
        v
    }
}

/// The browser settings now. On an SSH host, Leeway's relay takes them from the app that connected to it (the home
/// layer it holds in memory), all but which Chrome runs, which belongs to the host's own `config.json`.
pub fn current() -> Settings {
    let saved = saved();
    match leeway_core::config::home_layer() {
        Some(layer) => Settings { chrome: saved.chrome, ..Settings::from_json(&layer["browser"]) },
        None => saved,
    }
}

/// The browser settings in this computer's `config.json` (read again whenever it changes).
fn saved() -> Settings {
    static CACHE: Mutex<Option<(Option<SystemTime>, Settings)>> = Mutex::new(None);
    let path = leeway_core::config::home().join("config.json");
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let Ok(mut cache) = CACHE.lock() else { return Settings::default() };
    if let Some((m, s)) = cache.as_ref() {
        if *m == mtime {
            return s.clone();
        }
    }
    let v: Value = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let s = Settings::from_json(&v["browser"]);
    *cache = Some((mtime, s.clone()));
    s
}

/// What to do with one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Blocked; the text names what was blocked, for the page Leeway shows and the agent's tools.
    Block(String),
    /// The host is a name: allowed unless it resolves to a local-network address.
    Resolve(String),
}

/// A site-list entry: `example.com` (and its subdomains), `*.example.com` (subdomains only), `example.com/docs`
/// (that path and below), `example.com:8080` (that port), or an address such as `10.0.0.5`.
#[derive(Clone, Debug, PartialEq)]
struct Pattern {
    host: String,
    subdomains_only: bool,
    port: Option<u16>,
    path: Option<String>,
}

fn parse_pattern(s: &str) -> Option<Pattern> {
    let s = s.trim().to_ascii_lowercase();
    let s = s.split_once("://").map(|(_, r)| r.to_string()).unwrap_or(s);
    if s.is_empty() {
        return None;
    }
    let (hostport, path) = match s.find('/') {
        Some(i) => (&s[..i], Some(s[i..].trim_end_matches('/').to_string()).filter(|p| !p.is_empty())),
        None => (s.as_str(), None),
    };
    let (host, port) = if let Some(rest) = hostport.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        (h.to_string(), after.strip_prefix(':').and_then(|p| p.parse().ok()))
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !h.contains(':') => (h.to_string(), p.parse().ok()),
            _ => (hostport.to_string(), None),
        }
    };
    let (host, subdomains_only) = match host.strip_prefix("*.") {
        Some(h) => (h.to_string(), true),
        None => (host, false),
    };
    let host = host.trim_end_matches('.').to_string();
    (!host.is_empty()).then_some(Pattern { host, subdomains_only, port, path })
}

impl Pattern {
    fn matches(&self, host: &str, port: Option<u16>, path: &str) -> bool {
        let host_ok = if self.subdomains_only {
            host.ends_with(&format!(".{}", self.host))
        } else {
            host == self.host || host.ends_with(&format!(".{}", self.host))
        };
        let port_ok = self.port.is_none() || self.port == port;
        let path_ok = match &self.path {
            None => true,
            Some(p) => path == p || path.starts_with(&format!("{p}/")) || (path.starts_with(p.as_str()) && p.ends_with('/')),
        };
        host_ok && port_ok && path_ok
    }
}

fn any_match(list: &[String], host: &str, port: Option<u16>, path: &str) -> bool {
    list.iter().filter_map(|s| parse_pattern(s)).any(|p| p.matches(host, port, path))
}

const METADATA_HOSTS: &[&str] = &["169.254.169.254", "metadata.google.internal", "metadata", "fd00:ec2::254", "100.100.100.200"];

pub fn is_loopback_host(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost") || host.parse::<IpAddr>().is_ok_and(|ip| canonical(ip).is_loopback())
}

fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

/// An address on a local network (not loopback, which always loads).
pub fn is_local_network(ip: IpAddr) -> bool {
    match canonical(ip) {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private() || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast() || (o[0] == 100 && (64..128).contains(&o[1])) || o[0] == 0
        }
        IpAddr::V6(v6) => {
            let s = v6.segments()[0];
            v6.is_unspecified() || v6.is_multicast() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

fn is_metadata(host: &str) -> bool {
    METADATA_HOSTS.contains(&host) || host.parse::<IpAddr>().is_ok_and(|ip| canonical(ip) == IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)) || ip == IpAddr::V6(Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254)))
}

/// Judge `url` against the settings. `folders` are the chat's folders, where `file://` may read.
pub fn check(url: &str, s: &Settings, folders: &[PathBuf]) -> Verdict {
    let Ok(u) = url::Url::parse(url) else { return Verdict::Block(url.chars().take(80).collect()) };
    match u.scheme() {
        "about" | "data" | "blob" | "javascript" => return Verdict::Allow,
        "file" => {
            let ok = u.to_file_path().is_ok_and(|p| folders.iter().any(|f| inside(&p, f)));
            return if ok { Verdict::Allow } else { Verdict::Block("files outside this chat's folders".into()) };
        }
        "http" | "https" | "ws" | "wss" => {}
        other => return Verdict::Block(format!("{other}: pages")),
    }
    let Some(host) = u.host_str() else { return Verdict::Block(url.chars().take(80).collect()) };
    let host = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase();
    if is_metadata(&host) {
        return Verdict::Block(host);
    }
    if is_loopback_host(&host) {
        return Verdict::Allow;
    }
    let port = u.port_or_known_default();
    let path = u.path();
    let allowed_by_name = s.mode == Mode::BlockAll && any_match(&s.allowed, &host, port, path);
    match s.mode {
        Mode::AllowAll if any_match(&s.blocked, &host, port, path) => return Verdict::Block(host),
        Mode::BlockAll if !allowed_by_name => return Verdict::Block(host),
        _ => {}
    }
    if s.local_network || allowed_by_name {
        return Verdict::Allow;
    }
    match host.parse::<IpAddr>() {
        Ok(ip) if is_local_network(ip) => Verdict::Block(host),
        Ok(_) => Verdict::Allow,
        Err(_) => Verdict::Resolve(host),
    }
}

/// Does `host` resolve only to addresses outside the local network? Answers are kept for a minute.
pub fn resolves_outside(host: &str, port: u16) -> bool {
    static CACHE: Mutex<Vec<(String, bool, Instant)>> = Mutex::new(Vec::new());
    if let Ok(c) = CACHE.lock() {
        if let Some((_, ok, _)) = c.iter().find(|(h, _, t)| h == host && t.elapsed() < Duration::from_secs(60)) {
            return *ok;
        }
    }
    // A name that doesn't resolve can't reach anything; let Chrome show its own error for it.
    let ok = match (host, port).to_socket_addrs() {
        Ok(addrs) => addrs.into_iter().all(|a| !is_local_network(a.ip()) && !is_metadata(&a.ip().to_string())),
        Err(_) => true,
    };
    if let Ok(mut c) = CACHE.lock() {
        c.retain(|(h, _, t)| h != host && t.elapsed() < Duration::from_secs(60));
        if c.len() > 2000 {
            c.clear();
        }
        c.push((host.to_string(), ok, Instant::now()));
    }
    ok
}

fn inside(p: &Path, folder: &Path) -> bool {
    let norm = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    norm(p).starts_with(norm(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow_all(blocked: &[&str]) -> Settings {
        Settings { blocked: blocked.iter().map(|s| s.to_string()).collect(), ..Settings::default() }
    }
    fn block_all(allowed: &[&str]) -> Settings {
        Settings { mode: Mode::BlockAll, allowed: allowed.iter().map(|s| s.to_string()).collect(), ..Settings::default() }
    }

    #[test]
    fn allow_all_blocks_only_the_list() {
        let s = allow_all(&["facebook.com", "*.ads.net", "example.org/private", "shop.io:8443"]);
        assert_eq!(check("https://www.facebook.com/x", &s, &[]), Verdict::Block("www.facebook.com".into()));
        assert_eq!(check("https://facebook.com", &s, &[]), Verdict::Block("facebook.com".into()));
        assert_eq!(check("https://notfacebook.com", &s, &[]), Verdict::Resolve("notfacebook.com".into()));
        assert_eq!(check("https://ads.net", &s, &[]), Verdict::Resolve("ads.net".into()));
        assert_eq!(check("https://x.ads.net", &s, &[]), Verdict::Block("x.ads.net".into()));
        assert_eq!(check("https://example.org/private/a", &s, &[]), Verdict::Block("example.org".into()));
        assert_eq!(check("https://example.org/privateer", &s, &[]), Verdict::Resolve("example.org".into()));
        assert_eq!(check("https://shop.io:8443/", &s, &[]), Verdict::Block("shop.io".into()));
        assert_eq!(check("https://shop.io/", &s, &[]), Verdict::Resolve("shop.io".into()));
        assert_eq!(check("https://93.184.216.34/", &s, &[]), Verdict::Allow);
    }

    #[test]
    fn block_all_opens_only_the_list() {
        let s = block_all(&["https://docs.rs/", "github.com"]);
        assert_eq!(check("https://docs.rs/serde", &s, &[]), Verdict::Allow);
        assert_eq!(check("https://api.github.com", &s, &[]), Verdict::Allow);
        assert_eq!(check("https://crates.io", &s, &[]), Verdict::Block("crates.io".into()));
    }

    #[test]
    fn some_things_hold_whatever_the_list_says() {
        let s = block_all(&[]);
        assert_eq!(check("http://localhost:5173/", &s, &[]), Verdict::Allow);
        assert_eq!(check("http://127.0.0.1:8080/", &s, &[]), Verdict::Allow);
        assert_eq!(check("http://[::1]:3000/", &s, &[]), Verdict::Allow);
        assert_eq!(check("http://app.localhost/", &s, &[]), Verdict::Allow);
        assert_eq!(check("about:blank", &s, &[]), Verdict::Allow);
        let open = Settings { local_network: true, ..allow_all(&[]) };
        assert!(matches!(check("http://169.254.169.254/latest/meta-data", &open, &[]), Verdict::Block(_)));
        assert!(matches!(check("http://metadata.google.internal/", &open, &[]), Verdict::Block(_)));
        assert!(matches!(check("chrome://settings", &open, &[]), Verdict::Block(_)));
        assert!(matches!(check("devtools://devtools/x", &open, &[]), Verdict::Block(_)));
        assert!(matches!(check("chrome-extension://abc/x", &open, &[]), Verdict::Block(_)));
        assert!(matches!(check("file:///etc/passwd", &open, &[PathBuf::from("/home/me/proj")]), Verdict::Block(_)));
    }

    #[test]
    fn local_network_needs_the_switch_or_an_allowed_address() {
        let s = allow_all(&[]);
        assert_eq!(check("http://192.168.1.10/", &s, &[]), Verdict::Block("192.168.1.10".into()));
        assert_eq!(check("http://10.0.0.5:8080/", &s, &[]), Verdict::Block("10.0.0.5".into()));
        assert_eq!(check("http://[fd12::1]/", &s, &[]), Verdict::Block("fd12::1".into()));
        let on = Settings { local_network: true, ..s.clone() };
        assert_eq!(check("http://192.168.1.10/", &on, &[]), Verdict::Allow);
        assert_eq!(check("http://nas.lan/", &on, &[]), Verdict::Allow);
        let one = block_all(&["10.0.0.5"]);
        assert_eq!(check("http://10.0.0.5:8080/", &one, &[]), Verdict::Allow);
        assert_eq!(check("http://10.0.0.6/", &one, &[]), Verdict::Block("10.0.0.6".into()));
        assert!(is_local_network("::ffff:192.168.0.1".parse().unwrap()));
        assert!(!is_local_network("8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn files_open_inside_the_chats_folders() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("index.html");
        std::fs::write(&f, "<p>hi</p>").unwrap();
        let url = url::Url::from_file_path(&f).unwrap();
        assert_eq!(check(url.as_str(), &Settings::default(), &[dir.path().to_path_buf()]), Verdict::Allow);
        assert!(matches!(check(url.as_str(), &Settings::default(), &[]), Verdict::Block(_)));
    }

    #[test]
    fn settings_round_trip_and_default() {
        let s = Settings {
            enabled: false,
            mode: Mode::BlockAll,
            blocked: vec!["a.com".into()],
            allowed: vec!["b.com".into()],
            local_network: true,
            profiles: Profiles::Shared,
            javascript: false,
            chrome: Some(ChromeChoice::System),
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        assert_eq!(Settings::from_json(&Value::Null), Settings::default());
    }

    #[test]
    fn the_chrome_choice_is_unset_until_picked() {
        assert_eq!(Settings::default().chrome, None);
        assert!(Settings::default().to_json().get("chrome").is_none());
        assert_eq!(Settings::from_json(&json!({"chrome": "download"})).chrome, Some(ChromeChoice::Download));
        assert_eq!(Settings::from_json(&json!({"chrome": "system"})).chrome, Some(ChromeChoice::System));
        assert_eq!(Settings::from_json(&json!({"chrome": "extension"})).chrome, Some(ChromeChoice::Extension));
        assert_eq!(Settings::from_json(&json!({"chrome": "edge"})).chrome, None);
        assert_eq!(Settings::from_json(&json!({"chrome": null})).chrome, None);
    }

    #[test]
    fn the_browser_is_on_unless_turned_off() {
        assert!(Settings::default().enabled);
        assert!(Settings::default().to_json().get("enabled").is_none());
        assert!(!Settings::from_json(&json!({"enabled": false})).enabled);
        assert!(Settings::from_json(&json!({"enabled": "no"})).enabled);
    }
}
