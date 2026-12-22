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
//! A name is [`Verdict::Out`] when it falls under an out-of-scope target (out of scope wins over in scope),
//! [`Verdict::In`] when it falls under an in-scope one, and [`Verdict::Unlisted`] when it's an address that no
//! in-scope target covers or a host in one of the client's domains (the registrable domains of the listed host and
//! URL targets) that isn't listed. Anything else, such as a public reference site, is [`Verdict::Other`]: not a
//! target, so not this guardrail's business. IPv6 addresses aren't recognised yet.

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
    /// Whether it is a range rather than one address.
    pub fn is_range(self) -> bool {
        self.prefix < 32
    }
    fn loopback_or_none(self) -> bool {
        (self.first() >> 24) == 127 || self.first() == 0 && self.prefix == 32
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

/// The part of a host name an organisation registers: the last two labels, or three under a two-letter country
/// code's second level (`example.co.uk`).
pub fn registrable(host: &str) -> String {
    let host = norm_host(host.strip_prefix("*.").unwrap_or(host));
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 {
        return host;
    }
    let n = labels.len();
    let second = labels[n - 2];
    let take = if labels[n - 1].len() == 2
        && ["co", "com", "org", "net", "gov", "ac", "edu", "ltd", "plc"].contains(&second)
    {
        3
    } else {
        2
    };
    labels[n - take.min(n)..].join(".")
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
    /// A client host or an address that no in-scope target covers.
    Unlisted,
    /// Not a target: not this guardrail's business.
    Other,
}

/// The engagement's targets, ready to match against.
pub struct Scope {
    targets: Vec<(Pattern, Target)>,
    domains: Vec<String>,
}

impl Scope {
    pub fn new(e: &Engagement) -> Scope {
        let targets: Vec<(Pattern, Target)> = e.targets.iter().map(|t| (pattern(t), t.clone())).collect();
        let mut domains = vec![];
        for (p, _) in &targets {
            if let Pattern::Host { host, .. } = p {
                let d = registrable(host);
                if !domains.contains(&d) {
                    domains.push(d);
                }
            }
        }
        Scope { targets, domains }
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
        match n {
            Named::Net(c) if c.loopback_or_none() => Verdict::Other,
            Named::Net(_) => Verdict::Unlisted,
            Named::Host { host, .. } if host == "localhost" => Verdict::Other,
            Named::Host { host, .. } if self.domains.contains(&registrable(host)) => Verdict::Unlisted,
            Named::Host { .. } => Verdict::Other,
        }
    }

    /// Check a target as the person or agent wrote it, for `scope_check`: every network name in it, or, when it
    /// has none (a repository name), the target listed under that exact value.
    pub fn check(&self, value: &str) -> Vec<(String, Verdict)> {
        let names = names_in(value);
        if names.is_empty() {
            let v = value.trim();
            let hit = self.targets.iter().find(|(_, t)| t.value.trim().eq_ignore_ascii_case(v));
            let verdict = match hit {
                Some((_, t)) if t.in_scope => Verdict::In(t.value.clone()),
                Some((_, t)) => Verdict::Out(t.value.clone()),
                None => Verdict::Unlisted,
            };
            return vec![(v.to_string(), verdict)];
        }
        names.iter().map(|n| (n.show(), self.verdict(n))).collect()
    }

    /// The engagement as sandbox allow-list entries (see `leeway_sandbox::Network::allow`): each in-scope host
    /// (a `*.` target as itself and every host under it) and IPv4 address or range, then each out-of-scope one with
    /// a leading `!`, which keeps it out even inside an in-scope range. Repositories and names give none: their
    /// code is read from the project's folders.
    pub fn sites(&self) -> Vec<String> {
        let mut inside = vec![];
        let mut outside = vec![];
        for (p, t) in &self.targets {
            let list = if t.in_scope { &mut inside } else { &mut outside };
            let bang = if t.in_scope { "" } else { "!" };
            match p {
                Pattern::Host { host, wildcard } => {
                    list.push(format!("{bang}{host}"));
                    if *wildcard {
                        list.push(format!("{bang}*.{host}"));
                    }
                }
                Pattern::Net(n) => list.push(format!("{bang}{}", Named::Net(*n).show())),
                Pattern::RepoUrl { .. } | Pattern::Name(_) => {}
            }
        }
        let mut seen = std::collections::HashSet::new();
        inside.into_iter().chain(outside).filter(|s| seen.insert(s.clone())).collect()
    }

    /// Why a call that names these things must stop, or None, with whether it is because of an out-of-scope target
    /// (true) or one that isn't listed (false). The first out-of-scope name wins, then the first unlisted one.
    pub fn stop(&self, texts: &[&str]) -> Option<(bool, String)> {
        let mut unlisted = None;
        for text in texts {
            for n in names_in(text) {
                match self.verdict(&n) {
                    Verdict::Out(t) => {
                        let shown = n.show();
                        let under = if shown.eq_ignore_ascii_case(&t) {
                            String::new()
                        } else {
                            format!(" (it falls under {t})")
                        };
                        return Some((true, format!("{shown} is out of scope for this engagement{under}")));
                    }
                    Verdict::Unlisted if unlisted.is_none() => {
                        unlisted =
                            Some((false, format!("{} isn't one of this engagement's in-scope targets yet", n.show())))
                    }
                    _ => {}
                }
            }
        }
        unlisted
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
            ],
            ..Default::default()
        })
    }

    #[test]
    fn sites_for_the_sandbox() {
        assert_eq!(
            scope().sites(),
            vec![
                "app.northwind.example",
                "api.northwind.example",
                "10.20.0.0/24",
                "lab.contoso.example",
                "*.lab.contoso.example",
                "!payments.northwind.example",
                "!10.20.0.99",
            ]
        );
        let list = scope().sites();
        use leeway_core::sandbox::sb::net::allowed;
        assert_eq!(allowed(&list, "10.20.0.7"), Some(true));
        assert_eq!(allowed(&list, "10.20.0.99"), None);
        assert_eq!(allowed(&list, "payments.northwind.example"), None);
        assert_eq!(allowed(&list, "x.lab.contoso.example"), Some(false));
        assert_eq!(allowed(&list, "github.com"), None);
    }

    #[test]
    fn parses_ranges_and_registrable_domains() {
        assert_eq!(parse_net("10.20.0.0/24").unwrap().last(), parse_net("10.20.0.255").unwrap().addr);
        assert!(parse_net("10.20.0").is_none());
        assert!(parse_net("256.1.1.1").is_none());
        assert!(parse_net("1.2.3.4/33").is_none());
        assert_eq!(registrable("a.b.northwind.example"), "northwind.example");
        assert_eq!(registrable("shop.example.co.uk"), "example.co.uk");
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
    fn out_of_scope_wins_and_unlisted_client_hosts_stop() {
        let s = scope();
        let v = |x: &str| s.verdict(&names_in(x)[0]);
        assert_eq!(v("https://app.northwind.example/admin"), Verdict::In("https://app.northwind.example".into()));
        assert_eq!(v("payments.northwind.example"), Verdict::Out("payments.northwind.example".into()));
        assert_eq!(v("http://10.20.0.99/"), Verdict::Out("10.20.0.99".into()));
        assert_eq!(v("10.20.0.5"), Verdict::In("10.20.0.0/24".into()));
        // A range that reaches past the in-scope one, or overlaps an out-of-scope address.
        assert_eq!(v("10.20.0.0/16"), Verdict::Out("10.20.0.99".into()));
        assert_eq!(v("10.30.0.1"), Verdict::Unlisted);
        assert_eq!(v("www.northwind.example"), Verdict::Unlisted);
        assert_eq!(v("db.lab.contoso.example"), Verdict::In("*.lab.contoso.example".into()));
        // Not targets: public sites, other repositories on the same host, loopback, file names.
        assert_eq!(v("https://nvd.nist.gov/vuln/detail/CVE-2020-11023"), Verdict::Other);
        assert_eq!(v("https://github.com/someone/else"), Verdict::Other);
        assert_eq!(
            v("https://github.com/northwind/billing.git"),
            Verdict::In("https://github.com/northwind/billing".into())
        );
        assert_eq!(v("http://127.0.0.1:3000"), Verdict::Other);
        assert_eq!(v("notes.md"), Verdict::Other);
    }

    #[test]
    fn stop_names_the_reason() {
        let s = scope();
        assert_eq!(
            s.stop(&["curl https://payments.northwind.example/login"]).unwrap(),
            (true, "payments.northwind.example is out of scope for this engagement".to_string())
        );
        assert!(s
            .stop(&["ping 10.20.0.100", "open https://payments.northwind.example"])
            .unwrap()
            .1
            .contains("payments"));
        assert_eq!(
            s.stop(&["ping 172.16.0.1"]).unwrap(),
            (false, "172.16.0.1 isn't one of this engagement's in-scope targets yet".to_string())
        );
        assert_eq!(
            s.stop(&["curl https://app.northwind.example", "git clone https://github.com/northwind/billing"]),
            None
        );
        assert_eq!(s.stop(&["cargo test && cat README.md"]), None);
    }

    #[test]
    fn checks_repository_names() {
        let s =
            Scope::new(&Engagement { targets: vec![t("northwind/billing", "repository", true)], ..Default::default() });
        assert_eq!(
            s.check("northwind/billing"),
            vec![("northwind/billing".to_string(), Verdict::In("northwind/billing".into()))]
        );
        assert_eq!(s.check("northwind/payments")[0].1, Verdict::Unlisted);
    }

    #[test]
    fn an_empty_engagement_stops_addresses_only() {
        let s = Scope::new(&Engagement::default());
        assert_eq!(s.stop(&["curl https://example.com"]), None);
        assert!(s.stop(&["ping 10.0.0.1"]).is_some());
        assert_eq!(s.stop(&["curl http://localhost:8080"]), None);
    }
}
