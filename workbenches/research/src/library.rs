//! The Library: every paper the person (or the agent) added, one library for all projects, kept in Leeway's home
//! folder. Each project pins the papers it cares about; the app lists the pinned ones first.
//!
//! ```text
//! ~/.leeway/library/library.json   {"papers": [Paper, ...]}, newest last
//! ~/.leeway/library/pdfs/<id>.pdf  the paper's PDF, when there is one
//! ~/.leeway/library/notes/<id>.json {"notes": [Note, ...]}: the person's own notes and highlights, made in the viewer
//! ```
//!
//! The app and the agent's tools both change these files, so each change holds a lock (a `.lock` folder) and
//! writes through a temporary file.

use leeway_core::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Larger PDFs are not kept (the viewer shows up to 64 MB).
pub const PDF_LIMIT: u64 = 64 * 1024 * 1024;

/// One paper.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Paper {
    pub id: String,
    pub title: String,
    pub authors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    /// The journal, conference or preprint server.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub venue: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arxiv: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub doi: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// The BibTeX key it is cited by.
    pub key: String,
    /// `arxiv`, `doi`, `pdf` (the person's own PDF) or `manual`.
    pub source: String,
    pub added: f64,
    /// Whether `pdfs/<id>.pdf` is there.
    pub pdf: bool,
    /// The projects that pinned it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
}

/// A note or highlight the person made on a paper.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Note {
    pub id: String,
    /// 1-based; 0 for a note on the paper as a whole.
    pub page: u32,
    /// The text it was made on, if any.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub quote: String,
    /// What the person wrote; empty for a plain highlight.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    pub created: f64,
}

/// What is known about a paper before it is added.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Details {
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<u32>,
    pub venue: String,
    pub arxiv: String,
    pub doi: String,
    pub url: String,
}

/// The library's folder: `<home>/library`.
pub fn dir(home: &Path) -> PathBuf {
    home.join("library")
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
    papers: Vec<Paper>,
}

fn file(home: &Path) -> PathBuf {
    dir(home).join("library.json")
}

pub fn pdf_path(home: &Path, id: &str) -> PathBuf {
    dir(home).join("pdfs").join(format!("{id}.pdf"))
}

fn notes_path(home: &Path, id: &str) -> PathBuf {
    dir(home).join("notes").join(format!("{id}.json"))
}

fn valid_id(id: &str) -> Result<(), String> {
    if !id.is_empty()
        && id.len() <= 80
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && !id.starts_with('.')
    {
        Ok(())
    } else {
        Err(format!("{id:?} is not a paper in the library"))
    }
}

/// Every paper, newest last.
pub fn papers(home: &Path) -> Vec<Paper> {
    std::fs::read_to_string(file(home))
        .ok()
        .and_then(|t| serde_json::from_str::<File>(&t).ok())
        .map(|f| f.papers)
        .unwrap_or_default()
}

