//! Reports: pages of canvas blocks (see [`leeway_core::canvas`]) in the project folder, written freely:
//!
//! ```text
//! reports/
//!   client-report.canvas      one file per report
//! ```
//!
//! There are no report kinds and no template: one report can cover the whole engagement, another one team's
//! findings, another an interim update. A report can pull in live parts from the engagement and the assessment
//! files: severity counts, a findings table, one finding's details, the assessments, the engagement's scope and
//! rules, or every action the agent took in the project ([`crate::activity`]). A live part is an ordinary block (a facts block, a table or Markdown) with a note in the file of what it
//! shows; [`refresh`] writes the parts again from the files as they are now, and leaves the hand-written blocks
//! alone, so two reports that pull the same finding both show a fix to it. A live block someone changes by hand
//! stops being live.

use crate::activity::{self, Action};
use crate::assessments::{self as asm, Assessment, Finding};
use crate::engagement::Engagement;
use leeway_core::canvas::{self, Page};
use leeway_core::tool::ToolContext;
use leeway_core::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Who an app change is by.
pub const YOU: &str = "you";
/// The live parts a report can pull in.
pub const PARTS: [&str; 6] = ["counts", "findings", "finding", "assessments", "engagement", "activity"];
const MAX_TITLE: usize = 200;
const MAX_FILES: usize = 500;
/// Most actions an `activity` part lists (a table holds at most 2,000 rows).
const MAX_ACTIONS: usize = 1_999;

/// What a live block shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Live {
    /// One of [`PARTS`].
    pub part: String,
    /// For `counts`, `findings`, `assessments` and `activity`: only this target's. Empty: all.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    /// For `finding`: the finding's id.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub finding: String,
}

impl Live {
    /// "findings for api.example.com", for outlines.
    pub fn describe(&self) -> String {
        match (self.part.as_str(), self.target.is_empty()) {
            ("finding", _) => format!("finding {}", self.finding),
            (p, true) => p.to_string(),
            (p, false) => format!("{p} for {}", self.target),
        }
    }
}

/// A report.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    /// The file's name without `.canvas`.
    pub id: String,
    pub title: String,
    /// Goes up with every change.
    pub version: u64,
    pub blocks: Vec<Value>,
    /// The number of the next block id.
    pub next: u64,
    /// The live blocks, by block id.
    pub live: BTreeMap<String, Live>,
    pub created: f64,
    pub updated: f64,
    /// Who changed it last: a chat's session id, or `you`.
    pub by: String,
    /// The chats that changed it, first first.
    pub chats: Vec<String>,
}

impl Report {
    fn page(&self) -> Page {
        Page {
            id: self.id.clone(),
            title: self.title.clone(),
            kind: "report".into(),
            version: self.version,
            blocks: self.blocks.clone(),
            next: self.next,
            created: self.created,
            updated: self.updated,
            ..Default::default()
        }
    }

    /// The file, relative to the project folder.
    pub fn file(&self) -> String {
        format!("reports/{}.canvas", self.id)
    }

    fn touched(&mut self, by: &str) {
        self.version += 1;
        self.updated = now();
        self.by = by.to_string();
        if by != YOU && !by.is_empty() && !self.chats.iter().any(|c| c == by) {
            self.chats.push(by.to_string());
        }
    }

    fn version_of(&self, id: &str) -> Option<u64> {
        self.blocks.iter().find(|b| bid(b) == id).map(|b| b.get("v").and_then(Value::as_u64).unwrap_or(1))
    }
}

fn bid(b: &Value) -> &str {
    b.get("id").and_then(Value::as_str).unwrap_or("")
}

/// What the live parts are drawn from: the engagement, the assessment files and the project's chats.
#[derive(Clone, Debug, Default)]
pub struct Sources {
    pub engagement: Option<Engagement>,
    pub assessments: Vec<Assessment>,
    pub findings: Vec<Finding>,
    /// Leeway's home and the project, to read the chats' actions from when an `activity` part needs them.
    pub chats: Option<(PathBuf, String)>,
    pub space_chats: Option<(PathBuf, String)>,
    activity: std::cell::OnceCell<Vec<Action>>,
}

impl Sources {
    pub fn read(workdir: &Path, engagement: Option<Engagement>) -> Sources {
        Sources {
            engagement,
            assessments: asm::assessments(workdir),
            findings: asm::findings(workdir),
            ..Default::default()
        }
    }

