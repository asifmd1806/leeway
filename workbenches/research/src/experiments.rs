//! Experiments: pages of blocks, like canvases, with a status (planned, running, done or failed). An experiment
//! belongs to its project, not to one chat, so every chat of the project can read and change it:
//!
//! ```text
//! ~/.leeway/projects/<project>/experiments/<id>.json
//! ```
//!
//! The file holds the experiment's title, question, status, a line on how it stands (`note`), the runs done of how
//! many (`runs`), when it started and finished, the canvas blocks of its page (see [`leeway_core::canvas`]), who
//! changed it last (`by`: a chat's session id, or `you` for the person) and every chat that changed it (`chats`).
//! Blocks keep the canvas's ids, versions and `by`, so an edit can name the version it read.
//!
//! The model makes and changes experiments with the tools in [`tools`]; the app lists them in the Experiments view
//! and shows each in a tab, where the person changes the status.

use crate::library::{lock_in, write_atomic};
use leeway_core::canvas::{self, Page};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use leeway_core::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const STATUSES: [&str; 4] = ["planned", "running", "done", "failed"];
/// Who an app change is by.
pub const YOU: &str = "you";
/// Longest title, question or note, in characters.
const MAX_LINE: usize = 400;

/// Runs done of how many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runs {
    pub done: u64,
    pub total: u64,
}

/// An experiment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Experiment {
    pub id: String,
    pub title: String,
    pub question: String,
    /// One of [`STATUSES`].
    pub status: String,
    /// A line on how it stands, or why it stopped.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs: Option<Runs>,
    /// Goes up with every change.
    pub version: u64,
    /// The page's blocks, as a canvas's.
    pub blocks: Vec<Value>,
    /// The number of the next block id.
    pub next: u64,
    pub created: f64,
    pub updated: f64,
    /// When it was first set running.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<f64>,
    /// When it was set done or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished: Option<f64>,
    /// Who changed it last.
    pub by: String,
    /// The chats (session ids) that changed it, first first.
    pub chats: Vec<String>,
}

impl Experiment {
    fn page(&self) -> Page {
        Page {
            id: self.id.clone(),
            title: self.title.clone(),
            kind: "experiment".into(),
            version: self.version,
            blocks: self.blocks.clone(),
            next: self.next,
            created: self.created,
            updated: self.updated,
            ..Default::default()
        }
    }

    fn take_blocks(&mut self, page: Page) {
        self.blocks = page.blocks;
        self.next = page.next;
    }

    fn touched(&mut self, by: &str) {
        self.by = by.to_string();
        if by != YOU && !by.is_empty() && !self.chats.iter().any(|c| c == by) {
            self.chats.push(by.to_string());
        }
    }

    /// "running, 7 of 12 runs".
    pub fn state(&self) -> String {
        match self.runs {
            Some(r) if r.total > 0 => format!("{}, {} of {} runs", self.status, r.done, r.total),
            Some(r) if r.done > 0 => format!("{}, {} run{}", self.status, r.done, if r.done == 1 { "" } else { "s" }),
            _ => self.status.clone(),
        }
    }
}

/// A project id Leeway makes: letters, digits, `-` and `_`.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The folder of project `project`'s experiments.
pub fn dir(home: &Path, project: &str) -> Result<PathBuf, String> {
    if !plain(project) {
        return Err(format!("{project:?} isn't a project"));
    }
    Ok(home.join("projects").join(project).join("experiments"))
}

fn file(home: &Path, project: &str, id: &str) -> Result<PathBuf, String> {
    let id = id.trim();
    if !id.starts_with('x') || !plain(id) {
        return Err(format!("{id:?} isn't an experiment of this project"));
    }
    Ok(dir(home, project)?.join(format!("{id}.json")))
}

/// Every experiment of `project`: running ones first, then the most recently changed.
pub fn list(home: &Path, project: &str) -> Vec<Experiment> {
    let Ok(d) = dir(home, project) else { return vec![] };
    let mut out: Vec<Experiment> = std::fs::read_dir(&d)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|b| serde_json::from_slice::<Experiment>(&b).ok())
        .filter(|x| !x.id.is_empty())
        .collect();
    out.sort_by(|a, b| {
        (b.status == "running")
            .cmp(&(a.status == "running"))
            .then(b.updated.partial_cmp(&a.updated).unwrap_or(std::cmp::Ordering::Equal))
    });
    out
}

