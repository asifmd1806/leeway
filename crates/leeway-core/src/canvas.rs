//! Canvases: plans, reports and notes the model writes as pages of blocks, which the app shows read-only in the side
//! panel and the project's Artifacts tab.
//!
//! A canvas is an artifact of kind `canvas` (see [`crate::artifact`]), so it stays with the chat that wrote it and the
//! project's other chats can read it. Its file is the page:
//!
//! ```text
//! artifacts/canvases/<id>.json   the page: title, kind, version and blocks
//! ```
//!
//! Unlike other artifacts, a canvas's id doesn't come from its content: it is made when the page is first written and
//! stays as the page changes. Each change bumps the page's version and the artifact's hash, so the app sees it.
//!
//! The model writes a page with [`WRITE`], changes blocks with [`EDIT`] and reads it with [`READ`] (an outline unless
//! it asks for blocks). Every block has a short id (`b1`, `b2`…) that stays, a version `v` that goes up each time the
//! block changes, and `by`, who changed it last. An edit can name the version of the block it read, so a block that
//! changed since is not overwritten. Other chats of the same workspace can read a canvas but not write it.
//!
//! Blocks: `markdown {text}`, `callout {tone, text}`, `checklist {items: [{id, text, state, evidence?}]}`,
//! `table {columns, rows}` or `table {artifact}` (a CSV or TSV artifact), `facts {items: [{label, value}]}`,
//! `code {lang?, text}`, `plan` (the chat's live plan, see [`crate::plan`]) and `image`, `video`, `audio`, `file`
//! `{artifact, caption?}` (a path is kept as an artifact first).

use crate::artifact::{self, Entry, Kind};
use crate::tool::{Tool, ToolContext, ToolSpec};
use crate::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const WRITE: &str = "canvas_write";
pub const EDIT: &str = "canvas_edit";
pub const READ: &str = "canvas_read";
pub const TOOLS: [&str; 3] = [WRITE, EDIT, READ];
/// The MIME type of a canvas's file.
pub const MIME: &str = "application/vnd.leeway.canvas+json";
/// What a page is.
pub const KINDS: [&str; 5] = ["plan", "report", "notes", "design", "doc"];
pub const BLOCKS: [&str; 11] =
    ["markdown", "callout", "checklist", "table", "facts", "code", "plan", "image", "video", "audio", "file"];
pub const TONES: [&str; 4] = ["info", "pass", "warn", "fail"];
pub const STATES: [&str; 6] = ["todo", "doing", "done", "pass", "fail", "skip"];
/// Most blocks a page holds.
const MAX_BLOCKS: usize = 400;
/// Longest text in a block, in characters.
const MAX_TEXT: usize = 60_000;
/// Most rows in a table and items in a checklist or facts block.
const MAX_ROWS: usize = 2_000;
/// Biggest page file.
const MAX_PAGE: usize = 4 << 20;
/// Who changed a block: the model (the person's edits come later).
const AGENT: &str = "agent";

/// A canvas page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub id: String,
    pub title: String,
    /// One of [`KINDS`].
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Goes up with every write or edit.
    pub version: u64,
    /// Each an object with `id`, `type`, `v`, `by` and the fields of its type.
    pub blocks: Vec<Value>,
    /// The number of the next block id.
    pub next: u64,
    pub created: f64,
    pub updated: f64,
}

/// The file of canvas `id` in the session in `session_dir`.
pub fn path(session_dir: &Path, id: &str) -> PathBuf {
    artifact::dir(session_dir).join("canvases").join(format!("{id}.json"))
}

impl Page {
    /// The canvas `id` of the session in `session_dir`.
    pub fn load(session_dir: &Path, id: &str) -> Option<Page> {
        let id = id.trim();
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        serde_json::from_slice(&std::fs::read(path(session_dir, id)).ok()?).ok()
    }

    pub fn block(&self, id: &str) -> Option<&Value> {
        self.blocks.iter().find(|b| bid(b) == id.trim())
    }

    fn position(&self, id: &str) -> Result<usize, String> {
        self.blocks.iter().position(|b| bid(b) == id.trim()).ok_or_else(|| format!("no block {id:?} on this canvas"))
    }

    fn new_block_id(&mut self) -> String {
        loop {
            self.next += 1;
            let id = format!("b{}", self.next);
            if self.block(&id).is_none() {
                return id;
            }
        }
    }

    /// The outline the model reads: one line for the page and one for each block.
    pub fn outline(&self, session_dir: &Path) -> String {
        let mut out = vec![format!(
            "Canvas {} {:?} ({}, version {}, {} block{})",
            self.id,
            self.title,
            self.kind,
            self.version,
            self.blocks.len(),
            if self.blocks.len() == 1 { "" } else { "s" }
        )];
        for b in &self.blocks {
            out.push(format!(
                "{} v{} {}: {}",
                bid(b),
                b.get("v").and_then(Value::as_u64).unwrap_or(1),
                btype(b),
                gist(b, session_dir)
            ));
        }
        out.join("\n")
    }
}

fn bid(b: &Value) -> &str {
    b.get("id").and_then(Value::as_str).unwrap_or("")
}

fn btype(b: &Value) -> &str {
    b.get("type").and_then(Value::as_str).unwrap_or("")
}

fn first_line(s: &str, max: usize) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.chars().count() > max {
        format!("{}…", line.chars().take(max - 1).collect::<String>())
    } else {
        line.to_string()
    }
}

