//! Matching what a tool call names (URLs, host names, IPv4 addresses and ranges) against the engagement's targets.
//!
//! What a target covers comes from its value:
//!
//! - a host name covers that host; `*.example.com` covers `example.com` and every host under it;
//! - a URL covers its host, except a repository's URL, which covers only addresses under its path (so listing
//!   `https://github.com/org/repo` doesn't put all of github.com in or out of scope);
//! - an IPv4 address or range (`10.20.0.0/24`) covers the addresses in it;
//! - anything else (a repository name like `org/repo`, a folder) covers nothing on the network.
//!
//! A name is [`Verdict::Out`] when it falls under an out-of-scope target (out of scope wins over in scope), and
//! [`Verdict::In`] when it falls under an in-scope one. Anything else is [`Verdict::Other`]: the guardrail stops only
//! what the engagement lists as out of scope. IPv6 addresses aren't recognised yet.

use crate::engagement::{Engagement, Target};

/// What a target value covers.
#[derive(Clone, Debug, PartialEq)]
enum Pattern {
    Host {
        host: String,
        wildcard: bool,
    },
    Net(Net),
    /// A repository at a URL: only addresses on `host` under `path`.
    RepoUrl {
        host: String,
        path: String,
    },
    /// Nothing on the network.
    Name(String),
}

/// An IPv4 address range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Net {
    addr: u32,
    prefix: u8,
}

impl Net {
    fn mask(prefix: u8) -> u32 {
        if prefix == 0 {
            0
        } else {
            u32::MAX << (32 - prefix as u32)
        }
    }
    fn first(self) -> u32 {
        self.addr & Net::mask(self.prefix)
    }
    fn last(self) -> u32 {
        self.first() | !Net::mask(self.prefix)
    }
    /// Whether every address of `other` is in this range.
    fn contains(self, other: Net) -> bool {
        other.first() >= self.first() && other.last() <= self.last()
    }
    fn overlaps(self, other: Net) -> bool {
        other.first() <= self.last() && other.last() >= self.first()
    }
}

/// `10.20.0.5` or `10.20.0.0/24`.
pub fn parse_net(s: &str) -> Option<Net> {
    let s = s.trim().trim_end_matches('.');
    let (a, p) = match s.split_once('/') {
        Some((a, p)) => (a, p.parse::<u8>().ok().filter(|p| *p <= 32)?),
        None => (s, 32),
    };
    let parts: Vec<&str> = a.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut addr = 0u32;
    for part in parts {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: u32 = part.parse().ok()?;
        if n > 255 {
            return None;
        }
        addr = (addr << 8) | n;
    }
    Some(Net { addr, prefix: p })
}

/// A host name as written: letters, digits, `-` and dots, with a dot in it and a last label of letters.
fn looks_host(s: &str) -> bool {
    let s = s.strip_prefix("*.").unwrap_or(s);
    if s.len() > 253 || !s.contains('.') || s.starts_with('.') || s.starts_with('-') {
        return false;
    }
    if !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') || s.contains("..") {
        return false;
    }
    let last = s.rsplit('.').next().unwrap_or("");
    last.len() >= 2 && last.bytes().all(|b| b.is_ascii_alphabetic())
}

