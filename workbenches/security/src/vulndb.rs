//! The vulnerability database: known vulnerabilities and the public exploits that exist for them, searchable by
//! product and version or by CVE, the way ExploitDB's or Metasploit's index works. It is shared by every security
//! project and lives in Leeway's home folder:
//!
//! ```text
//! security/vulndb/
//!   nvd/2024.jsonl      NVD's CVEs, one compact entry a line, by the year in the CVE id
//!   index.json          product (vendor:product) -> CVE ids, built from the NVD files
//!   kev.json            CISA's Known Exploited Vulnerabilities list
//!   exploitdb.json      ExploitDB's public index: exploit ids, titles and the CVEs they name
//!   github/             GitHub's reviewed advisories, with the packages they affect (see [`github`])
//!   mine/<id>.json      entries the person or the agent added, and their changes to NVD entries
//!   status.json         when each source was last read, and how many entries it gave
//! ```
//!
//! It keeps catalogue entries and pointers (CVE, ExploitDB id, Metasploit module name, advisory links), never
//! exploit code or payloads, and it runs nothing. Filling it reads public reference feeds; it never touches a
//! target.

use leeway_core::util::now;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

pub mod github;

/// Who an app change is by.
pub const YOU: &str = "you";
/// The severities, worst first.
pub const SEVERITIES: [&str; 5] = ["critical", "high", "medium", "low", "none"];
/// The sources the database reads.
pub const SOURCES: [&str; 4] = ["nvd", "kev", "exploitdb", "github"];
const MAX_SUMMARY: usize = 1000;
const MAX_NOTES: usize = 4000;
const MAX_REFS: usize = 8;
const MAX_RANGES: usize = 30;
const MAX_KEYS: usize = 40;
/// How old the NVD copy can be before an update reads every year again rather than only the last days' changes
/// (NVD's file of changes covers the last eight days).
const FULL_AFTER_DAYS: f64 = 7.0;
const FIRST_YEAR: i32 = 2002;

/// The database's folder.
pub fn dir(home: &Path) -> PathBuf {
    home.join("security").join("vulndb")
}

/// One version range of one product an entry affects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Affected {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vendor: String,
    pub product: String,
    /// One version, `*` for every version, or empty when the range below says it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub start: String,
    #[serde(skip_serializing_if = "is_false")]
    pub start_excl: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub end: String,
    /// The end is the first version that isn't affected: the fixed version.
    #[serde(skip_serializing_if = "is_false")]
    pub end_excl: bool,
    /// The person's words for the versions, when they gave them that way rather than as a range.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The fixed version, when it isn't the end of the range.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fixed: String,
    /// The package registry, for a package's range from GitHub's advisories ("npm", "pip", "maven"…); the vendor is
    /// then the package's namespace, if it has one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ecosystem: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Affected {
    /// "1.2 to before 3.5.0", for people.
    pub fn versions(&self) -> String {
        if !self.text.is_empty() {
            return self.text.clone();
        }
        if !self.version.is_empty() && self.version != "*" && self.version != "-" {
            return self.version.clone();
        }
        let s = &self.start;
        let e = &self.end;
        match (s.is_empty(), e.is_empty()) {
            (true, true) => "all versions".into(),
            (false, true) if self.start_excl => format!("after {s}"),
            (false, true) => format!("{s} and later"),
            (true, false) if self.end_excl => format!("before {e}"),
            (true, false) => format!("up to {e}"),
            (false, false) => {
                let from = if self.start_excl { format!("after {s}") } else { s.clone() };
                if self.end_excl {
                    format!("{from} to before {e}")
                } else {
                    format!("{from} to {e}")
                }
            }
        }
    }

    /// The first version that isn't affected, when the range says it.
    pub fn fixed_in(&self) -> String {
        if !self.fixed.is_empty() {
            self.fixed.clone()
        } else if self.end_excl {
            self.end.clone()
        } else {
            String::new()
        }
    }

    /// "jquery", or "apache http_server" with the vendor when it differs; a package as "lodash (npm)".
    pub fn name(&self) -> String {
        if !self.ecosystem.is_empty() {
            return format!("{} ({})", github::package_name(self), github::ecosystem_label(&self.ecosystem));
        }
        if self.vendor.is_empty() || self.vendor == self.product {
            self.product.clone()
        } else {
            format!("{} {}", self.vendor, self.product)
        }
    }

    fn key(&self) -> String {
        format!("{}:{}", self.vendor, self.product).to_lowercase()
    }

    /// Whether `v` is in this range. A range given only as words covers every version (it can't be checked).
    pub fn covers(&self, v: &str) -> bool {
        let v = v.trim();
        if v.is_empty() || !self.text.is_empty() {
            return true;
        }
        if !self.version.is_empty() && self.version != "*" && self.version != "-" {
            return compare(v, &self.version) == Ordering::Equal;
        }
        if !self.start.is_empty() {
            let c = compare(v, &self.start);
            if c == Ordering::Less || (self.start_excl && c == Ordering::Equal) {
                return false;
            }
        }
        if !self.end.is_empty() {
            let c = compare(v, &self.end);
            if c == Ordering::Greater || (self.end_excl && c == Ordering::Equal) {
                return false;
            }
        }
        true
    }
}

/// An advisory or other public page about an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub url: String,
    /// What the page is: "Vendor advisory", "Patch", "Exploit" and so on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

/// A pointer to a public exploit: where it lives, never the exploit itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exploit {
    /// "exploitdb", "metasploit" or another source's name.
    pub source: String,
    /// ExploitDB's number, or Metasploit's module name such as `exploit/multi/http/struts2_content_type_ognl`.
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "is_false")]
    pub verified: bool,
}

impl Exploit {
    /// The public page about it.
    pub fn url(&self) -> String {
        match self.source.as_str() {
            "exploitdb" => format!("https://www.exploit-db.com/exploits/{}", self.id),
            "metasploit" if self.id.contains('/') => {
                format!("https://www.rapid7.com/db/modules/{}/", self.id.trim_matches('/'))
            }
            _ => String::new(),
        }
    }

    /// "EDB-49766" or the module name.
    pub fn label(&self) -> String {
        match self.source.as_str() {
            "exploitdb" => format!("EDB-{}", self.id),
            _ => self.id.clone(),
        }
    }
}

/// CISA's word that a vulnerability is being exploited.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kev {
    pub cve: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vendor: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub product: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// When CISA added it, as CISA writes it (2024-01-31).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub added: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub due: String,
    #[serde(skip_serializing_if = "is_false")]
    pub ransomware: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
}

/// One entry: a vulnerability, what it affects, and pointers to what's public about it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vuln {
    /// CVE-2020-11023, EDB-49766 for an exploit with no CVE, or V-0001 for an entry with neither.
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// One of [`SEVERITIES`], or empty when nobody has scored it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub severity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cvss: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vector: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub published: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub modified: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub affected: Vec<Affected>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<Link>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exploits: Vec<Exploit>,
    /// GitHub's advisories about it (GHSA ids); their pages are among the references.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ghsa: Vec<String>,
    /// Filled in from CISA's list when the entry is read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known_exploited: Option<Kev>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// When someone last checked the entry by hand (seconds since 1970), 0 never.
    #[serde(skip_serializing_if = "is_zero")]
    pub checked: f64,
    /// Where it came from: "nvd", "exploitdb", "kev", "github", or who added it ("you" or a chat).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// Who last changed it by hand, when someone did.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<String>,
}

fn is_zero(f: &f64) -> bool {
    *f == 0.0
}

impl Vuln {
    /// The NVD page for a CVE.
    pub fn nvd_url(&self) -> String {
        if is_cve(&self.id) {
            format!("https://nvd.nist.gov/vuln/detail/{}", self.id)
        } else {
            String::new()
        }
    }

    /// The fixed versions the ranges name.
    pub fn fixed(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for a in &self.affected {
            let f = a.fixed_in();
            if !f.is_empty() && !out.contains(&f) {
                out.push(f);
            }
        }
        out
    }

    /// A one-line name: the title, CISA's name, or the summary's first sentence.
    pub fn headline(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        if let Some(k) = &self.known_exploited {
            if !k.name.is_empty() {
                return k.name.clone();
            }
        }
        let s = self.summary.trim();
        let first = s.split(". ").next().unwrap_or(s);
        clip(first, 140)
    }

    /// The products it affects, "jquery 1.2 to before 3.5.0; …", at most `n` of them.
    pub fn affects(&self, n: usize) -> String {
        let mut parts: Vec<String> =
            self.affected.iter().take(n).map(|a| format!("{} {}", a.name(), a.versions())).collect();
        if self.affected.len() > n {
            parts.push(format!("and {} more", self.affected.len() - n));
        }
        parts.join("; ")
    }

    fn rank(&self) -> (u8, u8, i64, i64) {
        let sev = SEVERITIES.iter().position(|s| *s == self.severity).map(|i| 9 - i as u8).unwrap_or(0);
        (
            u8::from(self.known_exploited.is_some()),
            sev,
            (self.cvss.unwrap_or(0.0) * 10.0) as i64,
            year_of(&self.id) as i64,
        )
    }

    /// One line, for the agent.
    pub fn line(&self) -> String {
        let mut bits = vec![self.id.clone()];
        let sev = match (self.severity.as_str(), self.cvss) {
            ("", None) => "severity unknown".to_string(),
            (s, Some(c)) => format!("{} {c:.1}", cap(s)),
            (s, None) => cap(s),
        };
        bits.push(sev);
        if self.known_exploited.is_some() {
            bits.push("known exploited".into());
        }
        if !self.exploits.is_empty() {
            bits.push(format!(
                "public exploit ({})",
                self.exploits.iter().take(3).map(Exploit::label).collect::<Vec<_>>().join(", ")
            ));
        }
        if !self.affected.is_empty() {
            bits.push(self.affects(2));
        }
        let fixed = self.fixed();
        if !fixed.is_empty() {
            bits.push(format!("fixed in {}", fixed.join(", ")));
        }
        let h = self.headline();
        if !h.is_empty() {
            bits.push(h);
        }
        bits.join(" · ")
    }

