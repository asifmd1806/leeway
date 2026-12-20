//! Assessments and findings: plain Markdown files in the project folder, so chats, the Files panel and Git all see
//! the same thing.
//!
//! ```text
//! assessments/
//!   a-04-access-control.md        one file per assessment
//!   findings/f-004-....md         one file per finding
//! ```
//!
//! A file opens with a few `key: value` lines between `---` lines, which the panels and tools list; everything
//! after them is free text in whatever shape the person or the agent wants. An assessment carries its `id`, the
//! `target`, what was `assessed` and its `status`. A finding carries its `id`, `title`, `severity`, `target`,
//! whether it was `verified` (confirmed, partly or not confirmed), the assessment it was `found_in` and the one it
//! was `confirmed_in`, if any; `cvss`, `cve` and `evidence` are optional. A finding is a file of its own because one
//! assessment can find it and another confirm it. Other keys a person adds are kept, and listed as fields.

use leeway_core::skills::front_matter;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SEVERITIES: [&str; 5] = ["critical", "high", "medium", "low", "info"];
pub const VERIFIED: [&str; 3] = ["confirmed", "partly", "not confirmed"];
/// The statuses the tools suggest; a file may use any other.
pub const STATUSES: [&str; 3] = ["planned", "in progress", "done"];

const MAX_LINE: usize = 300;
const MAX_TEXT: usize = 200_000;
const MAX_FILES: usize = 2000;