/// A block in a few words, for the outline.
fn gist(b: &Value, session_dir: &Path) -> String {
    let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("");
    let n = |k: &str| b.get(k).and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    match btype(b) {
        "markdown" => first_line(s("text"), 80),
        "callout" => format!("{} {}", s("tone"), first_line(s("text"), 70)),
        "code" => format!(
            "{} lines{}",
            s("text").lines().count(),
            if s("lang").is_empty() { String::new() } else { format!(" of {}", s("lang")) }
        ),
        "checklist" => {
            let items = b.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
            let done = items
                .iter()
                .filter(|i| matches!(i.get("state").and_then(Value::as_str), Some("done" | "pass" | "skip")))
                .count();
            let failed = items.iter().filter(|i| i.get("state").and_then(Value::as_str) == Some("fail")).count();
            let failed = if failed > 0 { format!(", {failed} failed") } else { String::new() };
            format!("{done} of {} done{failed}", items.len())
        }
        "table" if !s("artifact").is_empty() => format!("from the artifact {}", s("artifact")),
        "table" => format!("{} columns, {} rows", n("columns"), n("rows")),
        "facts" => format!("{} facts", n("items")),
        "plan" => match crate::plan::Plan::load(session_dir) {
            Some(p) => format!("the chat's plan, {} of {} done", p.done(), p.steps.len()),
            None => "the chat's plan (it has none yet)".into(),
        },
        _ => {
            let cap = first_line(s("caption"), 60);
            format!("artifact {}{}", s("artifact"), if cap.is_empty() { String::new() } else { format!(", {cap}") })
        }
    }
}

/// Where a canvas is: the page, the session folder it is in, and for another chat's canvas that chat's title.
pub struct Found {
    pub page: Page,
    pub dir: PathBuf,
    /// None: the canvas is this chat's.
    pub chat: Option<String>,
}

/// The canvas `id`: this chat's, or one of its explicit workspace's other chats'.
pub fn find(session_dir: &Path, id: &str) -> Option<Found> {
    if let Some(page) = Page::load(session_dir, id) {
        return Some(Found { page, dir: session_dir.to_path_buf(), chat: None });
    }
    let f =
        artifact::others(session_dir).into_iter().find(|f| f.entry.id == id.trim() && f.entry.kind == Kind::Canvas)?;
    let page = Page::load(&f.dir, id)?;
    Some(Found { page, dir: f.dir, chat: Some(f.chat) })
}

/// A new canvas id: `c` and 11 hex digits, not used in this session yet.
fn new_id(session_dir: &Path) -> String {
    use std::hash::{BuildHasher, Hasher};
    loop {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0),
        );
        let id = format!("c{:011x}", h.finish() & 0xfff_ffff_ffff);
        if !path(session_dir, &id).exists() {
            return id;
        }
    }
}

/// Save `page` and put it on the session's artifact list (or update its entry there). Returns the entry.
pub fn store(session_dir: &Path, page: &Page, made_by: artifact::MadeBy, turn: u64) -> Result<Entry, String> {
    let bytes = serde_json::to_vec_pretty(page).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_PAGE {
        return Err(format!(
            "the page would be {}, over the {} a canvas can hold",
            artifact::human_size(bytes.len() as u64),
            artifact::human_size(MAX_PAGE as u64)
        ));
    }
    let file = path(session_dir, &page.id);
    std::fs::create_dir_all(file.parent().unwrap_or(session_dir))
        .map_err(|e| format!("could not save the canvas: {e}"))?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, &bytes)
        .and_then(|_| std::fs::rename(&tmp, &file))
        .map_err(|e| format!("could not save the canvas: {e}"))?;
    let hash = artifact::hash_file(&file, None).map_err(|e| format!("could not read the canvas back: {e}"))?;
    let mut index = artifact::Index::load(session_dir);
    let title = artifact::clean_title(Some(&page.title)).unwrap_or_else(|| "Untitled".into());
    let entry = match index.artifacts.iter_mut().find(|a| a.id == page.id) {
        Some(a) => {
            a.title = title;
            a.size = bytes.len() as u64;
            a.hash = hash;
            a.updated = Some(page.updated);
            a.clone()
        }
        None => {
            let e = Entry {
                id: page.id.clone(),
                kind: Kind::Canvas,
                title,
                file: Some(format!("canvases/{}.json", page.id)),
                source: file.display().to_string(),
                mime: MIME.into(),
                size: bytes.len() as u64,
                width: None,
                height: None,
                made_by,
                turn,
                how: artifact::How::Saved,
                created: page.created,
                hash,
                updated: Some(page.updated),
                made_with: None,
            };
            index.artifacts.push(e.clone());
            e
        }
    };
    index.store(session_dir).map_err(|e| format!("could not save the artifacts list: {e}"))?;
    Ok(entry)
}

// ---- blocks ------------------------------------------------------------------------------------------------------

/// What a block's media or table may point at: a path is kept as an artifact of this chat first.
struct Media<'a> {
    ctx: &'a ToolContext<'a>,
    /// Artifacts kept from paths while checking blocks (removed again when the write fails).
    kept: Vec<String>,
}

impl Media<'_> {
    /// The artifact a block names, or the path it gives kept as one.
    fn artifact(&mut self, b: &Map<String, Value>, kind: Option<Kind>) -> Result<String, String> {
        let s = |k: &str| b.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty());
        if let Some(id) = s("artifact") {
            let known = artifact::Index::load(self.ctx.session_dir).get(id).is_some()
                || artifact::others(self.ctx.session_dir).iter().any(|f| f.entry.id == id);
            return if known {
                Ok(id.to_string())
            } else {
                Err(format!("no artifact {id:?} in this chat or its workspace"))
            };
        }
        let Some(p) = s("path") else { return Err("give `artifact` (an artifact id) or `path` (a file)".into()) };
        let p = Path::new(p);
        let p = if p.is_absolute() { p.to_path_buf() } else { self.ctx.workdir.join(p) };
        let (made_by, turn) = artifact::made_by(self.ctx.session_dir);
        let opts = artifact::Add {
            title: s("caption").map(String::from),
            kind,
            how: artifact::How::Saved,
            made_by,
            turn,
            copy_max: artifact::copy_max(self.ctx.config),
        };
        let (e, new) = artifact::add(self.ctx.session_dir, &p, &opts)?;
        if new {
            self.kept.push(e.id.clone());
        }
        Ok(e.id)
    }

    fn undo(&self) {
        for id in &self.kept {
            let _ = artifact::remove(self.ctx.session_dir, id);
        }
    }
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => other.to_string(),
    }
}

fn limited(s: String, what: &str) -> Result<String, String> {
    if s.chars().count() > MAX_TEXT {
        return Err(format!("{what} is over {MAX_TEXT} characters"));
    }
    Ok(s)
}