pub fn get(home: &Path, project: &str, id: &str) -> Result<Experiment, String> {
    let f = file(home, project, id)?;
    let bytes = std::fs::read(&f).map_err(|_| format!("this project has no experiment {:?}", id.trim()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("experiment {:?} can't be read: {e}", id.trim()))
}

fn save(home: &Path, project: &str, x: &Experiment) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(x).map_err(|e| e.to_string())?;
    write_atomic(&file(home, project, &x.id)?, &bytes)
}

/// A new experiment id: `x` and 11 hex digits.
fn new_id(home: &Path, project: &str) -> Result<String, String> {
    use std::hash::{BuildHasher, Hasher};
    loop {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0),
        );
        let id = format!("x{:011x}", h.finish() & 0xfff_ffff_ffff);
        if !file(home, project, &id)?.exists() {
            return Ok(id);
        }
    }
}

fn line(s: &str, what: &str) -> Result<String, String> {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > MAX_LINE {
        return Err(format!("{what} is over {MAX_LINE} characters"));
    }
    Ok(s)
}

fn status_of(s: &str) -> Result<String, String> {
    let s = s.trim().to_ascii_lowercase();
    if STATUSES.contains(&s.as_str()) {
        Ok(s)
    } else {
        Err(format!("status {s:?} isn't one of {}", STATUSES.join(", ")))
    }
}

fn set_status_of(x: &mut Experiment, status: &str) {
    let t = now();
    if status == "running" && x.started.is_none() {
        x.started = Some(t);
    }
    x.finished =
        matches!(status, "done" | "failed").then(|| if x.status == status { x.finished.unwrap_or(t) } else { t });
    x.status = status.to_string();
}

/// Make an experiment of `project` with `make` filling it in (its blocks, say) before it is first saved.
pub fn create(
    home: &Path,
    project: &str,
    title: &str,
    question: &str,
    by: &str,
    make: impl FnOnce(&mut Experiment) -> Result<(), String>,
) -> Result<Experiment, String> {
    let title = line(title, "the title")?;
    if title.is_empty() {
        return Err("an experiment needs a title".into());
    }
    let d = dir(home, project)?;
    lock_in(&d, "the project's experiments", || {
        let t = now();
        let mut x = Experiment {
            id: new_id(home, project)?,
            title,
            question: line(question, "the question")?,
            status: "planned".into(),
            created: t,
            updated: t,
            version: 1,
            ..Default::default()
        };
        make(&mut x)?;
        x.touched(by);
        save(home, project, &x)?;
        Ok(x)
    })
}

/// Change experiment `id` of `project` with `f`, holding the lock, and save it as a new version by `by`.
pub fn change<T>(
    home: &Path,
    project: &str,
    id: &str,
    by: &str,
    f: impl FnOnce(&mut Experiment) -> Result<T, String>,
) -> Result<(Experiment, T), String> {
    let d = dir(home, project)?;
    lock_in(&d, "the project's experiments", || {
        let mut x = get(home, project, id)?;
        let out = f(&mut x)?;
        x.version += 1;
        x.updated = now();
        x.touched(by);
        save(home, project, &x)?;
        Ok((x, out))
    })
}

/// Set the status, and optionally the note and runs.
pub fn set_status(
    home: &Path,
    project: &str,
    id: &str,
    status: &str,
    note: Option<&str>,
    runs: Option<Runs>,
    by: &str,
) -> Result<Experiment, String> {
    let status = status_of(status)?;
    let note = note.map(|n| line(n, "the note")).transpose()?;
    change(home, project, id, by, |x| {
        set_status_of(x, &status);
        if let Some(n) = note {
            x.note = n;
        }
        if let Some(r) = runs {
            x.runs = Some(r);
        }
        Ok(())
    })
    .map(|(x, _)| x)
}

/// Change the title or question.
pub fn edit(
    home: &Path,
    project: &str,
    id: &str,
    title: Option<&str>,
    question: Option<&str>,
    by: &str,
) -> Result<Experiment, String> {
    let title = title.map(|t| line(t, "the title")).transpose()?;
    if title.as_deref() == Some("") {
        return Err("an experiment needs a title".into());
    }
    let question = question.map(|q| line(q, "the question")).transpose()?;
    change(home, project, id, by, |x| {
        if let Some(t) = title {
            x.title = t;
        }
        if let Some(q) = question {
            x.question = q;
        }
        Ok(())
    })
    .map(|(x, _)| x)
}