    /// With the actions of project `project`'s chats under Leeway's home `home`.
    pub fn with_chats(mut self, home: &Path, project: &str) -> Sources {
        self.chats = Some((home.to_path_buf(), project.to_string()));
        self.space_chats = None;
        self
    }

    pub fn with_space_chats(mut self, home: &Path, space: &str) -> Sources {
        self.space_chats = Some((home.to_path_buf(), space.to_string()));
        self.chats = None;
        self
    }

    /// With these actions (for tests).
    pub fn with_activity(self, actions: Vec<Action>) -> Sources {
        let _ = self.activity.set(actions);
        self
    }

    fn activity(&self) -> &[Action] {
        self.activity.get_or_init(|| match (&self.chats, &self.space_chats) {
            (Some((home, project)), None) => activity::of_project(home, project),
            (None, Some((home, space))) => activity::of_space(home, space),
            _ => vec![],
        })
    }
}

pub fn dir(workdir: &Path) -> PathBuf {
    workdir.join("reports")
}

fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn report_dir_safe(workdir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir(workdir)) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => Ok(()),
        Ok(_) => Err("Reports folder must not be linked or non-regular.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Reports folder unavailable.".into()),
    }
}

fn report_file_safe(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
}

fn path(workdir: &Path, id: &str) -> Result<PathBuf, String> {
    report_dir_safe(workdir)?;
    let id = id.trim().trim_start_matches("reports/").trim_end_matches(".canvas");
    if !plain(id) {
        return Err(format!("{id:?} isn't a report of this project"));
    }
    Ok(dir(workdir).join(format!("{id}.canvas")))
}

/// Every report, the most recently changed first.
pub fn list(workdir: &Path) -> Vec<Report> {
    if report_dir_safe(workdir).is_err() {
        return vec![];
    }
    let mut out: Vec<Report> = std::fs::read_dir(dir(workdir))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "canvas") && report_file_safe(p))
        .take(MAX_FILES)
        .filter_map(|p| {
            let id = p.file_stem()?.to_string_lossy().to_string();
            let mut r: Report = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
            r.id = id;
            Some(r)
        })
        .collect();
    out.sort_by(|a, b| b.updated.partial_cmp(&a.updated).unwrap_or(std::cmp::Ordering::Equal).then(a.id.cmp(&b.id)));
    out
}

pub fn get(workdir: &Path, id: &str) -> Result<Report, String> {
    let p = path(workdir, id)?;
    if !report_file_safe(&p) {
        return Err("Report unavailable or linked.".into());
    }
    let bytes = std::fs::read(&p).map_err(|_| format!("this project has no report {:?}", id.trim()))?;
    let mut r: Report =
        serde_json::from_slice(&bytes).map_err(|e| format!("report {:?} can't be read: {e}", id.trim()))?;
    r.id = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    Ok(r)
}

fn save(workdir: &Path, r: &Report) -> Result<(), String> {
    let p = path(workdir, &r.id)?;
    if std::fs::symlink_metadata(&p).is_ok() && !report_file_safe(&p) {
        return Err("Report must not be linked or non-regular.".into());
    }
    std::fs::create_dir_all(dir(workdir)).map_err(|e| format!("can't make the reports folder: {e}"))?;
    let bytes = serde_json::to_vec_pretty(r).map_err(|e| e.to_string())?;
    let tmp = p.with_extension(format!("canvas.{}.tmp", std::process::id()));
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| format!("can't create temporary report: {e}"))?;
    if let Err(e) = f.write_all(&bytes) {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("can't write {}: {e}", r.file()));
    }
    drop(f);
    std::fs::rename(&tmp, &p).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("can't write {}: {e}", r.file())
    })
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
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "report".into()
    } else {
        out
    }
}

fn title_of(t: &str) -> Result<String, String> {
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return Err("a report needs a title".into());
    }
    if t.chars().count() > MAX_TITLE {
        return Err(format!("the title is longer than {MAX_TITLE} characters"));
    }
    Ok(t)
}

// ---- live parts ----------------------------------------------------------------------------------------------------

