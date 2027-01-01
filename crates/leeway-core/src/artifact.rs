//! A session's artifacts: the images, videos, recordings, PDFs and other files its work made that are worth keeping,
//! which the app shows in the side panel's Artifacts view and the project's Artifacts tab.
//!
//! Artifacts live in the session's folder, so they stay with the chat that made them:
//!
//! ```text
//! artifacts/index.json        the list, newest last
//! artifacts/files/<id>.<ext>  a copy of each file up to the copy limit; bigger files are linked where they are
//! ```
//!
//! A file gets here three ways: the model saves it with [`SAVE`]; it is picked up after a batch of tool calls when
//! the batch made a media file, or created a new document, in the working folder or the session's `tmp/` folder
//! ([`capture`]); or the person saves it from the app. The model finds artifacts with [`LIST`] and looks at them with [`READ`], which shows
//! it images.
//!
//! An artifact's id comes from its content, so the same file saved twice is one artifact.
//!
//! The artifacts of every session in a Project or Space are owned by that workspace ([`in_project`], [`in_space`]): its sessions list
//! and reads them with [`LIST`] and [`READ`], but only the session that made one keeps or removes it, and the sandbox
//! lets commands read other sessions' folders without writing to them (Leeway's own folder is never writable).

use crate::config::WorkspaceOwner;
use crate::tool::{Tool, ToolContext, ToolSpec};
use crate::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

pub const SAVE: &str = "artifact_save";
pub const LIST: &str = "artifact_list";
pub const READ: &str = "artifact_read";
/// The tools, for code that treats them together.
pub const TOOLS: [&str; 3] = [SAVE, LIST, READ];
/// Most images one [`READ`] call shows the model.
pub const MAX_IMAGES: usize = 4;
/// How the message that shows the model the images its tools asked to show it ([`READ`], a browser screenshot)
/// starts. Transcripts from before browser screenshots start with [`IMAGES_NOTE_OLD`].
pub const IMAGES_NOTE: &str = "[harness] images the tools asked to show you";
pub const IMAGES_NOTE_OLD: &str = "[harness] images from artifact_read";
/// How the note that lists the artifacts picked up after tool calls starts; a line per artifact follows.
pub const KEPT_NOTE: &str = "[harness] kept as artifacts";
/// Most files and folders one [`capture`] looks at, so a huge working folder can't stall a turn.
const SCAN_LIMIT: usize = 20_000;
/// How deep [`capture`] goes into the working folder.
const SCAN_DEPTH: usize = 12;
/// Folders [`capture`] never looks in.
const SKIP_DIRS: [&str; 12] = [
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "venv",
    "__pycache__",
    "vendor",
    "Pods",
    "DerivedData",
    "coverage",
    "artifacts",
];
/// The most of a text artifact [`READ`] returns, in bytes.
const TEXT_MAX: usize = 20_000;

/// What an artifact is, which decides how the app shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Image,
    Video,
    Audio,
    Pdf,
    Html,
    File,
    /// A page the model writes with the canvas tools (see [`crate::canvas`]).
    Canvas,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Image => "image",
            Kind::Video => "video",
            Kind::Audio => "audio",
            Kind::Pdf => "pdf",
            Kind::Html => "html",
            Kind::File => "file",
            Kind::Canvas => "canvas",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Kind> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "image" => Kind::Image,
            "video" => Kind::Video,
            "audio" => Kind::Audio,
            "pdf" => Kind::Pdf,
            "html" => Kind::Html,
            "file" => Kind::File,
            "canvas" => Kind::Canvas,
            _ => return None,
        })
    }

    /// Media a batch of tool calls made or changed is picked up by [`capture`].
    pub fn is_media(&self) -> bool {
        matches!(self, Kind::Image | Kind::Video | Kind::Audio | Kind::Pdf)
    }
}

/// Documents: picked up by [`capture`] when a batch of tool calls creates one. Editing one that was already there
/// doesn't make it an artifact, so the project's own README or docs don't become artifacts when the agent edits them.
pub fn is_document(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    DOC_EXTS.contains(&ext.as_str())
}

/// Plain text and logs aren't here: commands write them as throwaway output all the time.
const DOC_EXTS: [&str; 14] =
    ["md", "markdown", "csv", "tsv", "html", "htm", "docx", "xlsx", "pptx", "odt", "ods", "odp", "rtf", "epub"];

/// Whether an artifact's file is text the app can show as it is (Markdown is rendered).
pub fn is_text(mime: &str) -> bool {
    (mime.starts_with("text/") && !mime.starts_with("text/html")) || mime.starts_with("application/json")
}

/// How an artifact got here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Picked up after a tool call made it.
    Auto,
    /// The model saved it.
    Saved,
    /// The person saved it.
    You,
}

/// Who made an artifact: the session, and for a thread the session that started it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MadeBy {
    pub session: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_of: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// The copy, relative to the artifacts folder (`files/<id>.<ext>`); None: the file was too big to copy and
    /// `source` is the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Where the file was when it became an artifact.
    pub source: String,
    pub mime: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    pub made_by: MadeBy,
    /// The model call the session was on when it was made.
    pub turn: u64,
    pub how: How,
    pub created: f64,
    /// The content hash the id comes from (a canvas's id stays when it changes; its hash is the page's now).
    pub hash: String,
    /// When a canvas last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<f64>,
    /// What a media service made it from: set for the files of a media job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_with: Option<MadeWith>,
}