pub fn remove(home: &Path, project: &str, id: &str) -> Result<(), String> {
    let f = file(home, project, id)?;
    let d = dir(home, project)?;
    lock_in(&d, "the project's experiments", || {
        std::fs::remove_file(&f).map_err(|_| format!("this project has no experiment {:?}", id.trim()))
    })
}

/// Experiment `x` as the app shows it: each media block and artifact table filled in from the project's artifacts
/// (see [`canvas::fill_media`]).
pub fn shown(x: &Experiment, sessions_root: &Path, project: &str, text_max: u64) -> Value {
    let mut v = serde_json::to_value(x).unwrap_or(Value::Null);
    let all = leeway_core::artifact::in_project(sessions_root, project);
    let mut lookup = |aid: &str| all.iter().find(|f| f.entry.id == aid).map(|f| (f.entry.clone(), f.path()));
    if let Some(blocks) = v.get_mut("blocks").and_then(Value::as_array_mut) {
        canvas::fill_media(blocks, &mut lookup, text_max);
    }
    v
}

// ---- tools -------------------------------------------------------------------------------------------------------

pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![Arc::new(List), Arc::new(Create), Arc::new(Read), Arc::new(Edit), Arc::new(SetStatus)]
}

fn home() -> PathBuf {
    leeway_core::config::home()
}

/// The session's project and its id, or why a chat without one can't keep experiments.
fn whose(session_dir: &Path) -> Result<(String, String), String> {
    let meta = leeway_core::session::Session { dir: session_dir.to_path_buf() }.load_meta().ok();
    let session = meta
        .as_ref()
        .map(|m| m.session_id.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| session_dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let project = meta
        .and_then(|m| m.project)
        .filter(|p| !p.is_empty())
        .ok_or("experiments belong to a project, and this chat has none")?;
    Ok((project, session))
}

fn s<'a>(args: &'a Value, k: &str) -> &'a str {
    args.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

fn runs_of(args: &Value, old: Option<Runs>) -> Option<Runs> {
    let done = args.get("runs_done").and_then(Value::as_u64);
    let total = args.get("runs_total").and_then(Value::as_u64);
    if done.is_none() && total.is_none() {
        return None;
    }
    let old = old.unwrap_or_default();
    Some(Runs { done: done.unwrap_or(old.done), total: total.unwrap_or(old.total) })
}

/// Experiments don't take plan blocks: a plan is one chat's.
fn no_plan<'a>(blocks: impl IntoIterator<Item = &'a Value>) -> Result<(), String> {
    if blocks
        .into_iter()
        .any(|b| b.get("type").and_then(Value::as_str).is_some_and(|t| t.trim().eq_ignore_ascii_case("plan")))
    {
        return Err("an experiment can't hold a plan block (a plan is one chat's); use a checklist".into());
    }
    Ok(())
}

fn summary(x: &Experiment) -> String {
    let mut parts = vec![x.id.clone(), x.title.clone(), x.state()];
    if !x.question.is_empty() {
        parts.push(format!("question: {}", x.question));
    }
    if !x.note.is_empty() {
        parts.push(format!("note: {}", x.note));
    }
    parts.join(" · ")
}

const STATUS_HELP: &str = "planned, running, done or failed";

pub struct List;

impl Tool for List {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "experiment_list".into(),
            description: "List this project's experiments (every chat of the project shares them): id · title · status and runs · \
                          question · note. Running ones first."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {"status": {"type": "string", "enum": STATUSES, "description": "Only experiments with this status."}}
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let (project, _) = whose(ctx.session_dir).map_err(|e| format!("experiment_list: {e}"))?;
        let want = s(args, "status").to_ascii_lowercase();
        let all: Vec<Experiment> =
            list(&home(), &project).into_iter().filter(|x| want.is_empty() || x.status == want).collect();
        if all.is_empty() {
            return Ok(if want.is_empty() {
                "This project has no experiments yet.".into()
            } else {
                format!("No {want} experiments.")
            });
        }
        Ok(all.iter().map(summary).collect::<Vec<_>>().join("\n"))
    }
}

pub struct Create;

