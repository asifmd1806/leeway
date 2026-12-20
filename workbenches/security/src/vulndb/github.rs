//! GitHub's advisory database: the advisories GitHub has reviewed, read from its REST API
//! (<https://docs.github.com/en/rest/security-advisories/global-advisories>), with the packages and version ranges each
//! one affects. They are kept beside NVD's copy:
//!
//! ```text
//! security/vulndb/github/
//!   2024.jsonl          advisories with a CVE, by the year in the CVE id (several advisories can share one)
//!   other.jsonl         advisories with no CVE, under their GHSA id
//!   ids.json            GHSA id -> the entry it is kept under (its CVE, or itself)
//!   state.json          how far the reading has got
//! ```
//!
//! An advisory with a CVE adds its packages, its GitHub link and anything NVD lacks to that CVE's entry; one with no
//! CVE is an entry of its own, under its GHSA id. The first update reads every reviewed advisory, the next ones only
//! those changed since. GitHub lets a reader with no sign-in make 60 requests an hour (100 advisories each), so
//! without one the first reading takes a few updates: each carries on where the last stopped. With the person's own
//! GitHub sign-in (`GITHUB_TOKEN`, `GH_TOKEN`, or the GitHub CLI's) it reads everything at once. The sign-in is only
//! ever sent to api.github.com.

use super::*;
use serde_json::Value;

/// The source's name in the status.
pub const NAME: &str = "github";
/// How many pages are read before they are written down.
const FLUSH_EVERY: usize = 20;
/// The most pages one update reads (a full reading is a few hundred).
const MAX_PAGES: usize = 2000;

/// Where the advisories are read from. Tests point it at their own server.
pub fn url() -> String {
    std::env::var("LEEWAY_GITHUB_ADVISORIES_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://api.github.com/advisories".into())
}