    /// The whole entry, for the agent.
    pub fn text(&self) -> String {
        let mut out = format!("{}: {}\n", self.id, self.headline());
        let mut fact = |k: &str, v: String| {
            if !v.is_empty() {
                out.push_str(&format!("{k}: {v}\n"));
            }
        };
        fact(
            "Severity",
            match (self.severity.as_str(), self.cvss) {
                ("", None) => "unknown".into(),
                (s, Some(c)) => format!(
                    "{} (CVSS {c:.1}{})",
                    cap(s),
                    if self.vector.is_empty() { String::new() } else { format!(", {}", self.vector) }
                ),
                (s, None) => cap(s),
            },
        );
        for a in &self.affected {
            fact("Affects", format!("{} {}", a.name(), a.versions()));
        }
        fact("Fixed in", self.fixed().join(", "));
        fact("Published", self.published.clone());
        fact("GitHub advisories", self.ghsa.join(", "));
        match &self.known_exploited {
            Some(k) => fact(
                "Known exploited",
                format!(
                    "yes, on CISA's list since {}{}",
                    if k.added.is_empty() { "an unknown date" } else { &k.added },
                    if k.ransomware { ", used in ransomware campaigns" } else { "" }
                ),
            ),
            None => fact("Known exploited", "not on CISA's list".into()),
        }
        if self.exploits.is_empty() {
            fact("Public exploits", "none known".into());
        }
        for e in &self.exploits {
            let url = e.url();
            fact(
                "Public exploit",
                format!(
                    "{}{}{}",
                    e.label(),
                    if e.title.is_empty() { String::new() } else { format!(" {}", e.title) },
                    if url.is_empty() { String::new() } else { format!(" <{url}>") }
                ),
            );
        }
        fact("NVD", self.nvd_url());
        for r in &self.references {
            fact(if r.kind.is_empty() { "Reference" } else { &r.kind }, r.url.clone());
        }
        fact("Summary", self.summary.clone());
        fact("Notes", self.notes.clone());
        if self.checked > 0.0 {
            fact("Last checked", date(self.checked));
        }
        if !self.by.is_empty() {
            fact("Changed by", self.by.clone());
        }
        out
    }
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>().trim_end())
    }
}