const A_KEYS: [&str; 6] = ["id", "target", "assessed", "status", "by", "updated"];
const F_KEYS: [&str; 13] = [
    "id",
    "title",
    "severity",
    "target",
    "verified",
    "found_in",
    "confirmed_in",
    "cvss",
    "cve",
    "evidence",
    "by",
    "updated",
    "file",
];

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Assessment {
    pub id: String,
    /// The file, relative to the project folder.
    pub file: String,
    pub target: String,
    pub assessed: String,
    pub status: String,
    pub by: String,
    pub updated: String,
    /// Any other `key: value` lines the file opens with.
    pub fields: BTreeMap<String, String>,
    #[serde(skip)]
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Finding {
    pub id: String,
    pub file: String,
    pub title: String,
    pub severity: String,
    pub target: String,
    pub verified: String,
    pub found_in: String,
    pub confirmed_in: String,
    pub cvss: String,
    pub cve: String,
    pub evidence: Vec<String>,
    pub by: String,
    pub updated: String,
    pub fields: BTreeMap<String, String>,
    #[serde(skip)]
    pub text: String,
}

impl Finding {
    /// The assessments behind it: where it was found, then where it was confirmed.
    pub fn assessments(&self) -> Vec<&str> {
        let mut v: Vec<&str> = vec![];
        for a in [self.found_in.as_str(), self.confirmed_in.as_str()] {
            if !a.is_empty() && !v.contains(&a) {
                v.push(a);
            }
        }
        v
    }
}

/// Where a severity sorts: critical first, unknown last.
pub fn severity_rank(s: &str) -> usize {
    SEVERITIES.iter().position(|x| x.eq_ignore_ascii_case(s)).unwrap_or(SEVERITIES.len())
}

pub fn dir(workdir: &Path) -> PathBuf {
    workdir.join("assessments")
}

fn findings_dir(workdir: &Path) -> PathBuf {
    dir(workdir).join("findings")
}

/// The text after the opening `---` block.
fn body(text: &str) -> &str {
    let mut it = text.split_inclusive('\n');
    if it.next().map(str::trim) != Some("---") {
        return text;
    }
    let mut at = text.find('\n').map(|i| i + 1).unwrap_or(text.len());
    for line in it {
        at += line.len();
        if line.trim() == "---" {
            return text[at..].trim_start_matches(['\r', '\n']);
        }
    }
    text
}

fn md_files(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md")))
        .collect();
    v.sort();
    v.truncate(MAX_FILES);
    v
}

fn rel(workdir: &Path, p: &Path) -> String {
    p.strip_prefix(workdir).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

fn take(m: &mut BTreeMap<String, String>, k: &str) -> String {
    m.remove(k).unwrap_or_default()
}

fn read_assessment(workdir: &Path, p: &Path) -> Option<Assessment> {
    let text = std::fs::read_to_string(p).ok()?;
    let mut m = front_matter(&text);
    if m.is_empty() {
        return None;
    }
    let id = take(&mut m, "id");
    Some(Assessment {
        id: if id.is_empty() { stem(p) } else { id },
        file: rel(workdir, p),
        target: take(&mut m, "target"),
        assessed: take(&mut m, "assessed"),
        status: take(&mut m, "status"),
        by: take(&mut m, "by"),
        updated: take(&mut m, "updated"),
        fields: m,
        text: body(&text).to_string(),
    })
}

fn read_finding(workdir: &Path, p: &Path) -> Option<Finding> {
    let text = std::fs::read_to_string(p).ok()?;
    let mut m = front_matter(&text);
    if m.is_empty() {
        return None;
    }
    let id = take(&mut m, "id");
    let evidence =
        take(&mut m, "evidence").split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
    Some(Finding {
        id: if id.is_empty() { stem(p) } else { id },
        file: rel(workdir, p),
        title: take(&mut m, "title"),
        severity: take(&mut m, "severity").to_lowercase(),
        target: take(&mut m, "target"),
        verified: take(&mut m, "verified").to_lowercase(),
        found_in: take(&mut m, "found_in"),
        confirmed_in: take(&mut m, "confirmed_in"),
        cvss: take(&mut m, "cvss"),
        cve: take(&mut m, "cve"),
        evidence,
        by: take(&mut m, "by"),
        updated: take(&mut m, "updated"),
        fields: m,
        text: body(&text).to_string(),
    })
}

/// Every assessment in the project folder, in id order.
pub fn assessments(workdir: &Path) -> Vec<Assessment> {
    let mut v: Vec<Assessment> = md_files(&dir(workdir)).iter().filter_map(|p| read_assessment(workdir, p)).collect();
    v.sort_by(|a, b| natural(&a.id, &b.id));
    v
}

/// Every finding, worst severity first, then in id order.
pub fn findings(workdir: &Path) -> Vec<Finding> {
    let mut v: Vec<Finding> =
        md_files(&findings_dir(workdir)).iter().filter_map(|p| read_finding(workdir, p)).collect();
    v.sort_by(|a, b| severity_rank(&a.severity).cmp(&severity_rank(&b.severity)).then_with(|| natural(&a.id, &b.id)));
    v
}

/// "A-9" before "A-10".
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| {
        let digits: String =
            s.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
        (s[..s.len() - digits.len()].to_lowercase(), digits.parse::<u64>().unwrap_or(0))
    };
    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}

pub fn find_assessment(workdir: &Path, id: &str) -> Result<Assessment, String> {
    assessments(workdir)
        .into_iter()
        .find(|a| a.id.eq_ignore_ascii_case(id.trim()))
        .ok_or_else(|| format!("there's no assessment {id}"))
}

pub fn find_finding(workdir: &Path, id: &str) -> Result<Finding, String> {
    findings(workdir)
        .into_iter()
        .find(|f| f.id.eq_ignore_ascii_case(id.trim()))
        .ok_or_else(|| format!("there's no finding {id}"))
}

/// The next id after the highest `PREFIX-n` in use: A-01, A-02 … / F-001, F-002 ….
fn next_id<'a>(prefix: &str, width: usize, used: impl Iterator<Item = &'a str>) -> String {
    let p = format!("{prefix}-");
    let n = used
        .filter_map(|id| {
            id.strip_prefix(&p).or_else(|| id.strip_prefix(&p.to_lowercase())).and_then(|n| n.parse::<u64>().ok())
        })
        .max()
        .unwrap_or(0);
    format!("{prefix}-{:0width$}", n + 1)
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    out.trim_end_matches('-').to_string()
}

fn line(name: &str, v: &str) -> Result<String, String> {
    let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
    if v.chars().count() > MAX_LINE {
        return Err(format!("{name} is longer than {MAX_LINE} characters"));
    }
    Ok(v)
}

fn now() -> String {
    // Seconds since 1970, as UTC "YYYY-MM-DD HH:MM".
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rest) = (s / 86_400, s % 86_400);
    let (y, m, d) = civil(days as i64);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rest / 3600, rest % 3600 / 60)
}