/// The provider, model and prompt a media service made an artifact with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MadeWith {
    pub provider: String,
    pub model: String,
    pub prompt: String,
}

impl Entry {
    /// The file to show: the copy, or the original when it was too big to copy.
    pub fn path(&self, session_dir: &Path) -> PathBuf {
        match &self.file {
            Some(f) => dir(session_dir).join(f),
            None => PathBuf::from(&self.source),
        }
    }

    /// One line for the model: id, kind, title and size.
    pub fn line(&self) -> String {
        let dims = match (self.width, self.height) {
            (Some(w), Some(h)) => format!(", {w}x{h}"),
            _ => String::new(),
        };
        format!("{} [{}] {} ({}{dims})", self.id, self.kind.as_str(), self.title, human_size(self.size))
    }
}

/// The list of one session's artifacts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    pub artifacts: Vec<Entry>,
}

/// The artifacts folder of the session in `session_dir`.
pub fn dir(session_dir: &Path) -> PathBuf {
    session_dir.join("artifacts")
}

/// The folder the model is told to keep throwaway media in, so it stays out of the project: the session's own
/// temporary folder, which the sandbox lets commands write to (and sets as `TMPDIR`).
pub fn scratch_dir(session_dir: &Path) -> PathBuf {
    session_dir.join("tmp")
}

fn index_path(session_dir: &Path) -> PathBuf {
    dir(session_dir).join("index.json")
}

/// Where the model's [`READ`] call leaves the images to show it with the next call (see [`take_attachments`]).
fn attach_path(session_dir: &Path) -> PathBuf {
    session_dir.join(".state").join("attach.json")
}