impl Tool for Create {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "experiment_create".into(),
            description: format!(
                "Make an experiment in this project: a page the person sees in the Experiments panel, with a status \
                 ({STATUS_HELP}; it starts planned). Give its `question` and blocks as for canvas_write; a good page has \
                 a facts block (Setup, Hardware, Measure, Files), a table titled Runs with a Status column (queued, \
                 running, done, failed), and a callout titled Results so far. Change it later with experiment_edit and \
                 experiment_set_status. Returns its id and its blocks' ids."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string"},
                    "question": {"type": "string", "description": "What the experiment answers, in a line."},
                    "status": {"type": "string", "enum": STATUSES, "description": "Leave out for planned."},
                    "note": {"type": "string", "description": "A line on how it stands."},
                    "runs_total": {"type": "integer", "description": "How many runs it has, when known."},
                    "blocks": {"type": "array", "items": canvas::block_schema()}
                },
                "required": ["title", "question"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = "experiment_create";
        let (project, by) = whose(ctx.session_dir).map_err(|e| format!("{name}: {e}"))?;
        let raw: Vec<Value> = match args.get("blocks") {
            Some(Value::Array(a)) => a.clone(),
            None | Some(Value::Null) => vec![],
            Some(_) => return Err(format!("{name}: `blocks` must be a list")),
        };
        no_plan(&raw).map_err(|e| format!("{name}: {e}"))?;
        let status = match s(args, "status") {
            "" => None,
            st => Some(status_of(st).map_err(|e| format!("{name}: {e}"))?),
        };
        let note = line(s(args, "note"), "the note").map_err(|e| format!("{name}: {e}"))?;
        let mut kept = vec![];
        let made = create(&home(), &project, s(args, "title"), s(args, "question"), &by, |x| {
            let mut page = x.page();
            kept = canvas::set_blocks(&mut page, &raw, ctx, &by).map_err(|e| format!("nothing was made:\n{e}"))?;
            x.take_blocks(page);
            if let Some(st) = &status {
                set_status_of(x, st);
            }
            x.note = note.clone();
            x.runs = runs_of(args, None);
            Ok(())
        });
        let x = match made {
            Ok(x) => x,
            Err(e) => {
                canvas::forget_kept(ctx.session_dir, &kept);
                return Err(format!("{name}: {e}"));
            }
        };
        let ids: Vec<&str> = x.blocks.iter().filter_map(|b| b.get("id").and_then(Value::as_str)).collect();
        Ok(format!(
            "Made experiment {} {:?} ({}); the person sees it in the Experiments panel. Blocks: {}.",
            x.id,
            x.title,
            x.state(),
            if ids.is_empty() { "none".to_string() } else { ids.join(", ") }
        ))
    }
}

pub struct Read;

impl Tool for Read {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "experiment_read".into(),
            description: "Read one of this project's experiments: its status, question and note and an outline of its page (a \
                          line for each block with its id and version); with `ids`, those blocks in full; with `full`, every \
                          block in full."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "experiment": {"type": "string"},
                    "ids": {"type": "array", "items": {"type": "string"}, "description": "Blocks to read in full."},
                    "full": {"type": "boolean"}
                },
                "required": ["experiment"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let (project, me) = whose(ctx.session_dir).map_err(|e| format!("experiment_read: {e}"))?;
        let x = get(&home(), &project, s(args, "experiment")).map_err(|e| format!("experiment_read: {e}"))?;
        let others = x.chats.iter().filter(|c| **c != me).count();
        let mut out = vec![format!(
            "Experiment {} {:?} ({}, version {}{})",
            x.id,
            x.title,
            x.state(),
            x.version,
            match others {
                0 => String::new(),
                n => format!(", also changed by {n} other chat{}", if n == 1 { "" } else { "s" }),
            }
        )];
        if !x.question.is_empty() {
            out.push(format!("Question: {}", x.question));
        }
        if !x.note.is_empty() {
            out.push(format!("Note: {}", x.note));
        }
        let ids: Vec<String> = match args.get("ids") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        let full = args.get("full").and_then(Value::as_bool).unwrap_or(false);
        if full {
            out.extend(x.blocks.iter().map(|b| serde_json::to_string(b).unwrap_or_default()));
        } else if !ids.is_empty() {
            for i in &ids {
                match x.blocks.iter().find(|b| b.get("id").and_then(Value::as_str) == Some(i.trim())) {
                    Some(b) => out.push(serde_json::to_string(b).unwrap_or_default()),
                    None => out.push(format!("{i}: no such block")),
                }
            }
        } else if x.blocks.is_empty() {
            out.push("(no blocks yet)".into());
        } else {
            out.extend(canvas::outline_lines(&x.blocks, ctx.session_dir));
        }
        Ok(out.join("\n"))
    }
}

