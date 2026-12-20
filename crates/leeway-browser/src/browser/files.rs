//! Files in and out of pages. Downloads land in the profile's own folder while they come in, then move to the
//! chat's `downloads` folder; the agent can copy one into the project. Uploads fill a page's file field, or the
//! file picker a page opens: Leeway catches the picker, so it never opens unseen in a Chrome with no window.

use super::{Browsers, Tab};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A download bigger than this is stopped.
pub const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;

/// A file picker a page opened: the file field it fills, and whether it takes more than one file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chooser {
    backend: i64,
    pub multiple: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub guid: String,
    pub tab: String,
    pub session: String,
    pub name: String,
    pub url: String,
    /// `downloading`, `done`, `canceled`, `too_big` or `failed`.
    pub state: String,
    pub received: u64,
    pub total: u64,
    /// Where the file is once it's done.
    pub path: Option<PathBuf>,
    /// The agent has been told about it.
    noticed: bool,
    chrome: String,
}

impl Download {
    pub fn info(&self) -> Value {
        json!({"tab": self.tab, "session": self.session, "name": self.name, "state": self.state, "received": self.received, "total": self.total, "path": self.path})
    }

    /// The download in a line, for the agent.
    pub fn line(&self) -> String {
        match self.state.as_str() {
            "done" => format!(
                "{} ({}), saved at {}",
                self.name,
                size(self.received),
                self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()
            ),
            "downloading" => format!("{} is still downloading ({} so far)", self.name, size(self.received)),
            "too_big" => format!("{} was stopped: it's over {}", self.name, size(MAX_DOWNLOAD)),
            "canceled" => format!("{} was canceled", self.name),
            _ => format!("{} failed", self.name),
        }
    }
}

/// Bytes as a person reads them.
pub fn size(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1u64 << 20) as f64),
        n if n >= 1 << 10 => format!("{} KB", n >> 10),
        n => format!("{n} bytes"),
    }
}