pub fn get(home: &Path, id: &str) -> Result<Paper, String> {
    papers(home).into_iter().find(|p| p.id == id).ok_or_else(|| format!("{id:?} is not a paper in the library"))
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("can't make {}: {e}", parent.display()))?;
    let tmp =
        parent.join(format!(".{}.{}.tmp", path.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("can't write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("can't write {}: {e}", path.display()))
}

/// Run `f` holding the library's lock.
fn locked<T>(home: &Path, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    lock_in(&dir(home), "the library", f)
}

/// Run `f` holding the lock of folder `d` (made when missing), which keeps `what`. A lock older than 30 seconds is
/// taken as left behind by a crash.
pub(crate) fn lock_in<T>(d: &Path, what: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::fs::create_dir_all(d).map_err(|e| format!("can't make {}: {e}", d.display()))?;
    let lock = d.join(".lock");
    let start = std::time::Instant::now();
    loop {
        match std::fs::create_dir(&lock) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = std::fs::metadata(&lock)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|a| a > Duration::from_secs(30));
                if stale {
                    let _ = std::fs::remove_dir(&lock);
                } else if start.elapsed() > Duration::from_secs(10) {
                    return Err(format!("{what} is busy; try again"));
                } else {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            Err(e) => return Err(format!("can't lock {what}: {e}")),
        }
    }
    let r = f();
    let _ = std::fs::remove_dir(&lock);
    r
}

fn change<T>(home: &Path, f: impl FnOnce(&mut Vec<Paper>) -> Result<T, String>) -> Result<T, String> {
    locked(home, || {
        let mut list = papers(home);
        let out = f(&mut list)?;
        let text = serde_json::to_string_pretty(&File { papers: list }).map_err(|e| e.to_string())?;
        write_atomic(&file(home), text.as_bytes())?;
        Ok(out)
    })
}

fn new_id(arxiv: &str) -> String {
    if !arxiv.is_empty() {
        return format!("arxiv-{}", arxiv.replace('/', "_"));
    }
    let t = now();
    let nanos =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    format!("p-{}-{:06x}", t as u64, (nanos ^ std::process::id()) & 0xffffff)
}

/// A BibTeX key: the first author's family name, the year and the title's first long word ("vaswani2017attention").
fn make_key(d: &Details, taken: &[String]) -> String {
    let family = d.authors.first().map(|a| family_name(a)).unwrap_or_default();
    let clean = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
    let word = d
        .title
        .split_whitespace()
        .map(clean)
        .find(|w| w.len() > 3 && !["with", "from", "that", "this", "into", "towards", "toward"].contains(&w.as_str()))
        .unwrap_or_default();
    let mut base = format!("{}{}{}", clean(&family), d.year.map(|y| y.to_string()).unwrap_or_default(), word);
    if base.is_empty() {
        base = "paper".into();
    }
    let mut key = base.clone();
    let mut n = 0u8;
    while taken.contains(&key) {
        key = format!("{base}{}", (b'a' + n % 26) as char);
        n += 1;
        if n > 26 {
            key = format!("{base}{n}");
        }
    }
    key
}

fn family_name(author: &str) -> String {
    let a = author.trim();
    if let Some((family, _)) = a.split_once(',') {
        return family.trim().to_string();
    }
    a.split_whitespace().last().unwrap_or("").to_string()
}

/// The library entry that is the same paper as `d` (same arXiv id or DOI), if there is one.
fn same(list: &[Paper], d: &Details) -> Option<usize> {
    list.iter().position(|p| {
        (!d.arxiv.is_empty() && p.arxiv.eq_ignore_ascii_case(&d.arxiv))
            || (!d.doi.is_empty() && p.doi.eq_ignore_ascii_case(&d.doi))
    })
}

/// Add a paper, with its PDF when given, and pin it in `pin` (a project id) when given. A paper already in the
/// library (same arXiv id or DOI) is kept, and gets the PDF and the pin. Returns the paper and whether it was new.
pub fn add(
    home: &Path,
    d: Details,
    source: &str,
    pdf: Option<&[u8]>,
    pin: Option<&str>,
) -> Result<(Paper, bool), String> {
    add_inner(home, d, source, pdf, pin, true)
}

/// Import from alphaXiv. A match (arXiv ID or DOI) is only opened, not changed.
/// Keep the duplicate check and conditional insertion inside the same library lock.
pub fn import_alphaxiv(home: &Path, d: Details, pin: Option<&str>) -> Result<(Paper, bool), String> {
    add_inner(home, d, "alphaxiv", None, pin, false)
}

fn add_inner(
    home: &Path,
    mut d: Details,
    source: &str,
    pdf: Option<&[u8]>,
    pin: Option<&str>,
    update_existing: bool,
) -> Result<(Paper, bool), String> {
    d.title = d.title.split_whitespace().collect::<Vec<_>>().join(" ");
    d.authors = d
        .authors
        .iter()
        .map(|a| a.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|a| !a.is_empty())
        .collect();
    if d.title.is_empty() {
        return Err("a paper needs a title".into());
    }
    if let Some(b) = pdf {
        if !is_pdf(b) {
            return Err("that file isn't a PDF".into());
        }
    }
    let (paper, fresh) = change(home, |list| {
        if let Some(i) = same(list, &d) {
            let p = &mut list[i];
            if update_existing {
                if let Some(pin) = pin.filter(|p| !p.is_empty()) {
                    if !p.pins.iter().any(|x| x == pin) {
                        p.pins.push(pin.to_string());
                    }
                }
                p.pdf |= pdf.is_some();
            }
            return Ok((p.clone(), false));
        }
        let taken: Vec<String> = list.iter().map(|p| p.key.clone()).collect();
        let mut id = new_id(&d.arxiv);
        while list.iter().any(|p| p.id == id) {
            id = new_id("");
        }
        let p = Paper {
            id,
            key: make_key(&d, &taken),
            title: d.title.clone(),
            authors: d.authors.clone(),
            year: d.year,
            venue: d.venue.trim().to_string(),
            arxiv: d.arxiv.clone(),
            doi: d.doi.clone(),
            url: d.url.clone(),
            source: source.to_string(),
            added: now(),
            pdf: pdf.is_some(),
            pins: pin.filter(|p| !p.is_empty()).map(|p| vec![p.to_string()]).unwrap_or_default(),
        };
        list.push(p.clone());
        Ok((p, true))
    })?;
    if let Some(b) = pdf {
        write_atomic(&pdf_path(home, &paper.id), b)?;
    }
    Ok((paper, fresh))
}

fn is_pdf(b: &[u8]) -> bool {
    b.windows(5).take(1024).any(|w| w == b"%PDF-")
}

/// Change a paper's details (title, authors, year, venue; empty values are kept as they are only for the title).
pub fn edit(home: &Path, id: &str, d: Details) -> Result<Paper, String> {
    valid_id(id)?;
    change(home, |list| {
        let p = list.iter_mut().find(|p| p.id == id).ok_or_else(|| format!("{id:?} is not a paper in the library"))?;
        let title = d.title.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title.is_empty() {
            p.title = title;
        }
        p.authors = d.authors.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
        p.year = d.year;
        p.venue = d.venue.trim().to_string();
        Ok(p.clone())
    })
}

/// Keep a PDF for a paper that has none (or replace its PDF).
pub fn set_pdf(home: &Path, id: &str, bytes: &[u8]) -> Result<Paper, String> {
    valid_id(id)?;
    if !is_pdf(bytes) {
        return Err("that file isn't a PDF".into());
    }
    change(home, |list| {
        let p = list.iter_mut().find(|p| p.id == id).ok_or_else(|| format!("{id:?} is not a paper in the library"))?;
        write_atomic(&pdf_path(home, id), bytes)?;
        p.pdf = true;
        Ok(p.clone())
    })
}

/// Attach a downloaded PDF only if the paper has no PDF now. A concurrent user upload wins
/// instead of being overwritten by an alphaXiv import.
pub fn set_pdf_if_missing(home: &Path, id: &str, bytes: &[u8]) -> Result<Paper, String> {
    valid_id(id)?;
    if !is_pdf(bytes) {
        return Err("that file isn't a PDF".into());
    }
    change(home, |list| {
        let p = list.iter_mut().find(|p| p.id == id).ok_or_else(|| format!("{id:?} is not a paper in the library"))?;
        if !p.pdf {
            write_atomic(&pdf_path(home, id), bytes)?;
            p.pdf = true;
        }
        Ok(p.clone())
    })
}

/// Take a paper out of the library, with its PDF and notes.
pub fn remove(home: &Path, id: &str) -> Result<(), String> {
    valid_id(id)?;
    change(home, |list| {
        let n = list.len();
        list.retain(|p| p.id != id);
        if list.len() == n {
            return Err(format!("{id:?} is not a paper in the library"));
        }
        Ok(())
    })?;
    let _ = std::fs::remove_file(pdf_path(home, id));
    let _ = std::fs::remove_file(notes_path(home, id));
    Ok(())
}

/// Pin a paper in a project, or unpin it.
pub fn pin(home: &Path, id: &str, project: &str, on: bool) -> Result<Paper, String> {
    valid_id(id)?;
    if project.is_empty() {
        return Err("only a project's chats can pin papers".into());
    }
    change(home, |list| {
        let p = list.iter_mut().find(|p| p.id == id).ok_or_else(|| format!("{id:?} is not a paper in the library"))?;
        p.pins.retain(|x| x != project);
        if on {
            p.pins.push(project.to_string());
        }
        Ok(p.clone())
    })
}

pub fn notes(home: &Path, id: &str) -> Vec<Note> {
    if valid_id(id).is_err() {
        return vec![];
    }
    std::fs::read_to_string(notes_path(home, id))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("notes").cloned())
        .and_then(|n| serde_json::from_value(n).ok())
        .unwrap_or_default()
}