fn one_of(v: Option<&Value>, allowed: &[&str], default: &str, what: &str) -> Result<String, String> {
    let s = text_of(v).trim().to_ascii_lowercase();
    if s.is_empty() {
        return Ok(default.into());
    }
    if allowed.contains(&s.as_str()) {
        Ok(s)
    } else {
        Err(format!("{what} {s:?} isn't one of {}", allowed.join(", ")))
    }
}

/// Check a block the model gave and keep only the fields of its type. `id` and `v` are set by the caller.
fn clean(raw: &Value, media: &mut Media<'_>) -> Result<Map<String, Value>, String> {
    let Some(b) = raw.as_object() else { return Err("a block must be an object with a `type`".into()) };
    let ty = text_of(b.get("type")).trim().to_ascii_lowercase();
    if !BLOCKS.contains(&ty.as_str()) {
        return Err(format!("unknown block type {ty:?}; use one of {}", BLOCKS.join(", ")));
    }
    let mut out = Map::new();
    out.insert("type".into(), json!(ty));
    match ty.as_str() {
        "markdown" => {
            out.insert("text".into(), json!(limited(text_of(b.get("text")), "the text")?));
        }
        "callout" => {
            out.insert("tone".into(), json!(one_of(b.get("tone"), &TONES, "info", "tone")?));
            out.insert("text".into(), json!(limited(text_of(b.get("text")), "the text")?));
        }
        "code" => {
            let lang = text_of(b.get("lang")).trim().to_string();
            if !lang.is_empty() {
                out.insert("lang".into(), json!(lang));
            }
            out.insert("text".into(), json!(limited(text_of(b.get("text")), "the code")?));
        }
        "checklist" => {
            let raw: Vec<Value> = b.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
            if raw.len() > MAX_ROWS {
                return Err(format!("a checklist holds at most {MAX_ROWS} items"));
            }
            let mut items: Vec<Value> = vec![];
            let mut used = std::collections::HashSet::new();
            for (k, it) in raw.iter().enumerate() {
                let (text, state, evidence, id) = match it {
                    Value::String(s) => (s.clone(), String::from("todo"), String::new(), String::new()),
                    Value::Object(o) => (
                        text_of(o.get("text")),
                        one_of(o.get("state"), &STATES, "todo", &format!("item {} state", k + 1))?,
                        text_of(o.get("evidence")),
                        text_of(o.get("id")).trim().to_string(),
                    ),
                    _ => return Err(format!("checklist item {} must be text or an object with `text`", k + 1)),
                };
                if text.trim().is_empty() {
                    return Err(format!("checklist item {} has no text", k + 1));
                }
                let id = if id.is_empty() || used.contains(&id) {
                    (1..)
                        .map(|n| format!("i{n}"))
                        .find(|i| {
                            !used.contains(i) && !raw.iter().any(|r| r.get("id").and_then(Value::as_str) == Some(i))
                        })
                        .unwrap_or_default()
                } else {
                    id
                };
                used.insert(id.clone());
                let mut item = json!({"id": id, "text": limited(text, "an item")?, "state": state});
                if !evidence.trim().is_empty() {
                    item["evidence"] = json!(limited(evidence, "the evidence")?);
                }
                items.push(item);
            }
            out.insert("items".into(), Value::Array(items));
        }
        "facts" => {
            let raw: Vec<Value> = b.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
            if raw.len() > MAX_ROWS {
                return Err(format!("a facts block holds at most {MAX_ROWS} facts"));
            }
            let items: Vec<Value> = raw
                .iter()
                .map(|o| json!({"label": text_of(o.get("label")), "value": text_of(o.get("value"))}))
                .collect();
            out.insert("items".into(), Value::Array(items));
        }
        "table" => {
            if b.get("artifact").or_else(|| b.get("path")).is_some() {
                let id = media.artifact(b, None)?;
                out.insert("artifact".into(), json!(id));
            } else {
                let columns: Vec<String> = b
                    .get("columns")
                    .and_then(Value::as_array)
                    .map(|c| c.iter().map(|v| text_of(Some(v))).collect())
                    .unwrap_or_default();
                let rows: Vec<Vec<String>> = b
                    .get("rows")
                    .and_then(Value::as_array)
                    .map(|r| {
                        r.iter()
                            .map(|row| {
                                row.as_array()
                                    .map(|c| c.iter().map(|v| text_of(Some(v))).collect())
                                    .unwrap_or_else(|| vec![text_of(Some(row))])
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if columns.is_empty() && rows.is_empty() {
                    return Err("a table needs `columns` and `rows`, or `artifact` (a CSV or TSV artifact)".into());
                }
                if rows.len() > MAX_ROWS {
                    return Err(format!("a table holds at most {MAX_ROWS} rows; keep bigger ones as a CSV artifact"));
                }
                out.insert("columns".into(), json!(columns));
                out.insert("rows".into(), json!(rows));
            }
        }
        "plan" => {}
        media_type => {
            let kind = match media_type {
                "image" => Kind::Image,
                "video" => Kind::Video,
                "audio" => Kind::Audio,
                _ => Kind::File,
            };
            let id = media.artifact(b, Some(kind).filter(|k| *k != Kind::File))?;
            out.insert("artifact".into(), json!(id));
            let cap = text_of(b.get("caption")).trim().to_string();
            if !cap.is_empty() {
                out.insert("caption".into(), json!(limited(cap, "the caption")?));
            }
        }
    }
    // A short heading over any block.
    let title = text_of(b.get("title")).trim().to_string();
    if !title.is_empty() && ty != "markdown" {
        out.insert("title".into(), json!(artifact::clean_title(Some(&title)).unwrap_or_default()));
    }
    Ok(out)
}

/// The fields that say what a block shows (not its id, version or author), to tell whether it changed.
fn content(b: &Value) -> Value {
    let mut b = b.clone();
    if let Some(o) = b.as_object_mut() {
        o.remove("id");
        o.remove("v");
        o.remove("by");
    }
    b
}

/// Put a block cleaned by [`clean`] on the page as `id`: version 1 when new, else one more than `old`'s when it
/// changed.
fn finish(mut b: Map<String, Value>, id: String, old: Option<&Value>, by: &str) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), json!(id));
    let fresh = Value::Object(b.clone());
    let v = match old {
        Some(o) if content(o) == content(&fresh) => return o.clone(),
        Some(o) => o.get("v").and_then(Value::as_u64).unwrap_or(1) + 1,
        None => 1,
    };
    out.append(&mut b);
    out.insert("v".into(), json!(v));
    out.insert("by".into(), json!(by));
    Value::Object(out)
}

fn check_version(op: &Value, block: &Value) -> Result<(), String> {
    let Some(want) = op.get("v").and_then(Value::as_u64) else { return Ok(()) };
    let now = block.get("v").and_then(Value::as_u64).unwrap_or(1);
    if want != now {
        return Err(format!(
            "block {} changed since you read it (you read v{want}, it is v{now}); read it again",
            bid(block)
        ));
    }
    Ok(())
}

/// Where an `insert` or `move` puts a block: after `after`, before `before`, or at the end.
fn place(page: &Page, op: &Value) -> Result<usize, String> {
    let s = |k: &str| op.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty());
    match (s("after"), s("before")) {
        (Some("start"), _) => Ok(0),
        (Some(a), _) => Ok(page.position(a)? + 1),
        (None, Some(b)) => page.position(b),
        (None, None) => Ok(page.blocks.len()),
    }
}