impl Index {
    pub fn load(session_dir: &Path) -> Index {
        std::fs::read(index_path(session_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn store(&self, session_dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir(session_dir))?;
        let tmp = index_path(session_dir).with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, index_path(session_dir))
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        let id = id.trim();
        self.artifacts.iter().find(|a| a.id == id)
    }
}

/// What to record about a new artifact.
#[derive(Clone, Debug)]
pub struct Add {
    pub title: Option<String>,
    pub kind: Option<Kind>,
    pub how: How,
    pub made_by: MadeBy,
    pub turn: u64,
    /// Copy files up to this many bytes into the artifacts folder; bigger ones are linked where they are.
    pub copy_max: u64,
}

/// Keep the file at `src` as an artifact of the session in `session_dir`. Returns the entry and whether it is new: a
/// file with the same content is already an artifact, and is returned as it was (with the new title, when the model
/// or the person saved what had been picked up on its own).
pub fn add(session_dir: &Path, src: &Path, opts: &Add) -> Result<(Entry, bool), String> {
    let meta = std::fs::metadata(src).map_err(|e| format!("cannot read {}: {e}", src.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", src.display()));
    }
    let src = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
    if src.starts_with(dir(session_dir)) {
        return Err(format!("{} is already in the artifacts folder", src.display()));
    }
    let size = meta.len();
    let copy = size <= opts.copy_max;
    let hash = if copy { hash_file(&src, None) } else { hash_file(&src, Some(size)) }
        .map_err(|e| format!("cannot read {}: {e}", src.display()))?;
    let id = hash[..12].to_string();
    let mut index = Index::load(session_dir);
    if let Some(i) = index.artifacts.iter().position(|a| a.id == id) {
        let a = &mut index.artifacts[i];
        if opts.how != How::Auto && a.how == How::Auto {
            a.how = opts.how;
            if let Some(t) = clean_title(opts.title.as_deref()) {
                a.title = t;
            }
            let a = a.clone();
            index.store(session_dir).map_err(|e| format!("could not save the artifacts list: {e}"))?;
            return Ok((a, false));
        }
        return Ok((a.clone(), false));
    }
    let ext = src.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    let file = if copy {
        let rel = if ext.is_empty() { format!("files/{id}") } else { format!("files/{id}.{ext}") };
        let to = dir(session_dir).join(&rel);
        std::fs::create_dir_all(to.parent().unwrap_or(session_dir)).map_err(|e| format!("could not copy: {e}"))?;
        std::fs::copy(&src, &to).map_err(|e| format!("could not copy {}: {e}", src.display()))?;
        Some(rel)
    } else {
        None
    };
    let kind = opts.kind.unwrap_or_else(|| kind_of(&src));
    let (width, height) = if kind == Kind::Image {
        image_size(&src).map(|(w, h)| (Some(w), Some(h))).unwrap_or_default()
    } else {
        (None, None)
    };
    let title = clean_title(opts.title.as_deref())
        .unwrap_or_else(|| src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| id.clone()));
    let entry = Entry {
        id,
        kind,
        title,
        file,
        source: src.display().to_string(),
        mime: mime_of(&ext).into(),
        size,
        width,
        height,
        made_by: opts.made_by.clone(),
        turn: opts.turn,
        how: opts.how,
        created: now(),
        hash,
        updated: None,
        made_with: None,
    };
    index.artifacts.push(entry.clone());
    index.store(session_dir).map_err(|e| format!("could not save the artifacts list: {e}"))?;
    Ok((entry, true))
}

/// Note what made the artifact `id`: the media service's provider, model and prompt.
pub fn describe(session_dir: &Path, id: &str, made_with: MadeWith) -> Result<(), String> {
    let mut index = Index::load(session_dir);
    let a = index.artifacts.iter_mut().find(|a| a.id == id).ok_or_else(|| format!("no artifact {id}"))?;
    a.made_with = Some(made_with);
    index.store(session_dir).map_err(|e| format!("could not save the artifacts list: {e}"))
}

/// Take the artifact `id` off the list and delete its copy. The original file, wherever it is, stays.
pub fn remove(session_dir: &Path, id: &str) -> Result<bool, String> {
    let mut index = Index::load(session_dir);
    let Some(i) = index.artifacts.iter().position(|a| a.id == id.trim()) else { return Ok(false) };
    let a = index.artifacts.remove(i);
    index.store(session_dir).map_err(|e| format!("could not save the artifacts list: {e}"))?;
    if let Some(f) = &a.file {
        let _ = std::fs::remove_file(dir(session_dir).join(f));
    }
    Ok(true)
}

/// An artifact of one of a project's sessions, with the session it is in.
#[derive(Clone, Debug, Serialize)]
pub struct Found {
    #[serde(flatten)]
    pub entry: Entry,
    /// The title of the chat that made it (its id while it has none).
    pub chat: String,
    /// The file is no longer where the list says.
    pub gone: bool,
    #[serde(skip)]
    pub dir: PathBuf,
}

impl Found {
    pub fn path(&self) -> PathBuf {
        self.entry.path(&self.dir)
    }
}

/// Every artifact made in the sessions of a Project under `root`, newest first.
/// A Space never matches even if an old project id happens to look like its id.
pub fn in_project(root: &Path, project: &str) -> Vec<Found> {
    in_owner(root, WorkspaceOwner::Project(project))
}

/// Every artifact made in a Space's sessions and child tasks under `root`, newest first.
pub fn in_space(root: &Path, space: &str) -> Vec<Found> {
    in_owner(root, WorkspaceOwner::Space(space))
}

fn in_owner(root: &Path, owner: WorkspaceOwner<'_>) -> Vec<Found> {
    if owner == WorkspaceOwner::Standalone {
        return vec![];
    }
    let mut out: Vec<Found> = vec![];
    for (s, m) in crate::session::Session::list(root) {
        if WorkspaceOwner::checked(m.project.as_deref(), m.space.as_deref()).ok() != Some(owner) {
            continue;
        }
        let chat = m.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| m.session_id.clone());
        for e in Index::load(&s.dir).artifacts {
            let gone = !e.path(&s.dir).is_file();
            out.push(Found { entry: e, chat: chat.clone(), gone, dir: s.dir.clone() });
        }
    }
    out.sort_by(|a, b| b.entry.created.partial_cmp(&a.entry.created).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The sessions folder a session's folder is in.
fn root_of(session_dir: &Path) -> PathBuf {
    session_dir.parent().map(Path::to_path_buf).unwrap_or_else(crate::session::Session::root)
}

/// The artifacts made by the other sessions of this chat's explicit owner, if any.
pub(crate) fn others(session_dir: &Path) -> Vec<Found> {
    let Ok(meta) = (crate::session::Session { dir: session_dir.to_path_buf() }).load_meta() else {
        return vec![];
    };
    let Ok(owner) = WorkspaceOwner::checked(meta.project.as_deref(), meta.space.as_deref()) else {
        return vec![];
    };
    let me = std::fs::canonicalize(session_dir).unwrap_or_else(|_| session_dir.to_path_buf());
    in_owner(&root_of(session_dir), owner)
        .into_iter()
        .filter(|f| std::fs::canonicalize(&f.dir).unwrap_or_else(|_| f.dir.clone()) != me)
        .collect()
}

pub(crate) fn clean_title(t: Option<&str>) -> Option<String> {
    let t: String = t?.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return None;
    }
    Some(if t.chars().count() > 120 { format!("{}…", t.chars().take(119).collect::<String>()) } else { t })
}

/// A file's kind, from its extension.
pub fn kind_of(path: &Path) -> Kind {
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif" | "ico" | "tif" | "tiff" | "heic" => {
            Kind::Image
        }
        "mp4" | "m4v" | "webm" | "mov" | "mkv" | "ogv" | "avi" => Kind::Video,
        "mp3" | "wav" | "ogg" | "oga" | "m4a" | "aac" | "flac" | "opus" | "weba" => Kind::Audio,
        "pdf" => Kind::Pdf,
        "html" | "htm" => Kind::Html,
        _ => Kind::File,
    }
}

/// The MIME type to serve a file with, from its extension (lower case, without the dot).
pub fn mime_of(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "heic" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "ogv" => "video/ogg",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "weba" => "audio/webm",
        "pdf" => "application/pdf",
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" | "log" => "text/plain; charset=utf-8",
        "md" | "markdown" => "text/markdown; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

pub fn human_size(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1u64 << 20) as f64),
        n if n >= 1 << 10 => format!("{:.0} KB", n as f64 / 1024.0),
        n => format!("{n} bytes"),
    }
}