fn save_notes(home: &Path, id: &str, list: &[Note]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&json!({"notes": list})).map_err(|e| e.to_string())?;
    write_atomic(&notes_path(home, id), text.as_bytes())
}

/// Add a note (or a highlight: a quote with no text) to a paper.
pub fn add_note(home: &Path, id: &str, page: u32, quote: &str, text: &str) -> Result<Note, String> {
    valid_id(id)?;
    get(home, id)?;
    let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.trim().to_string();
    if quote.is_empty() && text.is_empty() {
        return Err("a note needs some text".into());
    }
    locked(home, || {
        let mut list = notes(home, id);
        let n = Note { id: new_id("").replacen("p-", "n-", 1), page, quote, text, created: now() };
        list.push(n.clone());
        save_notes(home, id, &list)?;
        Ok(n)
    })
}

/// Change a note's text.
pub fn edit_note(home: &Path, id: &str, note: &str, text: &str) -> Result<Note, String> {
    valid_id(id)?;
    locked(home, || {
        let mut list = notes(home, id);
        let n = list.iter_mut().find(|n| n.id == note).ok_or("that note is gone")?;
        n.text = text.trim().to_string();
        let out = n.clone();
        save_notes(home, id, &list)?;
        Ok(out)
    })
}

pub fn remove_note(home: &Path, id: &str, note: &str) -> Result<(), String> {
    valid_id(id)?;
    locked(home, || {
        let mut list = notes(home, id);
        list.retain(|n| n.id != note);
        save_notes(home, id, &list)
    })
}