/// Apply one `canvas_edit` op to `page`. Returns what it did, for the reply.
fn apply(page: &mut Page, op: &Value, media: &mut Media<'_>, by: &str) -> Result<String, String> {
    let name = text_of(op.get("op")).trim().to_ascii_lowercase();
    let id = text_of(op.get("id")).trim().to_string();
    let need_id = || if id.is_empty() { Err(format!("{name} needs the block's `id`")) } else { Ok(()) };
    match name.as_str() {
        "insert" => {
            let raw = op.get("block").ok_or("insert needs a `block`")?;
            if page.blocks.len() >= MAX_BLOCKS {
                return Err(format!("a canvas holds at most {MAX_BLOCKS} blocks"));
            }
            let at = place(page, op)?;
            let b = clean(raw, media)?;
            let id = page.new_block_id();
            page.blocks.insert(at, finish(b, id.clone(), None, by));
            Ok(format!("inserted {id}"))
        }
        "update" => {
            need_id()?;
            let i = page.position(&id)?;
            let old = page.blocks[i].clone();
            check_version(op, &old)?;
            let mut merged = old.as_object().cloned().unwrap_or_default();
            let Some(fields) = op.get("block").and_then(Value::as_object) else {
                return Err("update needs `block`, the fields to change".into());
            };
            for (k, v) in fields {
                if !matches!(k.as_str(), "id" | "v" | "by") {
                    merged.insert(k.clone(), v.clone());
                }
            }
            let b = clean(&Value::Object(merged), media)?;
            page.blocks[i] = finish(b, id.clone(), Some(&old), by);
            Ok(format!("updated {id} (v{})", page.blocks[i]["v"]))
        }
        "replace_text" => {
            need_id()?;
            let i = page.position(&id)?;
            check_version(op, &page.blocks[i])?;
            let find = text_of(op.get("find"));
            let with = text_of(op.get("with"));
            if find.is_empty() {
                return Err("replace_text needs `find`".into());
            }
            let old = page.blocks[i].clone();
            let text = old
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("block {id} ({}) has no text to change", btype(&old)))?;
            match text.matches(&find).count() {
                0 => return Err(format!("block {id} doesn't contain {find:?}")),
                1 => {}
                n => {
                    return Err(format!(
                        "block {id} contains {find:?} {n} times; give more of the text so it is found once"
                    ))
                }
            }
            let mut b = old.as_object().cloned().unwrap_or_default();
            b.insert("text".into(), json!(limited(text.replacen(&find, &with, 1), "the text")?));
            let b = clean(&Value::Object(b), media)?;
            page.blocks[i] = finish(b, id.clone(), Some(&old), by);
            Ok(format!("changed text in {id} (v{})", page.blocks[i]["v"]))
        }
        "move" => {
            need_id()?;
            let i = page.position(&id)?;
            let b = page.blocks.remove(i);
            let at = match place(page, op) {
                Ok(at) => at,
                Err(e) => {
                    page.blocks.insert(i, b);
                    return Err(e);
                }
            };
            page.blocks.insert(at, b);
            Ok(format!("moved {id}"))
        }
        "delete" => {
            need_id()?;
            let i = page.position(&id)?;
            check_version(op, &page.blocks[i])?;
            page.blocks.remove(i);
            Ok(format!("deleted {id}"))
        }
        "check" => {
            need_id()?;
            let i = page.position(&id)?;
            check_version(op, &page.blocks[i])?;
            let old = page.blocks[i].clone();
            if btype(&old) != "checklist" {
                return Err(format!("block {id} isn't a checklist"));
            }
            let item = text_of(op.get("item")).trim().to_string();
            let mut items = old.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
            let k = items
                .iter()
                .position(|it| it.get("id").and_then(Value::as_str) == Some(item.as_str()))
                .ok_or_else(|| format!("checklist {id} has no item {item:?}"))?;
            let state = one_of(op.get("state"), &STATES, "done", "state")?;
            items[k]["state"] = json!(state);
            if let Some(e) = op.get("evidence") {
                let e = text_of(Some(e));
                if e.trim().is_empty() {
                    if let Some(o) = items[k].as_object_mut() {
                        o.remove("evidence");
                    }
                } else {
                    items[k]["evidence"] = json!(limited(e, "the evidence")?);
                }
            }
            let mut b = old.as_object().cloned().unwrap_or_default();
            b.insert("items".into(), Value::Array(items));
            let b = clean(&Value::Object(b), media)?;
            page.blocks[i] = finish(b, id.clone(), Some(&old), by);
            Ok(format!("{id} item {item} is {state}"))
        }
        "" => Err("each op needs `op`".into()),
        other => Err(format!("unknown op {other:?}; use insert, update, replace_text, move, delete or check")),
    }
}