pub struct Edit;

impl Tool for Edit {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "experiment_edit".into(),
            description: "Change one of this project's experiments: its `title` or `question`, its blocks with `ops` (as \
                          canvas_edit: insert, update, replace_text, move, delete, check; give `v` to make sure a block hasn't \
                          changed since you read it), or all its blocks at once with `blocks` (as canvas_write; blocks that \
                          give their old `id` keep it). Set the status with experiment_set_status."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "experiment": {"type": "string"},
                    "title": {"type": "string"},
                    "question": {"type": "string"},
                    "ops": {"type": "array", "items": {"type": "object", "description": "A canvas_edit op."}},
                    "blocks": {"type": "array", "items": canvas::block_schema()}
                },
                "required": ["experiment"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = "experiment_edit";
        let (project, by) = whose(ctx.session_dir).map_err(|e| format!("{name}: {e}"))?;
        let ops: Option<Vec<Value>> = args.get("ops").and_then(Value::as_array).cloned().filter(|o| !o.is_empty());
        let blocks: Option<Vec<Value>> = args.get("blocks").and_then(Value::as_array).cloned();
        let title = args.get("title").and_then(Value::as_str);
        let question = args.get("question").and_then(Value::as_str);
        if ops.is_none() && blocks.is_none() && title.is_none() && question.is_none() {
            return Err(format!("{name}: give `ops`, `blocks`, `title` or `question`"));
        }
        if ops.is_some() && blocks.is_some() {
            return Err(format!("{name}: give `ops` or `blocks`, not both"));
        }
        let given: Vec<&Value> =
            blocks.iter().flatten().chain(ops.iter().flatten().filter_map(|o| o.get("block"))).collect();
        no_plan(given).map_err(|e| format!("{name}: {e}"))?;
        let title = title.map(|t| line(t, "the title")).transpose().map_err(|e| format!("{name}: {e}"))?;
        if title.as_deref() == Some("") {
            return Err(format!("{name}: an experiment needs a title"));
        }
        let question = question.map(|q| line(q, "the question")).transpose().map_err(|e| format!("{name}: {e}"))?;
        let mut kept = vec![];
        let r = change(&home(), &project, s(args, "experiment"), &by, |x| {
            let mut done = vec![];
            let mut page = x.page();
            if let Some(b) = &blocks {
                kept = canvas::set_blocks(&mut page, b, ctx, &by).map_err(|e| format!("nothing was changed:\n{e}"))?;
                done.push(format!("{} block{}", page.blocks.len(), if page.blocks.len() == 1 { "" } else { "s" }));
            }
            if let Some(o) = &ops {
                let (d, k) = canvas::edit_blocks(&mut page, o, ctx, &by)?;
                kept = k;
                done.extend(d);
            }
            x.take_blocks(page);
            if let Some(t) = &title {
                x.title = t.clone();
                done.push("the title".into());
            }
            if let Some(q) = &question {
                x.question = q.clone();
                done.push("the question".into());
            }
            Ok(done)
        });
        match r {
            Ok((x, done)) => Ok(format!("Experiment {} is now version {}: {}.", x.id, x.version, done.join("; "))),
            Err(e) => {
                canvas::forget_kept(ctx.session_dir, &kept);
                Err(format!("{name}: {e}"))
            }
        }
    }
}

pub struct SetStatus;