/// Whether `s` is a GHSA id (`GHSA-xxxx-xxxx-xxxx`), in any case.
pub fn is_ghsa(s: &str) -> bool {
    let p: Vec<&str> = s.split('-').collect();
    p.len() == 4
        && p[0].eq_ignore_ascii_case("GHSA")
        && p[1..].iter().all(|x| x.len() == 4 && x.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// A GHSA id the way GitHub writes it: `GHSA-` and the rest in lower case.
pub fn norm_id(s: &str) -> String {
    match s.trim().split_once('-') {
        Some((_, rest)) => format!("GHSA-{}", rest.to_ascii_lowercase()),
        None => s.trim().to_string(),
    }
}

/// GitHub's ecosystem for a package URL's type (`pkg:npm/…` is npm, `pkg:pypi/…` is pip), or empty.
pub fn ecosystem_of_purl(purl: &str) -> &'static str {
    let t = purl.strip_prefix("pkg:").and_then(|r| r.split('/').next()).unwrap_or("").to_ascii_lowercase();
    match t.as_str() {
        "npm" => "npm",
        "pypi" => "pip",
        "maven" => "maven",
        "gem" => "rubygems",
        "golang" => "go",
        "cargo" => "rust",
        "nuget" => "nuget",
        "composer" => "composer",
        "hex" => "erlang",
        "pub" => "pub",
        "swift" => "swift",
        "github" => "actions",
        _ => "",
    }
}

/// An ecosystem as people name it.
pub fn ecosystem_label(e: &str) -> &str {
    match e {
        "npm" => "npm",
        "pip" => "PyPI",
        "maven" => "Maven",
        "rubygems" => "RubyGems",
        "go" => "Go",
        "rust" => "crates.io",
        "nuget" => "NuGet",
        "composer" => "Packagist",
        "erlang" => "Hex",
        "actions" => "GitHub Actions",
        "pub" => "Pub",
        "swift" => "Swift",
        e => e,
    }
}

/// A package's name split into the namespace (kept as the vendor) and the name: `org.apache.logging.log4j:log4j-core`,
/// `@babel/traverse`, `github.com/gin-gonic/gin`; a name with no namespace has an empty vendor.
fn split_package(ecosystem: &str, name: &str) -> (String, String) {
    let sep = if ecosystem == "maven" { ':' } else { '/' };
    match name.rsplit_once(sep) {
        Some((ns, n)) if !ns.is_empty() && !n.is_empty() => (ns.to_string(), n.to_string()),
        _ => (String::new(), name.to_string()),
    }
}

/// The package's whole name again, from a range's vendor and product.
pub fn package_name(a: &Affected) -> String {
    if a.vendor.is_empty() {
        a.product.clone()
    } else {
        format!("{}{}{}", a.vendor, if a.ecosystem == "maven" { ":" } else { "/" }, a.product)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Reading GitHub's answer

#[derive(Deserialize, Default)]
#[serde(default)]
struct Advisory {
    ghsa_id: Option<String>,
    cve_id: Option<String>,
    html_url: Option<String>,
    summary: Option<String>,
    description: Option<String>,
    severity: Option<String>,
    references: Option<Vec<String>>,
    published_at: Option<String>,
    updated_at: Option<String>,
    withdrawn_at: Option<String>,
    vulnerabilities: Option<Vec<Package>>,
    cvss: Option<Cvss>,
    cvss_severities: Option<Severities>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Package {
    package: Option<PackageId>,
    vulnerable_version_range: Option<String>,
    /// A version, or (in older answers) `{"identifier": version}`.
    first_patched_version: Option<Value>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PackageId {
    ecosystem: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Cvss {
    score: Option<f64>,
    vector_string: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Severities {
    cvss_v3: Option<Cvss>,
    cvss_v4: Option<Cvss>,
}

/// A description as plain prose: code blocks and indented code are left out (the database keeps no exploit code),
/// and the rest is one paragraph.
fn prose(md: &str) -> String {
    let mut out: Vec<&str> = vec![];
    let mut fenced = false;
    for line in md.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced || line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }
        let t = t.trim_start_matches('#').trim();
        if !t.is_empty() {
            out.push(t);
        }
    }
    out.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A range as GitHub writes it (`>= 1.0.0, < 1.2.3`, `<= 2.0`, `= 0.4.1`) with the first fixed version.
fn range(ecosystem: &str, name: &str, text: &str, fixed: &str) -> Affected {
    let (vendor, product) = split_package(ecosystem, name);
    let mut a = Affected { vendor, product, ecosystem: ecosystem.to_string(), ..Default::default() };
    let mut understood = true;
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (op, v) = [">=", "<=", ">", "<", "="]
            .iter()
            .find_map(|op| part.strip_prefix(op).map(|v| (*op, v.trim())))
            .unwrap_or(("=", part));
        if v.is_empty() || v.contains(char::is_whitespace) {
            understood = false;
            continue;
        }
        match op {
            ">=" | ">" => {
                a.start = v.to_string();
                a.start_excl = op == ">";
            }
            "<=" | "<" => {
                a.end = v.to_string();
                a.end_excl = op == "<";
            }
            _ => a.version = v.to_string(),
        }
    }
    if !understood {
        a = Affected { text: clip(text.trim(), 120), ..a };
    }
    if !(a.end_excl && a.end == fixed) {
        a.fixed = fixed.to_string();
    }
    for f in [&mut a.vendor, &mut a.product, &mut a.version, &mut a.start, &mut a.end, &mut a.fixed] {
        *f = clip(f.trim(), 120);
    }
    a
}

impl Advisory {
    /// The advisory's GHSA id and the entry it makes, or None for an advisory GitHub withdrew.
    fn into_entry(self) -> Option<Entry> {
        let ghsa = norm_id(self.ghsa_id.as_deref().unwrap_or(""));
        if !is_ghsa(&ghsa) {
            return None;
        }
        if self.withdrawn_at.as_deref().is_some_and(|w| !w.is_empty()) {
            return Some((ghsa, None));
        }
        let cve = self.cve_id.unwrap_or_default().trim().to_ascii_uppercase();
        let id = if is_cve(&cve) { cve } else { ghsa.clone() };
        let severity = match self.severity.unwrap_or_default().to_lowercase().as_str() {
            "moderate" => "medium".to_string(),
            s if SEVERITIES.contains(&s) => s.to_string(),
            _ => String::new(),
        };
        let scored = |c: &Option<Cvss>| {
            c.as_ref().and_then(|c| {
                c.score.filter(|s| *s > 0.0 && *s <= 10.0).map(|s| (s, c.vector_string.clone().unwrap_or_default()))
            })
        };
        let sev = self.cvss_severities.unwrap_or_default();
        let (cvss, vector) = match scored(&sev.cvss_v3).or_else(|| scored(&sev.cvss_v4)).or_else(|| scored(&self.cvss))
        {
            Some((s, v)) => (Some(s), v),
            None => (None, String::new()),
        };
        let mut affected = vec![];
        for p in self.vulnerabilities.unwrap_or_default() {
            let pkg = p.package.unwrap_or_default();
            let (eco, name) = (pkg.ecosystem.unwrap_or_default().to_lowercase(), pkg.name.unwrap_or_default());
            if name.trim().is_empty() {
                continue;
            }
            let fixed = match p.first_patched_version {
                Some(Value::String(s)) => s,
                Some(Value::Object(o)) => o.get("identifier").and_then(Value::as_str).unwrap_or("").to_string(),
                _ => String::new(),
            };
            let a = range(&eco, name.trim(), p.vulnerable_version_range.as_deref().unwrap_or(""), fixed.trim());
            if !affected.contains(&a) {
                affected.push(a);
            }
        }
        let html = self.html_url.unwrap_or_else(|| format!("https://github.com/advisories/{ghsa}"));
        let mut references = vec![Link { url: html.clone(), kind: "GitHub advisory".into() }];
        for r in self.references.unwrap_or_default() {
            let r = r.trim().to_string();
            if references.len() >= MAX_REFS {
                break;
            }
            let web = (r.starts_with("https://") || r.starts_with("http://"))
                && r.len() <= 500
                && !r.contains(char::is_whitespace);
            if web
                && !r.contains("nvd.nist.gov/")
                && !r.starts_with("https://github.com/advisories/")
                && !references.iter().any(|l| l.url == r)
            {
                references.push(Link { url: r, kind: String::new() });
            }
        }
        let day = |s: Option<String>| s.map(|s| s.get(..10).unwrap_or(&s).to_string()).unwrap_or_default();
        Some((
            ghsa.clone(),
            Some(Vuln {
                id,
                title: clip(self.summary.unwrap_or_default().trim(), 200),
                summary: clip(&prose(self.description.as_deref().unwrap_or("")), MAX_SUMMARY),
                severity,
                cvss,
                vector,
                published: day(self.published_at),
                modified: day(self.updated_at),
                affected: squeeze(affected).into_iter().take(MAX_RANGES).collect(),
                references,
                ghsa: vec![ghsa],
                source: NAME.into(),
                ..Default::default()
            }),
        ))
    }
}

/// An advisory's GHSA id and the entry it makes.
type Entry = (String, Option<Vuln>);

/// The advisories in one of GitHub's pages, and the latest `updated_at` among them.
fn read_page(body: &str) -> Result<(Vec<Entry>, String), String> {
    let list: Vec<Advisory> =
        serde_json::from_str(body).map_err(|e| format!("GitHub's advisories aren't the JSON they should be: {e}"))?;
    let latest = list.iter().filter_map(|a| a.updated_at.clone()).max().unwrap_or_default();
    Ok((list.into_iter().filter_map(Advisory::into_entry).collect(), latest))
}

// ---------------------------------------------------------------------------------------------------------------
// The files

fn gdir(home: &Path) -> PathBuf {
    dir(home).join("github")
}

/// The file an entry's advisories are kept in.
fn file_of(home: &Path, id: &str) -> PathBuf {
    if is_cve(id) {
        gdir(home).join(format!("{}.jsonl", shard_of(id)))
    } else {
        gdir(home).join("other.jsonl")
    }
}

fn files(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(gdir(home))
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect())
        .unwrap_or_default();
    out.sort();
    out
}

fn read_file(p: &Path, want: &dyn Fn(&str) -> bool) -> Vec<Vuln> {
    let Ok(f) = std::fs::File::open(p) else {
        return vec![];
    };
    BufReader::new(f)
        .lines()
        .map_while(Result::ok)
        .filter(|l| line_id(l).is_some_and(want))
        .filter_map(|l| serde_json::from_str(&l).ok())
        .collect()
}

/// Every advisory kept, for the product index.
pub(super) fn all(home: &Path) -> Vec<Vuln> {
    files(home).iter().flat_map(|p| read_file(p, &|_| true)).collect()
}

/// How far the reading has got.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// The latest `updated_at` read; the next update asks for what changed since.
    since: String,
    /// Every advisory up to `since` has been read.
    complete: bool,
}

static IDS: std::sync::LazyLock<Cached<BTreeMap<String, String>>> = std::sync::LazyLock::new(Default::default);

fn ids(home: &Path) -> Arc<BTreeMap<String, String>> {
    cached(&IDS, gdir(home).join("ids.json"))
}

/// The entry a GHSA id is kept under (its CVE, or itself), when GitHub has it.
pub fn alias(home: &Path, ghsa: &str) -> Option<String> {
    ids(home).get(&norm_id(ghsa)).cloned()
}

/// How many advisories are kept.
pub fn count(home: &Path) -> usize {
    ids(home).len()
}

/// The advisories kept for each of these entry ids (CVEs, or GHSA ids of advisories with no CVE).
pub(super) fn records(home: &Path, ids: &[String]) -> HashMap<String, Vec<Vuln>> {
    let mut by_file: BTreeMap<PathBuf, HashSet<&str>> = BTreeMap::new();
    for id in ids {
        if is_cve(id) || is_ghsa(id) {
            by_file.entry(file_of(home, id)).or_default().insert(id.as_str());
        }
    }
    let mut out: HashMap<String, Vec<Vuln>> = HashMap::new();
    for (p, want) in by_file {
        if !p.is_file() {
            continue;
        }
        for v in read_file(&p, &|id| want.contains(id)) {
            out.entry(v.id.clone()).or_default().push(v);
        }
    }
    out
}

/// Adds what GitHub's advisory says to an entry: its GHSA id and link, its packages, and what the entry lacks.
pub(super) fn merge(base: &mut Vuln, g: &Vuln) {
    for id in &g.ghsa {
        if !base.ghsa.contains(id) {
            base.ghsa.push(id.clone());
        }
    }
    let fill = |b: &mut String, v: &String| {
        if b.is_empty() {
            *b = v.clone();
        }
    };
    fill(&mut base.title, &g.title);
    fill(&mut base.summary, &g.summary);
    fill(&mut base.published, &g.published);
    fill(&mut base.modified, &g.modified);
    if base.severity.is_empty() {
        base.severity = g.severity.clone();
        base.cvss = g.cvss;
        base.vector = g.vector.clone();
    }
    for a in &g.affected {
        if !base.affected.contains(a) {
            base.affected.push(a.clone());
        }
    }
    // GitHub's own page first among the references, so it is there to cite.
    let mut at = base.references.iter().take_while(|l| l.kind == "GitHub advisory").count();
    for l in &g.references {
        // The same page, written with or without a closing slash.
        let same = |x: &str| x.trim_end_matches('/').eq_ignore_ascii_case(l.url.trim_end_matches('/'));
        if base.references.iter().any(|x| same(&x.url)) {
            continue;
        }
        if l.kind == "GitHub advisory" {
            base.references.insert(at, l.clone());
            at += 1;
        } else if base.references.len() < MAX_REFS + at {
            base.references.push(l.clone());
        }
    }
}

/// An entry made from GitHub's advisories alone (a CVE NVD hasn't got, or an advisory with no CVE).
pub(super) fn entry(id: &str, recs: &[Vuln]) -> Option<Vuln> {
    let first = recs.first()?;
    let mut v = Vuln { id: id.to_string(), source: NAME.into(), ..Default::default() };
    // The newest advisory's words first.
    let mut recs: Vec<&Vuln> = recs.iter().collect();
    recs.sort_by(|a, b| b.modified.cmp(&a.modified));
    for r in recs {
        merge(&mut v, r);
    }
    if v.title.is_empty() {
        v.title = first.title.clone();
    }
    Some(v)
}

/// Writes a batch of read advisories: each replaces what was kept for its GHSA id; a withdrawn one is taken out.
fn apply(home: &Path, ids: &mut BTreeMap<String, String>, batch: BTreeMap<String, Option<Vuln>>) -> Result<(), String> {
    let mut drop: BTreeMap<PathBuf, HashSet<String>> = BTreeMap::new();
    let mut add: BTreeMap<PathBuf, Vec<Vuln>> = BTreeMap::new();
    for (g, v) in batch {
        if let Some(old) = ids.remove(&g) {
            drop.entry(file_of(home, &old)).or_default().insert(g.clone());
        }
        if let Some(v) = v {
            let p = file_of(home, &v.id);
            drop.entry(p.clone()).or_default().insert(g.clone());
            ids.insert(g, v.id.clone());
            add.entry(p).or_default().push(v);
        }
    }
    let paths: BTreeSet<PathBuf> = drop.keys().chain(add.keys()).cloned().collect();
    for p in paths {
        let gone = drop.remove(&p).unwrap_or_default();
        let mut list: Vec<Vuln> =
            read_file(&p, &|_| true).into_iter().filter(|v| !v.ghsa.iter().any(|g| gone.contains(g))).collect();
        list.extend(add.remove(&p).unwrap_or_default());
        list.sort_by(|a, b| {
            (year_of(&a.id), a.id.rsplit('-').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0), &a.id).cmp(&(
                year_of(&b.id),
                b.id.rsplit('-').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0),
                &b.id,
            ))
        });
        let mut bytes = vec![];
        for v in &list {
            serde_json::to_writer(&mut bytes, v).map_err(|e| e.to_string())?;
            bytes.push(b'\n');
        }
        write_file(&p, &bytes)?;
    }
    write_json(&gdir(home).join("ids.json"), ids)
}

// ---------------------------------------------------------------------------------------------------------------
// Updating

/// One page of GitHub's answer.
#[derive(Default)]
pub struct Page {
    pub body: String,
    /// The next page's address (from the `Link` header).
    pub next: Option<String>,
    /// GitHub's limit on requests was reached: nothing was read.
    pub limited: bool,
    /// GitHub didn't accept the sign-in.
    pub unauthorized: bool,
}

/// The `rel="next"` address in a `Link` header.
pub fn next_link(link: &str) -> Option<String> {
    link.split(',')
        .find(|p| p.contains("rel=\"next\""))
        .and_then(|p| Some(p.split_once('<')?.1.split_once('>')?.0.trim().to_string()))
}

/// The person's own GitHub sign-in, when they have one: `GITHUB_TOKEN` or `GH_TOKEN`, or what the GitHub CLI (`gh`)
/// is signed in with. Never stored.
pub fn token() -> Option<String> {
    for k in ["GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(t) = std::env::var(k) {
            if !t.trim().is_empty() {
                return Some(t.trim().to_string());
            }
        }
    }
    let gh = leeway_core::util::on_path("gh")?;
    let mut child = std::process::Command::new(gh)
        .args(["auth", "token", "--hostname", "github.com"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let t = out.trim();
    (!t.is_empty() && !t.contains(char::is_whitespace)).then(|| t.to_string())
}

/// Whether a sign-in may be sent to this address: only GitHub's own API, over https.
pub fn signs_in(url: &str) -> bool {
    url.starts_with("https://api.github.com/")
}

/// What an update did.
pub struct Done {
    pub count: usize,
    /// Every advisory was read; otherwise GitHub's limit stopped it and the next update carries on.
    pub complete: bool,
}

fn first_url(base: &str, since: &str, whole_days: bool) -> String {
    let mut u = format!("{base}?type=reviewed&sort=updated&direction=asc&per_page=100");
    if !since.is_empty() {
        let since =
            if whole_days { since.get(..10).unwrap_or(since).to_string() } else { since.replace('Z', "+00:00") };
        let enc: String = since
            .chars()
            .map(|c| match c {
                ':' => "%3A".to_string(),
                '+' => "%2B".to_string(),
                c => c.to_string(),
            })
            .collect();
        u.push_str(&format!("&updated=%3E%3D{enc}"));
    }
    u
}

/// Reads the advisories changed since the last update (all of them the first time), until GitHub's limit stops it.
pub(super) fn update(home: &Path, fetch: &dyn Fetch, step: &mut dyn FnMut(String)) -> Result<Done, String> {
    let state_path = gdir(home).join("state.json");
    let state: State = read_json(&state_path);
    let mut ids: BTreeMap<String, String> = read_json(&gdir(home).join("ids.json"));
    let base = url();
    let origin: String = base.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    let mut token = if signs_in(&base) { token() } else { None };
    let mut url = first_url(&base, &state.since, false);
    let mut whole_days = false;
    let mut pending: BTreeMap<String, Option<Vuln>> = BTreeMap::new();
    let mut latest = state.since.clone();
    let mut read = 0usize;
    let mut pages = 0usize;
    let mut complete = false;
    let flush = |pending: &mut BTreeMap<String, Option<Vuln>>,
                 ids: &mut BTreeMap<String, String>,
                 latest: &str,
                 complete: bool|
     -> Result<(), String> {
        if !pending.is_empty() {
            apply(home, ids, std::mem::take(pending))?;
        }
        write_json(&state_path, &State { since: latest.to_string(), complete })
    };
    let res: Result<(), String> = loop {
        step(format!("GitHub's advisories ({read} read)"));
        let page = match fetch.page(&url, token.as_deref().filter(|_| signs_in(&url))) {
            Ok(p) => p,
            // GitHub may not take a time in `updated`: ask by whole days instead (the boundary day is read again).
            Err(e) if pages == 0 && !whole_days && !state.since.is_empty() && e.contains("422") => {
                whole_days = true;
                url = first_url(&base, &state.since, true);
                continue;
            }
            Err(e) => break Err(e),
        };
        if page.unauthorized {
            if token.take().is_some() {
                continue;
            }
            break Err("GitHub refused the request".into());
        }
        if page.limited {
            break Ok(());
        }
        let (list, last) = match read_page(&page.body) {
            Ok(x) => x,
            Err(e) => break Err(e),
        };
        read += list.len();
        if last > latest {
            latest = last;
        }
        for (g, v) in list {
            pending.insert(g, v);
        }
        pages += 1;
        match page.next {
            Some(n) if n.starts_with(&origin) && pages < MAX_PAGES => url = n,
            _ => {
                complete = true;
                break Ok(());
            }
        }
        if pages.is_multiple_of(FLUSH_EVERY) {
            if let Err(e) = flush(&mut pending, &mut ids, &latest, false) {
                break Err(e);
            }
        }
    };
    // What was read is kept, whatever stopped the reading.
    let kept = flush(&mut pending, &mut ids, &latest, complete);
    res?;
    kept?;
    Ok(Done { count: ids.len(), complete })
}

/// Writes GitHub's pages the way [`update`] would, from text already in hand. For tests and fixtures.
pub fn fill(home: &Path, pages: &[&str]) -> Result<(), String> {
    let mut ids: BTreeMap<String, String> = read_json(&gdir(home).join("ids.json"));
    let mut batch = BTreeMap::new();
    for p in pages {
        for (g, v) in read_page(p)?.0 {
            batch.insert(g, v);
        }
    }
    apply(home, &mut ids, batch)?;
    write_json(&gdir(home).join("state.json"), &State { since: String::new(), complete: true })?;
    build_index(home)?;
    let mut st = status(home);
    let mut s = st.source(NAME);
    s.updated = now();
    s.count = ids.len();
    st.set(s);
    save_status(home, &st);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{EXPLOITDB, KEV, NVD};
    use super::*;
    use std::sync::Mutex;

    /// jQuery's advisory (CVE NVD has), Log4Shell (a CVE NVD's copy lacks), one with no CVE, and a withdrawn one.
    pub const PAGE: &str = r#"[
      {"ghsa_id":"GHSA-jpcq-cgw6-v4j6","cve_id":"CVE-2020-11023","html_url":"https://github.com/advisories/GHSA-jpcq-cgw6-v4j6",
       "summary":"Potential XSS vulnerability in jQuery","description":"Impact:\nPassing HTML containing `<option>` elements...\n```js\n$('<option>').appendTo(x)\n```\nPatched in 3.5.0.",
       "type":"reviewed","severity":"medium","references":["https://nvd.nist.gov/vuln/detail/CVE-2020-11023","https://blog.jquery.com/2020/04/10/jquery-3-5-0-released"],
       "published_at":"2020-04-29T22:18:55Z","updated_at":"2024-01-02T10:00:00Z","withdrawn_at":null,
       "vulnerabilities":[{"package":{"ecosystem":"npm","name":"jquery"},"vulnerable_version_range":">= 1.0.3, < 3.5.0","first_patched_version":"3.5.0"},
                          {"package":{"ecosystem":"nuget","name":"jQuery"},"vulnerable_version_range":">= 1.0.3, < 3.5.0","first_patched_version":{"identifier":"3.5.0"}}],
       "cvss":null,"cvss_severities":{"cvss_v3":{"vector_string":"CVSS:3.1/AV:N/AC:H","score":6.9},"cvss_v4":{"vector_string":null,"score":0.0}}},
      {"ghsa_id":"GHSA-jfh8-c2jp-5v3q","cve_id":"CVE-2021-44228","html_url":"https://github.com/advisories/GHSA-jfh8-c2jp-5v3q",
       "summary":"Remote code injection in Log4j","description":"Apache Log4j2 JNDI features do not protect against attacker controlled LDAP endpoints.",
       "type":"reviewed","severity":"critical","references":[],"published_at":"2021-12-10T00:40:56Z","updated_at":"2024-02-01T00:00:00Z",
       "vulnerabilities":[{"package":{"ecosystem":"maven","name":"org.apache.logging.log4j:log4j-core"},"vulnerable_version_range":">= 2.0-beta9, < 2.15.0","first_patched_version":"2.15.0"}],
       "cvss_severities":{"cvss_v3":{"vector_string":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","score":10.0}}},
      {"ghsa_id":"GHSA-AAAA-bbbb-cccc","cve_id":null,"summary":"Path traversal in examplepkg",
       "description":"examplepkg before 2.1.0 lets a crafted name escape the upload folder.","type":"reviewed","severity":"high",
       "updated_at":"2024-03-01T00:00:00Z","vulnerabilities":[{"package":{"ecosystem":"pip","name":"examplepkg"},"vulnerable_version_range":"< 2.1.0","first_patched_version":"2.1.0"}]},
      {"ghsa_id":"GHSA-wwww-xxxx-yyyy","cve_id":null,"summary":"Gone","withdrawn_at":"2024-01-01T00:00:00Z","updated_at":"2024-03-02T00:00:00Z","vulnerabilities":[]}
    ]"#;

    #[test]
    fn ranges_read_the_way_github_writes_them() {
        let a = range("npm", "@babel/traverse", ">= 7.0.0, < 7.23.2", "7.23.2");
        assert_eq!(
            (a.vendor.as_str(), a.product.as_str(), a.versions(), a.fixed_in()),
            ("@babel", "traverse", "7.0.0 to before 7.23.2".to_string(), "7.23.2".to_string())
        );
        assert!(a.fixed.is_empty());
        assert_eq!(a.name(), "@babel/traverse (npm)");
        let a = range("maven", "org.apache.logging.log4j:log4j-core", "<= 2.14.1", "2.15.0");
        assert_eq!(
            (a.vendor.as_str(), a.product.as_str(), a.fixed_in()),
            ("org.apache.logging.log4j", "log4j-core", "2.15.0".to_string())
        );
        assert_eq!(a.name(), "org.apache.logging.log4j:log4j-core (Maven)");
        assert!(a.covers("2.14.1") && !a.covers("2.15.0"));
        let a = range("pip", "django", "= 4.2.1", "");
        assert!(a.covers("4.2.1") && !a.covers("4.2.2"));
        assert_eq!(range("go", "github.com/gin-gonic/gin", "< 1.9.1", "").vendor, "github.com/gin-gonic");
        assert_eq!(range("pip", "x", "whatever this is", "").versions(), "whatever this is");
        assert_eq!(next_link(r#"<https://api.github.com/advisories?after=Y2>; rel="next", <https://api.github.com/advisories?before=Y1>; rel="prev""#).as_deref(), Some("https://api.github.com/advisories?after=Y2"));
        assert_eq!(ecosystem_of_purl("pkg:pypi/django@4.2"), "pip");
        assert!(is_ghsa("ghsa-jfh8-C2JP-5v3q") && !is_ghsa("GHSA-1"));
        assert_eq!(norm_id("ghsa-JFH8-c2jp-5v3q"), "GHSA-jfh8-c2jp-5v3q");
    }

    #[test]
    fn advisories_join_the_cves_and_stand_alone_without_one() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        super::super::fill(h, &[NVD], KEV, EXPLOITDB).unwrap();
        fill(h, &[PAGE]).unwrap();
        assert_eq!(status(h).source(NAME).count, 3);

        // NVD's entry gains GitHub's advisory, its link first, and the packages.
        let v = get(h, "CVE-2020-11023").unwrap();
        assert_eq!(v.source, "nvd");
        assert_eq!(v.ghsa, ["GHSA-jpcq-cgw6-v4j6"]);
        assert_eq!(v.references[0].url, "https://github.com/advisories/GHSA-jpcq-cgw6-v4j6");
        assert_eq!(v.references[0].kind, "GitHub advisory");
        assert_eq!(v.references.iter().filter(|r| r.url.contains("blog.jquery.com")).count(), 1, "{:?}", v.references);
        assert!(v.affected.iter().any(|a| a.name() == "jquery (npm)"), "{:?}", v.affected);
        assert!(v.affected.iter().any(|a| a.name() == "jQuery (NuGet)" && a.fixed_in() == "3.5.0"));
        assert!(v.known_exploited.is_some());
        assert!(v.text().contains("GitHub advisories: GHSA-jpcq-cgw6-v4j6"), "{}", v.text());
        // The GHSA id finds the same entry, in any case.
        assert_eq!(get(h, "ghsa-JPCQ-cgw6-v4j6").unwrap().id, "CVE-2020-11023");
        assert_eq!(
            search(h, &Query { query: "GHSA-jpcq-cgw6-v4j6".into(), ..Default::default() }).entries[0].id,
            "CVE-2020-11023"
        );

        // A CVE NVD's copy lacks is GitHub's entry, found by package and version.
        let f = search(h, &Query { query: "log4j-core 2.14.1".into(), ..Default::default() });
        assert_eq!(f.entries.len(), 1);
        let l = &f.entries[0];
        assert_eq!(
            (l.id.as_str(), l.source.as_str(), l.severity.as_str(), l.cvss),
            ("CVE-2021-44228", "github", "critical", Some(10.0))
        );
        assert_eq!(l.headline(), "Remote code injection in Log4j");
        assert!(search(h, &Query { query: "log4j-core 2.15.0".into(), ..Default::default() }).entries.is_empty());

        // One with no CVE stands under its GHSA id; its description keeps no code.
        let e = get(h, "GHSA-aaaa-bbbb-cccc").unwrap();
        assert_eq!((e.severity.as_str(), e.fixed()), ("high", vec!["2.1.0".to_string()]));
        assert_eq!(
            search(h, &Query { query: "examplepkg 2.0".into(), ..Default::default() }).entries[0].id,
            "GHSA-aaaa-bbbb-cccc"
        );
        assert!(!get(h, "CVE-2020-11023").unwrap().summary.contains("appendTo"));
        assert!(get(h, "GHSA-wwww-xxxx-yyyy").is_err());

        // An SBOM's component matches in its own registry only.
        let ask = |purl: &str| {
            ("org.apache.logging.log4j".to_string(), "log4j-core".to_string(), "2.14.1".to_string(), purl.to_string())
        };
        let found = for_components(
            h,
            &[ask("pkg:maven/org.apache.logging.log4j/log4j-core@2.14.1"), ask("pkg:npm/log4j-core@2.14.1"), ask("")],
        );
        assert_eq!(found.iter().map(Vec::len).collect::<Vec<_>>(), [1, 0, 1]);
        let jq = for_components(h, &[(String::new(), "jquery".into(), "3.4.1".into(), "pkg:npm/jquery@3.4.1".into())]);
        assert!(jq[0].iter().any(|v| v.id == "CVE-2020-11023"));

        // A change by hand to GitHub's entry outlives the next reading.
        write(
            h,
            Change { id: "CVE-2021-44228".into(), notes: "Seen on the billing service.".into(), ..Default::default() },
            YOU,
            false,
        )
        .unwrap();
        fill(h, &[PAGE]).unwrap();
        assert_eq!(get(h, "CVE-2021-44228").unwrap().notes, "Seen on the billing service.");
    }

    #[test]
    fn an_update_reads_page_by_page_and_carries_on_after_the_limit() {
        // Two pages, then GitHub's limit; the next update asks from the last change read.
        struct Gh(Mutex<Vec<(String, bool)>>, Mutex<usize>);
        impl Fetch for Gh {
            fn get(&self, url: &str) -> Result<Box<dyn Read + Send>, String> {
                Err(format!("could not reach {url}"))
            }
            fn page(&self, url: &str, token: Option<&str>) -> Result<Page, String> {
                self.0.lock().unwrap().push((url.to_string(), token.is_some()));
                let mut left = self.1.lock().unwrap();
                if *left == 0 {
                    return Ok(Page { limited: true, ..Default::default() });
                }
                *left -= 1;
                let all: Vec<Value> = serde_json::from_str(PAGE).unwrap();
                let (body, next) = if url.contains("after=2") {
                    (&all[2..], None)
                } else {
                    (&all[..2], Some("http://127.0.0.1:1/advisories?after=2".to_string()))
                };
                Ok(Page { body: serde_json::to_string(body).unwrap(), next, ..Default::default() })
            }
        }
        let _turn = super::super::tests::UPDATES.lock().unwrap_or_else(|e| e.into_inner());
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        std::env::set_var("LEEWAY_GITHUB_ADVISORIES_URL", "http://127.0.0.1:1/advisories");
        let f = Gh(Mutex::new(vec![]), Mutex::new(1));
        let st = super::super::update(h, &f, 2021).unwrap();
        let g = st.source(NAME);
        assert!(g.partial && g.error.is_empty(), "{g:?}");
        assert_eq!(g.count, 2);
        let urls = f.0.lock().unwrap().clone();
        assert!(urls[0].0.ends_with("?type=reviewed&sort=updated&direction=asc&per_page=100"), "{urls:?}");
        // No sign-in is sent anywhere but GitHub's API.
        assert!(urls.iter().all(|(_, t)| !t));
        assert!(!due(h));
        // The next update starts from the last change it read, and finishes.
        f.0.lock().unwrap().clear();
        *f.1.lock().unwrap() = 5;
        let st = super::super::update(h, &f, 2021).unwrap();
        let g = st.source(NAME);
        assert!(!g.partial && g.error.is_empty(), "{g:?}");
        assert_eq!(g.count, 3);
        let urls = f.0.lock().unwrap().clone();
        assert!(urls[0].0.ends_with("&updated=%3E%3D2024-02-01T00%3A00%3A00%2B00%3A00"), "{urls:?}");
        assert_eq!(search(h, &Query { query: "examplepkg".into(), ..Default::default() }).entries.len(), 1);
        std::env::remove_var("LEEWAY_GITHUB_ADVISORIES_URL");
    }
}