// ---- the tools ---------------------------------------------------------------------------------------------------

/// Give the model the canvas tools when artifacts and canvases are on; take them away otherwise.
pub fn install(registry: &mut crate::plugin::Registry, config: &crate::Config) {
    for t in TOOLS {
        registry.remove_tool(t);
    }
    if config.artifacts && config.canvas {
        registry.add_tool(Arc::new(WriteTool));
        registry.add_tool(Arc::new(EditTool));
        registry.add_tool(Arc::new(ReadTool));
    }
}

/// The JSON schema of one block, for tools that take blocks.
pub fn block_schema() -> Value {
    json!({
        "type": "object",
        "description": "A block. markdown {text}; callout {tone: info|pass|warn|fail, text}; checklist {items: [{text, state: todo|doing|done|pass|fail|skip, evidence?}]}; table {columns, rows} or {artifact} for a CSV or TSV artifact; facts {items: [{label, value}]}; code {lang?, text}; plan {} shows this chat's live plan; image|video|audio|file {artifact or path, caption?}. Any block but markdown may have a short `title`.",
        "properties": {
            "type": {"type": "string", "enum": BLOCKS},
            "id": {"type": "string", "description": "Only with canvas_write over an existing canvas: keep a block's id."},
            "title": {"type": "string"},
            "text": {"type": "string"},
            "tone": {"type": "string", "enum": TONES},
            "lang": {"type": "string"},
            "items": {"type": "array", "items": {"type": "object"}},
            "columns": {"type": "array", "items": {"type": "string"}},
            "rows": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}},
            "artifact": {"type": "string", "description": "An artifact id (see artifact_list)."},
            "path": {"type": "string", "description": "A file to keep as an artifact and show."},
            "caption": {"type": "string"}
        },
        "required": ["type"]
    })
}

struct WriteTool;

impl Tool for WriteTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: WRITE.into(),
            description: leeway_prompts::render(
                "tools/canvas_write.md.jinja",
                leeway_prompts::context! { canvas_edit => EDIT },
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "canvas": {"type": "string", "description": "A canvas id of this chat, to write over it."},
                    "title": {"type": "string"},
                    "kind": {"type": "string", "enum": KINDS, "description": "Leave out for doc."},
                    "template": {"type": "string", "description": "The template the page follows, if any."},
                    "blocks": {"type": "array", "items": block_schema()}
                },
                "required": ["title", "blocks"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let title = artifact::clean_title(args.get("title").and_then(Value::as_str))
            .ok_or_else(|| format!("{WRITE}: `title` is required"))?;
        let kind = one_of(args.get("kind"), &KINDS, "doc", "kind").map_err(|e| format!("{WRITE}: {e}"))?;
        let raw: Vec<Value> = match args.get("blocks") {
            Some(Value::Array(a)) => a.clone(),
            None | Some(Value::Null) => vec![],
            Some(_) => return Err(format!("{WRITE}: `blocks` must be a list")),
        };
        if raw.len() > MAX_BLOCKS {
            return Err(format!("{WRITE}: a canvas holds at most {MAX_BLOCKS} blocks"));
        }
        let existing = args.get("canvas").and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty());
        let old = match existing {
            Some(id) => match Page::load(ctx.session_dir, id) {
                Some(p) => Some(p),
                None => {
                    return Err(match find(ctx.session_dir, id) {
                        Some(f) => format!(
                            "{WRITE}: canvas {id} belongs to the chat {:?}, so it is read-only here; read it with {READ}, or write a new canvas",
                            f.chat.unwrap_or_default()
                        ),
                        None => format!("{WRITE}: this chat has no canvas {id}; leave out `canvas` to make a new one"),
                    })
                }
            },
            None => None,
        };
        let t = now();
        let mut page =
            old.clone().unwrap_or_else(|| Page { id: new_id(ctx.session_dir), created: t, ..Default::default() });
        page.title = title;
        page.kind = kind;
        page.template = args.get("template").and_then(Value::as_str).and_then(|s| artifact::clean_title(Some(s)));
        let kept =
            set_blocks(&mut page, &raw, ctx, AGENT).map_err(|e| format!("{WRITE}: nothing was written:\n{e}"))?;
        page.version += 1;
        page.updated = t;
        let (made_by, turn) = artifact::made_by(ctx.session_dir);
        if let Err(e) = store(ctx.session_dir, &page, made_by, turn) {
            forget_kept(ctx.session_dir, &kept);
            return Err(format!("{WRITE}: {e}"));
        }
        let ids: Vec<&str> = page.blocks.iter().map(bid).collect();
        Ok(format!(
            "{} canvas {} {:?} ({}), version {}; the person sees it beside the chat. Blocks: {}.",
            if old.is_some() { "Wrote" } else { "Made" },
            page.id,
            page.title,
            page.kind,
            page.version,
            if ids.is_empty() { "none".to_string() } else { ids.join(", ") }
        ))
    }
}

struct EditTool;

impl Tool for EditTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: EDIT.into(),
            description: leeway_prompts::render(
                "tools/canvas_edit.md.jinja",
                leeway_prompts::context! { canvas_read => READ },
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "canvas": {"type": "string"},
                    "ops": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "op": {"type": "string", "enum": ["insert", "update", "replace_text", "move", "delete", "check"]},
                                "id": {"type": "string", "description": "The block."},
                                "v": {"type": "integer", "description": "The block's version you read."},
                                "block": block_schema(),
                                "after": {"type": "string"},
                                "before": {"type": "string"},
                                "find": {"type": "string"},
                                "with": {"type": "string"},
                                "item": {"type": "string", "description": "A checklist item's id."},
                                "state": {"type": "string", "enum": STATES},
                                "evidence": {"type": "string"}
                            },
                            "required": ["op"]
                        }
                    }
                },
                "required": ["canvas", "ops"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let id = args
            .get("canvas")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .ok_or_else(|| format!("{EDIT}: `canvas` is required"))?;
        let mut page = match Page::load(ctx.session_dir, id) {
            Some(p) => p,
            None => {
                return Err(match find(ctx.session_dir, id) {
                    Some(f) => format!(
                        "{EDIT}: canvas {id} belongs to the chat {:?}, so it is read-only here",
                        f.chat.unwrap_or_default()
                    ),
                    None => format!("{EDIT}: this chat has no canvas {id}"),
                })
            }
        };
        let ops: Vec<Value> = args.get("ops").and_then(Value::as_array).cloned().unwrap_or_default();
        if ops.is_empty() {
            return Err(format!("{EDIT}: `ops` must list at least one op"));
        }
        let (done, kept) = edit_blocks(&mut page, &ops, ctx, AGENT).map_err(|e| format!("{EDIT}: {e}"))?;
        page.version += 1;
        page.updated = now();
        let (made_by, turn) = artifact::made_by(ctx.session_dir);
        if let Err(e) = store(ctx.session_dir, &page, made_by, turn) {
            forget_kept(ctx.session_dir, &kept);
            return Err(format!("{EDIT}: {e}"));
        }
        Ok(format!("Canvas {} is now version {}: {}.", page.id, page.version, done.join("; ")))
    }
}