/// Days since 1970-01-01 to a date (Howard Hinnant's algorithm).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn render(keys: &[(&str, String)], extra: &BTreeMap<String, String>, text: &str) -> String {
    let mut out = String::from("---\n");
    for (k, v) in keys {
        if !v.is_empty() {
            out.push_str(&format!("{k}: {v}\n"));
        }
    }
    for (k, v) in extra {
        out.push_str(&format!("{k}: {v}\n"));
    }
    out.push_str("---\n\n");
    out.push_str(text.trim());
    out.push('\n');
    out
}

fn write_file(p: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("can't make {}: {e}", d.display()))?;
    }
    let tmp = p.with_extension("md.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("can't write {}: {e}", p.display()))?;
    std::fs::rename(&tmp, p).map_err(|e| format!("can't write {}: {e}", p.display()))
}

/// What an assessment write changes; None keeps what the file has.
#[derive(Default, Debug, Clone)]
pub struct AssessmentInput {
    pub id: Option<String>,
    pub target: Option<String>,
    pub assessed: Option<String>,
    pub status: Option<String>,
    pub text: Option<String>,
}

/// Makes an assessment (no id) or changes one. `by`: a chat's session id, or "you".
pub fn write_assessment(workdir: &Path, input: AssessmentInput, by: &str) -> Result<Assessment, String> {
    let all = assessments(workdir);
    let old = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => Some(
            all.iter()
                .find(|a| a.id.eq_ignore_ascii_case(id))
                .cloned()
                .ok_or_else(|| format!("there's no assessment {id}"))?,
        ),
        None => None,
    };
    let mut a = old.clone().unwrap_or_default();
    if let Some(v) = input.target {
        a.target = line("target", &v)?;
    }
    if let Some(v) = input.assessed {
        a.assessed = line("assessed", &v)?;
    }
    if let Some(v) = input.status {
        a.status = line("status", &v)?.to_lowercase();
    }
    if let Some(v) = input.text {
        if v.len() > MAX_TEXT {
            return Err(format!("the text is longer than {MAX_TEXT} bytes"));
        }
        a.text = v;
    }
    if a.target.is_empty() || a.assessed.is_empty() {
        return Err("an assessment needs its target and what was assessed".into());
    }
    if a.status.is_empty() {
        a.status = "in progress".into();
    }
    a.by = by.to_string();
    a.updated = now();
    let path = match &old {
        Some(o) => workdir.join(&o.file),
        None => {
            a.id = next_id("A", 2, all.iter().map(|x| x.id.as_str()));
            let name = format!("{}-{}", a.id.to_lowercase(), slug(&a.assessed));
            dir(workdir).join(format!("{}.md", name.trim_end_matches('-')))
        }
    };
    let keys = [
        ("id", a.id.clone()),
        ("target", a.target.clone()),
        ("assessed", a.assessed.clone()),
        ("status", a.status.clone()),
        ("by", a.by.clone()),
        ("updated", a.updated.clone()),
    ];
    let extra: BTreeMap<String, String> =
        a.fields.iter().filter(|(k, _)| !A_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    write_file(&path, &render(&keys, &extra, &a.text))?;
    a.file = rel(workdir, &path);
    Ok(a)
}

#[derive(Default, Debug, Clone)]
pub struct FindingInput {
    pub id: Option<String>,
    pub title: Option<String>,
    pub severity: Option<String>,
    pub target: Option<String>,
    pub verified: Option<String>,
    pub found_in: Option<String>,
    pub confirmed_in: Option<String>,
    pub cvss: Option<String>,
    pub cve: Option<String>,
    pub evidence: Option<Vec<String>>,
    pub text: Option<String>,
}

fn one_of(name: &str, v: &str, allowed: &[&str]) -> Result<String, String> {
    let v = v.trim().to_lowercase();
    if allowed.contains(&v.as_str()) {
        Ok(v)
    } else {
        Err(format!("{name} must be one of {}", allowed.join(", ")))
    }
}