fn live_of(raw: &Value) -> Option<Result<(Live, Option<String>), String>> {
    let o = raw.as_object()?;
    let ty = o.get("type").and_then(Value::as_str)?.trim().to_ascii_lowercase();
    if ty != "live" {
        return None;
    }
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
    let part = s("part").to_ascii_lowercase();
    if !PARTS.contains(&part.as_str()) {
        return Some(Err(format!("a live block's `part` must be one of {}", PARTS.join(", "))));
    }
    let live = Live {
        finding: if part == "finding" { s("finding").to_ascii_uppercase() } else { String::new() },
        target: if part == "finding" || part == "engagement" { String::new() } else { s("target") },
        part,
    };
    if live.part == "finding" && live.finding.is_empty() {
        return Some(Err("a live `finding` block needs `finding`, the finding's id".into()));
    }
    Some(Ok((live, Some(s("title")).filter(|t| !t.is_empty()))))
}

fn same_target(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn or_dash(s: &str) -> String {
    if s.trim().is_empty() {
        "–".into()
    } else {
        s.to_string()
    }
}

/// The block a live part shows now, in the canvas's own shape (without id, version or title).
pub fn render(live: &Live, src: &Sources) -> Value {
    let mine = |t: &str| live.target.is_empty() || same_target(t, &live.target);
    match live.part.as_str() {
        "counts" => {
            let fs: Vec<&Finding> = src.findings.iter().filter(|f| mine(&f.target)).collect();
            let mut items: Vec<Value> = asm::SEVERITIES.iter().map(|s| json!({"label": cap(s), "value": fs.iter().filter(|f| f.severity.eq_ignore_ascii_case(s)).count().to_string()})).collect();
            let confirmed = fs.iter().filter(|f| f.verified.eq_ignore_ascii_case("confirmed")).count();
            items.push(json!({"label": "Confirmed", "value": format!("{confirmed} of {}", fs.len())}));
            json!({"type": "facts", "items": items})
        }
        "findings" => {
            let rows: Vec<Value> = src
                .findings
                .iter()
                .filter(|f| mine(&f.target))
                .map(|f| {
                    let mut how = vec![];
                    if !f.found_in.is_empty() {
                        how.push(format!("found in {}", f.found_in));
                    }
                    if !f.confirmed_in.is_empty() {
                        how.push(format!("confirmed in {}", f.confirmed_in));
                    }
                    json!([
                        f.id,
                        f.title,
                        cap(&f.severity),
                        or_dash(&f.target),
                        cap(&or_dash(&f.verified)),
                        or_dash(&how.join(", "))
                    ])
                })
                .collect();
            json!({"type": "table", "columns": ["ID", "Finding", "Severity", "Target", "Verified", "Assessments"], "rows": rows})
        }
        "assessments" => {
            let rows: Vec<Value> = src
                .assessments
                .iter()
                .filter(|a| mine(&a.target))
                .map(|a| {
                    let fs: Vec<&str> = src
                        .findings
                        .iter()
                        .filter(|f| f.assessments().iter().any(|x| x.eq_ignore_ascii_case(&a.id)))
                        .map(|f| f.id.as_str())
                        .collect();
                    json!([
                        a.id,
                        or_dash(&a.target),
                        or_dash(&a.assessed),
                        cap(&or_dash(&a.status)),
                        or_dash(&fs.join(", "))
                    ])
                })
                .collect();
            json!({"type": "table", "columns": ["ID", "Target", "Assessed", "Status", "Findings"], "rows": rows})
        }
        "activity" => {
            let names: Vec<String> = if live.target.is_empty() {
                vec![]
            } else {
                let n: Vec<String> = crate::scope::names_in(&live.target).iter().map(|n| n.show()).collect();
                if n.is_empty() {
                    vec![live.target.trim().to_ascii_lowercase()]
                } else {
                    n
                }
            };
            let all: Vec<&Action> = src
                .activity()
                .iter()
                .filter(|a| names.is_empty() || names.iter().any(|n| a.what.to_ascii_lowercase().contains(n)))
                .collect();
            if all.is_empty() {
                return json!({"type": "callout", "tone": "info", "text": "No actions recorded yet."});
            }
            let row = |a: &Action| json!([a.when(), a.chat, a.tool, or_dash(&a.what), or_dash(&a.result)]);
            let mut rows: Vec<Value> = all.iter().take(MAX_ACTIONS).map(|a| row(a)).collect();
            if all.len() > MAX_ACTIONS {
                rows.push(json!(["", "", "", format!("{} more actions after these", all.len() - MAX_ACTIONS), ""]));
            }
            json!({"type": "table", "columns": ["When", "Chat", "Tool", "What", "Result"], "rows": rows})
        }
        "engagement" => match &src.engagement {
            Some(e) => json!({"type": "markdown", "text": under(e.text.trim())}),
            None => json!({"type": "callout", "tone": "warn", "text": "This project has no engagement.md yet."}),
        },
        _ => {
            let Some(f) = src.findings.iter().find(|f| f.id.eq_ignore_ascii_case(&live.finding)) else {
                return json!({"type": "callout", "tone": "warn", "text": format!("Finding {} isn't in this project's assessments any more.", live.finding)});
            };
            let title_of = |id: &str| {
                src.assessments
                    .iter()
                    .find(|a| a.id.eq_ignore_ascii_case(id))
                    .map(|a| format!("{id} ({})", or_dash(&a.assessed)))
                    .unwrap_or_else(|| id.to_string())
            };
            let mut facts = vec![
                format!("**Severity:** {}", cap(&or_dash(&f.severity))),
                format!("**Target:** {}", or_dash(&f.target)),
                format!("**Verified:** {}", cap(&or_dash(&f.verified))),
            ];
            if !f.cvss.is_empty() {
                facts.push(format!("**CVSS:** {}", f.cvss));
            }
            if !f.cve.is_empty() {
                facts.push(format!("**CVE:** {}", f.cve));
            }
            let mut text = format!("### {} {}\n\n{}", f.id, f.title, facts.join(" · "));
            let mut from = vec![];
            if !f.found_in.is_empty() {
                from.push(format!("Found in {}", title_of(&f.found_in)));
            }
            if !f.confirmed_in.is_empty() {
                from.push(format!("confirmed in {}", title_of(&f.confirmed_in)));
            }
            if !from.is_empty() {
                text.push_str(&format!("\n\n{}.", from.join(", ")));
            }
            let body = f.text.trim();
            if !body.is_empty() {
                text.push_str("\n\n");
                text.push_str(&under(body));
            }
            if !f.evidence.is_empty() {
                text.push_str(&format!(
                    "\n\n**Evidence:** {}",
                    f.evidence.iter().map(|e| format!("`{e}`")).collect::<Vec<_>>().join(", ")
                ));
            }
            json!({"type": "markdown", "text": text})
        }
    }
}

/// `text` with its headings two levels down (`## Impact` becomes `#### Impact`), so they sit under the finding's own.
fn under(text: &str) -> String {
    let mut fenced = false;
    let mut out = vec![];
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            fenced = !fenced;
        }
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if !fenced && (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            out.push(format!("{} {}", "#".repeat((hashes + 2).min(6)), t[hashes..].trim()));
        } else {
            out.push(l.to_string());
        }
    }
    out.join("\n")
}