struct ReadTool;

impl Tool for ReadTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: READ.into(),
            description: leeway_prompts::render(
                "tools/canvas_read.md.jinja",
                leeway_prompts::context! { artifact_list => crate::artifact::LIST },
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "canvas": {"type": "string"},
                    "ids": {"type": "array", "items": {"type": "string"}, "description": "Blocks to read in full."},
                    "full": {"type": "boolean"}
                },
                "required": ["canvas"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let id = args
            .get("canvas")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .ok_or_else(|| format!("{READ}: `canvas` is required"))?;
        let f =
            find(ctx.session_dir, id).ok_or_else(|| format!("{READ}: no canvas {id} in this chat or its workspace"))?;
        let from = match &f.chat {
            Some(c) => format!("\nfrom the chat {c:?} (read-only)"),
            None => String::new(),
        };
        let ids: Vec<String> = match args.get("ids") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        let full = args.get("full").and_then(Value::as_bool).unwrap_or(false);
        if !full && ids.is_empty() {
            return Ok(format!("{}{from}", f.page.outline(&f.dir)));
        }
        let mut out = vec![format!(
            "Canvas {} {:?} ({}, version {}){from}",
            f.page.id, f.page.title, f.page.kind, f.page.version
        )];
        let show = |b: &Value| {
            let mut b = b.clone();
            if btype(&b) == "plan" {
                b["steps"] = match crate::plan::Plan::load(&f.dir) {
                    Some(p) => json!(p.render()),
                    None => json!("(no plan yet)"),
                };
            }
            serde_json::to_string(&b).unwrap_or_default()
        };
        if full {
            out.extend(f.page.blocks.iter().map(show));
        } else {
            for i in &ids {
                match f.page.block(i) {
                    Some(b) => out.push(show(b)),
                    None => out.push(format!("{i}: no such block")),
                }
            }
        }
        Ok(out.join("\n"))
    }
}

// ---- blocks for other pages --------------------------------------------------------------------------------------

/// Put the blocks the model gave on `page` in place of its blocks, as [`WRITE`] does: each is checked, blocks that
/// give an old `id` of the page keep it (and their version when unchanged), and `by` is who changed them. A media
/// block's or table's `path` is kept as an artifact of the chat in `ctx` first. Returns the artifacts so kept, for
/// [`forget_kept`] when the page can't be saved; on an error nothing is kept and the page is as it was.
pub fn set_blocks(page: &mut Page, raw: &[Value], ctx: &ToolContext<'_>, by: &str) -> Result<Vec<String>, String> {
    if raw.len() > MAX_BLOCKS {
        return Err(format!("a page holds at most {MAX_BLOCKS} blocks"));
    }
    let old = page.clone();
    let mut media = Media { ctx, kept: vec![] };
    let mut errors = vec![];
    let mut taken = std::collections::HashSet::new();
    let mut pending: Vec<(Map<String, Value>, Option<Value>)> = vec![];
    for (k, rb) in raw.iter().enumerate() {
        match clean(rb, &mut media) {
            Ok(b) => {
                let keep = rb
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|i| old.block(i))
                    .cloned()
                    .filter(|o| taken.insert(bid(o).to_string()));
                pending.push((b, keep));
            }
            Err(e) => errors.push(format!("block {}: {e}", k + 1)),
        }
    }
    if !errors.is_empty() {
        media.undo();
        return Err(errors.join("\n"));
    }
    let mut blocks = vec![];
    for (b, keep) in pending {
        let id = match &keep {
            Some(o) => bid(o).to_string(),
            None => page.new_block_id(),
        };
        blocks.push(finish(b, id, keep.as_ref(), by));
    }
    page.blocks = blocks;
    Ok(media.kept)
}

/// Apply [`EDIT`]'s `ops` to `page` in order, all or none, with `by` as who changed the blocks. Returns what each op
/// did and the artifacts kept from paths (see [`set_blocks`]).
pub fn edit_blocks(
    page: &mut Page,
    ops: &[Value],
    ctx: &ToolContext<'_>,
    by: &str,
) -> Result<(Vec<String>, Vec<String>), String> {
    let before = page.clone();
    let mut media = Media { ctx, kept: vec![] };
    let mut done = vec![];
    for (k, op) in ops.iter().enumerate() {
        match apply(page, op, &mut media, by) {
            Ok(d) => done.push(d),
            Err(e) => {
                media.undo();
                *page = before;
                return Err(format!("op {} failed, so nothing was changed: {e}", k + 1));
            }
        }
    }
    Ok((done, media.kept))
}

/// Take back the artifacts [`set_blocks`] or [`edit_blocks`] kept, when the page they were for wasn't saved.
pub fn forget_kept(session_dir: &Path, kept: &[String]) {
    for id in kept {
        let _ = artifact::remove(session_dir, id);
    }
}