/// A name a page suggested, safe to use as a file name in a folder.
pub fn safe_file_name(suggested: &str) -> String {
    let last = suggested.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .map(|c| if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    let mut name: String = trimmed.chars().take(150).collect();
    if name.is_empty() {
        name = "download".into();
    }
    name
}

/// `name` in `dir`, or "name (2).ext" and so on when that's taken.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// The chat's own downloads folder (inside its session folder).
pub fn chat_downloads(session: &str) -> PathBuf {
    leeway_core::session::Session::root().join(session).join("downloads")
}

impl Browsers {
    // ---- file pickers ----------------------------------------------------------------------------------------

    pub(super) fn on_chooser(&self, tab: &str, p: &Value) {
        let Some(backend) = p["backendNodeId"].as_i64() else { return };
        let multiple = p["mode"] == "selectMultiple";
        self.update(tab, |t| t.chooser = Some(Chooser { backend, multiple }));
    }

    /// Put `files` in the picker the page opened (the person's pick in the panel), or close it with none.
    pub fn choose_files(&self, tab: &str, files: Option<&[PathBuf]>) -> Result<()> {
        let chooser = self.tab(tab).and_then(|t| t.chooser);
        self.update(tab, |t| t.chooser = None);
        let (Some(c), Some(files)) = (chooser, files) else { return Ok(()) };
        if files.is_empty() {
            return Ok(());
        }
        self.set_files(tab, c.backend, files)
    }

    fn set_files(&self, tab: &str, backend: i64, files: &[PathBuf]) -> Result<()> {
        let (conn, cdp) = self.conn_of(tab)?;
        let list: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        conn.call(Some(&cdp), "DOM.setFileInputFiles", json!({"files": list, "backendNodeId": backend}))
            .map_err(|e| anyhow!("The page didn't take the files: {e}"))?;
        Ok(())
    }

    /// Upload `files` into the page: into the file field `r`, or the picker that pressing `r` opens, or (with no
    /// ref) the picker the page has open.
    pub fn upload(&self, tab: &str, r: Option<&str>, files: &[PathBuf], cancel: &AtomicBool) -> Result<String> {
        if files.is_empty() {
            bail!("browser_upload needs files");
        }
        let names = files
            .iter()
            .map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(", ");
        if let Some(r) = r {
            let (rf, _) = self.locate(tab, r)?;
            let (conn, cdp) = self.conn_of(tab)?;
            let node = conn
                .call(Some(&cdp), "DOM.describeNode", json!({"backendNodeId": rf.backend_node}))
                .map_err(|e| anyhow!(e))?;
            if is_file_input(&node["node"]) {
                if files.len() > 1 && !has_attr(&node["node"], "multiple") {
                    bail!("That file field takes one file.");
                }
                self.set_files(tab, rf.backend_node, files)?;
                return Ok(format!("Put {names} in {} \"{}\".", rf.role, rf.name));
            }
            // A button that opens a picker: press it and catch the picker.
            self.update(tab, |t| t.chooser = None);
            self.click(tab, r, "left", 1, 0)?;
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut st = self.lock();
            while st.tabs.get(tab).is_some_and(|t| t.chooser.is_none())
                && Instant::now() < deadline
                && !cancel.load(Ordering::Relaxed)
            {
                st = self
                    .changed
                    .wait_timeout(st, Duration::from_millis(100))
                    .map(|(g, _)| g)
                    .unwrap_or_else(|e| e.into_inner().0);
            }
        }
        let Some(c) = self.tab(tab).and_then(|t| t.chooser) else {
            bail!("No file picker opened. Give the ref of the file field, or of the button that opens the picker.");
        };
        if files.len() > 1 && !c.multiple {
            bail!("The page's file picker takes one file.");
        }
        self.update(tab, |t| t.chooser = None);
        self.set_files(tab, c.backend, files)?;
        Ok(format!("Put {names} in the page's file picker."))
    }

    // ---- downloads -------------------------------------------------------------------------------------------

    pub(super) fn on_download_begin(&self, chrome: &str, p: &Value) {
        let guid = p["guid"].as_str().unwrap_or("").to_string();
        if guid.is_empty() {
            return;
        }
        let frame = p["frameId"].as_str().unwrap_or("");
        let tab = {
            let st = self.lock();
            let mine: Vec<&Tab> = st.tabs.values().filter(|t| t.chrome == chrome).collect();
            // The page's own frame names its tab; otherwise the one the agent works in, or the newest.
            mine.iter()
                .find(|t| t.target == frame)
                .or_else(|| mine.iter().find(|t| t.busy.is_some()))
                .or_else(|| mine.iter().max_by_key(|t| t.id[1..].parse::<u64>().unwrap_or(0)))
                .map(|t| (t.id.clone(), t.owner.session.clone()))
        };
        let Some((tab, session)) = tab else { return };
        let d = Download {
            guid,
            tab,
            session,
            name: safe_file_name(p["suggestedFilename"].as_str().unwrap_or("")),
            url: p["url"].as_str().unwrap_or("").chars().take(500).collect(),
            state: "downloading".into(),
            received: 0,
            total: 0,
            path: None,
            noticed: false,
            chrome: chrome.to_string(),
        };
        let info = d.info();
        {
            let mut st = self.lock();
            st.downloads.push(d);
            let n = st.downloads.len();
            if n > 200 {
                st.downloads.drain(..n - 200);
            }
        }
        self.changed.notify_all();
        self.emit(json!({"kind": "browser_download", "download": info}));
    }

    pub(super) fn on_download_progress(&self, chrome: &str, p: &Value) {
        let guid = p["guid"].as_str().unwrap_or("");
        let (received, total) = (p["receivedBytes"].as_u64().unwrap_or(0), p["totalBytes"].as_u64().unwrap_or(0));
        let state = p["state"].as_str().unwrap_or("inProgress");
        let staged = crate::chrome::downloads_dir(chrome).join(guid);
        let Some(mut d) = self.lock().downloads.iter().find(|d| d.guid == guid && d.chrome == chrome).cloned() else {
            return;
        };
        if d.state != "downloading" {
            return;
        }
        d.received = received;
        d.total = total;
        match state {
            "completed" => match keep(&staged, &chat_downloads(&d.session), &d.name) {
                Ok(path) => {
                    d.state = "done".into();
                    d.path = Some(path);
                }
                Err(e) => d.state = format!("failed: {e}"),
            },
            "canceled" => d.state = "canceled".into(),
            _ if received > MAX_DOWNLOAD || total > MAX_DOWNLOAD => {
                if let Some(c) = self.lock().chromes.get(chrome).map(|c| c.conn.clone()) {
                    c.post(None, "Browser.cancelDownload", json!({"guid": guid}));
                }
                d.state = "too_big".into();
                let _ = std::fs::remove_file(&staged);
            }
            _ => {}
        }
        let changed = d.state != "downloading";
        let info = d.info();
        if let Some(slot) = self.lock().downloads.iter_mut().find(|x| x.guid == d.guid && x.chrome == chrome) {
            *slot = d;
        }
        self.changed.notify_all();
        if changed {
            self.emit(json!({"kind": "browser_download", "download": info}));
        }
    }

    /// Whether the tab started a download the agent hasn't heard of (waiting a moment for Chrome to say so).
    pub(super) fn downloading(&self, tab: &str) -> bool {
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut st = self.lock();
        loop {
            if st.downloads.iter().any(|d| d.tab == tab && !d.noticed) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            st = self
                .changed
                .wait_timeout(st, Duration::from_millis(50))
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
    }

    /// A chat's downloads, oldest first.
    pub fn downloads(&self, session: &str) -> Vec<Download> {
        self.lock().downloads.iter().filter(|d| d.session == session).cloned().collect()
    }

    /// Downloads the tab started that the agent hasn't heard of, once they're done: waiting up to `start` for one to
    /// begin (zero: only those Chrome has already announced), and up to `max` for ones still coming in.
    pub fn new_downloads(&self, tab: &str, start: Duration, max: Duration, cancel: &AtomicBool) -> Vec<Download> {
        let begun = Instant::now();
        let deadline = begun + max;
        let mut st = self.lock();
        loop {
            let mine = || st.downloads.iter().filter(|d| d.tab == tab && !d.noticed);
            let waiting = if mine().next().is_none() {
                begun.elapsed() < start
            } else {
                mine().any(|d| d.state == "downloading")
            };
            if !waiting || Instant::now() > deadline || cancel.load(Ordering::Relaxed) {
                break;
            }
            st = self
                .changed
                .wait_timeout(st, Duration::from_millis(200))
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
        let mut out = vec![];
        for d in st.downloads.iter_mut().filter(|d| d.tab == tab && !d.noticed) {
            d.noticed = true;
            out.push(d.clone());
        }
        out
    }
}

/// Move a finished download from where Chrome wrote it to the chat's folder, under its own name.
fn keep(staged: &Path, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let to = free_path(dir, name);
    if std::fs::rename(staged, &to).is_err() {
        std::fs::copy(staged, &to)?;
        let _ = std::fs::remove_file(staged);
    }
    Ok(to)
}

fn has_attr(node: &Value, name: &str) -> bool {
    node["attributes"]
        .as_array()
        .is_some_and(|a| a.iter().step_by(2).any(|k| k.as_str().is_some_and(|k| k.eq_ignore_ascii_case(name))))
}

fn is_file_input(node: &Value) -> bool {
    if !node["nodeName"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("input")) {
        return false;
    }
    let a = node["attributes"].as_array().cloned().unwrap_or_default();
    a.chunks(2).any(|kv| {
        kv[0].as_str().is_some_and(|k| k.eq_ignore_ascii_case("type"))
            && kv.get(1).and_then(Value::as_str).is_some_and(|v| v.trim().eq_ignore_ascii_case("file"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggested_names_become_safe_file_names() {
        assert_eq!(safe_file_name("report.pdf"), "report.pdf");
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("a\\b\\c:d.txt"), "c_d.txt");
        assert_eq!(safe_file_name(".."), "download");
        assert_eq!(safe_file_name(""), "download");
        assert_eq!(safe_file_name("x\u{0}y"), "x_y");
    }

    #[test]
    fn taken_names_get_a_number() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(free_path(dir.path(), "a.pdf"), dir.path().join("a.pdf"));
        std::fs::write(dir.path().join("a.pdf"), "1").unwrap();
        assert_eq!(free_path(dir.path(), "a.pdf"), dir.path().join("a (2).pdf"));
        std::fs::write(dir.path().join("a (2).pdf"), "1").unwrap();
        assert_eq!(free_path(dir.path(), "a.pdf"), dir.path().join("a (3).pdf"));
        std::fs::write(dir.path().join("notes"), "1").unwrap();
        assert_eq!(free_path(dir.path(), "notes"), dir.path().join("notes (2)"));
    }

    #[test]
    fn file_fields_are_told_apart() {
        assert!(is_file_input(&json!({"nodeName": "INPUT", "attributes": ["type", "FILE", "multiple", ""]})));
        assert!(has_attr(&json!({"attributes": ["type", "file", "multiple", ""]}), "multiple"));
        assert!(!is_file_input(&json!({"nodeName": "INPUT", "attributes": ["type", "text"]})));
        assert!(!is_file_input(&json!({"nodeName": "BUTTON", "attributes": []})));
    }

    #[test]
    fn sizes_read_as_words() {
        assert_eq!(size(12), "12 bytes");
        assert_eq!(size(2048), "2 KB");
        assert_eq!(size(3 * 1024 * 1024 / 2), "1.5 MB");
    }
}