fn default_title(live: &Live) -> Option<String> {
    let base = match live.part.as_str() {
        "counts" => "Findings by severity",
        "findings" => "Findings",
        "assessments" => "Assessments",
        "engagement" => "Engagement",
        "activity" => "Everything done",
        _ => return None,
    };
    Some(if live.target.is_empty() { base.to_string() } else { format!("{base}: {}", live.target) })
}

/// The block a live part shows now, with a title for the first write.
fn rendered(live: &Live, title: Option<String>, src: &Sources) -> Value {
    let mut b = render(live, src);
    if b["type"] != "markdown" {
        if let Some(t) = title.or_else(|| default_title(live)) {
            b["title"] = json!(t);
        }
    }
    b
}

/// What a block shows, for telling whether a live part is out of date (its id, version, author and title aside).
fn shows(b: &Value) -> Value {
    let mut b = b.clone();
    if let Some(o) = b.as_object_mut() {
        for k in ["id", "v", "by", "title"] {
            o.remove(k);
        }
    }
    b
}

/// The live blocks of `r` that no longer show what the files say.
pub fn stale(r: &Report, src: &Sources) -> Vec<String> {
    r.blocks
        .iter()
        .filter_map(|b| r.live.get(bid(b)).filter(|l| shows(b) != render(l, src)).map(|_| bid(b).to_string()))
        .collect()
}