/// Fill in `blocks` as the app shows them (see [`shown`]): each media block's and artifact table's artifact found by
/// `lookup`, which gives its entry and file. Plan blocks are left as they are.
pub fn fill_media(blocks: &mut [Value], lookup: &mut dyn FnMut(&str) -> Option<(Entry, PathBuf)>, text_max: u64) {
    for b in blocks.iter_mut() {
        let ty = btype(b).to_string();
        if ty == "plan" {
            continue;
        }
        let Some(aid) = b.get("artifact").and_then(Value::as_str).map(String::from) else { continue };
        let Some((e, path)) = lookup(&aid) else { continue };
        let gone = !path.is_file();
        b["media"] =
            json!({"session": e.made_by.session, "kind": e.kind, "title": e.title, "mime": e.mime, "gone": gone});
        if ty == "table" && !gone {
            if let Ok(file) = std::fs::File::open(&path) {
                let mut buf = vec![];
                let _ = std::io::Read::read_to_end(&mut std::io::Read::take(file, text_max), &mut buf);
                b["text"] = json!(String::from_utf8_lossy(&buf));
            }
        }
    }
}

/// A one-line gist of each block, as the model reads in an outline: `b3 v2 checklist: 4 of 6 done`.
pub fn outline_lines(blocks: &[Value], session_dir: &Path) -> Vec<String> {
    blocks
        .iter()
        .map(|b| {
            format!(
                "{} v{} {}: {}",
                bid(b),
                b.get("v").and_then(Value::as_u64).unwrap_or(1),
                btype(b),
                gist(b, session_dir)
            )
        })
        .collect()
}

// ---- for the app -------------------------------------------------------------------------------------------------