/// Adds a finding (no id) or changes one. Its assessments must exist.
pub fn write_finding(workdir: &Path, input: FindingInput, by: &str) -> Result<Finding, String> {
    let all = findings(workdir);
    let known = assessments(workdir);
    let old = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => Some(
            all.iter()
                .find(|f| f.id.eq_ignore_ascii_case(id))
                .cloned()
                .ok_or_else(|| format!("there's no finding {id}"))?,
        ),
        None => None,
    };
    let mut f = old.clone().unwrap_or_default();
    let assessment = |name: &str, v: &str| -> Result<String, String> {
        let v = v.trim();
        if v.is_empty() {
            return Ok(String::new());
        }
        known
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case(v))
            .map(|a| a.id.clone())
            .ok_or_else(|| format!("{name}: there's no assessment {v}"))
    };
    if let Some(v) = input.title {
        f.title = line("title", &v)?;
    }
    if let Some(v) = input.severity {
        f.severity = one_of("severity", &v, &SEVERITIES)?;
    }
    if let Some(v) = input.target {
        f.target = line("target", &v)?;
    }
    if let Some(v) = input.verified {
        f.verified = one_of("verified", &v, &VERIFIED)?;
    }
    if let Some(v) = input.found_in {
        f.found_in = assessment("found_in", &v)?;
    }
    if let Some(v) = input.confirmed_in {
        f.confirmed_in = assessment("confirmed_in", &v)?;
    }
    if let Some(v) = input.cvss {
        f.cvss = line("cvss", &v)?;
    }
    if let Some(v) = input.cve {
        f.cve = line("cve", &v)?;
    }
    if let Some(v) = input.evidence {
        f.evidence = v
            .iter()
            .map(|e| line("evidence", &e.replace(',', " ")))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|e| !e.is_empty())
            .collect();
    }
    if let Some(v) = input.text {
        if v.len() > MAX_TEXT {
            return Err(format!("the text is longer than {MAX_TEXT} bytes"));
        }
        f.text = v;
    }
    if f.title.is_empty()
        || f.target.is_empty()
        || f.severity.is_empty()
        || f.verified.is_empty()
        || f.found_in.is_empty()
    {
        return Err(
            "a finding needs its title, severity, target, whether it was verified and the assessment it was found in"
                .into(),
        );
    }
    f.by = by.to_string();
    f.updated = now();
    let path = match &old {
        Some(o) => workdir.join(&o.file),
        None => {
            f.id = next_id("F", 3, all.iter().map(|x| x.id.as_str()));
            let name = format!("{}-{}", f.id.to_lowercase(), slug(&f.title));
            findings_dir(workdir).join(format!("{}.md", name.trim_end_matches('-')))
        }
    };
    let keys = [
        ("id", f.id.clone()),
        ("title", f.title.clone()),
        ("severity", f.severity.clone()),
        ("target", f.target.clone()),
        ("verified", f.verified.clone()),
        ("found_in", f.found_in.clone()),
        ("confirmed_in", f.confirmed_in.clone()),
        ("cvss", f.cvss.clone()),
        ("cve", f.cve.clone()),
        ("evidence", f.evidence.join(", ")),
        ("by", f.by.clone()),
        ("updated", f.updated.clone()),
    ];
    let extra: BTreeMap<String, String> =
        f.fields.iter().filter(|(k, _)| !F_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    write_file(&path, &render(&keys, &extra, &f.text))?;
    f.file = rel(workdir, &path);
    Ok(f)
}

/// One line per finding, for the agent: "F-004 · high · confirmed · api.example · title (found in A-09, confirmed in A-04)".
pub fn finding_line(f: &Finding) -> String {
    let mut s = format!(
        "{} · {} · {} · {} · {}",
        f.id,
        or_dash(&f.severity),
        or_dash(&f.verified),
        or_dash(&f.target),
        f.title
    );
    let mut from = vec![];
    if !f.found_in.is_empty() {
        from.push(format!("found in {}", f.found_in));
    }
    if !f.confirmed_in.is_empty() {
        from.push(format!("confirmed in {}", f.confirmed_in));
    }
    if !from.is_empty() {
        s.push_str(&format!(" ({})", from.join(", ")));
    }
    s
}