/// Write each live block of `r` again from `src`, as `by`. Returns the blocks that changed.
fn refresh_blocks(r: &mut Report, src: &Sources, by: &str) -> Vec<String> {
    let mut changed = vec![];
    for b in r.blocks.iter_mut() {
        let id = bid(b).to_string();
        let Some(l) = r.live.get(&id) else { continue };
        let fresh = render(l, src);
        if shows(b) == fresh {
            continue;
        }
        let mut out = Map::new();
        out.insert("id".into(), json!(id));
        if let Some(Value::Object(f)) = Some(fresh) {
            out.extend(f);
        }
        if let Some(t) = b.get("title").filter(|_| out.get("type") != Some(&json!("markdown"))) {
            out.insert("title".into(), t.clone());
        }
        out.insert("v".into(), json!(b.get("v").and_then(Value::as_u64).unwrap_or(1) + 1));
        out.insert("by".into(), json!(by));
        *b = Value::Object(out);
        changed.push(id);
    }
    changed
}

/// Refresh every live part of report `id` from the files as they are now, and save it when one changed.
pub fn refresh(workdir: &Path, id: &str, src: &Sources, by: &str) -> Result<(Report, Vec<String>), String> {
    let mut r = get(workdir, id)?;
    let changed = refresh_blocks(&mut r, src, by);
    if !changed.is_empty() {
        r.touched(by);
        save(workdir, &r)?;
    }
    Ok((r, changed))
}

// ---- writing ---------------------------------------------------------------------------------------------------------

/// What a write does to a report.
pub enum Change<'a> {
    /// All its blocks, as canvas_write's (`live` blocks allowed).
    Blocks(&'a [Value]),
    /// canvas_edit's ops (`live` blocks allowed in `insert` and `update`).
    Ops(&'a [Value]),
    /// Only the title, or nothing.
    None,
}

/// Turn the `live` blocks among `raw` into the blocks they show now, noting which (by index) were live.
fn prepare(raw: &[Value], src: &Sources) -> Result<(Vec<Value>, BTreeMap<usize, Live>), String> {
    let mut out = vec![];
    let mut live = BTreeMap::new();
    let mut errors = vec![];
    for (k, b) in raw.iter().enumerate() {
        match live_of(b) {
            Some(Ok((l, title))) => {
                let mut r = rendered(&l, title, src);
                if let Some(id) = b.get("id") {
                    r["id"] = id.clone();
                }
                out.push(r);
                live.insert(k, l);
            }
            Some(Err(e)) => errors.push(format!("block {}: {e}", k + 1)),
            None => out.push(b.clone()),
        }
    }
    if errors.is_empty() {
        Ok((out, live))
    } else {
        Err(errors.join("\n"))
    }
}

/// Report text and inline tables are sufficient for defensive review. Never let a
/// report become an alternate file copier, including via a canvas update that
/// merges fields into a previously stored attachment.
fn offline_block(value: &Value) -> bool {
    match value {
        Value::Object(o) => {
            !o.contains_key("artifact")
                && !o.contains_key("path")
                && !o
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "image" | "video" | "audio" | "file"))
                && o.values().all(offline_block)
        }
        Value::Array(values) => values.iter().all(offline_block),
        _ => true,
    }
}

fn attachment_error() -> String {
    "Security reports accept inline text, tables and live parts only; path/artifact-backed attachments are not allowed."
        .into()
}