/// Canvas `id` of the session in `session_dir` (or of its workspace) as the app shows it: each media block with its
/// artifact (`media`: `session`, `kind`, `title`, `mime`, `gone`; none when it no longer exists), each table from an
/// artifact with the artifact's `text` (up to `text_max` bytes), and each plan block with the chat's `steps`.
pub fn shown(session_dir: &Path, id: &str, text_max: u64) -> Option<Value> {
    let f = find(session_dir, id)?;
    let mut page = serde_json::to_value(&f.page).ok()?;
    let own = artifact::Index::load(&f.dir);
    let mut theirs: Option<Vec<artifact::Found>> = None;
    let mut lookup = |aid: &str| -> Option<(Entry, PathBuf)> {
        if let Some(e) = own.get(aid) {
            return Some((e.clone(), e.path(&f.dir)));
        }
        let all = theirs.get_or_insert_with(|| artifact::others(&f.dir));
        all.iter().find(|x| x.entry.id == aid).map(|x| (x.entry.clone(), x.path()))
    };
    if let Some(blocks) = page.get_mut("blocks").and_then(Value::as_array_mut) {
        for b in blocks.iter_mut().filter(|b| btype(b) == "plan") {
            b["steps"] = match crate::plan::Plan::load(&f.dir) {
                Some(p) => json!(p.steps),
                None => json!([]),
            };
        }
        fill_media(blocks, &mut lookup, text_max);
    }
    page["chat"] = json!(f.chat);
    Some(page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn ctx<'a>(s: &'a Path, w: &'a Path, config: &'a crate::Config) -> ToolContext<'a> {
        ToolContext {
            workdir: w,
            session_dir: s,
            output_path: s.join("out.txt"),
            config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        }
    }

    fn canvas_id(out: &str) -> String {
        out.split_whitespace().nth(2).unwrap().to_string()
    }

    #[test]
    fn writes_a_canvas_as_an_artifact() {
        let s = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        std::fs::write(w.path().join("shot.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        let config = crate::Config::default();
        let c = ctx(s.path(), w.path(), &config);
        let out = WriteTool
            .call(
                &json!({"title": "Release report", "kind": "report", "blocks": [
                    {"type": "markdown", "text": "# Summary\nAll good."},
                    {"type": "callout", "tone": "pass", "text": "Tests pass"},
                    {"type": "checklist", "items": ["Build", {"text": "Ship", "state": "doing"}]},
                    {"type": "table", "columns": ["a", "b"], "rows": [[1, 2]]},
                    {"type": "image", "path": "shot.png", "caption": "The new screen"},
                    {"type": "plan"}
                ]}),
                &c,
            )
            .unwrap();
        assert!(out.starts_with("Made canvas c"), "{out}");
        assert!(out.contains("b1, b2, b3, b4, b5, b6"), "{out}");
        let id = canvas_id(&out);
        let index = artifact::Index::load(s.path());
        let e = index.get(&id).unwrap();
        assert_eq!((e.kind, e.title.as_str(), e.mime.as_str()), (Kind::Canvas, "Release report", MIME));
        assert!(e.path(s.path()).is_file());
        // The image was kept as an artifact too.
        assert_eq!(index.artifacts.len(), 2);
        let page = Page::load(s.path(), &id).unwrap();
        assert_eq!(page.blocks[2]["items"][0], json!({"id": "i1", "text": "Build", "state": "todo"}));
        assert_eq!(page.blocks[3]["rows"], json!([["1", "2"]]));
        let outline = ReadTool.call(&json!({"canvas": id}), &c).unwrap();
        assert!(outline.contains("b3 v1 checklist: 0 of 2 done"), "{outline}");
        assert!(outline.contains("b6 v1 plan: the chat's plan (it has none yet)"), "{outline}");
        let shown = shown(s.path(), &id, 1 << 20).unwrap();
        assert_eq!(shown["blocks"][4]["media"]["kind"], json!("image"));
        assert_eq!(shown["blocks"][5]["steps"], json!([]));
    }

    #[test]
    fn bad_blocks_write_nothing() {
        let s = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        std::fs::write(w.path().join("a.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        let config = crate::Config::default();
        let c = ctx(s.path(), w.path(), &config);
        let err = WriteTool
            .call(&json!({"title": "T", "blocks": [{"type": "image", "path": "a.png"}, {"type": "chart"}, {"type": "callout", "tone": "loud"}]}), &c)
            .unwrap_err();
        assert!(err.contains("block 2: unknown block type") && err.contains("block 3: tone"), "{err}");
        assert!(artifact::Index::load(s.path()).artifacts.is_empty(), "the image kept for block 1 is taken back");
    }

    #[test]
    fn edits_blocks_by_id_and_version() {
        let s = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let config = crate::Config::default();
        let c = ctx(s.path(), w.path(), &config);
        let out = WriteTool
            .call(
                &json!({"title": "Plan", "kind": "plan", "blocks": [
                    {"type": "markdown", "text": "Intro text here."},
                    {"type": "checklist", "items": [{"text": "One"}, {"text": "Two"}]}
                ]}),
                &c,
            )
            .unwrap();
        let id = canvas_id(&out);
        let hash1 = artifact::Index::load(s.path()).get(&id).unwrap().hash.clone();
        let out = EditTool
            .call(
                &json!({"canvas": id, "ops": [
                    {"op": "replace_text", "id": "b1", "v": 1, "find": "Intro", "with": "Opening"},
                    {"op": "check", "id": "b2", "item": "i2", "state": "pass", "evidence": "ran it"},
                    {"op": "insert", "after": "start", "block": {"type": "callout", "tone": "warn", "text": "Careful"}},
                    {"op": "move", "id": "b2", "after": "b3"}
                ]}),
                &c,
            )
            .unwrap();
        assert!(out.contains("version 2"), "{out}");
        let page = Page::load(s.path(), &id).unwrap();
        let order: Vec<&str> = page.blocks.iter().map(bid).collect();
        assert_eq!(order, vec!["b3", "b2", "b1"]);
        assert_eq!(page.block("b1").unwrap()["text"], json!("Opening text here."));
        assert_eq!(page.block("b1").unwrap()["v"], json!(2));
        assert_eq!(page.block("b2").unwrap()["items"][1]["state"], json!("pass"));
        assert_ne!(artifact::Index::load(s.path()).get(&id).unwrap().hash, hash1, "a change shows as a new hash");
        // A stale version, or one bad op, changes nothing.
        let err = EditTool.call(&json!({"canvas": id, "ops": [{"op": "delete", "id": "b3"}, {"op": "update", "id": "b1", "v": 1, "block": {"text": "x"}}]}), &c).unwrap_err();
        assert!(err.contains("op 2 failed") && err.contains("you read v1, it is v2"), "{err}");
        assert_eq!(Page::load(s.path(), &id).unwrap().blocks.len(), 3);
        // Writing over a canvas keeps the ids it is given and bumps only what changed.
        let out = WriteTool
            .call(&json!({"canvas": id, "title": "Plan", "blocks": [{"id": "b1", "type": "markdown", "text": "Opening text here."}, {"type": "code", "text": "x"}]}), &c)
            .unwrap();
        assert!(out.contains("Blocks: b1, b4"), "{out}");
        let page = Page::load(s.path(), &id).unwrap();
        assert_eq!((page.version, page.block("b1").unwrap()["v"].clone()), (3, json!(2)));
        assert_eq!(artifact::Index::load(s.path()).artifacts.len(), 1);
    }

    #[test]
    fn other_chats_canvases_are_read_only() {
        use crate::session::Session;
        let root = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let config = crate::Config::default();
        let mk = |title: &str| {
            let s = Session::create(root.path(), w.path(), &config).unwrap();
            let mut m = s.load_meta().unwrap();
            m.project = Some("p1".into());
            m.title = Some(title.into());
            s.save_meta(&m).unwrap();
            s.dir
        };
        let a = mk("chat a");
        let b = mk("chat b");
        let out = WriteTool
            .call(
                &json!({"title": "Notes", "blocks": [{"type": "markdown", "text": "hi"}]}),
                &ctx(&a, w.path(), &config),
            )
            .unwrap();
        let id = canvas_id(&out);
        let cb = ctx(&b, w.path(), &config);
        let read = ReadTool.call(&json!({"canvas": id}), &cb).unwrap();
        assert!(read.contains("from the chat \"chat a\" (read-only)"), "{read}");
        let err = EditTool.call(&json!({"canvas": id, "ops": [{"op": "delete", "id": "b1"}]}), &cb).unwrap_err();
        assert!(err.contains("read-only"), "{err}");
        let err = WriteTool.call(&json!({"canvas": id, "title": "Mine", "blocks": []}), &cb).unwrap_err();
        assert!(err.contains("read-only"), "{err}");
        assert!(shown(&b, &id, 100).unwrap()["chat"] == json!("chat a"));
    }

    #[test]
    fn same_space_can_read_but_other_space_and_legacy_project_cannot_read_canvas() {
        use crate::session::Session;
        let root = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let config = crate::Config::default();
        let mk = |space: Option<&str>, project: Option<&str>| {
            let s = Session::create(root.path(), w.path(), &config).unwrap();
            let mut m = s.load_meta().unwrap();
            m.space = space.map(str::to_string);
            m.project = project.map(str::to_string);
            s.save_meta(&m).unwrap();
            s.dir
        };
        let a = mk(Some("space-one"), None);
        let b = mk(Some("space-one"), None);
        let elsewhere = mk(Some("space-two"), None);
        let legacy = mk(None, Some("space-one"));
        let out = WriteTool.call(
            &json!({"title":"Notes","blocks":[{"type":"markdown","text":"private"}]}),
            &ctx(&a, w.path(), &config),
        ).unwrap();
        let id = canvas_id(&out);
        assert!(ReadTool.call(&json!({"canvas": id}), &ctx(&b, w.path(), &config)).unwrap().contains("read-only"));
        assert!(EditTool.call(
            &json!({"canvas": id, "ops":[{"op":"delete","id":"b1"}]}),
            &ctx(&b, w.path(), &config),
        ).unwrap_err().contains("read-only"));
        assert!(find(&elsewhere, &id).is_none());
        assert!(find(&legacy, &id).is_none());
    }

    #[test]
    fn tools_follow_the_config() {
        let has = |r: &crate::plugin::Registry, n: &str| r.tools().iter().any(|t| t.spec().name == n);
        let mut registry = crate::plugin::Registry::new();
        let mut config = crate::Config::default();
        install(&mut registry, &config);
        assert!(has(&registry, WRITE));
        config.canvas = false;
        install(&mut registry, &config);
        assert!(!has(&registry, WRITE));
        config.canvas = true;
        config.artifacts = false;
        install(&mut registry, &config);
        assert!(!has(&registry, READ));
    }
}