pub fn assessment_line(a: &Assessment, fs: &[Finding]) -> String {
    let mine: Vec<String> = fs
        .iter()
        .filter(|f| f.assessments().iter().any(|x| x.eq_ignore_ascii_case(&a.id)))
        .map(|f| format!("{} {}", f.id, f.severity))
        .collect();
    let mut s =
        format!("{} · {} · {} · {} · {}", a.id, or_dash(&a.target), or_dash(&a.assessed), or_dash(&a.status), a.file);
    if !mine.is_empty() {
        s.push_str(&format!(" · findings: {}", mine.join(", ")));
    }
    s
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() {
        "–"
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_reads_and_keeps_other_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        let a = write_assessment(
            w,
            AssessmentInput {
                target: Some("api.example.com".into()),
                assessed: Some("Access control".into()),
                text: Some("## What we did\nTried other accounts' invoices.".into()),
                ..Default::default()
            },
            "s1",
        )
        .unwrap();
        assert_eq!(
            (a.id.as_str(), a.status.as_str(), a.file.as_str()),
            ("A-01", "in progress", "assessments/a-01-access-control.md")
        );
        // A person adds a field of their own; a later write keeps it and the text.
        let p = w.join(&a.file);
        let t = std::fs::read_to_string(&p).unwrap().replacen("---\n", "---\nowner: Sam\n", 1);
        std::fs::write(&p, t).unwrap();
        let a = write_assessment(
            w,
            AssessmentInput { id: Some("a-01".into()), status: Some("Done".into()), ..Default::default() },
            "you",
        )
        .unwrap();
        assert_eq!(a.status, "done");
        let back = find_assessment(w, "A-01").unwrap();
        assert_eq!(back.fields.get("owner").map(String::as_str), Some("Sam"));
        assert!(back.text.starts_with("## What we did"), "{:?}", back.text);
        let b = write_assessment(
            w,
            AssessmentInput {
                target: Some("app.example.com".into()),
                assessed: Some("Sign-in".into()),
                ..Default::default()
            },
            "s1",
        )
        .unwrap();
        assert_eq!(b.id, "A-02");
        assert!(write_assessment(w, AssessmentInput { target: Some("x".into()), ..Default::default() }, "s1").is_err());
    }

    #[test]
    fn findings_link_assessments_and_sort_by_severity() {
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        for (t, what) in [("api.example.com", "Access control"), ("example/billing", "Code review")] {
            write_assessment(
                w,
                AssessmentInput { target: Some(t.into()), assessed: Some(what.into()), ..Default::default() },
                "s",
            )
            .unwrap();
        }
        let low = FindingInput {
            title: Some("Verbose errors".into()),
            severity: Some("Low".into()),
            target: Some("api.example.com".into()),
            verified: Some("partly".into()),
            found_in: Some("A-01".into()),
            ..Default::default()
        };
        write_finding(w, low, "s").unwrap();
        let high = FindingInput {
            title: Some("Missing ownership check on invoices".into()),
            severity: Some("high".into()),
            target: Some("api.example.com".into()),
            verified: Some("confirmed".into()),
            found_in: Some("A-02".into()),
            confirmed_in: Some("a-01".into()),
            evidence: Some(vec!["evidence/a.png".into()]),
            text: Some("Found in the handler; confirmed with two test accounts.".into()),
            ..Default::default()
        };
        let f = write_finding(w, high, "s").unwrap();
        assert_eq!(f.id, "F-002");
        assert_eq!(f.assessments(), vec!["A-02", "A-01"]);
        let all = findings(w);
        assert_eq!(all[0].id, "F-002");
        assert_eq!(all[0].evidence, vec!["evidence/a.png"]);
        assert!(finding_line(&all[0]).contains("(found in A-02, confirmed in A-01)"));
        let a = find_assessment(w, "A-01").unwrap();
        assert!(
            assessment_line(&a, &all).ends_with("findings: F-002 high, F-001 low"),
            "{}",
            assessment_line(&a, &all)
        );
        // Bad values and unknown assessments are refused.
        let bad = FindingInput { id: Some("F-001".into()), severity: Some("severe".into()), ..Default::default() };
        assert!(write_finding(w, bad, "s").unwrap_err().contains("severity must be one of"));
        let bad = FindingInput { id: Some("F-001".into()), confirmed_in: Some("A-09".into()), ..Default::default() };
        assert!(write_finding(w, bad, "s").unwrap_err().contains("no assessment A-09"));
    }

    #[test]
    fn ids_and_dates() {
        assert_eq!(next_id("A", 2, ["A-01", "A-09", "x"].into_iter()), "A-10");
        assert_eq!(natural("A-9", "A-10"), std::cmp::Ordering::Less);
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_434), (2025, 12, 12));
        assert_eq!(body("---\na: 1\n---\n\nhello\n"), "hello\n");
    }
}