/// A content hash, as 32 hex digits (two 64-bit FNV-1a runs with different starts). With `partial` (the file's
/// size), only the size, the first and the last megabyte count: enough to tell big linked files apart without
/// reading gigabytes.
pub(crate) fn hash_file(path: &Path, partial: Option<u64>) -> std::io::Result<String> {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x6c62_272e_07bb_0142;
    let mut feed = |bytes: &[u8]| {
        for &x in bytes {
            a = (a ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3);
            b = (b ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(5);
        }
    };
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 16];
    match partial {
        None => loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            feed(&buf[..n]);
        },
        Some(size) => {
            use std::io::{Seek, SeekFrom};
            feed(&size.to_le_bytes());
            let mut head = Vec::new();
            (&mut f).take(1 << 20).read_to_end(&mut head)?;
            feed(&head);
            if size > 2 << 20 {
                f.seek(SeekFrom::End(-(1 << 20)))?;
                let mut tail = Vec::new();
                f.read_to_end(&mut tail)?;
                feed(&tail);
            }
        }
    }
    Ok(format!("{a:016x}{b:016x}"))
}

/// Width and height of a png, gif, jpeg or webp image, from its header.
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(256 * 1024).read_to_end(&mut head).ok()?;
    let be16 = |b: &[u8], i: usize| -> Option<u32> { Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32) };
    let le16 = |b: &[u8], i: usize| -> Option<u32> { Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32) };
    let be32 = |b: &[u8], i: usize| -> Option<u32> { Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?)) };
    let h = &head;
    if h.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((be32(h, 16)?, be32(h, 20)?));
    }
    if h.starts_with(b"GIF8") {
        return Some((le16(h, 6)?, le16(h, 8)?));
    }
    if h.len() > 30 && &h[0..4] == b"RIFF" && &h[8..12] == b"WEBP" {
        let le24 =
            |i: usize| -> Option<u32> { Some(u32::from_le_bytes([*h.get(i)?, *h.get(i + 1)?, *h.get(i + 2)?, 0])) };
        return match &h[12..16] {
            b"VP8 " => Some((le16(h, 26)? & 0x3fff, le16(h, 28)? & 0x3fff)),
            b"VP8L" => {
                let v = u32::from_le_bytes(h.get(21..25)?.try_into().ok()?);
                Some(((v & 0x3fff) + 1, ((v >> 14) & 0x3fff) + 1))
            }
            b"VP8X" => Some((le24(24)? + 1, le24(27)? + 1)),
            _ => None,
        };
    }
    if h.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        while i + 9 < h.len() {
            if h[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = h[i + 1];
            if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                return Some((be16(h, i + 7)?, be16(h, i + 5)?));
            }
            if marker == 0xd8 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
                i += 2;
                continue;
            }
            i += 2 + be16(h, i + 2)? as usize;
        }
    }
    None
}

// ---- picking up what tool calls made -----------------------------------------------------------------------------

/// Walk the files under `roots` that `keep` wants, with when each was last changed. Hidden folders and build or
/// dependency folders ([`SKIP_DIRS`]) are skipped, and the walk stops after [`SCAN_LIMIT`] entries.
fn walk(roots: &[PathBuf], keep: impl Fn(&Path) -> bool, mut found: impl FnMut(PathBuf, Option<SystemTime>)) {
    let mut seen = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = roots.iter().filter(|r| r.is_dir()).map(|r| (r.clone(), 0)).collect();
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > SCAN_LIMIT {
                return;
            }
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < SCAN_DEPTH && !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_ref()) {
                    stack.push((e.path(), depth + 1));
                }
            } else if ft.is_file() && keep(Path::new(name.as_ref())) {
                found(e.path(), e.metadata().ok().and_then(|m| m.modified().ok()));
            }
        }
    }
}

/// Media files under `roots` changed at or after `since` (less two seconds, for file systems that keep times to the
/// second), newest last.
pub fn changed_media(roots: &[PathBuf], since: SystemTime) -> Vec<PathBuf> {
    let since = since.checked_sub(Duration::from_secs(2)).unwrap_or(since);
    let mut found: Vec<(SystemTime, PathBuf)> = vec![];
    walk(
        roots,
        |p| kind_of(p).is_media(),
        |p, m| {
            if let Some(m) = m.filter(|m| *m >= since) {
                found.push((m, p));
            }
        },
    );
    found.sort();
    found.into_iter().map(|(_, p)| p).collect()
}

/// The documents ([`is_document`]) under `roots` now, so [`capture`] can tell which ones a batch created.
pub fn documents(roots: &[PathBuf]) -> std::collections::HashSet<PathBuf> {
    let mut out = std::collections::HashSet::new();
    walk(roots, is_document, |p, _| {
        out.insert(p);
    });
    out
}