fn norm_host(h: &str) -> String {
    h.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Split a URL into its host and path (without query or fragment). None when it has no host.
fn split_url(u: &str) -> Option<(String, String)> {
    let rest = u.split_once("://")?.1;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let path = rest[end..].split(['?', '#']).next().unwrap_or("").to_string();
    let host = authority.rsplit('@').next().unwrap_or("");
    if host.starts_with('[') {
        return None; // IPv6
    }
    let host = host.split(':').next().unwrap_or("");
    let host = norm_host(host);
    if host.is_empty() {
        return None;
    }
    Some((host, path))
}

fn clean_path(p: &str) -> String {
    p.trim().trim_end_matches('/').trim_end_matches(".git").trim_end_matches('/').to_ascii_lowercase()
}

fn pattern(t: &Target) -> Pattern {
    let v = t.value.trim();
    let repo = t.kind == "repository";
    if v.contains("://") {
        if let Some((host, path)) = split_url(v) {
            if repo {
                return Pattern::RepoUrl { host, path: clean_path(&path) };
            }
            if let Some(n) = parse_net(&host) {
                return Pattern::Net(n);
            }
            let wildcard = host.starts_with("*.");
            return Pattern::Host { host: host.trim_start_matches("*.").to_string(), wildcard };
        }
        return Pattern::Name(v.to_string());
    }
    if let Some(n) = parse_net(v) {
        return Pattern::Net(n);
    }
    // "host/path" without a scheme: the host part.
    let head = v.split('/').next().unwrap_or("");
    let head = head.split(':').next().unwrap_or("");
    if !repo && looks_host(head) {
        let wildcard = head.starts_with("*.");
        return Pattern::Host { host: norm_host(head.trim_start_matches("*.")), wildcard };
    }
    if repo && looks_host(head) && v.contains('/') {
        // "github.com/org/repo"
        let path = format!("/{}", v.split_once('/').map(|x| x.1).unwrap_or(""));
        return Pattern::RepoUrl { host: norm_host(head), path: clean_path(&path) };
    }
    Pattern::Name(v.to_string())
}

/// Something a tool call names that could be a target.
#[derive(Clone, Debug, PartialEq)]
pub enum Named {
    /// A host, with the path when it came from a URL.
    Host {
        host: String,
        path: Option<String>,
    },
    Net(Net),
}

impl Named {
    /// How it reads in a message.
    pub fn show(&self) -> String {
        match self {
            Named::Host { host, .. } => host.clone(),
            Named::Net(n) => {
                let a = n.addr;
                let ip = format!("{}.{}.{}.{}", a >> 24, (a >> 16) & 255, (a >> 8) & 255, a & 255);
                if n.prefix == 32 {
                    ip
                } else {
                    format!("{ip}/{}", n.prefix)
                }
            }
        }
    }
}

/// The URLs, host names and IPv4 addresses or ranges in `text`.
pub fn names_in(text: &str) -> Vec<Named> {
    const MAX: usize = 200_000;
    let text = if text.len() > MAX {
        let mut end = MAX;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        &text[..end]
    } else {
        text
    };
    let mut out = vec![];
    let mut push = |n: Named| {
        let seen = match &n {
            // A host already found in a URL.
            Named::Host { host, path: None } => {
                out.iter().any(|o| matches!(o, Named::Host { host: h, .. } if h == host))
            }
            _ => out.contains(&n),
        };
        if !seen {
            out.push(n);
        }
    };
    // URLs.
    let mut from = 0;
    while let Some(i) = text[from..].find("://") {
        let at = from + i;
        let start = text[..at]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '+' || c == '.' || c == '-'))
            .map(|j| j + 1)
            .unwrap_or(0);
        let end = text[at..]
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`' | ')' | ']' | '}' | '|' | '\\')
            })
            .map(|j| at + j)
            .unwrap_or(text.len());
        if start < at {
            if let Some((host, path)) = split_url(&text[start..end]) {
                match parse_net(&host) {
                    Some(n) => push(Named::Net(n)),
                    None if looks_host(&host) || host == "localhost" => push(Named::Host { host, path: Some(path) }),
                    None => {}
                }
            }
        }
        from = at + 3;
    }
    // Addresses and ranges, then host names.
    // A version number written like an address ("==1.2.3.4", "v1.2.3.4") isn't one.
    let mut start = None;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        if c.is_ascii_digit() || c == '.' || c == '/' {
            start.get_or_insert(i);
            continue;
        }
        if let Some(s0) = start.take() {
            let tok = &text[s0..i];
            let before = text[..s0].chars().next_back();
            let version =
                matches!(before, Some('=' | 'v' | 'V' | '@' | '~' | '^')) || c.is_ascii_alphabetic() || c == '-';
            if !version && tok.matches('.').count() >= 3 {
                if let Some(n) = parse_net(tok) {
                    push(Named::Net(n));
                }
            }
        }
    }
    for tok in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '*')) {
        let tok = tok.trim_end_matches('.');
        if looks_host(tok) && parse_net(tok).is_none() {
            push(Named::Host { host: norm_host(tok.trim_start_matches("*.")), path: None });
        }
    }
    out
}

/// Whether target `t` covers `n`: fully (`Some(true)`), only in part (`Some(false)`, a range that overlaps), or not
/// at all (None).
fn covers(p: &Pattern, n: &Named) -> Option<bool> {
    match (p, n) {
        (Pattern::Host { host, wildcard }, Named::Host { host: h, .. }) => {
            (h == host || (*wildcard && h.ends_with(&format!(".{host}")))).then_some(true)
        }
        (Pattern::Net(t), Named::Net(c)) => {
            if t.contains(*c) {
                Some(true)
            } else if t.overlaps(*c) {
                Some(false)
            } else {
                None
            }
        }
        (Pattern::RepoUrl { host, path }, Named::Host { host: h, path: Some(cp) }) => {
            let cp = clean_path(cp);
            (h == host && !path.is_empty() && (cp == *path || cp.starts_with(&format!("{path}/")))).then_some(true)
        }
        _ => None,
    }
}

/// Where a named thing stands against the engagement.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Covered by this in-scope target.
    In(String),
    /// Covered (at least in part) by this out-of-scope target.
    Out(String),
    /// Not one of the listed targets.
    Other,
}

/// The engagement's targets, ready to match against.
pub struct Scope {
    targets: Vec<(Pattern, Target)>,
}

impl Scope {
    pub fn new(e: &Engagement) -> Scope {
        Scope { targets: e.targets.iter().map(|t| (pattern(t), t.clone())).collect() }
    }

    pub fn verdict(&self, n: &Named) -> Verdict {
        for (p, t) in self.targets.iter().filter(|(_, t)| !t.in_scope) {
            if covers(p, n).is_some() {
                return Verdict::Out(t.value.clone());
            }
        }
        for (p, t) in self.targets.iter().filter(|(_, t)| t.in_scope) {
            if covers(p, n) == Some(true) {
                return Verdict::In(t.value.clone());
            }
        }
        Verdict::Other
    }

    /// Why a call that names these things must stop (the first one out of scope), or None.
    pub fn stop(&self, texts: &[&str]) -> Option<String> {
        for text in texts {
            for n in names_in(text) {
                if let Verdict::Out(t) = self.verdict(&n) {
                    let shown = n.show();
                    let under =
                        if shown.eq_ignore_ascii_case(&t) { String::new() } else { format!(" (it falls under {t})") };
                    return Some(format!("{shown} is out of scope for this engagement{under}"));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(value: &str, kind: &str, in_scope: bool) -> Target {
        Target { value: value.into(), kind: kind.into(), in_scope, notes: String::new() }
    }

    fn scope() -> Scope {
        Scope::new(&Engagement {
            targets: vec![
                t("https://app.northwind.example", "web", true),
                t("api.northwind.example", "api", true),
                t("10.20.0.0/24", "network", true),
                t("https://github.com/northwind/billing", "repository", true),
                t("payments.northwind.example", "web", false),
                t("10.20.0.99", "host", false),
                t("*.lab.contoso.example", "host", true),
                t("https://github.com/northwind/secrets", "repository", false),
            ],
            ..Default::default()
        })
    }

    #[test]
    fn parses_ranges_and_host_names() {
        assert_eq!(parse_net("10.20.0.0/24").unwrap().last(), parse_net("10.20.0.255").unwrap().addr);
        assert!(parse_net("10.20.0").is_none());
        assert!(parse_net("256.1.1.1").is_none());
        assert!(parse_net("1.2.3.4/33").is_none());
        assert!(!looks_host("plan.md1"));
        assert!(looks_host("plan.md"));
    }

    #[test]
    fn finds_names_in_commands() {
        let n = names_in("curl -s https://user@app.northwind.example:8443/login?x=1 && ping 10.20.0.7; cat notes.txt");
        assert!(
            n.contains(&Named::Host { host: "app.northwind.example".into(), path: Some("/login".into()) }),
            "{n:?}"
        );
        assert!(n.contains(&Named::Net(parse_net("10.20.0.7").unwrap())), "{n:?}");
        assert!(n.contains(&Named::Host { host: "notes.txt".into(), path: None }), "{n:?}");
        assert!(names_in("version 1.2.3 and 2.0").is_empty());
        assert!(names_in("pip install foo==1.2.3.4 bar@1.2.3.4 v1.2.3.4").is_empty());
    }

    #[test]
    fn out_of_scope_wins() {
        let s = scope();
        let v = |x: &str| s.verdict(&names_in(x)[0]);
        assert_eq!(v("https://app.northwind.example/admin"), Verdict::In("https://app.northwind.example".into()));
        assert_eq!(v("payments.northwind.example"), Verdict::Out("payments.northwind.example".into()));
        assert_eq!(v("http://10.20.0.99/"), Verdict::Out("10.20.0.99".into()));
        assert_eq!(v("10.20.0.5"), Verdict::In("10.20.0.0/24".into()));
        // A range that reaches over an out-of-scope address.
        assert_eq!(v("10.20.0.0/16"), Verdict::Out("10.20.0.99".into()));
        assert_eq!(v("db.lab.contoso.example"), Verdict::In("*.lab.contoso.example".into()));
        // Not listed: new hosts, public sites, other repositories on the same host.
        assert_eq!(v("www.northwind.example"), Verdict::Other);
        assert_eq!(v("10.30.0.1"), Verdict::Other);
        assert_eq!(v("https://github.com/someone/else"), Verdict::Other);
        assert_eq!(
            v("https://github.com/northwind/billing.git"),
            Verdict::In("https://github.com/northwind/billing".into())
        );
        assert_eq!(
            v("https://github.com/northwind/secrets/blob/main/x"),
            Verdict::Out("https://github.com/northwind/secrets".into())
        );
    }

    #[test]
    fn stops_only_out_of_scope_names() {
        let s = scope();
        assert_eq!(
            s.stop(&["curl https://payments.northwind.example/login"]).unwrap(),
            "payments.northwind.example is out of scope for this engagement"
        );
        assert!(s.stop(&["ping 10.20.0.100", "open https://payments.northwind.example"]).unwrap().contains("payments"));
        assert_eq!(s.stop(&["ping 172.16.0.1", "curl https://www.northwind.example"]), None);
        assert_eq!(s.stop(&["cargo test && cat README.md"]), None);
        assert_eq!(Scope::new(&Engagement::default()).stop(&["ping 10.0.0.1"]), None);
    }
}