fn offline_change(change: &Change<'_>, report: &Report) -> Result<(), String> {
    match change {
        Change::Blocks(blocks) if !blocks.iter().all(offline_block) => return Err(attachment_error()),
        Change::Ops(ops) => {
            for op in *ops {
                if !offline_block(op) {
                    return Err(attachment_error());
                }
                let name = op.get("op").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
                // A partial canvas update can inherit the old block's artifact
                // or path. Deleting or moving existing attachments doesn't read them.
                if matches!(name.as_str(), "update" | "replace_text" | "check") {
                    let id = op.get("id").and_then(Value::as_str).unwrap_or("").trim();
                    if report.blocks.iter().find(|b| bid(b) == id).is_some_and(|b| !offline_block(b)) {
                        return Err(attachment_error());
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Make a report titled `title`, or change report `id` (title, blocks or ops) when given, as `by`. Returns the report
/// and what was done.
pub fn write(
    workdir: &Path,
    id: Option<&str>,
    title: Option<&str>,
    change: Change<'_>,
    src: &Sources,
    ctx: &ToolContext<'_>,
    by: &str,
) -> Result<(Report, Vec<String>, bool), String> {
    let title = title.map(title_of).transpose()?;
    let (mut r, made) = match id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => (get(workdir, id)?, false),
        None => {
            let Some(t) = &title else {
                return Err("give a `title` to make a report, or `report` to change one".into());
            };
            let base = slug(t);
            let mut id = base.clone();
            let mut n = 1;
            while path(workdir, &id)?.exists() {
                n += 1;
                id = format!("{}-{n}", base.chars().take(60).collect::<String>());
            }
            let t0 = now();
            (Report { id, title: t.clone(), created: t0, updated: t0, ..Default::default() }, true)
        }
    };
    offline_change(&change, &r)?;
    let before: BTreeMap<String, u64> =
        r.blocks.iter().map(|b| (bid(b).to_string(), b.get("v").and_then(Value::as_u64).unwrap_or(1))).collect();
    let mut page = r.page();
    let mut done = vec![];
    let mut fresh: BTreeMap<String, Live> = BTreeMap::new();
    let mut kept = vec![];
    match change {
        Change::Blocks(raw) => {
            let (blocks, live) = prepare(raw, src)?;
            kept = canvas::set_blocks(&mut page, &blocks, ctx, by)?;
            for (k, l) in live {
                if let Some(b) = page.blocks.get(k) {
                    fresh.insert(bid(b).to_string(), l);
                }
            }
            done.push(format!("{} block{}", page.blocks.len(), if page.blocks.len() == 1 { "" } else { "s" }));
        }
        Change::Ops(ops) => {
            let mut prepared = vec![];
            let mut live_at: BTreeMap<usize, Live> = BTreeMap::new();
            for (k, op) in ops.iter().enumerate() {
                let mut op = op.clone();
                if let Some(b) = op.get("block") {
                    match live_of(b) {
                        Some(Ok((l, t))) => {
                            op["block"] = rendered(&l, t, src);
                            live_at.insert(k, l);
                        }
                        Some(Err(e)) => return Err(format!("op {}: {e}", k + 1)),
                        None => {}
                    }
                }
                prepared.push(op);
            }
            let (d, k) = canvas::edit_blocks(&mut page, &prepared, ctx, by)?;
            kept = k;
            for (k, l) in live_at {
                let id =
                    d.get(k).and_then(|s| s.strip_prefix("inserted ")).map(str::to_string).unwrap_or_else(|| {
                        prepared[k].get("id").and_then(Value::as_str).unwrap_or("").trim().to_string()
                    });
                if !id.is_empty() {
                    fresh.insert(id, l);
                }
            }
            done.extend(d);
        }
        Change::None => {}
    }
    r.blocks = page.blocks;
    r.next = page.next;
    // A live block stays live while nobody changed it by hand.
    let mut live: BTreeMap<String, Live> = r
        .live
        .iter()
        .filter(|(id, _)| r.version_of(id).is_some_and(|v| before.get(*id) == Some(&v)))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    live.extend(fresh);
    live.retain(|id, _| r.version_of(id).is_some());
    r.live = live;
    if let Some(t) = title.filter(|_| !made) {
        if t != r.title {
            r.title = t;
            done.push("the title".into());
        }
    }
    r.touched(by);
    if let Err(e) = save(workdir, &r) {
        canvas::forget_kept(ctx.session_dir, &kept);
        return Err(e);
    }
    Ok((r, done, made))
}

/// Change a report's title from the app.
pub fn rename(workdir: &Path, id: &str, title: &str) -> Result<Report, String> {
    let title = title_of(title)?;
    let mut r = get(workdir, id)?;
    r.title = title;
    r.touched(YOU);
    save(workdir, &r)?;
    Ok(r)
}

/// One line per report, for the agent.
pub fn line(r: &Report) -> String {
    format!(
        "{} · {:?} · {} block{}, {} live · version {} · {}",
        r.id,
        r.title,
        r.blocks.len(),
        if r.blocks.len() == 1 { "" } else { "s" },
        r.live.len(),
        r.version,
        r.file()
    )
}

/// The outline the agent reads: a line per block, with what each live block shows and whether it is out of date.
pub fn outline(r: &Report, src: &Sources, session_dir: &Path) -> Vec<String> {
    let old = stale(r, src);
    r.blocks
        .iter()
        .zip(canvas::outline_lines(&r.blocks, session_dir))
        .map(|(b, l)| match r.live.get(bid(b)) {
            Some(live) => format!(
                "{l} [live: {}{}]",
                live.describe(),
                if old.iter().any(|x| x == bid(b)) { ", out of date" } else { "" }
            ),
            None => l,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    fn finding(id: &str, sev: &str, target: &str) -> Finding {
        Finding {
            id: id.into(),
            title: format!("Title {id}"),
            severity: sev.into(),
            target: target.into(),
            verified: "confirmed".into(),
            found_in: "A-01".into(),
            text: "What, impact, fix.".into(),
            ..Default::default()
        }
    }

    #[cfg(unix)]
    #[test]
    fn linked_report_files_and_directories_are_not_read_or_written() {
        use std::os::unix::fs::symlink;
        let w = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let outer = other.path().join("linked.canvas");
        std::fs::write(
            &outer,
            serde_json::to_vec(&Report { title: "Outside synthetic report".into(), ..Default::default() }).unwrap(),
        )
        .unwrap();
        std::fs::create_dir(dir(w.path())).unwrap();
        symlink(&outer, dir(w.path()).join("linked.canvas")).unwrap();
        assert!(get(w.path(), "linked").is_err());
        assert!(list(w.path()).is_empty());
        assert!(save(w.path(), &Report { id: "linked".into(), ..Default::default() }).is_err());
        std::fs::remove_file(dir(w.path()).join("linked.canvas")).unwrap();
        std::fs::remove_dir(dir(w.path())).unwrap();
        symlink(other.path(), dir(w.path())).unwrap();
        assert!(get(w.path(), "linked").is_err());
        assert!(save(w.path(), &Report { id: "new".into(), ..Default::default() }).is_err());
        assert!(!other.path().join("new.canvas").exists());
    }

    #[test]
    fn rejected_attachment_writes_create_no_report_or_artifact() {
        let w = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let input = outside.path().join("synthetic.csv");
        std::fs::write(&input, "a,b\n1,2\n").unwrap();
        let config = leeway_core::Config::default();
        let ctx = ToolContext {
            workdir: w.path(),
            session_dir: w.path(),
            output_path: w.path().join("out.txt"),
            config: &config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let src = Sources::default();
        let blocks = [json!({"type":"table","path": input})];
        assert!(write(w.path(), None, Some("Rejected"), Change::Blocks(&blocks), &src, &ctx, "s1").is_err());
        assert!(list(w.path()).is_empty());
        assert!(leeway_core::artifact::Index::load(w.path()).artifacts.is_empty());
        let (r, _, _) = write(
            w.path(),
            None,
            Some("Inline"),
            Change::Blocks(&[json!({"type":"markdown","text":"Prepared review."})]),
            &src,
            &ctx,
            "s1",
        )
        .unwrap();
        let before = get(w.path(), &r.id).unwrap();
        let ops = [json!({"op":"insert","block":{"type":"file","path":input}})];
        assert!(write(w.path(), Some(&r.id), None, Change::Ops(&ops), &src, &ctx, "s1").is_err());
        assert_eq!(get(w.path(), &r.id).unwrap(), before);
        assert!(leeway_core::artifact::Index::load(w.path()).artifacts.is_empty());
    }

    #[test]
    fn report_attachments_cannot_be_an_alternate_file_reader() {
        let empty = Report::default();
        for block in [
            json!({"type":"file","path":"unlisted.txt"}),
            json!({"type":"table","path":"/excluded.txt"}),
            json!({"type":"table","artifact":"previous-artifact"}),
            json!({"type":"IMAGE","path":"linked.txt"}),
        ] {
            assert!(offline_change(&Change::Blocks(&[block.clone()]), &empty).is_err());
            assert!(offline_change(&Change::Ops(&[json!({"op":"insert","block":block})]), &empty).is_err());
        }
        let legacy =
            Report { blocks: vec![json!({"id":"b1","type":"table","path":"old-file.txt"})], ..Default::default() };
        assert!(
            offline_change(&Change::Ops(&[json!({"op":"update","id":"b1","block":{"title":"new"}})]), &legacy).is_err()
        );
        assert!(offline_change(&Change::Ops(&[json!({"op":"delete","id":"b1"})]), &legacy).is_ok());
        let safe = [
            json!({"type":"markdown","text":"Prepared evidence reference: source.txt line 1."}),
            json!({"type":"table","columns":["Expected","Observed"],"rows":[["deny","deny"]]}),
            json!({"type":"live","part":"findings"}),
        ];
        assert!(offline_change(&Change::Blocks(&safe), &empty).is_ok());
    }

    #[test]
    fn the_activity_part_lists_every_action() {
        let a = |t: f64, what: &str, result: &str| Action {
            t,
            chat: "Recon".into(),
            tool: "bash".into(),
            what: what.into(),
            result: result.into(),
        };
        let src = Sources::default().with_activity(vec![
            a(0.0, "nmap -sV app.example.com", "done"),
            a(60.0, "curl -I https://api.example.com/v1", "failed"),
        ]);
        let all = render(&Live { part: "activity".into(), ..Default::default() }, &src);
        assert_eq!(all["columns"], json!(["When", "Chat", "Tool", "What", "Result"]));
        assert_eq!(
            all["rows"][1],
            json!(["1970-01-01 00:01 UTC", "Recon", "bash", "curl -I https://api.example.com/v1", "failed"])
        );
        let api = render(
            &Live { part: "activity".into(), target: "https://api.example.com".into(), ..Default::default() },
            &src,
        );
        assert_eq!(api["rows"].as_array().unwrap().len(), 1);
        let none = render(&Live { part: "activity".into(), ..Default::default() }, &Sources::default());
        assert_eq!(none["type"], json!("callout"));
    }

    #[test]
    fn live_parts_follow_the_files_and_hand_edits_end_them() {
        let w = tempfile::tempdir().unwrap();
        let config = leeway_core::Config::default();
        let ctx = ToolContext {
            workdir: w.path(),
            session_dir: w.path(),
            output_path: w.path().join("out.txt"),
            config: &config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let mut src = Sources {
            findings: vec![finding("F-001", "high", "api.example.com"), finding("F-002", "low", "app.example.com")],
            ..Default::default()
        };
        let blocks = [
            json!({"type": "markdown", "text": "# Summary\n\nWritten by hand."}),
            json!({"type": "live", "part": "counts"}),
            json!({"type": "live", "part": "findings", "target": "api.example.com", "title": "API findings"}),
            json!({"type": "live", "part": "finding", "finding": "f-001"}),
        ];
        let (r, _, made) =
            write(w.path(), None, Some("Client report"), Change::Blocks(&blocks), &src, &ctx, "s1").unwrap();
        assert!(made);
        assert_eq!(r.id, "client-report");
        assert_eq!(r.live.len(), 3);
        assert_eq!(r.blocks[2]["title"], json!("API findings"));
        assert_eq!(r.blocks[2]["rows"].as_array().unwrap().len(), 1);
        assert!(r.blocks[3]["text"].as_str().unwrap().contains("### F-001 Title F-001"));
        assert_eq!(
            under("## Impact\n\n```\n# not a heading\n```\n###### Deep"),
            "#### Impact\n\n```\n# not a heading\n```\n###### Deep"
        );
        assert!(stale(&r, &src).is_empty());

        // A second report of the same title gets its own file.
        let (r2, ..) = write(w.path(), None, Some("Client report"), Change::None, &src, &ctx, "s1").unwrap();
        assert_eq!(r2.id, "client-report-2");

        // The finding is fixed in its file: the parts that show it are out of date until refreshed.
        src.findings[0].severity = "medium".into();
        let old = stale(&r, &src);
        assert_eq!(old, ["b2", "b3", "b4"]);
        let (r, changed) = refresh(w.path(), &r.id, &src, YOU).unwrap();
        assert_eq!(changed, old);
        assert_eq!(r.blocks[0]["v"], json!(1));
        assert_eq!(r.blocks[2]["title"], json!("API findings"));
        assert_eq!(r.blocks[1]["v"], json!(2));
        assert!(stale(&r, &src).is_empty());

        // Changing a live block by hand makes it the person's; inserting a live part makes it live.
        let ops = [
            json!({"op": "replace_text", "id": "b4", "find": "What, impact, fix.", "with": "Rewritten."}),
            json!({"op": "insert", "block": {"type": "live", "part": "engagement"}}),
        ];
        let (r, done, _) = write(w.path(), Some(&r.id), None, Change::Ops(&ops), &src, &ctx, "s2").unwrap();
        assert_eq!(done[1], "inserted b5");
        assert!(!r.live.contains_key("b4") && r.live.contains_key("b5") && r.live.contains_key("b2"));
        assert_eq!(r.chats, ["s1", "s2"]);
        assert_eq!(list(w.path()).len(), 2);

        assert!(write(w.path(), None, None, Change::None, &src, &ctx, "s1").is_err());
        assert!(get(w.path(), "../x").is_err());
        let bad = [json!({"type": "live", "part": "everything"})];
        assert!(write(w.path(), Some(&r.id), None, Change::Blocks(&bad), &src, &ctx, "s1").is_err());
    }
}