/// Keep as artifacts what a batch of tool calls made in `roots` since `since`: media it made or changed, and
/// documents that weren't there before it (`docs_before`, from [`documents`]). Returns the new artifacts and the
/// documents there now, to compare the next batch with.
pub fn capture(
    session_dir: &Path,
    roots: &[PathBuf],
    since: SystemTime,
    docs_before: &std::collections::HashSet<PathBuf>,
    opts: &Add,
) -> (Vec<Entry>, std::collections::HashSet<PathBuf>) {
    let docs_now = documents(roots);
    let mut new_docs: Vec<(SystemTime, PathBuf)> = docs_now
        .iter()
        .filter(|p| !docs_before.contains(*p))
        .map(|p| (std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(since), p.clone()))
        .collect();
    new_docs.sort();
    let mut out = vec![];
    for p in changed_media(roots, since).into_iter().chain(new_docs.into_iter().map(|(_, p)| p)).take(50) {
        if let Ok((e, true)) = add(session_dir, &p, opts) {
            out.push(e);
        }
    }
    (out, docs_now)
}

/// The images the model asked to see with [`READ`] since the last call, removed from where they waited.
pub fn take_attachments(session_dir: &Path) -> Vec<String> {
    let p = attach_path(session_dir);
    let Ok(raw) = std::fs::read(&p) else { return vec![] };
    let _ = std::fs::remove_file(&p);
    serde_json::from_slice(&raw).unwrap_or_default()
}

/// Show the model these image files with its next call (see [`take_attachments`]).
pub fn attach(session_dir: &Path, paths: &[String]) -> std::io::Result<()> {
    let mut all = take_attachments(session_dir);
    all.extend(paths.iter().cloned());
    std::fs::create_dir_all(session_dir.join(".state"))?;
    std::fs::write(attach_path(session_dir), serde_json::to_vec(&all).unwrap_or_default())
}

// ---- the tools ---------------------------------------------------------------------------------------------------

/// Give the model the artifact tools when `artifacts` is on in its config; take them away otherwise.
pub fn install(registry: &mut crate::plugin::Registry, config: &crate::Config, session_dir: &Path) {
    for t in TOOLS {
        registry.remove_tool(t);
    }
    if config.artifacts {
        let scratch = scratch_dir(session_dir);
        let _ = std::fs::create_dir_all(&scratch);
        registry.add_tool(Arc::new(SaveTool { scratch }));
        registry.add_tool(Arc::new(ListTool));
        registry.add_tool(Arc::new(ReadTool));
    }
    crate::canvas::install(registry, config);
}

/// Who is making an artifact from a tool call, and on which model call: from the session's own record.
pub fn made_by(session_dir: &Path) -> (MadeBy, u64) {
    let meta = crate::session::Session { dir: session_dir.to_path_buf() }.load_meta().unwrap_or_default();
    let session = if meta.session_id.is_empty() {
        session_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        meta.session_id
    };
    (MadeBy { session, thread_of: meta.thread_of }, meta.meter.turn)
}

/// The copy limit in bytes.
pub fn copy_max(config: &crate::Config) -> u64 {
    config.artifact_copy_max_mb.saturating_mul(1 << 20)
}

struct SaveTool {
    scratch: PathBuf,
}

impl Tool for SaveTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SAVE.into(),
            description: leeway_prompts::render(
                "tools/artifact_save.md.jinja",
                leeway_prompts::context! { scratch => self.scratch.display().to_string() },
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "The file, absolute or relative to the working folder."},
                    "title": {"type": "string", "description": "A short title the person sees."},
                    "kind": {"type": "string", "enum": ["image", "video", "audio", "pdf", "html", "file"], "description": "Leave out to go by the extension."}
                },
                "required": ["path"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let path = args.get("path").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty());
        let Some(path) = path else { return Err(format!("{SAVE}: `path` is required")) };
        let p = Path::new(path);
        let p = if p.is_absolute() { p.to_path_buf() } else { ctx.workdir.join(p) };
        let kind = match args.get("kind").and_then(Value::as_str).filter(|k| !k.trim().is_empty()) {
            Some(k) => Some(Kind::parse(k).ok_or_else(|| format!("{SAVE}: unknown kind {k:?}"))?),
            None => None,
        };
        if kind == Some(Kind::Canvas) {
            return Err(format!("{SAVE}: write canvases with {}", crate::canvas::WRITE));
        }
        let (made_by, turn) = made_by(ctx.session_dir);
        let opts = Add {
            title: args.get("title").and_then(Value::as_str).map(String::from),
            kind,
            how: How::Saved,
            made_by,
            turn,
            copy_max: copy_max(ctx.config),
        };
        let (e, new) = add(ctx.session_dir, &p, &opts).map_err(|e| format!("{SAVE}: {e}"))?;
        let linked = if e.file.is_none() {
            " It is too big to copy, so it is linked where it is: keep the file there."
        } else {
            ""
        };
        Ok(format!("{} artifact {}{linked}", if new { "Saved" } else { "Already an" }, e.line()))
    }
}

struct ListTool;

