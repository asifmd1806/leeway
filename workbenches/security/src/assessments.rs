//! Assessments and findings: plain Markdown files in the project folder, so chats, the Files panel and Git all see
//! the same thing.
//!
//! ```text
//! assessments/
//!   a-04-access-control.md        one file per assessment
//!   findings/f-004-....md         one file per finding
//! ```
//!
//! The agent writes them with its own file tools, as the workbench's assessment skill says, and so can the person.
//! A file opens with a few `key: value` lines between `---` lines, which the panels and reports list; the sections
//! after them are the skill's. An assessment carries its `id`, the
//! `target`, what was `assessed` and its `status`. A finding carries its `id`, `title`, `severity`, `target`,
//! whether it was `verified` (confirmed, partly or not confirmed), the assessment it was `found_in` and the one it
//! was `confirmed_in`, if any; `cvss`, `cve` and `evidence` are optional. A finding is a file of its own because one
//! assessment can find it and another confirm it. Other keys a person adds are kept, and listed as fields.

use leeway_core::skills::front_matter;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SEVERITIES: [&str; 5] = ["critical", "high", "medium", "low", "info"];

const MAX_FILES: usize = 2000;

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
    // Never follow linked note directories or files. The user may have an
    // old or untrusted workspace with links; live reports must not read them.
    let regular_dir = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
    if !regular_dir(d) || !d.parent().is_some_and(regular_dir) {
        return vec![];
    }
    let mut v: Vec<PathBuf> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
                && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_files_the_agent_writes() {
        let w = tempfile::tempdir().unwrap();
        let w = w.path();
        std::fs::create_dir_all(w.join("assessments/findings")).unwrap();
        std::fs::write(
            w.join("assessments/a-02-sign-in.md"),
            "---\nid: A-02\ntarget: app.example.com\nassessed: Sign-in\nstatus: done\n---\n\n## Goal\n",
        )
        .unwrap();
        std::fs::write(
            w.join("assessments/a-10-api.md"),
            "---\nid: A-10\ntarget: api.example.com\nassessed: Access control\nstatus: in progress\nowner: Dana\n---\n\n## What was done\n",
        )
        .unwrap();
        std::fs::write(w.join("assessments/notes.md"), "No front matter, so not an assessment.\n").unwrap();
        std::fs::write(
            w.join("assessments/findings/f-001-low.md"),
            "---\nid: F-001\ntitle: Verbose errors\nseverity: Low\ntarget: app.example.com\nverified: confirmed\nfound_in: A-02\n---\n",
        )
        .unwrap();
        std::fs::write(
            w.join("assessments/findings/f-002-high.md"),
            "---\nid: F-002\ntitle: Missing ownership check\nseverity: high\ntarget: api.example.com\nverified: confirmed\nfound_in: A-10\nconfirmed_in: A-02\nevidence: evidence/a.txt, evidence/b.png\n---\n\n## Impact\n",
        )
        .unwrap();
        let a = assessments(w);
        assert_eq!(a.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["A-02", "A-10"]);
        assert_eq!(a[1].fields.get("owner").map(String::as_str), Some("Dana"));
        assert_eq!(a[1].text, "## What was done\n");
        let f = findings(w);
        assert_eq!(f.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["F-002", "F-001"]);
        assert_eq!(f[0].assessments(), ["A-10", "A-02"]);
        assert_eq!(f[0].evidence, ["evidence/a.txt", "evidence/b.png"]);
        assert_eq!(f[1].severity, "low");
        assert_eq!(f[0].file, "assessments/findings/f-002-high.md");
    }
}