/// How many notes each paper has, by id.
pub fn note_counts(home: &Path) -> std::collections::BTreeMap<String, usize> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir(home).join("notes")) else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if let Some(id) = name.strip_suffix(".json") {
            let n = notes(home, id).len();
            if n > 0 {
                out.insert(id.to_string(), n);
            }
        }
    }
    out
}

/// Papers whose title, authors, venue, year, arXiv id, DOI or key hold every word of `query`. Pinned in `project`
/// first, then newest first.
pub fn search(home: &Path, query: &str, project: Option<&str>) -> Vec<Paper> {
    let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
    let mut list: Vec<Paper> = papers(home)
        .into_iter()
        .filter(|p| {
            let hay = format!(
                "{} {} {} {} {} {} {}",
                p.title,
                p.authors.join(" "),
                p.venue,
                p.year.map(|y| y.to_string()).unwrap_or_default(),
                p.arxiv,
                p.doi,
                p.key
            )
            .to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect();
    sort(&mut list, project);
    list
}

/// Pinned in `project` first, then the rest; newest first within each.
pub fn sort(list: &mut [Paper], project: Option<&str>) {
    let pinned = |p: &Paper| project.is_some_and(|pr| p.pins.iter().any(|x| x == pr));
    list.sort_by(|a, b| {
        pinned(b).cmp(&pinned(a)).then(b.added.partial_cmp(&a.added).unwrap_or(std::cmp::Ordering::Equal))
    });
}

/// "Vaswani et al.", "Buttenschoen, Morris, Deane", "Chai Discovery".
pub fn short_authors(authors: &[String]) -> String {
    match authors.len() {
        0 => String::new(),
        1 => authors[0].clone(),
        2 | 3 => authors.iter().map(|a| family_name(a)).collect::<Vec<_>>().join(", "),
        _ => format!("{} et al.", family_name(&authors[0])),
    }
}

// ---- BibTeX ---------------------------------------------------------------------------------------------------------

fn bib_escape(s: &str) -> String {
    s.replace('\\', "\\textbackslash{}")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace('&', "\\&")
        .replace('%', "\\%")
        .replace('#', "\\#")
        .replace('_', "\\_")
}

/// The paper as a BibTeX entry.
pub fn bibtex(p: &Paper) -> String {
    let kind = if p.venue.is_empty() || p.venue.eq_ignore_ascii_case("arxiv") { "misc" } else { "article" };
    let mut fields = vec![("title".to_string(), format!("{{{}}}", bib_escape(&p.title)))];
    if !p.authors.is_empty() {
        fields.push((
            "author".into(),
            format!("{{{}}}", p.authors.iter().map(|a| bib_escape(a)).collect::<Vec<_>>().join(" and ")),
        ));
    }
    if let Some(y) = p.year {
        fields.push(("year".into(), format!("{{{y}}}")));
    }
    if !p.venue.is_empty() && kind == "article" {
        fields.push(("journal".into(), format!("{{{}}}", bib_escape(&p.venue))));
    }
    if !p.arxiv.is_empty() {
        fields.push(("eprint".into(), format!("{{{}}}", p.arxiv)));
        fields.push(("archivePrefix".into(), "{arXiv}".into()));
    }
    if !p.doi.is_empty() {
        fields.push(("doi".into(), format!("{{{}}}", bib_escape(&p.doi))));
    }
    if !p.url.is_empty() {
        fields.push(("url".into(), format!("{{{}}}", p.url)));
    }
    let body = fields.iter().map(|(k, v)| format!("  {k} = {v}")).collect::<Vec<_>>().join(",\n");
    format!("@{kind}{{{},\n{body}\n}}\n", p.key)
}

// ---- finding a paper's details ---------------------------------------------------------------------------------------

/// What a reference names: an arXiv id (from an id, an arXiv or alphaXiv link), or a DOI (from a DOI or a doi.org
/// link).
#[derive(Debug, PartialEq)]
pub enum Ref {
    Arxiv(String),
    Doi(String),
}

pub fn parse_ref(s: &str) -> Option<Ref> {
    let s = s.trim().trim_end_matches('/');
    let lower = s.to_lowercase();
    // A DOI: "10.xxxx/...", maybe behind doi.org/ or "doi:".
    let doi_at = lower.find("10.");
    if let Some(i) = doi_at {
        let before = &lower[..i];
        if before.is_empty() || before.ends_with("doi.org/") || before.ends_with("doi:") || before.ends_with("doi: ") {
            let doi = s[i..].trim();
            if doi.contains('/') {
                return Some(Ref::Doi(doi.to_string()));
            }
        }
    }
    // arXiv: a new-style id (2410.01234, maybe v2) or an old one (hep-th/9901001), alone or after /abs/ or /pdf/.
    let tail = ["arxiv.org/abs/", "arxiv.org/pdf/", "alphaxiv.org/abs/", "alphaxiv.org/overview/", "arxiv:"]
        .iter()
        .find_map(|m| lower.find(m).map(|i| &s[i + m.len()..]))
        .unwrap_or(s);
    let id = tail.trim().trim_end_matches(".pdf").split(['?', '#']).next().unwrap_or("");
    let id = match id.rfind('v') {
        Some(i)
            if i > 0
                && id[i + 1..].chars().all(|c| c.is_ascii_digit())
                && !id[i + 1..].is_empty()
                && id[..i].chars().last().is_some_and(|c| c.is_ascii_digit()) =>
        {
            &id[..i]
        }
        _ => id,
    };
    let new_style = {
        let mut parts = id.split('.');
        let (a, b) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        parts.next().is_none()
            && a.len() == 4
            && a.chars().all(|c| c.is_ascii_digit())
            && (4..=5).contains(&b.len())
            && b.chars().all(|c| c.is_ascii_digit())
    };
    let old_style = id.split_once('/').is_some_and(|(a, b)| {
        !a.is_empty()
            && a.chars().all(|c| c.is_ascii_lowercase() || c == '-' || c == '.')
            && b.len() == 7
            && b.chars().all(|c| c.is_ascii_digit())
    });
    (new_style || old_style).then(|| Ref::Arxiv(id.to_string()))
}

/// Where arXiv and Crossref are: `LEEWAY_ARXIV_URL` and `LEEWAY_CROSSREF_URL` change them (for tests).
fn arxiv_api() -> String {
    std::env::var("LEEWAY_ARXIV_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://export.arxiv.org".into())
}
fn arxiv_pdf_base() -> String {
    std::env::var("LEEWAY_ARXIV_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://arxiv.org".into())
}
fn crossref_api() -> String {
    std::env::var("LEEWAY_CROSSREF_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://api.crossref.org".into())
}

fn agent(url: &str, timeout_s: u64) -> ureq::Agent {
    let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter().any(|p| url.starts_with(p));
    if local {
        ureq::AgentBuilder::new().timeout(Duration::from_secs(timeout_s)).build()
    } else {
        leeway_providers::http::agent_for(url, Some(timeout_s), None)
    }
}

fn fetch(url: &str, timeout_s: u64, limit: u64) -> Result<Vec<u8>, String> {
    match agent(url, timeout_s)
        .get(url)
        .set("User-Agent", &format!("leeway-research-workbench/{}", leeway_core::VERSION))
        .call()
    {
        Ok(r) => {
            let mut bytes = vec![];
            r.into_reader()
                .take(limit + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("the answer from {url} broke off: {e}"))?;
            if bytes.len() as u64 > limit {
                return Err(format!("{url} is too big to keep"));
            }
            Ok(bytes)
        }
        Err(ureq::Error::Status(404, _)) => Err(format!("{url} has no such paper")),
        Err(ureq::Error::Status(code, _)) => Err(format!("{url} answered {code}")),
        Err(ureq::Error::Transport(t)) => Err(format!("could not reach {url}: {t}")),
    }
}

/// The text between the first `<tag ...>` and `</tag>` in `xml` (after `from`).
fn between<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let mut out = vec![];
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        if !after.starts_with('>') && !after.starts_with(' ') {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else { break };
        out.push(&body[..end]);
        rest = &body[end + close.len()..];
    }
    out
}

fn unxml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A paper's details from arXiv's Atom answer.
pub fn arxiv_details(xml: &str, id: &str) -> Result<Details, String> {
    let entry = *between(xml, "entry").first().ok_or_else(|| format!("arXiv has no paper {id}"))?;
    let title = between(entry, "title").first().map(|t| unxml(t)).unwrap_or_default();
    if title.is_empty() || title.eq_ignore_ascii_case("error") {
        return Err(format!("arXiv has no paper {id}"));
    }
    let authors =
        between(entry, "author").iter().filter_map(|a| between(a, "name").first().map(|n| unxml(n))).collect();
    let year = between(entry, "published").first().and_then(|d| d.trim().get(..4)).and_then(|y| y.parse().ok());
    let venue = between(entry, "arxiv:journal_ref").first().map(|j| unxml(j)).unwrap_or_else(|| "arXiv".into());
    let doi = between(entry, "arxiv:doi").first().map(|d| unxml(d)).unwrap_or_default();
    Ok(Details { title, authors, year, venue, arxiv: id.to_string(), doi, url: format!("https://arxiv.org/abs/{id}") })
}

/// A paper's details from Crossref's answer for a DOI.
pub fn crossref_details(v: &Value, doi: &str) -> Result<Details, String> {
    let m = v.get("message").ok_or_else(|| format!("Crossref has no paper {doi}"))?;
    let first = |k: &str| {
        m.get(k)
            .and_then(|x| x.as_array())
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .map(unxml)
            .unwrap_or_default()
    };
    let title = first("title");
    if title.is_empty() {
        return Err(format!("Crossref has no title for {doi}"));
    }
    let authors = m
        .get("author")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let given = x.get("given").and_then(Value::as_str).unwrap_or("");
                    let family =
                        x.get("family").and_then(Value::as_str).or_else(|| x.get("name").and_then(Value::as_str))?;
                    Some(format!("{given} {family}").trim().to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    let year = ["issued", "published-print", "published-online", "created"]
        .iter()
        .find_map(|k| m.get(*k)?.get("date-parts")?.get(0)?.get(0)?.as_u64())
        .and_then(|y| u32::try_from(y).ok());
    Ok(Details {
        title,
        authors,
        year,
        venue: first("container-title"),
        arxiv: String::new(),
        doi: doi.to_string(),
        url: format!("https://doi.org/{doi}"),
    })
}

/// Look a reference up: arXiv's API for an arXiv id, Crossref for a DOI.
pub fn lookup(r: &Ref) -> Result<Details, String> {
    match r {
        Ref::Arxiv(id) => {
            let url = format!("{}/api/query?id_list={}&max_results=1", arxiv_api(), id);
            let xml = String::from_utf8_lossy(&fetch(&url, 20, 4 * 1024 * 1024)?).into_owned();
            arxiv_details(&xml, id)
        }
        Ref::Doi(doi) => {
            let url = format!("{}/works/{}", crossref_api(), doi.replace(' ', "%20"));
            let v: Value = serde_json::from_slice(&fetch(&url, 20, 4 * 1024 * 1024)?)
                .map_err(|e| format!("Crossref's answer: {e}"))?;
            crossref_details(&v, doi)
        }
    }
}

/// An arXiv paper's PDF.
pub fn fetch_arxiv_pdf(id: &str) -> Result<Vec<u8>, String> {
    let bytes = fetch(&format!("{}/pdf/{id}", arxiv_pdf_base()), 60, PDF_LIMIT)?;
    if is_pdf(&bytes) {
        Ok(bytes)
    } else {
        Err(format!("arXiv sent no PDF for {id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(title: &str, authors: &[&str], year: u32) -> Details {
        Details {
            title: title.into(),
            authors: authors.iter().map(|a| a.to_string()).collect(),
            year: Some(year),
            ..Details::default()
        }
    }

    #[test]
    fn alpha_import_keeps_duplicate_pins_even_when_only_doi_matches() {
        let home = tempfile::tempdir().unwrap();
        let mut original = d("Edited original", &["Local author"], 2024);
        original.doi = "10.1234/synthetic".into();
        let (existing, _) = add(home.path(), original, "doi", None, Some("old")).unwrap();
        let mut incoming = d("Remote title", &["Remote author"], 2024);
        incoming.arxiv = "2412.09871".into();
        incoming.doi = "10.1234/synthetic".into();
        let (matched, fresh) = import_alphaxiv(home.path(), incoming.clone(), Some("other")).unwrap();
        assert!(!fresh);
        assert_eq!(matched, existing);
        incoming.doi.clear();
        let (fresh_paper, fresh) = import_alphaxiv(home.path(), incoming.clone(), Some("space:lab")).unwrap();
        assert!(fresh);
        assert_eq!(fresh_paper.pins, ["space:lab"]);
        let (raced, fresh) = import_alphaxiv(home.path(), incoming, Some("space:other")).unwrap();
        assert!(!fresh);
        assert_eq!(raced, fresh_paper);
    }

    #[test]
    fn conditional_pdf_attachment_never_replaces_an_explicit_pdf() {
        let home = tempfile::tempdir().unwrap();
        let original = b"%PDF-1.7\nuser selection";
        let download = b"%PDF-1.7\ndownload";
        let (paper, _) = add(home.path(), d("Paper", &[], 2024), "manual", None, None).unwrap();
        set_pdf(home.path(), &paper.id, original).unwrap();
        set_pdf_if_missing(home.path(), &paper.id, download).unwrap();
        assert_eq!(std::fs::read(pdf_path(home.path(), &paper.id)).unwrap(), original);
        let (paper, _) = add(home.path(), d("Other paper", &[], 2024), "manual", None, None).unwrap();
        assert!(set_pdf_if_missing(home.path(), &paper.id, download).unwrap().pdf);
        assert_eq!(std::fs::read(pdf_path(home.path(), &paper.id)).unwrap(), download);
    }

    #[test]
    fn references_are_read_from_ids_and_links() {
        assert_eq!(parse_ref("2410.01234"), Some(Ref::Arxiv("2410.01234".into())));
        assert_eq!(parse_ref("https://arxiv.org/abs/2410.01234v3"), Some(Ref::Arxiv("2410.01234".into())));
        assert_eq!(parse_ref("arxiv.org/pdf/1706.03762.pdf"), Some(Ref::Arxiv("1706.03762".into())));
        assert_eq!(parse_ref("https://www.alphaxiv.org/abs/2502.12345"), Some(Ref::Arxiv("2502.12345".into())));
        assert_eq!(parse_ref("arXiv:hep-th/9901001"), Some(Ref::Arxiv("hep-th/9901001".into())));
        assert_eq!(
            parse_ref("https://doi.org/10.1038/s41586-024-07487-w"),
            Some(Ref::Doi("10.1038/s41586-024-07487-w".into()))
        );
        assert_eq!(parse_ref("10.1126/science.ade2574"), Some(Ref::Doi("10.1126/science.ade2574".into())));
        assert_eq!(parse_ref("protein folding"), None);
        assert_eq!(parse_ref("1234.5"), None);
    }

    #[test]
    fn papers_are_added_once_pinned_per_project_and_cited() {
        let h = tempfile::tempdir().unwrap();
        let home = h.path();
        let mut a =
            d("Attention is all you need", &["Ashish Vaswani", "Noam Shazeer", "Niki Parmar", "Jakob Uszkoreit"], 2017);
        a.arxiv = "1706.03762".into();
        a.venue = "NeurIPS".into();
        let (p, fresh) = add(home, a.clone(), "arxiv", None, Some("proj-1")).unwrap();
        assert!(fresh);
        assert_eq!(p.id, "arxiv-1706.03762");
        assert_eq!(p.key, "vaswani2017attention");
        assert_eq!(short_authors(&p.authors), "Vaswani et al.");
        // The same paper again: kept once, pinned in the second project too, and now with its PDF.
        let (again, fresh) = add(home, a, "arxiv", Some(b"%PDF-1.7\n..."), Some("proj-2")).unwrap();
        assert!(!fresh);
        assert_eq!(again.pins, vec!["proj-1", "proj-2"]);
        assert!(again.pdf && pdf_path(home, &p.id).is_file());

        let (b, _) = add(
            home,
            d("Highly accurate protein structure prediction with AlphaFold", &["John Jumper"], 2021),
            "manual",
            None,
            None,
        )
        .unwrap();
        assert_eq!(papers(home).len(), 2);
        // Pinned in the project first, then newest first.
        let order: Vec<String> = search(home, "", Some("proj-1")).into_iter().map(|p| p.id).collect();
        assert_eq!(order, vec![p.id.clone(), b.id.clone()]);
        pin(home, &p.id, "proj-1", false).unwrap();
        let order: Vec<String> = search(home, "", Some("proj-1")).into_iter().map(|p| p.id).collect();
        assert_eq!(order, vec![b.id.clone(), p.id.clone()]);
        assert_eq!(search(home, "jumper 2021", None).len(), 1);
        assert!(pin(home, &b.id, "", true).is_err());

        let bib = bibtex(&get(home, &p.id).unwrap());
        assert!(bib.starts_with("@article{vaswani2017attention,"), "{bib}");
        assert!(bib.contains("author = {Ashish Vaswani and Noam Shazeer and Niki Parmar and Jakob Uszkoreit}"));
        assert!(bib.contains("eprint = {1706.03762}"));

        // A second paper with the same key gets a letter.
        let (c, _) = add(home, d("Attention please", &["Vaswani, A."], 2017), "manual", None, None).unwrap();
        assert_eq!(c.key, "vaswani2017attentiona");

        assert!(add(home, d("  ", &[], 2020), "manual", None, None).is_err());
        assert!(add(home, d("Not a pdf", &[], 2020), "pdf", Some(b"hello"), None).is_err());

        remove(home, &p.id).unwrap();
        assert!(!pdf_path(home, &p.id).exists());
        assert!(get(home, &p.id).is_err());
        assert!(remove(home, "../library").is_err());
    }

    #[test]
    fn notes_are_kept_per_paper_and_counted() {
        let h = tempfile::tempdir().unwrap();
        let home = h.path();
        let (p, _) = add(home, d("A paper", &["A. Author"], 2024), "manual", None, None).unwrap();
        let n = add_note(home, &p.id, 3, "  the   key result ", "Check the baseline").unwrap();
        assert_eq!((n.page, n.quote.as_str()), (3, "the key result"));
        add_note(home, &p.id, 4, "a highlight", "").unwrap();
        assert!(add_note(home, &p.id, 1, " ", " ").is_err());
        assert_eq!(note_counts(home).get(&p.id), Some(&2));
        edit_note(home, &p.id, &n.id, "Baseline checked").unwrap();
        assert_eq!(notes(home, &p.id)[0].text, "Baseline checked");
        remove_note(home, &p.id, &n.id).unwrap();
        assert_eq!(notes(home, &p.id).len(), 1);
        assert!(add_note(home, "missing", 1, "x", "").is_err());
    }

    #[test]
    fn arxiv_and_crossref_answers_are_read() {
        let xml = r#"<feed><title type="html">ArXiv Query</title><entry><id>http://arxiv.org/abs/1706.03762v7</id>
            <published>2017-06-12T17:57:34Z</published><title>Attention Is All
            You Need</title><author><name>Ashish Vaswani</name></author><author><name>Noam Shazeer</name></author>
            <arxiv:doi>10.48550/x</arxiv:doi></entry></feed>"#;
        let a = arxiv_details(xml, "1706.03762").unwrap();
        assert_eq!(a.title, "Attention Is All You Need");
        assert_eq!(a.authors, vec!["Ashish Vaswani", "Noam Shazeer"]);
        assert_eq!((a.year, a.venue.as_str(), a.doi.as_str()), (Some(2017), "arXiv", "10.48550/x"));
        assert!(arxiv_details("<feed></feed>", "1").is_err());

        let v = json!({"message": {"title": ["Evolutionary-scale prediction"], "author": [{"given": "Zeming", "family": "Lin"}],
            "issued": {"date-parts": [[2023, 3]]}, "container-title": ["Science"]}});
        let c = crossref_details(&v, "10.1126/science.ade2574").unwrap();
        assert_eq!(
            (c.title.as_str(), c.year, c.venue.as_str()),
            ("Evolutionary-scale prediction", Some(2023), "Science")
        );
        assert_eq!(c.authors, vec!["Zeming Lin"]);
    }
}