impl Tool for ListTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: LIST.into(),
            description: leeway_prompts::render("tools/artifact_list.md.jinja", ()),
            parameters: json!({
                "type": "object",
                "properties": {
                    "scope": {"type": "string", "enum": ["session", "project", "space"], "description": "Leave out for this chat's; space and project name the chat's explicit owner type."},
                    "kind": {"type": "string", "enum": ["image", "video", "audio", "pdf", "html", "file", "canvas"]},
                    "query": {"type": "string", "description": "Words in the title or file name."}
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let kind = args.get("kind").and_then(Value::as_str).and_then(Kind::parse);
        let query = args.get("query").and_then(Value::as_str).unwrap_or("").to_lowercase();
        let scope = args.get("scope").and_then(Value::as_str).unwrap_or("session").trim().to_ascii_lowercase();
        let fits = |a: &Entry| {
            kind.is_none_or(|k| a.kind == k)
                && query
                    .split_whitespace()
                    .all(|w| a.title.to_lowercase().contains(w) || a.source.to_lowercase().contains(w))
        };
        let index = Index::load(ctx.session_dir);
        let mine: Vec<String> = index.artifacts.iter().rev().filter(|a| fits(a)).take(100).map(Entry::line).collect();
        if scope == "session" {
            if mine.is_empty() {
                return Ok(if index.artifacts.is_empty() {
                    "This chat has no artifacts yet.".into()
                } else {
                    "No artifacts match.".into()
                });
            }
            return Ok(mine.join("\n"));
        }
        let meta = (crate::session::Session { dir: ctx.session_dir.to_path_buf() })
            .load_meta()
            .map_err(|e| format!("{LIST}: cannot read this chat's ownership: {e}"))?;
        let owner = WorkspaceOwner::checked(meta.project.as_deref(), meta.space.as_deref())
            .map_err(|e| format!("{LIST}: {e}"))?;
        let label = match (scope.as_str(), owner) {
            ("space", WorkspaceOwner::Space(_)) => "Space",
            ("project", WorkspaceOwner::Project(_)) => "project",
            _ => return Err(format!("{LIST}: this chat has no {scope} owner")),
        };
        let theirs: Vec<String> = others(ctx.session_dir)
            .iter()
            .filter(|f| fits(&f.entry))
            .take(100)
            .map(|f| format!("{} (from the chat {:?})", f.entry.line(), f.chat))
            .collect();
        let mut out = vec![];
        if !mine.is_empty() {
            out.push(format!("This chat:\n{}", mine.join("\n")));
        }
        if !theirs.is_empty() {
            out.push(format!("Other chats of the {label} (read-only):\n{}", theirs.join("\n")));
        }
        if out.is_empty() {
            return Ok(format!("No artifacts match in this {label}."));
        }
        Ok(out.join("\n\n"))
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
                "tools/artifact_read.md.jinja",
                leeway_prompts::context! { artifact_list => LIST, max_images => MAX_IMAGES },
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "ids": {"type": "array", "items": {"type": "string"}, "description": "Artifact ids."}
                },
                "required": ["ids"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let ids: Vec<String> = match args.get("ids").or_else(|| args.get("id")) {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        if ids.is_empty() {
            return Err(format!("{READ}: `ids` must list at least one artifact id"));
        }
        let index = Index::load(ctx.session_dir);
        let mut theirs: Option<Vec<Found>> = None;
        let mut out = vec![];
        let mut images = vec![];
        for id in ids.iter().take(20) {
            let (a, path, from) = match index.get(id) {
                Some(a) => (a.clone(), a.path(ctx.session_dir), String::new()),
                None => {
                    let found = theirs.get_or_insert_with(|| others(ctx.session_dir));
                    match found.iter().find(|f| f.entry.id == id.trim()) {
                        Some(f) => (f.entry.clone(), f.path(), format!("\n  from the chat {:?} (read-only)", f.chat)),
                        None => {
                            out.push(format!("{id}: no such artifact in this chat or its workspace"));
                            continue;
                        }
                    }
                }
            };
            let mut text = format!("{}{from}\n  file: {}", a.line(), path.display());
            if !path.is_file() {
                text.push_str("\n  the file is no longer there");
                out.push(text);
                continue;
            }
            match a.kind {
                Kind::Canvas => text.push_str(&format!("\n  a canvas: read it with {}", crate::canvas::READ)),
                Kind::Image if !ctx.config.artifact_images => text.push_str("\n  showing images is off in settings"),
                Kind::Image if images.len() >= MAX_IMAGES => {
                    text.push_str(&format!("\n  not shown: at most {MAX_IMAGES} images a call"))
                }
                Kind::Image if a.size > ctx.config.image_max_bytes => text.push_str("\n  too big to show you"),
                Kind::Image if !matches!(a.mime.as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp") => {
                    text.push_str("\n  only png, jpeg, gif and webp images can be shown to you")
                }
                Kind::Image => {
                    images.push(path.display().to_string());
                    text.push_str("\n  shown to you with your next call");
                }
                Kind::Html | Kind::File if a.size as usize <= TEXT_MAX * 4 => match std::fs::read(&path) {
                    Ok(b) if std::str::from_utf8(&b).is_ok() => {
                        let s = String::from_utf8_lossy(&b);
                        let cut: String = s.chars().take(TEXT_MAX).collect();
                        let more = if cut.len() < s.len() { "\n  [cut; read the file for the rest]" } else { "" };
                        text.push_str(&format!("\n---\n{cut}{more}"));
                    }
                    _ => {}
                },
                _ => {}
            }
            out.push(text);
        }
        if !images.is_empty() {
            attach(ctx.session_dir, &images).map_err(|e| format!("{READ}: could not attach the images: {e}"))?;
        }
        Ok(out.join("\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(how: How) -> Add {
        Add {
            title: None,
            kind: None,
            how,
            made_by: MadeBy { session: "s1".into(), thread_of: None },
            turn: 3,
            copy_max: 1 << 20,
        }
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        b
    }

    #[test]
    fn adds_copies_and_dedups() {
        let s = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let f = w.path().join("shot.png");
        std::fs::write(&f, png(640, 480)).unwrap();
        let (a, new) = add(s.path(), &f, &opts(How::Auto)).unwrap();
        assert!(new);
        assert_eq!((a.kind, a.width, a.height, a.title.as_str()), (Kind::Image, Some(640), Some(480), "shot.png"));
        assert_eq!(a.mime, "image/png");
        assert!(a.path(s.path()).is_file());
        assert!(a.path(s.path()).starts_with(dir(s.path())));
        // The same content again is the same artifact; saving it gives it a title.
        let copy = w.path().join("again.png");
        std::fs::copy(&f, &copy).unwrap();
        let (b, new) = add(s.path(), &copy, &opts(How::Auto)).unwrap();
        assert!(!new);
        assert_eq!(b.id, a.id);
        let (c, _) = add(s.path(), &copy, &Add { title: Some("Login  page".into()), ..opts(How::Saved) }).unwrap();
        assert_eq!((c.title.as_str(), c.how), ("Login page", How::Saved));
        assert_eq!(Index::load(s.path()).artifacts.len(), 1);
        assert!(remove(s.path(), &a.id).unwrap());
        assert!(!a.path(s.path()).exists());
        assert!(f.exists());
        assert!(Index::load(s.path()).artifacts.is_empty());
    }

    #[test]
    fn links_files_over_the_copy_limit() {
        let s = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let f = w.path().join("clip.mp4");
        std::fs::write(&f, vec![7u8; 4096]).unwrap();
        let (a, _) = add(s.path(), &f, &Add { copy_max: 1000, ..opts(How::Saved) }).unwrap();
        assert_eq!((a.kind, a.file.clone()), (Kind::Video, None));
        assert_eq!(a.path(s.path()), std::fs::canonicalize(&f).unwrap());
    }

    #[test]
    fn captures_new_media_and_new_documents() {
        let s = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let roots = [w.path().to_path_buf()];
        std::fs::write(w.path().join("old.png"), png(1, 1)).unwrap();
        let old = SystemTime::now() - Duration::from_secs(60);
        let f = std::fs::File::options().write(true).open(w.path().join("old.png")).unwrap();
        f.set_modified(old).unwrap();
        std::fs::write(w.path().join("README.md"), b"# Project").unwrap();
        let before = documents(&roots);
        let since = SystemTime::now();
        std::fs::create_dir_all(w.path().join("node_modules/x")).unwrap();
        std::fs::write(w.path().join("node_modules/x/icon.png"), png(2, 2)).unwrap();
        std::fs::write(w.path().join("node_modules/x/notes.md"), b"dep").unwrap();
        std::fs::create_dir_all(w.path().join("out2/deep")).unwrap();
        std::fs::write(w.path().join("out2/deep/run.webm"), b"webm").unwrap();
        // An edit to a document that was there isn't picked up; a new one is; code never is.
        std::fs::write(w.path().join("README.md"), b"# Project, edited").unwrap();
        std::fs::write(w.path().join("report.md"), b"# Findings").unwrap();
        std::fs::write(w.path().join("main.rs"), b"fn main() {}").unwrap();
        let (got, now) = capture(s.path(), &roots, since, &before, &opts(How::Auto));
        let names: Vec<&str> = got.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(names, vec!["run.webm", "report.md"]);
        assert_eq!(got[1].mime, "text/markdown; charset=utf-8");
        // Picking up again finds nothing new.
        assert!(capture(s.path(), &roots, since, &now, &opts(How::Auto)).0.is_empty());
    }

    #[test]
    fn reads_image_sizes() {
        let d = tempfile::tempdir().unwrap();
        let gif = d.path().join("a.gif");
        std::fs::write(&gif, b"GIF89a\x20\x00\x10\x00\x00\x00\x00").unwrap();
        assert_eq!(image_size(&gif), Some((32, 16)));
        let jpg = d.path().join("a.jpg");
        let mut j = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0, 50, 0, 100, 3, 0, 0, 0, 0];
        j.extend([0; 8]);
        std::fs::write(&jpg, j).unwrap();
        assert_eq!(image_size(&jpg), Some((100, 50)));
        assert_eq!(kind_of(Path::new("x.MOV")), Kind::Video);
        assert_eq!(kind_of(Path::new("x.pdf")), Kind::Pdf);
    }

    #[test]
    fn a_project_shares_its_artifacts_read_only() {
        use crate::session::Session;
        let root = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let config = crate::Config::default();
        let chat = |project: Option<&str>, title: &str| {
            let s = Session::create(root.path(), w.path(), &config).unwrap();
            let mut m = s.load_meta().unwrap();
            m.project = project.map(String::from);
            m.title = Some(title.into());
            s.save_meta(&m).unwrap();
            s
        };
        let me = chat(Some("p1"), "Mine");
        let other = chat(Some("p1"), "Login check");
        let elsewhere = chat(Some("p2"), "Elsewhere");
        let img = w.path().join("after.png");
        std::fs::write(&img, png(8, 8)).unwrap();
        let (theirs, _) = add(&other.dir, &img, &opts(How::Auto)).unwrap();
        let page = w.path().join("other.html");
        std::fs::write(&page, "<p>p2</p>").unwrap();
        add(&elsewhere.dir, &page, &opts(How::Saved)).unwrap();

        let all = in_project(root.path(), "p1");
        assert_eq!(
            all.iter().map(|f| (f.chat.as_str(), f.entry.title.as_str())).collect::<Vec<_>>(),
            vec![("Login check", "after.png")]
        );

        let ctx = ToolContext {
            workdir: w.path(),
            session_dir: &me.dir,
            output_path: me.dir.join("out.txt"),
            config: &config,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        assert_eq!(ListTool.call(&json!({}), &ctx).unwrap(), "This chat has no artifacts yet.");
        let listed = ListTool.call(&json!({"scope": "project"}), &ctx).unwrap();
        assert!(
            listed.contains("after.png") && listed.contains("Login check") && !listed.contains("other.html"),
            "{listed}"
        );
        let read = ReadTool.call(&json!({"ids": [theirs.id]}), &ctx).unwrap();
        assert!(read.contains("read-only") && read.contains("shown to you"), "{read}");
        assert_eq!(take_attachments(&me.dir), vec![theirs.path(&other.dir).display().to_string()]);
        // Nothing of another project, and a chat with no project has only its own.
        assert!(ReadTool.call(&json!({"ids": ["nope"]}), &ctx).unwrap().contains("no such artifact"));
        let lone = chat(None, "Lone");
        let ctx = ToolContext { session_dir: &lone.dir, ..ctx };
        assert!(ListTool.call(&json!({"scope": "project"}), &ctx).is_err());
    }

    #[test]
    fn space_artifacts_never_cross_into_another_space_or_legacy_project() {
        use crate::session::Session;
        let root = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let config = crate::Config::default();
        let chat = |project: Option<&str>, space: Option<&str>, title: &str| {
            let s = Session::create(root.path(), w.path(), &config).unwrap();
            let mut m = s.load_meta().unwrap();
            m.project = project.map(String::from);
            m.space = space.map(String::from);
            m.title = Some(title.into());
            s.save_meta(&m).unwrap();
            s
        };
        let me = chat(None, Some("space-one"), "Mine");
        let sibling = chat(None, Some("space-one"), "Sibling");
        let another = chat(None, Some("space-two"), "Another");
        let legacy = chat(Some("space-one"), None, "Legacy with same ID");
        let standalone = chat(None, None, "Standalone");
        let attach = |s: &Session, name: &str| {
            let path = w.path().join(format!("{name}.txt"));
            std::fs::write(&path, name).unwrap();
            add(&s.dir, &path, &opts(How::Saved)).unwrap().0
        };
        let ours = attach(&sibling, "ours");
        let other = attach(&another, "other");
        let old = attach(&legacy, "old");
        let lone = attach(&standalone, "lone");
        assert_eq!(in_space(root.path(), "space-one").len(), 1);
        assert_eq!(in_space(root.path(), "space-one")[0].entry.id, ours.id);
        assert_eq!(in_project(root.path(), "space-one")[0].entry.id, old.id);
        let ctx = ToolContext {
            workdir: w.path(),
            session_dir: &me.dir,
            output_path: me.dir.join("out.txt"),
            config: &config,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let list = ListTool.call(&json!({"scope": "space"}), &ctx).unwrap();
        assert!(list.contains("ours.txt") && !list.contains("old.txt") && !list.contains("other.txt"));
        assert!(ListTool.call(&json!({"scope": "project"}), &ctx).is_err());
        assert!(ReadTool.call(&json!({"ids":[ours.id]}), &ctx).unwrap().contains("read-only"));
        for denied in [other.id, old.id, lone.id] {
            assert!(ReadTool.call(&json!({"ids":[denied]}), &ctx).unwrap().contains("no such artifact"));
        }
    }

    #[test]
    fn read_tool_attaches_images() {
        let s = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        let f = w.path().join("shot.png");
        std::fs::write(&f, png(4, 4)).unwrap();
        let page = w.path().join("report.html");
        std::fs::write(&page, "<h1>Report</h1>").unwrap();
        let (img, _) = add(s.path(), &f, &opts(How::Auto)).unwrap();
        let (html, _) = add(s.path(), &page, &opts(How::Saved)).unwrap();
        let config = crate::Config::default();
        let ctx = ToolContext {
            workdir: w.path(),
            session_dir: s.path(),
            output_path: s.path().join("out.txt"),
            config: &config,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let out = ReadTool.call(&json!({"ids": [img.id, html.id, "nope"]}), &ctx).unwrap();
        assert!(out.contains("shown to you"), "{out}");
        assert!(out.contains("<h1>Report</h1>"), "{out}");
        assert!(out.contains("nope: no such artifact"), "{out}");
        let att = take_attachments(s.path());
        assert_eq!(att, vec![img.path(s.path()).display().to_string()]);
        assert!(take_attachments(s.path()).is_empty());
        let listed = ListTool.call(&json!({"kind": "html"}), &ctx).unwrap();
        assert!(listed.contains("report.html") && !listed.contains("shot.png"), "{listed}");
    }
}