/// A date for people, from seconds since 1970.
pub fn date(t: f64) -> String {
    jiff::Timestamp::from_second(t as i64).map(|ts| ts.strftime("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// Whether `s` is a CVE id.
pub fn is_cve(s: &str) -> bool {
    let mut p = s.split('-');
    matches!((p.next(), p.next(), p.next(), p.next()), (Some("CVE"), Some(y), Some(n), None) if y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()) && n.len() >= 4 && n.bytes().all(|b| b.is_ascii_digit()))
}

fn year_of(id: &str) -> i32 {
    id.split('-').nth(1).and_then(|y| y.parse().ok()).unwrap_or(0)
}

/// The NVD file a CVE is kept in.
fn shard_of(id: &str) -> i32 {
    year_of(id).max(FIRST_YEAR)
}

// ---------------------------------------------------------------------------------------------------------------
// Versions

#[derive(Debug, PartialEq, Eq)]
enum Part {
    Num(u64),
    Word(String),
}

fn parts(v: &str) -> Vec<Part> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut digits = false;
    let flush = |cur: &mut String, digits: bool, out: &mut Vec<Part>| {
        if !cur.is_empty() {
            out.push(if digits { Part::Num(cur.parse().unwrap_or(u64::MAX)) } else { Part::Word(cur.to_lowercase()) });
            cur.clear();
        }
    };
    for c in v.trim().trim_start_matches(['v', 'V']).chars() {
        if c.is_ascii_alphanumeric() {
            let d = c.is_ascii_digit();
            if !cur.is_empty() && d != digits {
                flush(&mut cur, digits, &mut out);
            }
            digits = d;
            cur.push(c);
        } else {
            flush(&mut cur, digits, &mut out);
        }
    }
    flush(&mut cur, digits, &mut out);
    out
}

/// Words that come after a release ("8.2p1" is after 8.2); other words come before it ("3.0rc1" is before 3.0).
fn after_release(w: &str) -> bool {
    matches!(
        w,
        "p" | "pl" | "patch" | "post" | "sp" | "update" | "u" | "r" | "build" | "hotfix" | "final" | "ga" | "release"
    )
}

/// Compares two versions the way people read them: 1.10 is after 1.9, 3.0rc1 is before 3.0, 8.2p1 is after 8.2.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (parts(a), parts(b));
    let n = a.len().max(b.len());
    for i in 0..n {
        let c = match (a.get(i), b.get(i)) {
            (Some(Part::Num(x)), Some(Part::Num(y))) => x.cmp(y),
            (Some(Part::Word(x)), Some(Part::Word(y))) => x.cmp(y),
            (Some(Part::Num(_)), Some(Part::Word(y))) => {
                if after_release(y) {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            (Some(Part::Word(x)), Some(Part::Num(_))) => {
                if after_release(x) {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
            (Some(Part::Num(x)), None) => {
                if *x == 0 && a[i..].iter().all(|p| *p == Part::Num(0)) {
                    Ordering::Equal
                } else {
                    Ordering::Greater
                }
            }
            (None, Some(Part::Num(y))) => {
                if *y == 0 && b[i..].iter().all(|p| *p == Part::Num(0)) {
                    Ordering::Equal
                } else {
                    Ordering::Less
                }
            }
            (Some(Part::Word(x)), None) => {
                if after_release(x) {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
            (None, Some(Part::Word(y))) => {
                if after_release(y) {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            (None, None) => Ordering::Equal,
        };
        if c != Ordering::Equal {
            return c;
        }
    }
    Ordering::Equal
}

// ---------------------------------------------------------------------------------------------------------------
// Reading NVD's feeds

#[derive(Deserialize, Default)]
#[serde(default)]
struct NvdFeed {
    vulnerabilities: Vec<NvdItem>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct NvdItem {
    cve: NvdCve,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NvdCve {
    id: String,
    published: String,
    last_modified: String,
    vuln_status: String,
    descriptions: Vec<NvdText>,
    metrics: NvdMetrics,
    configurations: Vec<NvdConfig>,
    references: Vec<NvdRef>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct NvdText {
    lang: String,
    value: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NvdMetrics {
    cvss_metric_v40: Vec<NvdMetric>,
    cvss_metric_v31: Vec<NvdMetric>,
    cvss_metric_v30: Vec<NvdMetric>,
    cvss_metric_v2: Vec<NvdMetric>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NvdMetric {
    #[serde(rename = "type")]
    kind: String,
    cvss_data: NvdCvss,
    base_severity: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NvdCvss {
    base_score: f64,
    base_severity: String,
    vector_string: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct NvdConfig {
    nodes: Vec<NvdNode>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NvdNode {
    cpe_match: Vec<NvdMatch>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NvdMatch {
    vulnerable: bool,
    criteria: String,
    version_start_including: String,
    version_start_excluding: String,
    version_end_including: String,
    version_end_excluding: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct NvdRef {
    url: String,
    tags: Vec<String>,
}

/// The reference kinds kept, most useful first.
const REF_KINDS: [(&str, &str); 6] = [
    ("Vendor Advisory", "Vendor advisory"),
    ("Patch", "Patch"),
    ("Mitigation", "Mitigation"),
    ("Release Notes", "Release notes"),
    ("Third Party Advisory", "Advisory"),
    ("Exploit", "Exploit"),
];

impl NvdCve {
    fn into_vuln(self) -> Option<Vuln> {
        if !is_cve(&self.id) || self.vuln_status.eq_ignore_ascii_case("rejected") {
            return None;
        }
        let summary = self
            .descriptions
            .iter()
            .find(|d| d.lang == "en")
            .or(self.descriptions.first())
            .map(|d| clip(d.value.trim(), MAX_SUMMARY))
            .unwrap_or_default();
        let m = &self.metrics;
        let pick = |list: &Vec<NvdMetric>| {
            list.iter().find(|x| x.kind == "Primary").or(list.first()).map(|x| {
                (
                    x.cvss_data.base_score,
                    if x.cvss_data.base_severity.is_empty() {
                        x.base_severity.clone()
                    } else {
                        x.cvss_data.base_severity.clone()
                    },
                    x.cvss_data.vector_string.clone(),
                )
            })
        };
        let metric = pick(&m.cvss_metric_v31)
            .or_else(|| pick(&m.cvss_metric_v40))
            .or_else(|| pick(&m.cvss_metric_v30))
            .or_else(|| pick(&m.cvss_metric_v2));
        let (cvss, severity, vector) = match metric {
            Some((score, sev, vec)) => (Some(score), sev.to_lowercase(), vec),
            None => (None, String::new(), String::new()),
        };
        let mut affected: Vec<Affected> = vec![];
        for c in &self.configurations {
            for n in &c.nodes {
                for x in n.cpe_match.iter().filter(|x| x.vulnerable) {
                    if let Some(a) = from_cpe(x) {
                        if !affected.contains(&a) {
                            affected.push(a);
                        }
                    }
                }
            }
        }
        let mut references: Vec<Link> = vec![];
        for (tag, kind) in REF_KINDS {
            for r in self.references.iter().filter(|r| r.tags.iter().any(|t| t == tag)) {
                if references.len() < MAX_REFS && !references.iter().any(|l| l.url == r.url) {
                    references.push(Link { url: r.url.clone(), kind: kind.to_string() });
                }
            }
        }
        Some(Vuln {
            id: self.id,
            summary,
            severity,
            cvss,
            vector,
            published: self.published.get(..10).unwrap_or(&self.published).to_string(),
            modified: self.last_modified.get(..10).unwrap_or(&self.last_modified).to_string(),
            affected: squeeze(affected),
            references,
            source: "nvd".into(),
            ..Default::default()
        })
    }
}

/// A CPE match (`cpe:2.3:a:vendor:product:version:update:…`) as a range.
fn from_cpe(m: &NvdMatch) -> Option<Affected> {
    let f: Vec<&str> = m.criteria.split(':').collect();
    if f.len() < 6 || f[0] != "cpe" {
        return None;
    }
    let unescape = |s: &str| s.replace('\\', "");
    let mut version = unescape(f[5]);
    let update = f.get(6).map(|u| unescape(u)).unwrap_or_default();
    if version != "*" && version != "-" && !update.is_empty() && update != "*" && update != "-" {
        let glue = if update.starts_with(|c: char| c.is_ascii_alphabetic()) { "" } else { "-" };
        version = format!("{version}{glue}{update}");
    }
    let ranged =
        [&m.version_start_including, &m.version_start_excluding, &m.version_end_including, &m.version_end_excluding]
            .iter()
            .any(|s| !s.is_empty());
    Some(Affected {
        vendor: unescape(f[3]),
        product: unescape(f[4]),
        version: if ranged && version == "*" { String::new() } else { version },
        start: if m.version_start_including.is_empty() {
            m.version_start_excluding.clone()
        } else {
            m.version_start_including.clone()
        },
        start_excl: m.version_start_including.is_empty() && !m.version_start_excluding.is_empty(),
        end: if m.version_end_including.is_empty() {
            m.version_end_excluding.clone()
        } else {
            m.version_end_including.clone()
        },
        end_excl: m.version_end_including.is_empty() && !m.version_end_excluding.is_empty(),
        ..Default::default()
    })
}

/// Keeps at most [`MAX_RANGES`] ranges a product: a product listed version by version beyond that becomes one range
/// from its first listed version to its last.
fn squeeze(list: Vec<Affected>) -> Vec<Affected> {
    let mut by: Vec<(String, Vec<Affected>)> = vec![];
    for a in list {
        match by.iter_mut().find(|(k, _)| *k == a.key()) {
            Some((_, v)) => v.push(a),
            None => by.push((a.key(), vec![a])),
        }
    }
    let mut out = vec![];
    for (_, v) in by {
        if v.len() <= MAX_RANGES {
            out.extend(v);
            continue;
        }
        let (ranges, singles): (Vec<Affected>, Vec<Affected>) =
            v.into_iter().partition(|a| a.version.is_empty() || a.version == "*");
        let mut singles = singles;
        singles.sort_by(|a, b| compare(&a.version, &b.version));
        if let (Some(first), Some(last)) = (singles.first().cloned(), singles.last().cloned()) {
            out.push(Affected {
                vendor: first.vendor,
                product: first.product,
                start: first.version,
                end: last.version,
                ..Default::default()
            });
        }
        out.extend(ranges.into_iter().take(MAX_RANGES));
    }
    out
}

/// The entries in one of NVD's JSON feeds.
fn read_nvd(r: impl Read) -> Result<Vec<Vuln>, String> {
    let feed: NvdFeed = serde_json::from_reader(BufReader::new(r))
        .map_err(|e| format!("NVD's feed isn't the JSON it should be: {e}"))?;
    Ok(feed.vulnerabilities.into_iter().filter_map(|i| i.cve.into_vuln()).collect())
}

// ---------------------------------------------------------------------------------------------------------------
// CISA's list and ExploitDB's index

#[derive(Deserialize, Default)]
#[serde(default)]
struct KevFeed {
    vulnerabilities: Vec<KevItem>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct KevItem {
    #[serde(rename = "cveID")]
    cve_id: String,
    vendor_project: String,
    product: String,
    vulnerability_name: String,
    date_added: String,
    due_date: String,
    short_description: String,
    known_ransomware_campaign_use: String,
}

fn read_kev(r: impl Read) -> Result<Vec<Kev>, String> {
    let feed: KevFeed = serde_json::from_reader(BufReader::new(r))
        .map_err(|e| format!("CISA's list isn't the JSON it should be: {e}"))?;
    Ok(feed
        .vulnerabilities
        .into_iter()
        .filter(|k| is_cve(&k.cve_id))
        .map(|k| Kev {
            cve: k.cve_id,
            vendor: k.vendor_project,
            product: k.product,
            name: k.vulnerability_name,
            added: k.date_added,
            due: k.due_date,
            ransomware: k.known_ransomware_campaign_use.eq_ignore_ascii_case("known"),
            summary: clip(&k.short_description, MAX_SUMMARY),
        })
        .collect())
}

/// One row of ExploitDB's index. Only the pointer: its number, title and the CVEs it names, never the exploit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edb {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub platform: String,
    #[serde(skip_serializing_if = "is_false")]
    pub verified: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cves: Vec<String>,
}

impl Edb {
    fn exploit(&self) -> Exploit {
        Exploit { source: "exploitdb".into(), id: self.id.clone(), title: self.title.clone(), verified: self.verified }
    }
}

/// The fields of one CSV record, or None at the end.
fn csv_record(r: &mut impl BufRead) -> Result<Option<Vec<String>>, String> {
    let mut fields = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    let mut line = String::new();
    let mut started = false;
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(|e| format!("ExploitDB's index broke off: {e}"))? == 0 {
            if !started {
                return Ok(None);
            }
            fields.push(std::mem::take(&mut cur));
            return Ok(Some(fields));
        }
        started = true;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if quoted {
                if c == '"' {
                    if chars.peek() == Some(&'"') {
                        cur.push('"');
                        chars.next();
                    } else {
                        quoted = false;
                    }
                } else {
                    cur.push(c);
                }
            } else {
                match c {
                    '"' => quoted = true,
                    ',' => fields.push(std::mem::take(&mut cur)),
                    '\r' | '\n' => {}
                    c => cur.push(c),
                }
            }
        }
        if !quoted {
            fields.push(std::mem::take(&mut cur));
            return Ok(Some(fields));
        }
    }
}

fn read_exploitdb(r: impl Read) -> Result<Vec<Edb>, String> {
    let mut r = BufReader::new(r);
    let head = csv_record(&mut r)?.ok_or("ExploitDB's index is empty")?;
    let col = |name: &str| head.iter().position(|h| h.trim() == name);
    let (Some(id), Some(title)) = (col("id"), col("description")) else {
        return Err("ExploitDB's index has no id or description column".into());
    };
    let (date, kind, platform, verified, codes) =
        (col("date_published"), col("type"), col("platform"), col("verified"), col("codes"));
    let mut out = vec![];
    while let Some(row) = csv_record(&mut r)? {
        let get = |i: Option<usize>| i.and_then(|i| row.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
        let id = get(Some(id));
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let cves = get(codes).split(';').map(str::trim).filter(|c| is_cve(c)).map(str::to_string).collect();
        out.push(Edb {
            id,
            title: clip(&get(Some(title)), 300),
            date: get(date),
            kind: get(kind),
            platform: get(platform),
            verified: get(verified) == "1",
            cves,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// The files

/// When each source was last read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceStatus {
    pub name: String,
    /// When it was last read without an error (seconds since 1970), 0 never.
    pub updated: f64,
    pub count: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// Read only in part: the next update carries on.
    #[serde(skip_serializing_if = "is_false")]
    pub partial: bool,
}

/// The database's state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub sources: Vec<SourceStatus>,
    /// An update is running.
    pub running: bool,
    /// What the running update is reading.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub step: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub started: f64,
    /// When the last update finished, whatever came of it.
    #[serde(skip_serializing_if = "is_zero")]
    pub tried: f64,
}

impl Status {
    pub fn source(&self, name: &str) -> SourceStatus {
        self.sources
            .iter()
            .find(|s| s.name == name)
            .cloned()
            .unwrap_or(SourceStatus { name: name.into(), ..Default::default() })
    }

    fn set(&mut self, s: SourceStatus) {
        match self.sources.iter_mut().find(|x| x.name == s.name) {
            Some(x) => *x = s,
            None => self.sources.push(s),
        }
    }

    /// Whether any source has been read.
    pub fn filled(&self) -> bool {
        self.sources.iter().any(|s| s.updated > 0.0)
    }
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(p: &Path) -> T {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_file(p: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("can't make {}: {e}", d.display()))?;
    }
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("can't write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, p).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("can't write {}: {e}", p.display())
    })
}

fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<(), String> {
    write_file(p, &serde_json::to_vec(v).map_err(|e| e.to_string())?)
}

/// The database's state. An update that stopped without saying so (Leeway quit) shows as not running after two hours.
pub fn status(home: &Path) -> Status {
    let mut s: Status = read_json(&dir(home).join("status.json"));
    if s.running && now() - s.started > 7200.0 {
        s.running = false;
        s.step.clear();
    }
    for name in SOURCES {
        if !s.sources.iter().any(|x| x.name == name) {
            s.sources.push(SourceStatus { name: name.into(), ..Default::default() });
        }
    }
    s.sources.sort_by_key(|x| SOURCES.iter().position(|n| *n == x.name).unwrap_or(9));
    s
}

fn save_status(home: &Path, s: &Status) {
    let _ = write_json(&dir(home).join("status.json"), s);
}

fn shard_path(home: &Path, year: i32) -> PathBuf {
    dir(home).join("nvd").join(format!("{year}.jsonl"))
}

fn shards(home: &Path) -> Vec<i32> {
    let mut out: Vec<i32> = std::fs::read_dir(dir(home).join("nvd"))
        .map(|d| d.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".jsonl")?.parse().ok()).collect())
        .unwrap_or_default();
    out.sort();
    out
}

/// The id at the start of a shard line (`{"id":"CVE-…"`), without reading the rest.
fn line_id(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("{\"id\":\"")?;
    Some(&rest[..rest.find('"')?])
}

/// The entries of one NVD file whose id `want` accepts.
fn read_shard(home: &Path, year: i32, want: &dyn Fn(&str) -> bool) -> Vec<Vuln> {
    let Ok(f) = std::fs::File::open(shard_path(home, year)) else {
        return vec![];
    };
    BufReader::new(f)
        .lines()
        .map_while(Result::ok)
        .filter(|l| line_id(l).is_some_and(want))
        .filter_map(|l| serde_json::from_str(&l).ok())
        .collect()
}

fn write_shard(home: &Path, year: i32, list: &mut [Vuln]) -> Result<(), String> {
    list.sort_by_key(|v| (year_of(&v.id), v.id.rsplit('-').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0)));
    let mut bytes = vec![];
    for v in list.iter() {
        serde_json::to_writer(&mut bytes, v).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
    }
    write_file(&shard_path(home, year), &bytes)
}

/// Product (`vendor:product`, lower case) to the entry ids that affect it: NVD's CVEs, and GitHub's packages (the
/// namespace as the vendor) to their CVEs or GHSA ids.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    pub products: BTreeMap<String, Vec<String>>,
    /// How many CVEs NVD's copy holds.
    pub nvd: usize,
}

fn build_index(home: &Path) -> Result<Index, String> {
    let mut ix = Index::default();
    let add = |ix: &mut Index, v: &Vuln| {
        let mut seen = HashSet::new();
        for a in &v.affected {
            let mut k = a.key();
            // A package with no namespace joins NVD's product of the same name ("jquery" and "jquery:jquery").
            if a.vendor.is_empty() {
                let same = format!("{0}:{0}", a.product.to_lowercase());
                if ix.products.contains_key(&same) {
                    k = same;
                }
            }
            if seen.insert(k.clone()) {
                ix.products.entry(k).or_default().push(v.id.clone());
            }
        }
    };
    for y in shards(home) {
        for v in read_shard(home, y, &|_| true) {
            ix.nvd += usize::from(!v.affected.is_empty());
            add(&mut ix, &v);
        }
    }
    for v in github::all(home) {
        add(&mut ix, &v);
    }
    for ids in ix.products.values_mut() {
        ids.sort();
        ids.dedup();
    }
    write_json(&dir(home).join("index.json"), &ix)?;
    Ok(ix)
}

type Cached<T> = Mutex<HashMap<PathBuf, (SystemTime, Arc<T>)>>;

/// Reads a file once and keeps it until it changes on disk.
fn cached<T: for<'de> Deserialize<'de> + Default + Send + Sync + 'static>(
    cache: &'static Cached<T>,
    p: PathBuf,
) -> Arc<T> {
    let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(m), Some((t, v))) = (modified, c.get(&p)) {
        if *t == m {
            return v.clone();
        }
    }
    let v: Arc<T> = Arc::new(read_json(&p));
    if let Some(m) = modified {
        c.insert(p, (m, v.clone()));
    }
    v
}

static INDEX: std::sync::LazyLock<Cached<Index>> = std::sync::LazyLock::new(Default::default);
static KEV: std::sync::LazyLock<Cached<Vec<Kev>>> = std::sync::LazyLock::new(Default::default);
static EDB: std::sync::LazyLock<Cached<Vec<Edb>>> = std::sync::LazyLock::new(Default::default);

fn index(home: &Path) -> Arc<Index> {
    cached(&INDEX, dir(home).join("index.json"))
}
fn kev(home: &Path) -> Arc<Vec<Kev>> {
    cached(&KEV, dir(home).join("kev.json"))
}
fn edb(home: &Path) -> Arc<Vec<Edb>> {
    cached(&EDB, dir(home).join("exploitdb.json"))
}

fn mine_dir(home: &Path) -> PathBuf {
    dir(home).join("mine")
}

fn valid_id(id: &str) -> Result<(), String> {
    if !id.is_empty()
        && id.len() <= 40
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && !id.starts_with('.')
    {
        Ok(())
    } else {
        Err(format!("{id:?} is not an entry id"))
    }
}

/// The entries and changes the person and the agent made.
fn mine(home: &Path) -> Vec<Vuln> {
    let mut out: Vec<Vuln> = std::fs::read_dir(mine_dir(home))
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a: &Vuln, b| a.id.cmp(&b.id));
    out
}

/// Whether an entry is the person's or a chat's own, rather than a feed's (or a change to one).
fn own(v: &Vuln) -> bool {
    !matches!(v.source.as_str(), "" | "nvd" | "kev" | "exploitdb" | github::NAME)
}

fn mine_one(home: &Path, id: &str) -> Option<Vuln> {
    valid_id(id).ok()?;
    serde_json::from_slice(&std::fs::read(mine_dir(home).join(format!("{id}.json"))).ok()?).ok()
}

/// Lays a hand-made change over a feed's entry: what the change says wins, lists add up.
fn overlay(base: &mut Vuln, m: &Vuln) {
    let take = |b: &mut String, v: &String| {
        if !v.is_empty() {
            *b = v.clone();
        }
    };
    take(&mut base.title, &m.title);
    take(&mut base.summary, &m.summary);
    take(&mut base.severity, &m.severity);
    take(&mut base.vector, &m.vector);
    take(&mut base.notes, &m.notes);
    take(&mut base.by, &m.by);
    if m.cvss.is_some() {
        base.cvss = m.cvss;
    }
    if !m.affected.is_empty() {
        base.affected = m.affected.clone();
    }
    for l in &m.references {
        if !base.references.iter().any(|x| x.url == l.url) {
            base.references.push(l.clone());
        }
    }
    for e in &m.exploits {
        if !base.exploits.iter().any(|x| x.source == e.source && x.id == e.id) {
            base.exploits.push(e.clone());
        }
    }
    for c in &m.chats {
        if !base.chats.contains(c) {
            base.chats.push(c.clone());
        }
    }
    if m.checked > 0.0 {
        base.checked = m.checked;
    }
}

/// The GitHub advisories kept under an entry's CVE, or its GHSA id, unless the entry came from GitHub itself.
fn github_key(home: &Path, v: &Vuln) -> Option<String> {
    if v.source == github::NAME {
        None
    } else if is_cve(&v.id) {
        Some(v.id.clone())
    } else if github::is_ghsa(&v.id) {
        github::alias(home, &v.id)
    } else {
        None
    }
}

/// Adds what GitHub's advisories, CISA's list, ExploitDB's index and the hand-made changes say about each entry.
fn complete(home: &Path, list: &mut [Vuln]) {
    let keys: Vec<String> = list.iter().filter_map(|v| github_key(home, v)).collect();
    let gh = if keys.is_empty() { HashMap::new() } else { github::records(home, &keys) };
    let kev = kev(home);
    let edb = edb(home);
    let kev_by: HashMap<&str, &Kev> = kev.iter().map(|k| (k.cve.as_str(), k)).collect();
    let mut edb_by: HashMap<&str, Vec<&Edb>> = HashMap::new();
    if list.iter().any(|v| is_cve(&v.id)) {
        for e in edb.iter() {
            for c in &e.cves {
                edb_by.entry(c.as_str()).or_default().push(e);
            }
        }
    }
    let mine = if list.len() == 1 { mine_one(home, &list[0].id).into_iter().collect() } else { mine(home) };
    let changes: HashMap<&str, &Vuln> = mine.iter().filter(|m| !own(m)).map(|m| (m.id.as_str(), m)).collect();
    for v in list.iter_mut() {
        if let Some(recs) = github_key(home, v).and_then(|k| gh.get(&k)) {
            for r in recs {
                github::merge(v, r);
            }
        }
        if let Some(k) = kev_by.get(v.id.as_str()) {
            v.known_exploited = Some((*k).clone());
        }
        for e in edb_by.get(v.id.as_str()).map(Vec::as_slice).unwrap_or(&[]) {
            if !v.exploits.iter().any(|x| x.source == "exploitdb" && x.id == e.id) {
                v.exploits.push(e.exploit());
            }
        }
        if !own(v) {
            if let Some(m) = changes.get(v.id.as_str()) {
                overlay(v, m);
            }
        }
    }
}

/// Whether nothing has been read into the database and nobody has added to it.
pub fn is_empty(home: &Path) -> bool {
    !status(home).filled() && mine(home).is_empty()
}

/// An entry made from GitHub's advisories alone, when GitHub has it.
fn github_entry(home: &Path, id: &str) -> Option<Vuln> {
    let recs = github::records(home, &[id.to_string()]);
    github::entry(id, recs.get(id)?)
}

/// One entry, with everything known about it.
pub fn get(home: &Path, id: &str) -> Result<Vuln, String> {
    let id = id.trim();
    let id = if id.to_ascii_uppercase().starts_with("CVE-") || id.to_ascii_uppercase().starts_with("EDB-") {
        id.to_ascii_uppercase()
    } else if github::is_ghsa(id) {
        github::norm_id(id)
    } else {
        id.to_string()
    };
    valid_id(&id)?;
    // A GitHub advisory with a CVE is part of that CVE's entry.
    if github::is_ghsa(&id) {
        if let Some(to) = github::alias(home, &id).filter(|to| *to != id) {
            return get(home, &to);
        }
    }
    let mut v = if is_cve(&id) {
        read_shard(home, shard_of(&id), &|x| x == id).into_iter().next().or_else(|| github_entry(home, &id))
    } else if github::is_ghsa(&id) {
        github_entry(home, &id)
    } else if let Some(n) = id.strip_prefix("EDB-") {
        edb(home).iter().find(|e| e.id == n).map(|e| Vuln {
            id: id.clone(),
            title: e.title.clone(),
            published: e.date.clone(),
            exploits: vec![e.exploit()],
            source: "exploitdb".into(),
            ..Default::default()
        })
    } else {
        None
    };
    if v.is_none() {
        v = mine_one(home, &id);
    }
    if v.is_none() && is_cve(&id) {
        // Not in the NVD copy (not read yet, or too new): what CISA's list and ExploitDB say, if anything.
        v = stubs(home, std::slice::from_ref(&id)).pop();
    }
    let v = v.ok_or_else(|| format!("{id} isn't in the database"))?;
    let mut one = [v];
    complete(home, &mut one);
    let [v] = one;
    Ok(v)
}

// ---------------------------------------------------------------------------------------------------------------
// Searching

/// What to look for.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Query {
    /// A product, service or server ("nginx", "apache tomcat"), a CVE, or an ExploitDB id.
    pub query: String,
    /// Only entries that affect this version.
    pub version: String,
    /// Only these severities.
    pub severity: Vec<String>,
    /// Only entries on CISA's known exploited list.
    pub known_exploited: bool,
    /// Only entries with a public exploit.
    pub exploit: bool,
    pub limit: usize,
}

/// What a search found.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Found {
    pub entries: Vec<Vuln>,
    /// How many matched, before the limit.
    pub total: usize,
    /// The products the query matched, "jquery:jquery".
    pub products: Vec<String>,
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '.')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Splits "nginx 1.18.0" into the product and a trailing version.
pub fn split_version(q: &str) -> (String, String) {
    let q = q.trim();
    match q.rsplit_once(char::is_whitespace) {
        Some((p, v)) if v.starts_with(|c: char| c.is_ascii_digit()) && !p.trim().is_empty() => {
            (p.trim().to_string(), v.to_string())
        }
        _ => (q.to_string(), String::new()),
    }
}

fn key_words(k: &str) -> Vec<String> {
    words(&k.replace(['_', ':'], " "))
}

/// Whether every query word is found in the product's words (as a word or the start of one).
fn key_matches(q: &[String], k: &str) -> bool {
    let kw = key_words(k);
    q.iter().all(|w| kw.iter().any(|x| x.starts_with(w.as_str())))
}

fn wanted(q: &Query, v: &Vuln) -> bool {
    (q.severity.is_empty() || q.severity.iter().any(|s| s.eq_ignore_ascii_case(&v.severity)))
        && (!q.known_exploited || v.known_exploited.is_some())
        && (!q.exploit || !v.exploits.is_empty())
}

/// Keeps the ranges of the matched products, and drops the entry when none covers the version.
fn fits(v: &Vuln, keys: &BTreeSet<String>, qw: &[String], version: &str) -> bool {
    let ranges: Vec<&Affected> = v
        .affected
        .iter()
        .filter(|a| keys.contains(&a.key()) || (keys.is_empty() && key_matches(qw, &a.key())))
        .collect();
    if ranges.is_empty() {
        return version.is_empty()
            && !qw.is_empty()
            && qw.iter().all(|w| v.headline().to_lowercase().contains(w.as_str()));
    }
    version.is_empty() || ranges.iter().any(|a| a.covers(version))
}

/// Searches the database: by product and version, by CVE or ExploitDB id, or (with no query) CISA's known exploited
/// list and the entries with public exploits.
pub fn search(home: &Path, q: &Query) -> Found {
    let limit = if q.limit == 0 { 50 } else { q.limit.min(500) };
    let (text, mut version) = (q.query.trim().to_string(), q.version.trim().to_string());
    let upper = text.to_ascii_uppercase();
    if is_cve(&upper)
        || github::is_ghsa(&text)
        || (upper.starts_with("EDB-") && valid_id(&upper).is_ok())
        || (!text.is_empty() && mine_one(home, &text).is_some())
    {
        let entries: Vec<Vuln> = get(home, &text).into_iter().collect();
        return Found { total: entries.len(), entries, products: vec![] };
    }
    let mut product = text.clone();
    if version.is_empty() {
        (product, version) = split_version(&text);
    }
    let qw = words(&product);
    let mut found: Vec<Vuln> = vec![];
    let mut keys = BTreeSet::new();
    if qw.is_empty() {
        // No product: browse what's known to be exploited, or has a public exploit.
        if q.known_exploited || !q.exploit {
            for k in kev(home).iter().rev() {
                found.push(Vuln { id: k.cve.clone(), ..Default::default() });
            }
        } else {
            let mut seen = HashSet::new();
            for e in edb(home).iter().rev() {
                for c in &e.cves {
                    if seen.insert(c.clone()) {
                        found.push(Vuln { id: c.clone(), ..Default::default() });
                    }
                }
                if found.len() >= 500 {
                    break;
                }
            }
        }
        let ids: Vec<String> = found.iter().map(|v| v.id.clone()).collect();
        found = load(home, &ids);
    } else {
        // The products the words match: the closest names first, then the ones with the most entries.
        let ix = index(home);
        let joined = qw.join(" ");
        let mut matched: Vec<(&String, &Vec<String>)> =
            ix.products.iter().filter(|(k, _)| key_matches(&qw, k)).collect();
        matched.sort_by_key(|(k, ids)| {
            let kw = key_words(k);
            let product = k.split(':').nth(1).unwrap_or("").replace('_', " ");
            (u8::from(product != joined), u8::from(kw.join(" ") != joined), kw.len(), std::cmp::Reverse(ids.len()))
        });
        matched.truncate(MAX_KEYS);
        let mut ids: Vec<String> = vec![];
        for (k, list) in &matched {
            keys.insert((*k).clone());
            ids.extend(list.iter().cloned());
        }
        ids.sort();
        ids.dedup();
        found = load(home, &ids);
        found.retain(|v| fits(v, &keys, &qw, &version));
        // CISA's list for products NVD hasn't been read for.
        let have: HashSet<String> = found.iter().map(|v| v.id.clone()).collect();
        let more: Vec<String> = kev(home)
            .iter()
            .filter(|k| {
                !have.contains(&k.cve) && key_matches(&qw, &format!("{} {}", k.vendor, k.product)) && version.is_empty()
            })
            .map(|k| k.cve.clone())
            .collect();
        for id in more {
            if let Ok(v) = get(home, &id) {
                found.push(v);
            }
        }
        // ExploitDB rows whose title names the product (and the version, when one is asked for): their CVEs NVD
        // didn't match, and the exploits that have no CVE.
        let vlow = version.to_lowercase();
        let mut have: HashSet<String> = found.iter().map(|v| v.id.clone()).collect();
        let mut more = vec![];
        for e in edb(home).iter() {
            let t = e.title.to_lowercase();
            let tw = words(&t);
            if !(qw.iter().all(|w| tw.iter().any(|x| x.starts_with(w.as_str())))
                && (vlow.is_empty() || t.contains(&vlow)))
            {
                continue;
            }
            if e.cves.is_empty() {
                found.push(Vuln {
                    id: format!("EDB-{}", e.id),
                    title: e.title.clone(),
                    published: e.date.clone(),
                    exploits: vec![e.exploit()],
                    source: "exploitdb".into(),
                    ..Default::default()
                });
            }
            for c in &e.cves {
                if have.insert(c.clone()) {
                    more.push(c.clone());
                }
            }
        }
        if !more.is_empty() {
            let extra = load(home, &more);
            // With a version asked for, an NVD entry has to cover it; the title already named it.
            found.extend(extra.into_iter().filter(|v| {
                version.is_empty()
                    || v.affected.is_empty()
                    || v.affected.iter().any(|a| a.covers(&version))
                    || v.source != "nvd"
            }));
        }
    }
    // The person's and the agent's own entries.
    let have: HashSet<String> = found.iter().map(|v| v.id.clone()).collect();
    for m in mine(home) {
        if !own(&m) || have.contains(&m.id) || shadowed(home, &m) {
            continue;
        }
        let hit = if qw.is_empty() {
            true
        } else {
            m.affected.iter().any(|a| key_matches(&qw, &a.key()) || key_matches(&qw, &a.name()))
                || words(&m.headline()).iter().any(|w| qw.contains(w))
        };
        if hit && (version.is_empty() || m.affected.is_empty() || m.affected.iter().any(|a| a.covers(&version))) {
            let mut one = [m];
            complete(home, &mut one);
            let [m] = one;
            found.push(m);
        }
    }
    found.retain(|v| wanted(q, v));
    found.sort_by(|a, b| b.rank().cmp(&a.rank()).then_with(|| b.id.cmp(&a.id)));
    let total = found.len();
    found.truncate(limit);
    // Show the ranges of the products asked about first.
    if !keys.is_empty() {
        for v in &mut found {
            v.affected.sort_by_key(|a| u8::from(!keys.contains(&a.key())));
        }
    }
    Found { entries: found, total, products: keys.into_iter().collect() }
}

/// Whether an entry someone added under a GHSA id is GitHub's advisory now (shown under GitHub's entry instead).
fn shadowed(home: &Path, m: &Vuln) -> bool {
    github::is_ghsa(&m.id) && github::alias(home, &m.id).is_some()
}

/// The NVD entries with these ids, completed.
fn load(home: &Path, ids: &[String]) -> Vec<Vuln> {
    let mut by_year: BTreeMap<i32, HashSet<&str>> = BTreeMap::new();
    for id in ids {
        if is_cve(id) {
            by_year.entry(shard_of(id)).or_default().insert(id.as_str());
        }
    }
    let mut out = vec![];
    let mut got = HashSet::new();
    for (y, want) in &by_year {
        for v in read_shard(home, *y, &|id| want.contains(id)) {
            got.insert(v.id.clone());
            out.push(v);
        }
    }
    // Ids NVD hasn't got (its copy not read yet, too new, or not a CVE): GitHub's advisories, then what CISA's list
    // and ExploitDB say.
    let rest: Vec<String> =
        ids.iter().filter(|i| (is_cve(i) || github::is_ghsa(i)) && !got.contains(*i)).cloned().collect();
    if !rest.is_empty() {
        let recs = github::records(home, &rest);
        for id in &rest {
            if let Some(v) = recs.get(id).and_then(|r| github::entry(id, r)) {
                got.insert(id.clone());
                out.push(v);
            }
        }
    }
    let missing: Vec<String> = ids.iter().filter(|i| is_cve(i) && !got.contains(*i)).cloned().collect();
    out.extend(stubs(home, &missing));
    complete(home, &mut out);
    out
}

/// Entries for CVEs NVD's copy hasn't got, from CISA's list and ExploitDB's titles. Not completed.
fn stubs(home: &Path, ids: &[String]) -> Vec<Vuln> {
    if ids.is_empty() {
        return vec![];
    }
    let want: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let kev = kev(home);
    let kev_by: HashMap<&str, &Kev> =
        kev.iter().filter(|k| want.contains(k.cve.as_str())).map(|k| (k.cve.as_str(), k)).collect();
    let edb = edb(home);
    let mut titles: HashMap<&str, &str> = HashMap::new();
    for e in edb.iter() {
        for c in &e.cves {
            if want.contains(c.as_str()) {
                titles.entry(c.as_str()).or_insert(e.title.as_str());
            }
        }
    }
    let mut out = vec![];
    for id in ids {
        let k = kev_by.get(id.as_str());
        let t = titles.get(id.as_str());
        if k.is_none() && t.is_none() {
            continue;
        }
        out.push(Vuln {
            id: id.clone(),
            title: if k.is_none() { t.map(|t| t.to_string()).unwrap_or_default() } else { String::new() },
            summary: k.map(|k| k.summary.clone()).unwrap_or_default(),
            affected: k
                .map(|k| {
                    vec![Affected {
                        vendor: k.vendor.clone(),
                        product: k.product.clone(),
                        text: "versions not given".into(),
                        ..Default::default()
                    }]
                })
                .unwrap_or_default(),
            source: "kev".into(),
            ..Default::default()
        });
    }
    out
}

/// The products with the most entries, for browsing: `(vendor:product, count)`.
pub fn products(home: &Path, n: usize) -> Vec<(String, usize)> {
    let ix = index(home);
    let mut all: Vec<(String, usize)> = ix.products.iter().map(|(k, v)| (k.clone(), v.len())).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    all.truncate(n);
    all
}

// ---------------------------------------------------------------------------------------------------------------
// Adding and changing entries by hand

/// What the person or the agent gives to add or change an entry. Empty fields leave the entry as it is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    /// A CVE, or empty for a new entry with no CVE (it gets a V- id).
    pub id: String,
    pub title: String,
    pub summary: String,
    pub severity: String,
    pub cvss: Option<f64>,
    /// Replaces the affected ranges.
    pub affected: Vec<Affected>,
    /// Added to the references.
    pub references: Vec<Link>,
    /// Added to the exploit pointers.
    pub exploits: Vec<Exploit>,
    pub notes: String,
}

fn check_text(name: &str, s: &str, max: usize) -> Result<(), String> {
    if s.chars().count() > max {
        return Err(format!("{name} is longer than {max} characters"));
    }
    if s.contains("```") || s.contains("\\x") || s.lines().count() > 40 {
        return Err(format!(
            "{name} looks like code: the database keeps pointers to public sources, never exploit code or payloads"
        ));
    }
    Ok(())
}

fn check(c: &Change) -> Result<(), String> {
    check_text("the title", &c.title, 200)?;
    check_text("the summary", &c.summary, MAX_SUMMARY)?;
    check_text("the notes", &c.notes, MAX_NOTES)?;
    if !c.severity.is_empty() && !SEVERITIES.contains(&c.severity.to_lowercase().as_str()) {
        return Err(format!("severity is one of {}", SEVERITIES.join(", ")));
    }
    if let Some(s) = c.cvss {
        if !(0.0..=10.0).contains(&s) {
            return Err("a CVSS score is between 0 and 10".into());
        }
    }
    for a in &c.affected {
        if a.product.trim().is_empty() {
            return Err("each affected range needs a product".into());
        }
        for f in [&a.vendor, &a.product, &a.version, &a.start, &a.end, &a.text, &a.fixed] {
            check_text("an affected range", f, 120)?;
        }
    }
    for l in &c.references {
        if !(l.url.starts_with("https://") || l.url.starts_with("http://"))
            || l.url.len() > 500
            || l.url.contains(char::is_whitespace)
        {
            return Err(format!("{:?} isn't a web address", l.url));
        }
    }
    for e in &c.exploits {
        let id = e.id.trim();
        if e.source.trim().is_empty() || id.is_empty() || id.len() > 120 || id.contains(char::is_whitespace) {
            return Err("each exploit pointer needs its source (exploitdb, metasploit or another) and its id or module name, with no spaces".into());
        }
        if e.source == "exploitdb" && !id.trim_start_matches("EDB-").bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("{id:?} isn't an ExploitDB number"));
        }
        check_text("an exploit's title", &e.title, 300)?;
    }
    Ok(())
}

fn tidy(mut c: Change) -> Change {
    c.severity = c.severity.trim().to_lowercase();
    for e in &mut c.exploits {
        e.source = e.source.trim().to_lowercase();
        e.id = e.id.trim().trim_start_matches("EDB-").to_string();
    }
    c.affected.retain(|a| !a.product.trim().is_empty());
    for a in &mut c.affected {
        a.product = a.product.trim().to_string();
        a.vendor = a.vendor.trim().to_string();
    }
    c
}

fn next_own_id(home: &Path) -> String {
    let n = mine(home).iter().filter_map(|v| v.id.strip_prefix("V-")?.parse::<u32>().ok()).max().unwrap_or(0);
    format!("V-{:04}", n + 1)
}

/// Adds an entry (`add`) or changes one (an NVD entry's change is kept beside it, so the next NVD update doesn't
/// undo it). `by` is "you" or the chat. Returns the entry as it reads now.
pub fn write(home: &Path, c: Change, by: &str, add: bool) -> Result<Vuln, String> {
    let c = tidy(c);
    check(&c)?;
    let id = c.id.trim().to_string();
    let id = if id.to_ascii_uppercase().starts_with("CVE-") { id.to_ascii_uppercase() } else { id };
    let (mut entry, id) = if id.is_empty() {
        if !add {
            return Err("say which entry to change".into());
        }
        if c.affected.is_empty() || (c.title.trim().is_empty() && c.summary.trim().is_empty()) {
            return Err("a new entry needs the product with its affected versions, and a title or summary".into());
        }
        let id = next_own_id(home);
        (Vuln { id: id.clone(), source: by.to_string(), ..Default::default() }, id)
    } else {
        valid_id(&id)?;
        let existing = get(home, &id).ok();
        if add && existing.is_some() && !is_cve(&id) {
            return Err(format!("{id} is already in the database; change it instead"));
        }
        if !add && existing.is_none() {
            return Err(format!("{id} isn't in the database"));
        }
        if !is_cve(&id) && existing.is_none() {
            return Err("an entry's id is its CVE, or leave it empty for a new entry with no CVE".into());
        }
        // An entry of the person's or a chat's is kept whole; an NVD, CISA or ExploitDB entry only as the change.
        let mine = mine_one(home, &id).filter(own);
        match (mine, existing) {
            (Some(m), _) => (m, id),
            (None, Some(_)) => (mine_one(home, &id).unwrap_or(Vuln { id: id.clone(), ..Default::default() }), id),
            (None, None) => (Vuln { id: id.clone(), source: by.to_string(), ..Default::default() }, id),
        }
    };
    let set = |f: &mut String, v: String| {
        if !v.trim().is_empty() {
            *f = v.trim().to_string();
        }
    };
    set(&mut entry.title, c.title);
    set(&mut entry.summary, c.summary);
    set(&mut entry.severity, c.severity);
    set(&mut entry.notes, c.notes);
    if c.cvss.is_some() {
        entry.cvss = c.cvss;
    }
    if !c.affected.is_empty() {
        entry.affected = c.affected;
    }
    for l in c.references {
        if !entry.references.iter().any(|x| x.url == l.url) {
            entry.references.push(l);
        }
    }
    for e in c.exploits {
        if !entry.exploits.iter().any(|x| x.source == e.source && x.id == e.id) {
            entry.exploits.push(e);
        }
    }
    entry.by = by.to_string();
    if by != YOU && !entry.chats.iter().any(|c| c == by) {
        entry.chats.push(by.to_string());
    }
    entry.checked = now();
    entry.known_exploited = None;
    write_json(&mine_dir(home).join(format!("{id}.json")), &entry)?;
    get(home, &id)
}

// ---------------------------------------------------------------------------------------------------------------
// Imports from other tools' files

/// Adds entries read from another tool's file (an SBOM's vulnerabilities). `source` says where they came from
/// ("cyclonedx:bom.json"). An entry the database already has from NVD, CISA or ExploitDB is left as it is; one
/// already imported or added by hand gets the new affected versions and links added to it. Returns how many were
/// added or changed, and how many the feeds already had.
pub fn import(home: &Path, entries: Vec<Vuln>, source: &str) -> Result<(usize, usize), String> {
    let (mut added, mut known) = (0, 0);
    for mut v in entries {
        v.id = v.id.trim().to_string();
        if v.id.to_ascii_uppercase().starts_with("CVE-") {
            v.id = v.id.to_ascii_uppercase();
        }
        if valid_id(&v.id).is_err() || v.id.to_ascii_uppercase().starts_with("EDB-") || v.id.starts_with("V-") {
            continue;
        }
        v.summary = clip(&v.summary, MAX_SUMMARY);
        if check_text("the summary", &v.summary, MAX_SUMMARY).is_err() {
            v.summary.clear();
        }
        if !SEVERITIES.contains(&v.severity.as_str()) {
            v.severity.clear();
        }
        v.cvss = v.cvss.filter(|c| (0.0..=10.0).contains(c));
        v.affected.retain(|a| !a.product.trim().is_empty());
        for a in &mut v.affected {
            for f in
                [&mut a.vendor, &mut a.product, &mut a.version, &mut a.start, &mut a.end, &mut a.text, &mut a.fixed]
            {
                *f = clip(f.trim(), 120);
            }
        }
        v.affected.truncate(MAX_RANGES);
        v.references.retain(|l| {
            (l.url.starts_with("https://") || l.url.starts_with("http://"))
                && l.url.len() <= 500
                && !l.url.contains(char::is_whitespace)
        });
        v.references.truncate(MAX_REFS);
        if v.affected.is_empty() {
            continue;
        }
        let existing = mine_one(home, &v.id);
        let mut entry = match existing {
            Some(m) if own(&m) => {
                let mut m = m;
                for a in v.affected {
                    if m.affected.len() < MAX_RANGES && !m.affected.contains(&a) {
                        m.affected.push(a);
                    }
                }
                for l in v.references {
                    if m.references.len() < MAX_REFS && !m.references.iter().any(|x| x.url == l.url) {
                        m.references.push(l);
                    }
                }
                let fill = |f: &mut String, x: String| {
                    if f.is_empty() {
                        *f = x;
                    }
                };
                fill(&mut m.summary, v.summary);
                fill(&mut m.severity, v.severity);
                fill(&mut m.vector, v.vector);
                if m.cvss.is_none() {
                    m.cvss = v.cvss;
                }
                m
            }
            _ => {
                if get(home, &v.id).is_ok() {
                    known += 1;
                    continue;
                }
                Vuln {
                    source: source.to_string(),
                    checked: 0.0,
                    by: String::new(),
                    chats: vec![],
                    known_exploited: None,
                    exploits: vec![],
                    ..v
                }
            }
        };
        entry.known_exploited = None;
        write_json(&mine_dir(home).join(format!("{}.json", entry.id)), &entry)?;
        added += 1;
    }
    Ok((added, known))
}

/// Whether an entry was read from another tool's file.
pub fn imported(v: &Vuln) -> bool {
    v.source.starts_with("cyclonedx:")
}

fn norm(s: &str) -> String {
    s.trim().trim_start_matches('@').to_lowercase().replace(['-', '.', ' '], "_")
}

/// The entries that affect each of these components (`(group, name, version, purl)`, as an SBOM lists them). A
/// component matches a product of the same name; when several vendors have a product of that name, only one whose
/// vendor the group names, or a package with no namespace. A package's range from GitHub's advisories counts only
/// for the same registry, when the package URL names one. A component with no version matches nothing, since no
/// range can be checked.
pub fn for_components(home: &Path, asks: &[(String, String, String, String)]) -> Vec<Vec<Vuln>> {
    let ix = index(home);
    let mut by_product: HashMap<String, Vec<&String>> = HashMap::new();
    for k in ix.products.keys() {
        if let Some((_, p)) = k.split_once(':') {
            by_product.entry(norm(p)).or_default().push(k);
        }
    }
    let keys: Vec<Vec<&String>> = asks
        .iter()
        .map(|(group, name, version, _)| {
            if version.trim().is_empty() {
                return vec![];
            }
            let n = norm(name);
            let all = by_product.get(&n).cloned().unwrap_or_default();
            if all.len() <= 1 {
                return all;
            }
            let g: Vec<String> = group
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect();
            all.into_iter()
                .filter(|k| {
                    let vendor = norm(k.rsplit_once(':').map(|(v, _)| v).unwrap_or(""));
                    vendor.is_empty() || vendor == n || vendor == norm(group) || g.iter().any(|w| norm(w) == vendor)
                })
                .collect()
        })
        .collect();
    let mut ids: Vec<String> =
        keys.iter().flatten().flat_map(|k| ix.products.get(*k).cloned().unwrap_or_default()).collect();
    ids.sort();
    ids.dedup();
    let loaded: HashMap<String, Vuln> = load(home, &ids).into_iter().map(|v| (v.id.clone(), v)).collect();
    let mut own_entries: Vec<Vuln> = mine(home).into_iter().filter(|m| own(m) && !shadowed(home, m)).collect();
    complete(home, &mut own_entries);
    asks.iter()
        .zip(keys)
        .map(|((group, name, version, purl), keys)| {
            let version = version.trim();
            if version.is_empty() {
                return vec![];
            }
            let eco = github::ecosystem_of_purl(purl);
            let same_registry = |a: &Affected| a.ecosystem.is_empty() || eco.is_empty() || a.ecosystem == eco;
            let mut out: Vec<Vuln> = vec![];
            let mut seen = HashSet::new();
            for k in &keys {
                for id in ix.products.get(*k).map(Vec::as_slice).unwrap_or(&[]) {
                    if let Some(v) = loaded.get(id) {
                        if v.affected.iter().any(|a| a.key() == **k && same_registry(a) && a.covers(version))
                            && seen.insert(v.id.clone())
                        {
                            out.push(v.clone());
                        }
                    }
                }
            }
            let (n, g) = (norm(name), norm(group));
            for v in &own_entries {
                if v.affected.iter().any(|a| {
                    norm(&a.product) == n
                        && (a.vendor.is_empty() || g.is_empty() || norm(&a.vendor) == g || norm(&a.vendor) == n)
                        && a.covers(version)
                }) && seen.insert(v.id.clone())
                {
                    out.push(v.clone());
                }
            }
            out.sort_by(|a, b| b.rank().cmp(&a.rank()).then_with(|| b.id.cmp(&a.id)));
            out
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Updating from the public feeds

/// Where the feeds are read from. Tests point these at their own files.
pub fn nvd_base() -> String {
    std::env::var("LEEWAY_NVD_FEEDS_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://nvd.nist.gov/feeds/json/cve/2.0".into())
}
pub fn kev_url() -> String {
    std::env::var("LEEWAY_KEV_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json".into())
}
pub fn exploitdb_url() -> String {
    std::env::var("LEEWAY_EXPLOITDB_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://gitlab.com/exploit-database/exploitdb/-/raw/main/files_exploits.csv".into())
}

/// Reads a feed. The app's reads the web; tests give their own.
pub trait Fetch: Sync {
    fn get(&self, url: &str) -> Result<Box<dyn Read + Send>, String>;

    /// One page of GitHub's API, with the next page's address; `token` is the person's sign-in, for GitHub's API
    /// only. By default the page is read with [`Fetch::get`] and has no next page.
    fn page(&self, url: &str, _token: Option<&str>) -> Result<github::Page, String> {
        let mut body = String::new();
        self.get(url)?.read_to_string(&mut body).map_err(|e| format!("{url} broke off: {e}"))?;
        Ok(github::Page { body, ..Default::default() })
    }
}

/// Reads feeds from the web.
pub struct Web;

impl Fetch for Web {
    fn get(&self, url: &str) -> Result<Box<dyn Read + Send>, String> {
        let agent = if ["http://127.0.0.1", "http://localhost"].iter().any(|p| url.starts_with(p)) {
            ureq::AgentBuilder::new().timeout_read(std::time::Duration::from_secs(120)).build()
        } else {
            leeway_providers::http::agent_for(url, None, Some(120))
        };
        match agent.get(url).set("User-Agent", "Leeway").call() {
            Ok(r) => Ok(Box::new(r.into_reader())),
            Err(ureq::Error::Status(code, _)) => Err(format!("{url} answered {code}")),
            Err(ureq::Error::Transport(t)) => Err(format!("could not reach {url}: {t}")),
        }
    }

    fn page(&self, url: &str, token: Option<&str>) -> Result<github::Page, String> {
        let agent = if ["http://127.0.0.1", "http://localhost"].iter().any(|p| url.starts_with(p)) {
            ureq::AgentBuilder::new().timeout_read(std::time::Duration::from_secs(120)).build()
        } else {
            leeway_providers::http::agent_for(url, None, Some(120))
        };
        let mut req = agent
            .get(url)
            .set("User-Agent", "Leeway")
            .set("Accept", "application/vnd.github+json")
            .set("X-GitHub-Api-Version", "2022-11-28");
        if let Some(t) = token.filter(|_| github::signs_in(url)) {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        match req.call() {
            Ok(r) => {
                let next = r.header("link").and_then(github::next_link);
                let body = r.into_string().map_err(|e| format!("{url} broke off: {e}"))?;
                Ok(github::Page { body, next, ..Default::default() })
            }
            Err(ureq::Error::Status(401, _)) => Ok(github::Page { unauthorized: true, ..Default::default() }),
            Err(ureq::Error::Status(code @ (403 | 429), r))
                if code == 429
                    || r.header("x-ratelimit-remaining") == Some("0")
                    || r.header("retry-after").is_some() =>
            {
                Ok(github::Page { limited: true, ..Default::default() })
            }
            Err(ureq::Error::Status(code, _)) => Err(format!("{url} answered {code}")),
            Err(ureq::Error::Transport(t)) => Err(format!("could not reach {url}: {t}")),
        }
    }
}

fn gz(r: Box<dyn Read + Send>) -> impl Read {
    flate2::read::GzDecoder::new(r)
}

/// Whether an update is running in this process.
static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether an update is running in this process.
pub fn updating() -> bool {
    RUNNING.load(std::sync::atomic::Ordering::SeqCst)
}

/// Whether the copy is old enough that opening the panel should update it: read before, more than a day ago (an
/// hour, while GitHub's advisories are only partly read).
pub fn due(home: &Path) -> bool {
    let st = status(home);
    let after = if st.source(github::NAME).partial { 3600.0 } else { 86400.0 };
    st.filled() && !st.running && !updating() && now() - st.tried > after
}

/// This year, for [`update`].
pub fn this_year() -> i32 {
    jiff::Timestamp::now().strftime("%Y").to_string().parse().unwrap_or(2026)
}

/// Reads the public feeds into the database: every NVD year the first time (and after a week), only the last days'
/// changes otherwise; CISA's list and ExploitDB's index whole. One source failing doesn't stop the others. Refused
/// while another update runs.
pub fn update(home: &Path, fetch: &dyn Fetch, year_now: i32) -> Result<Status, String> {
    let _done = Busy::take().ok_or("the database is already being updated")?;
    Ok(run(home, fetch, year_now))
}

/// [`update`] in the background, from the web. False when an update is already running.
pub fn start(home: PathBuf) -> bool {
    let Some(busy) = Busy::take() else {
        return false;
    };
    std::thread::spawn(move || {
        let _done = busy;
        run(&home, &Web, this_year());
    });
    true
}

/// Holds the right to update until dropped.
struct Busy;

impl Busy {
    fn take() -> Option<Busy> {
        (!RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst)).then_some(Busy)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

fn run(home: &Path, fetch: &dyn Fetch, year_now: i32) -> Status {
    let mut st = status(home);
    st.running = true;
    st.started = now();
    let step = |st: &mut Status, s: String| {
        st.step = s;
        save_status(home, st);
    };

    // NVD.
    let mut nvd = st.source("nvd");
    let full = nvd.updated == 0.0 || now() - nvd.updated > FULL_AFTER_DAYS * 86400.0 || shards(home).is_empty();
    let base = nvd_base();
    let res: Result<(), String> = (|| {
        if full {
            let years: Vec<i32> = (FIRST_YEAR..=year_now).collect();
            for (i, y) in years.iter().enumerate() {
                step(&mut st, format!("NVD {y} ({} of {})", i + 1, years.len()));
                let mut list = read_nvd(gz(fetch.get(&format!("{base}/nvdcve-2.0-{y}.json.gz"))?))?;
                write_shard(home, *y, &mut list)?;
            }
        } else {
            for feed in ["modified", "recent"] {
                step(&mut st, format!("NVD's {feed} changes"));
                let list = read_nvd(gz(fetch.get(&format!("{base}/nvdcve-2.0-{feed}.json.gz"))?))?;
                let mut by: BTreeMap<i32, Vec<Vuln>> = BTreeMap::new();
                for v in list {
                    by.entry(shard_of(&v.id)).or_default().push(v);
                }
                for (y, new) in by {
                    let ids: HashSet<String> = new.iter().map(|v| v.id.clone()).collect();
                    let mut all = read_shard(home, y, &|id| !ids.contains(id));
                    all.extend(new);
                    write_shard(home, y, &mut all)?;
                }
            }
        }
        Ok(())
    })();

    // GitHub's advisories.
    let mut g = st.source(github::NAME);
    match github::update(home, fetch, &mut |s| step(&mut st, s)) {
        Ok(d) => {
            g.count = d.count;
            g.partial = !d.complete;
            g.error.clear();
            g.updated = now();
        }
        Err(e) => {
            g.count = github::count(home);
            g.error = e;
        }
    }
    st.set(g);

    // The product index, over NVD's copy and GitHub's advisories.
    step(&mut st, "the product index".into());
    match (res, build_index(home)) {
        (Ok(()), Ok(ix)) => {
            nvd.count = ix.nvd;
            nvd.error.clear();
            nvd.updated = now();
        }
        (Err(e), _) | (_, Err(e)) => nvd.error = e,
    }
    st.set(nvd);

    // CISA's known exploited list.
    step(&mut st, "CISA's known exploited list".into());
    let mut k = st.source("kev");
    match fetch
        .get(&kev_url())
        .and_then(read_kev)
        .and_then(|list| write_json(&dir(home).join("kev.json"), &list).map(|_| list.len()))
    {
        Ok(n) => {
            k.count = n;
            k.error.clear();
            k.updated = now();
        }
        Err(e) => k.error = e,
    }
    st.set(k);

    // ExploitDB's index.
    step(&mut st, "ExploitDB's index".into());
    let mut x = st.source("exploitdb");
    match fetch
        .get(&exploitdb_url())
        .and_then(read_exploitdb)
        .and_then(|list| write_json(&dir(home).join("exploitdb.json"), &list).map(|_| list.len()))
    {
        Ok(n) => {
            x.count = n;
            x.error.clear();
            x.updated = now();
        }
        Err(e) => x.error = e,
    }
    st.set(x);

    st.running = false;
    st.step.clear();
    st.started = 0.0;
    st.tried = now();
    save_status(home, &st);
    st
}

/// Writes the feeds' answers the way [`update`] would, from text already in hand. For tests and fixtures.
pub fn fill(home: &Path, nvd: &[&str], kev_json: &str, exploitdb_csv: &str) -> Result<(), String> {
    let mut by: BTreeMap<i32, Vec<Vuln>> = BTreeMap::new();
    for f in nvd {
        for v in read_nvd(f.as_bytes())? {
            by.entry(shard_of(&v.id)).or_default().push(v);
        }
    }
    for (y, mut list) in by {
        write_shard(home, y, &mut list)?;
    }
    build_index(home)?;
    write_json(&dir(home).join("kev.json"), &read_kev(kev_json.as_bytes())?)?;
    write_json(&dir(home).join("exploitdb.json"), &read_exploitdb(exploitdb_csv.as_bytes())?)?;
    let mut st = status(home);
    for name in ["nvd", "kev", "exploitdb"] {
        let mut s = st.source(name);
        s.updated = now();
        if name == "nvd" {
            s.count = index(home).nvd;
        } else if name == "kev" {
            s.count = kev(home).len();
        } else {
            s.count = edb(home).len();
        }
        st.set(s);
    }
    st.tried = now();
    save_status(home, &st);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    pub const NVD: &str = r#"{"format":"NVD_CVE","version":"2.0","vulnerabilities":[
      {"cve":{"id":"CVE-2020-11022","published":"2020-04-29T22:15:11.903","lastModified":"2023-11-07T03:14:15.837","vulnStatus":"Modified",
        "descriptions":[{"lang":"en","value":"In jQuery versions greater than or equal to 1.2 and before 3.5.0, passing HTML from untrusted sources to one of jQuery's DOM manipulation methods may execute untrusted code."}],
        "metrics":{"cvssMetricV31":[{"source":"nvd@nist.gov","type":"Primary","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:H/PR:N/UI:R/S:C/C:L/I:L/A:N","baseScore":6.1,"baseSeverity":"MEDIUM"}}]},
        "configurations":[{"nodes":[{"operator":"OR","negate":false,"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:jquery:jquery:*:*:*:*:*:*:*:*","versionStartIncluding":"1.2","versionEndExcluding":"3.5.0","matchCriteriaId":"x"}]}]}],
        "references":[{"url":"https://blog.jquery.com/2020/04/10/jquery-3-5-0-released/","source":"x","tags":["Release Notes","Vendor Advisory"]},{"url":"https://github.com/jquery/jquery/commit/1d61fd9407e6fbe82fe55cb0b938307aa0791f77","tags":["Patch"]}]}},
      {"cve":{"id":"CVE-2020-11023","published":"2020-04-29T21:15:11.743","lastModified":"2024-07-12T00:00:00.000","vulnStatus":"Analyzed",
        "descriptions":[{"lang":"en","value":"In jQuery versions greater than or equal to 1.0.3 and before 3.5.0, passing HTML containing <option> elements from untrusted sources to one of jQuery's DOM manipulation methods may execute untrusted code."}],
        "metrics":{"cvssMetricV31":[{"type":"Primary","cvssData":{"baseScore":6.9,"baseSeverity":"MEDIUM","vectorString":"CVSS:3.1/AV:N"}}]},
        "configurations":[{"nodes":[{"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:jquery:jquery:*:*:*:*:*:*:*:*","versionStartIncluding":"1.0.3","versionEndExcluding":"3.5.0"},{"vulnerable":false,"criteria":"cpe:2.3:o:debian:debian_linux:9.0:*:*:*:*:*:*:*"}]}]}],
        "references":[]}},
      {"cve":{"id":"CVE-2021-41773","published":"2021-10-05T09:15:07.593","lastModified":"2024-06-01T00:00:00.000","vulnStatus":"Analyzed",
        "descriptions":[{"lang":"en","value":"A flaw was found in a change made to path normalization in Apache HTTP Server 2.4.49. An attacker could use a path traversal attack to map URLs to files outside the directories configured."}],
        "metrics":{"cvssMetricV31":[{"type":"Primary","cvssData":{"baseScore":7.5,"baseSeverity":"HIGH","vectorString":"CVSS:3.1/AV:N/AC:L"}}]},
        "configurations":[{"nodes":[{"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:apache:http_server:2.4.49:*:*:*:*:*:*:*"}]}]}],
        "references":[{"url":"https://httpd.apache.org/security/vulnerabilities_24.html","tags":["Vendor Advisory"]}]}},
      {"cve":{"id":"CVE-2020-14145","published":"2020-06-29T18:15:11.693","vulnStatus":"Analyzed",
        "descriptions":[{"lang":"en","value":"The client side in OpenSSH 5.7 through 8.4 has an Observable Discrepancy leading to an information leak in the algorithm negotiation."}],
        "metrics":{"cvssMetricV31":[{"type":"Primary","cvssData":{"baseScore":5.9,"baseSeverity":"MEDIUM"}}]},
        "configurations":[{"nodes":[{"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:openbsd:openssh:*:*:*:*:*:*:*:*","versionStartIncluding":"5.7","versionEndIncluding":"8.4"}]}]}],
        "references":[]}},
      {"cve":{"id":"CVE-2021-99999","vulnStatus":"Rejected","descriptions":[{"lang":"en","value":"Rejected reason: not a vulnerability."}]}}
    ]}"#;

    pub const KEV: &str = r#"{"title":"CISA Catalog of Known Exploited Vulnerabilities","count":2,"vulnerabilities":[
      {"cveID":"CVE-2020-11023","vendorProject":"JQuery","product":"JQuery","vulnerabilityName":"JQuery Cross-Site Scripting (XSS) Vulnerability","dateAdded":"2025-01-23","shortDescription":"JQuery contains a persistent cross-site scripting (XSS) vulnerability.","requiredAction":"Apply mitigations per vendor instructions.","dueDate":"2025-02-13","knownRansomwareCampaignUse":"Unknown"},
      {"cveID":"CVE-2021-41773","vendorProject":"Apache","product":"HTTP Server","vulnerabilityName":"Apache HTTP Server Path Traversal Vulnerability","dateAdded":"2021-11-03","shortDescription":"Apache HTTP Server contains a path traversal vulnerability.","dueDate":"2021-11-17","knownRansomwareCampaignUse":"Known"}
    ]}"#;

    pub const EXPLOITDB: &str = "id,file,description,date_published,author,type,platform,port,date_added,date_updated,verified,codes,tags,aliases,screenshot_url,application_url,source_url\n\
50383,exploits/multiple/webapps/50383.sh,\"Apache HTTP Server 2.4.49 - Path Traversal & Remote Code Execution (RCE)\",2021-10-06,\"Lucas Souza\",webapps,multiple,,2021-10-06,2021-10-06,1,CVE-2021-41773,,,,,\n\
49766,exploits/javascript/webapps/49766.txt,\"jQuery 1.0.3 - Cross-Site Scripting (XSS)\",2021-04-13,\"Someone\",webapps,javascript,,2021-04-13,2021-04-13,0,CVE-2020-11023,,,,,\n\
47000,exploits/linux/remote/47000.py,\"Acme Widget Server 1.2 - Remote Buffer Overflow\",2019-06-01,\"Someone, Else\",remote,linux,8080,2019-06-01,2019-06-01,0,,,,,,\n";

    #[test]
    fn versions_compare_the_way_people_read_them() {
        assert_eq!(compare("1.10", "1.9"), Ordering::Greater);
        assert_eq!(compare("3.0rc1", "3.0"), Ordering::Less);
        assert_eq!(compare("8.2p1", "8.2"), Ordering::Greater);
        assert_eq!(compare("8.2p1", "8.3"), Ordering::Less);
        assert_eq!(compare("1.0", "1.0.0"), Ordering::Equal);
        assert_eq!(compare("v2.4.49", "2.4.49"), Ordering::Equal);
        let a = Affected {
            product: "jquery".into(),
            start: "1.2".into(),
            end: "3.5.0".into(),
            end_excl: true,
            ..Default::default()
        };
        assert!(a.covers("3.4.1"));
        assert!(!a.covers("3.5.0"));
        assert!(!a.covers("1.1"));
        assert_eq!(a.versions(), "1.2 to before 3.5.0");
        assert_eq!(a.fixed_in(), "3.5.0");
    }

    #[test]
    fn reads_the_feeds_and_searches_by_product_version_and_cve() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        fill(h, &[NVD], KEV, EXPLOITDB).unwrap();
        // The rejected CVE is left out; the others are indexed by product.
        let st = status(h);
        assert_eq!(st.source("nvd").count, 4);
        assert_eq!(st.source("kev").count, 2);
        assert_eq!(st.source("exploitdb").count, 3);

        let f = search(h, &Query { query: "jquery 3.4.1".into(), ..Default::default() });
        let ids: Vec<&str> = f.entries.iter().map(|v| v.id.as_str()).collect();
        // The known exploited one first.
        assert_eq!(ids, ["CVE-2020-11023", "CVE-2020-11022"]);
        assert_eq!(f.products, ["jquery:jquery"]);
        let first = &f.entries[0];
        assert_eq!(first.known_exploited.as_ref().unwrap().added, "2025-01-23");
        assert_eq!(first.exploits[0].label(), "EDB-49766");
        assert_eq!(first.fixed(), ["3.5.0"]);
        assert!(first.line().contains("known exploited"), "{}", first.line());
        // 3.5.0 is fixed.
        assert!(search(h, &Query { query: "jquery".into(), version: "3.5.0".into(), ..Default::default() })
            .entries
            .is_empty());
        // Product words in any order, with the vendor.
        let f = search(h, &Query { query: "apache http server 2.4.49".into(), ..Default::default() });
        assert_eq!(f.entries[0].id, "CVE-2021-41773");
        assert!(f.entries[0].known_exploited.as_ref().unwrap().ransomware);
        assert_eq!(f.entries[0].exploits[0].url(), "https://www.exploit-db.com/exploits/50383");
        assert!(search(h, &Query { query: "apache http server 2.4.50".into(), ..Default::default() })
            .entries
            .is_empty());
        // OpenSSH's portable versions.
        assert_eq!(search(h, &Query { query: "openssh 8.2p1".into(), ..Default::default() }).entries.len(), 1);
        assert!(search(h, &Query { query: "openssh 8.5".into(), ..Default::default() }).entries.is_empty());
        // A CVE, case aside.
        assert_eq!(
            search(h, &Query { query: "cve-2020-11022".into(), ..Default::default() }).entries[0].id,
            "CVE-2020-11022"
        );
        // An exploit with no CVE is found by its title.
        let f = search(h, &Query { query: "acme widget".into(), ..Default::default() });
        assert_eq!(f.entries[0].id, "EDB-47000");
        assert_eq!(get(h, "EDB-47000").unwrap().exploits[0].id, "47000");
        // Filters.
        let f = search(h, &Query { known_exploited: true, ..Default::default() });
        assert_eq!(f.entries.len(), 2);
        let f = search(h, &Query { query: "jquery".into(), severity: vec!["high".into()], ..Default::default() });
        assert!(f.entries.is_empty());
        // Browsing.
        assert_eq!(products(h, 1), [("jquery:jquery".to_string(), 2)]);
        // A full entry for the agent.
        let t = get(h, "CVE-2021-41773").unwrap().text();
        assert!(t.contains("Affects: apache http_server 2.4.49"), "{t}");
        assert!(t.contains("used in ransomware campaigns"), "{t}");
        assert!(t.contains("Vendor advisory: https://httpd.apache.org/security/vulnerabilities_24.html"), "{t}");
    }

    #[test]
    fn hand_entries_and_changes_outlive_an_update() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        fill(h, &[NVD], KEV, EXPLOITDB).unwrap();
        // A change to an NVD entry: a Metasploit module and a note.
        let c = Change {
            id: "cve-2021-41773".into(),
            exploits: vec![Exploit {
                source: "metasploit".into(),
                id: "exploit/multi/http/apache_normalize_path_rce".into(),
                ..Default::default()
            }],
            notes: "Seen on the staging host's banner.".into(),
            ..Default::default()
        };
        let v = write(h, c, "s1", false).unwrap();
        assert_eq!(v.chats, ["s1"]);
        assert_eq!(v.exploits.len(), 2);
        assert_eq!(
            v.exploits[1].url(),
            "https://www.rapid7.com/db/modules/exploit/multi/http/apache_normalize_path_rce/"
        );
        assert!(v.checked > 0.0);
        // NVD's data stays, under the change.
        assert_eq!(v.severity, "high");
        fill(h, &[NVD], KEV, EXPLOITDB).unwrap();
        assert_eq!(get(h, "CVE-2021-41773").unwrap().notes, "Seen on the staging host's banner.");
        // A new entry with no CVE.
        let a = Change {
            title: "Default admin password in Acme Router firmware".into(),
            severity: "High".into(),
            affected: vec![Affected {
                vendor: "acme".into(),
                product: "router firmware".into(),
                end: "4.2".into(),
                end_excl: true,
                ..Default::default()
            }],
            references: vec![Link {
                url: "https://acme.example/advisories/2024-01".into(),
                kind: "Vendor advisory".into(),
            }],
            ..Default::default()
        };
        let v = write(h, a, YOU, true).unwrap();
        assert_eq!(v.id, "V-0001");
        assert_eq!(v.source, YOU);
        let f = search(h, &Query { query: "acme router 4.1".into(), ..Default::default() });
        assert_eq!(f.entries.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["V-0001"]);
        assert!(search(h, &Query { query: "acme router 4.2".into(), ..Default::default() }).entries.is_empty());
        // Pointers only.
        let bad = Change { id: "V-0001".into(), notes: "```\nimport socket\n```".into(), ..Default::default() };
        assert!(write(h, bad, YOU, false).unwrap_err().contains("never exploit code"));
        let bad = Change {
            id: "V-0001".into(),
            references: vec![Link { url: "javascript:alert(1)".into(), kind: String::new() }],
            ..Default::default()
        };
        assert!(write(h, bad, YOU, false).is_err());
    }

    /// Updates are one at a time in a process: tests that update take turns.
    pub static UPDATES: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn an_update_reads_every_year_then_only_changes() {
        let _turn = UPDATES.lock().unwrap_or_else(|e| e.into_inner());
        struct Fixture(Mutex<Vec<String>>);
        impl Fetch for Fixture {
            fn get(&self, url: &str) -> Result<Box<dyn Read + Send>, String> {
                self.0.lock().unwrap().push(url.to_string());
                let body: Vec<u8> = if url.ends_with(".json.gz") {
                    let text = if url.contains("2020") || url.contains("modified") {
                        NVD
                    } else {
                        r#"{"vulnerabilities":[]}"#
                    };
                    let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
                    e.write_all(text.as_bytes()).unwrap();
                    e.finish().unwrap()
                } else if url.contains("known_exploited") {
                    KEV.as_bytes().to_vec()
                } else if url.contains("exploitdb") {
                    return Err("could not reach exploitdb".into());
                } else {
                    vec![]
                };
                Ok(Box::new(std::io::Cursor::new(body)))
            }
        }
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let f = Fixture(Mutex::new(vec![]));
        let st = update(h, &f, 2021).unwrap();
        let urls = f.0.lock().unwrap().clone();
        assert_eq!(urls.iter().filter(|u| u.contains("nvdcve-2.0-20")).count(), 20, "{urls:?}");
        assert_eq!(st.source("nvd").count, 4);
        assert_eq!(st.source("kev").count, 2);
        // One source failing leaves the others.
        assert!(st.source("exploitdb").error.contains("could not reach"));
        assert!(!st.running);
        assert_eq!(search(h, &Query { query: "jquery 3.4.1".into(), ..Default::default() }).entries.len(), 2);
        // The next update reads only the changes.
        f.0.lock().unwrap().clear();
        update(h, &f, 2021).unwrap();
        let urls = f.0.lock().unwrap().clone();
        assert!(urls.iter().any(|u| u.ends_with("nvdcve-2.0-modified.json.gz")), "{urls:?}");
        assert!(!urls.iter().any(|u| u.ends_with("nvdcve-2.0-2020.json.gz")));
        assert_eq!(search(h, &Query { query: "jquery 3.4.1".into(), ..Default::default() }).entries.len(), 2);
    }
}