impl Tool for SetStatus {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "experiment_set_status".into(),
            description: format!(
                "Set the status of one of this project's experiments ({STATUS_HELP}), and optionally a line on how it \
                 stands (`note`: why it failed, say) and the runs done of how many. Set running when the first run \
                 starts, and done once the results are in and the conclusion is written on the page."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "experiment": {"type": "string"},
                    "status": {"type": "string", "enum": STATUSES},
                    "note": {"type": "string"},
                    "runs_done": {"type": "integer"},
                    "runs_total": {"type": "integer"}
                },
                "required": ["experiment", "status"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = "experiment_set_status";
        let (project, by) = whose(ctx.session_dir).map_err(|e| format!("{name}: {e}"))?;
        let home = home();
        let id = s(args, "experiment");
        let old = get(&home, &project, id).map_err(|e| format!("{name}: {e}"))?;
        let note = args.get("note").and_then(Value::as_str);
        let x = set_status(&home, &project, id, s(args, "status"), note, runs_of(args, old.runs), &by)
            .map_err(|e| format!("{name}: {e}"))?;
        Ok(format!("Experiment {} {:?} is {}.", x.id, x.title, x.state()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn keeps_experiments_per_project() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let x = create(h, "p-1", "Boltz vs Chai", "Which places the ligand better?", "s1", |_| Ok(())).unwrap();
        assert!(x.id.starts_with('x') && x.status == "planned" && x.chats == ["s1"]);
        assert!(list(h, "p-2").is_empty());
        let x = set_status(h, "p-1", &x.id, "Running", None, Some(Runs { done: 7, total: 12 }), "s2").unwrap();
        assert_eq!((x.state().as_str(), x.chats.len(), x.version), ("running, 7 of 12 runs", 2, 2));
        assert!(x.started.is_some() && x.finished.is_none());
        let x = set_status(h, "p-1", &x.id, "failed", Some("ran out of GPU memory"), None, YOU).unwrap();
        assert!(x.finished.is_some() && x.note == "ran out of GPU memory" && x.by == YOU && x.chats.len() == 2);
        assert!(set_status(h, "p-1", &x.id, "paused", None, None, YOU).is_err());
        let x = edit(h, "p-1", &x.id, Some("Boltz-1 vs Chai-1"), None, YOU).unwrap();
        assert_eq!(list(h, "p-1")[0].title, "Boltz-1 vs Chai-1");
        assert!(get(h, "p-1", "../x").is_err() && dir(h, "../p").is_err());
        remove(h, "p-1", &x.id).unwrap();
        assert!(list(h, "p-1").is_empty());
    }

    #[test]
    fn tools_need_a_project_and_refuse_plan_blocks() {
        let s = tempfile::tempdir().unwrap();
        let config = leeway_core::Config::default();
        let ctx = ToolContext {
            workdir: s.path(),
            session_dir: s.path(),
            output_path: s.path().join("out.txt"),
            config: &config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let e = Create.call(&json!({"title": "T", "question": "Q"}), &ctx).unwrap_err();
        assert!(e.contains("belong to a project"), "{e}");
        assert!(no_plan(&[json!({"type": "plan"})]).is_err());
        assert!(no_plan(&[json!({"type": "facts", "items": []})]).is_ok());
    }

    #[test]
    fn blocks_follow_the_canvas_rules() {
        // The page's blocks go through the canvas's checks: ids, versions and who changed them.
        let s = tempfile::tempdir().unwrap();
        let config = leeway_core::Config::default();
        let ctx = ToolContext {
            workdir: s.path(),
            session_dir: s.path(),
            output_path: s.path().join("out.txt"),
            config: &config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let x = create(h, "p", "T", "Q", "s1", |x| {
            let mut page = x.page();
            canvas::set_blocks(
                &mut page,
                &[
                    json!({"type": "facts", "items": [{"label": "Setup", "value": "5 samples"}]}),
                    json!({"type": "callout", "text": "Too early"}),
                ],
                &ctx,
                "s1",
            )?;
            x.take_blocks(page);
            Ok(())
        })
        .unwrap();
        assert_eq!(x.blocks[1]["id"], json!("b2"));
        assert_eq!(x.blocks[1]["by"], json!("s1"));
        let (x, done) = change(h, "p", &x.id, "s2", |x| {
            let mut page = x.page();
            let (d, _) = canvas::edit_blocks(
                &mut page,
                &[json!({"op": "replace_text", "id": "b2", "find": "Too early", "with": "Boltz wins", "v": 1})],
                &ctx,
                "s2",
            )?;
            x.take_blocks(page);
            Ok(d)
        })
        .unwrap();
        assert_eq!(done, ["changed text in b2 (v2)"]);
        assert_eq!((x.blocks[1]["by"].as_str(), x.blocks[0]["by"].as_str()), (Some("s2"), Some("s1")));
        // A stale version changes nothing.
        let err = change(h, "p", &x.id, "s1", |x| {
            let mut page = x.page();
            canvas::edit_blocks(&mut page, &[json!({"op": "delete", "id": "b2", "v": 1})], &ctx, "s1")
        })
        .unwrap_err();
        assert!(err.contains("changed since you read it"), "{err}");
        assert_eq!(get(h, "p", &x.id).unwrap().version, 2);
    }
}
