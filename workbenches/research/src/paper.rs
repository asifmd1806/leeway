//! Papers: build a LaTeX paper into a PDF with [Tectonic](https://tectonic-typesetting.github.io), and keep its
//! bibliography in step with the person's library.
//!
//! Tectonic isn't shipped with Leeway: the first build downloads it from its GitHub release (a fixed version, checked
//! against the release's SHA-256) into `~/.leeway/tools/tectonic/<version>/`. `LEEWAY_TECTONIC` names another
//! `tectonic` to use instead, and `LEEWAY_TECTONIC_URL` another place to download the release files from. Tectonic
//! then fetches the TeX files a paper needs on its own the first time they're used, and keeps them in its cache.
//!
//! A build starts from the paper's root: the file itself when it has `\documentclass`, else the file a `% !TEX root =`
//! line names, else a `.tex` file with `\documentclass` in its folder or the folders above it (up to the project
//! folder), `main.tex` first. The PDF is written next to the root (`main.tex` makes `main.pdf`), as LaTeX does.
//! Before building, the `.bib` file the paper names (`\bibliography{references}` or `\addbibresource{...}`) gets an
//! entry for every key the paper cites that is in the library and not in the file yet, so `\cite{vaswani2017attention}`
//! just works; entries already there are left as they are. Shell escape stays off.

use crate::library;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const TECTONIC_VERSION: &str = "0.17.0";
/// The longest a build may take (the first one also fetches the TeX files it needs).
const BUILD_TIMEOUT: Duration = Duration::from_secs(600);
/// The biggest Tectonic download.
const DOWNLOAD_MAX: u64 = 200 << 20;

/// Tectonic's release file for this computer, with its SHA-256 (from the release page).
fn asset() -> Option<(&'static str, &'static str)> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => (
            "tectonic-0.17.0-x86_64-unknown-linux-musl.tar.gz",
            "8533d07f9ccbd7a65824b9e0459041bca34af1eb33daba48f59215593753a3b7",
        ),
        ("linux", "aarch64") => (
            "tectonic-0.17.0-aarch64-unknown-linux-musl.tar.gz",
            "b10954a95404f3ab2328d2fa59a5ebab8e657f893fab096f98be8db7c0c979b8",
        ),
        ("macos", "x86_64") => (
            "tectonic-0.17.0-x86_64-apple-darwin.tar.gz",
            "7c90ef5b6ddb1eb1937e4337add5237b79338e4b9676459fa91187d24d6cdf80",
        ),
        ("macos", "aarch64") => (
            "tectonic-0.17.0-aarch64-apple-darwin.tar.gz",
            "a3f1cac7c5678f01661a92212f58480ae3b0634115d880dbc59e2953ded45667",
        ),
        ("windows", "x86_64") => (
            "tectonic-0.17.0-x86_64-pc-windows-msvc.zip",
            "f61ce51f0b0ade1015b7de7ef368541c5424e9756ecbd0d7af97d6d48030845f",
        ),
        _ => return None,
    })
}

const RELEASES: &str = "https://github.com/tectonic-typesetting/tectonic/releases/download/tectonic%400.17.0";

fn exe() -> &'static str {
    if cfg!(windows) {
        "tectonic.exe"
    } else {
        "tectonic"
    }
}

/// Where the downloaded Tectonic lives.
pub fn tectonic_dir(home: &Path) -> PathBuf {
    home.join("tools").join("tectonic").join(TECTONIC_VERSION)
}

/// The Tectonic to build with, if there is one yet: `LEEWAY_TECTONIC`, or the one downloaded before.
pub fn tectonic_ready(home: &Path) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LEEWAY_TECTONIC").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let p = tectonic_dir(home).join(exe());
    p.is_file().then_some(p)
}

/// The Tectonic to build with, downloading it first when there's none yet.
pub fn tectonic(home: &Path) -> Result<PathBuf, String> {
    if let Some(p) = tectonic_ready(home) {
        return Ok(p);
    }
    let dir = tectonic_dir(home);
    let parent = dir.parent().unwrap_or(home).to_path_buf();
    library::lock_in(&parent, "the Tectonic download", || {
        if let Some(p) = tectonic_ready(home) {
            return Ok(p);
        }
        download(&dir)?;
        tectonic_ready(home).ok_or_else(|| "Tectonic's download held no tectonic program".into())
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn download(dir: &Path) -> Result<(), String> {
    let (name, sum) = asset().ok_or_else(|| {
        format!(
            "Tectonic has no build for this computer ({} {}); set LEEWAY_TECTONIC to a tectonic you installed",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let base = std::env::var("LEEWAY_TECTONIC_URL")
        .ok()
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| RELEASES.into());
    let url = format!("{base}/{name}");
    let agent = leeway_providers::http::agent_for(&url, Some(600), None);
    let resp = agent.get(&url).call().map_err(|e| format!("couldn't download Tectonic: {e}"))?;
    let mut bytes = vec![];
    std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), DOWNLOAD_MAX + 1), &mut bytes)
        .map_err(|e| format!("couldn't download Tectonic: {e}"))?;
    if bytes.len() as u64 > DOWNLOAD_MAX {
        return Err("Tectonic's download is bigger than it should be, so it wasn't used".into());
    }
    if sha256_hex(&bytes) != sum {
        return Err("Tectonic's download doesn't match its release's checksum, so it wasn't used".into());
    }
    let parent = dir.parent().ok_or("no folder for Tectonic")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("can't make {}: {e}", parent.display()))?;
    let work = parent.join(format!(".download-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("can't make {}: {e}", work.display()))?;
    let r = (|| {
        let archive = work.join(name);
        std::fs::write(&archive, &bytes).map_err(|e| format!("can't save Tectonic's download: {e}"))?;
        let out = work.join("out");
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        // tar unpacks both kinds: .tar.gz everywhere, and .zip with the tar (bsdtar) Windows ships.
        let flag = if name.ends_with(".zip") { "-xf" } else { "-xzf" };
        let st = std::process::Command::new("tar")
            .arg(flag)
            .arg(&archive)
            .arg("-C")
            .arg(&out)
            .status()
            .map_err(|e| format!("couldn't unpack Tectonic (tar: {e})"))?;
        if !st.success() {
            return Err("couldn't unpack Tectonic's download".to_string());
        }
        let found = find_file(&out, exe(), 3).ok_or("Tectonic's download held no tectonic program")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&found, std::fs::Permissions::from_mode(0o755));
        }
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
        std::fs::rename(&found, dir.join(exe())).map_err(|e| format!("can't keep Tectonic: {e}"))
    })();
    let _ = std::fs::remove_dir_all(&work);
    r
}

fn find_file(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.filter_map(Result::ok) {
        let p = e.path();
        if p.is_file() && e.file_name() == name {
            return Some(p);
        }
        if p.is_dir() && depth > 0 {
            if let Some(f) = find_file(&p, name, depth - 1) {
                return Some(f);
            }
        }
    }
    None
}

// ---- reading LaTeX -------------------------------------------------------------------------------------------------

/// `text` without its comments (a `%` not after a backslash, to the line's end).
fn uncommented(text: &str) -> String {
    text.lines()
        .map(|l| {
            let b = l.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if b[i] == b'%' {
                    return &l[..i];
                }
                i += 1;
            }
            l
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every `\name...{arg}` in `text` for the commands given (each name a prefix: `cite` matches `\citep`, `\citeauthor`),
/// skipping `*` and `[...]` options. Returns the braces' contents.
fn args_of(text: &str, names: &[&str]) -> Vec<String> {
    let mut out = vec![];
    let b = text.as_bytes();
    let mut i = 0;
    while let Some(off) = text[i..].find('\\') {
        let start = i + off + 1;
        let mut j = start;
        while j < b.len() && b[j].is_ascii_alphabetic() {
            j += 1;
        }
        let word = &text[start..j];
        i = j.max(start);
        // `\citep`, `\citet` and the like count as `\cite`; any other name has to match whole, so
        // `\bibliographystyle` isn't `\bibliography` and `\includegraphics` isn't `\include`.
        if word.is_empty() || !names.iter().any(|n| word == *n || (n.ends_with("cite") && word.starts_with(n))) {
            continue;
        }
        let mut k = j;
        loop {
            while k < b.len() && (b[k] == b' ' || b[k] == b'*') {
                k += 1;
            }
            if k < b.len() && b[k] == b'[' {
                match text[k..].find(']') {
                    Some(e) => k += e + 1,
                    None => break,
                }
            } else {
                break;
            }
        }
        if k < b.len() && b[k] == b'{' {
            if let Some(e) = text[k..].find('}') {
                out.push(text[k + 1..k + e].to_string());
                i = k + e + 1;
            }
        }
    }
    out
}

fn starts_document(text: &str) -> bool {
    uncommented(text).contains("\\documentclass")
}

/// The file a `% !TEX root = ...` line at the top of `text` names.
fn magic_root(text: &str) -> Option<String> {
    text.lines().take(20).find_map(|l| {
        let l = l.trim_start().strip_prefix('%')?.trim_start();
        let rest = l.strip_prefix("!TEX")?.trim_start();
        let rest = rest.strip_prefix("root")?.trim_start().strip_prefix('=')?.trim();
        (!rest.is_empty()).then(|| rest.to_string())
    })
}

/// The root of the paper `file` is part of; `top` is the folder not to look above.
pub fn root_of(file: &Path, top: &Path) -> Result<PathBuf, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("can't read {}: {e}", file.display()))?;
    if starts_document(&text) {
        return Ok(file.to_path_buf());
    }
    let dir = file.parent().unwrap_or(top);
    if let Some(r) = magic_root(&text) {
        let p = dir.join(r);
        if p.is_file() {
            return Ok(p);
        }
    }
    let mut d = Some(dir);
    while let Some(here) = d {
        let mut found: Vec<PathBuf> = std::fs::read_dir(here)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("tex")))
            .filter(|p| std::fs::read_to_string(p).is_ok_and(|t| starts_document(&t)))
            .collect();
        found.sort_by_key(|p| (p.file_name().is_none_or(|n| n != "main.tex"), p.clone()));
        if let Some(p) = found.into_iter().next() {
            return Ok(p);
        }
        if here == top {
            break;
        }
        d = here.parent().filter(|p| p.starts_with(top));
    }
    Err(format!("{} isn't part of a LaTeX document (no \\documentclass in it or the folders above it)", file.display()))
}

/// The text of `root` and the files it `\input`s or `\include`s (from its folder, a few levels deep), comments out.
fn paper_text(root: &Path) -> String {
    fn walk(p: &Path, dir: &Path, depth: usize, seen: &mut BTreeSet<PathBuf>, out: &mut String) {
        if depth > 6 || !seen.insert(p.to_path_buf()) {
            return;
        }
        let Ok(t) = std::fs::read_to_string(p) else { return };
        let t = uncommented(&t);
        for inc in args_of(&t, &["input", "include", "subfile"]) {
            let name = inc.trim();
            if name.is_empty() {
                continue;
            }
            let mut f = dir.join(name);
            if f.extension().is_none() {
                f.set_extension("tex");
            }
            if f.is_file() {
                walk(&f, dir, depth + 1, seen, out);
            }
        }
        out.push_str(&t);
        out.push('\n');
    }
    let mut out = String::new();
    walk(root, root.parent().unwrap_or(Path::new(".")), 0, &mut BTreeSet::new(), &mut out);
    out
}

/// The keys `text` cites, in order of first use.
pub fn cited(text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = vec![];
    for arg in args_of(text, &["cite", "parencite", "textcite", "autocite", "footcite", "nocite"]) {
        for k in arg.split(',').map(str::trim).filter(|k| !k.is_empty() && *k != "*") {
            if seen.insert(k.to_string()) {
                out.push(k.to_string());
            }
        }
    }
    out
}

/// The `.bib` file the paper names, if it names one.
fn bib_file(root: &Path, text: &str) -> Option<PathBuf> {
    let dir = root.parent()?;
    if let Some(a) = args_of(text, &["addbibresource"]).into_iter().next() {
        return Some(dir.join(a.trim()));
    }
    let names = args_of(text, &["bibliography"]).into_iter().find(|a| !a.trim().is_empty())?;
    let first = names.split(',').next()?.trim().to_string();
    let mut p = dir.join(first);
    if p.extension().is_none_or(|x| x != "bib") {
        p.set_extension("bib");
    }
    Some(p)
}

/// The keys of the entries in a `.bib` file's text.
pub fn bib_keys(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for part in text.split('@').skip(1) {
        let Some(open) = part.find(['{', '(']) else { continue };
        let kind = part[..open].trim().to_ascii_lowercase();
        if kind.is_empty()
            || kind == "comment"
            || kind == "string"
            || kind == "preamble"
            || !kind.chars().all(|c| c.is_ascii_alphabetic())
        {
            continue;
        }
        let rest = &part[open + 1..];
        let key = rest.split(',').next().unwrap_or("").trim();
        if !key.is_empty() && !key.contains(['{', '}', '\n']) {
            out.insert(key.to_string());
        }
    }
    out
}

/// What a build found wrong, or worth a look.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    /// `error` or `warning`.
    pub kind: String,
    /// The file, as Tectonic names it (relative to the root's folder), if it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub message: String,
}

/// What [`sync_bib`] did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BibSync {
    /// The `.bib` file, when the paper names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// Keys added to it from the library.
    pub added: Vec<String>,
    /// Keys cited that are neither in the file nor in the library.
    pub missing: Vec<String>,
}

/// Add to the paper's `.bib` file an entry for each key it cites that the library has and the file doesn't.
pub fn sync_bib(home: &Path, root: &Path) -> Result<BibSync, String> {
    let text = paper_text(root);
    let keys = cited(&text);
    let Some(file) = bib_file(root, &text) else {
        return Ok(BibSync::default());
    };
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let have = bib_keys(&old);
    let papers = library::papers(home);
    let mut add = vec![];
    let mut out = BibSync { file: Some(file.clone()), ..Default::default() };
    for k in keys.iter().filter(|k| !have.contains(*k)) {
        match papers.iter().find(|p| p.key == *k) {
            Some(p) => {
                add.push(library::bibtex(p));
                out.added.push(k.clone());
            }
            None => out.missing.push(k.clone()),
        }
    }
    if !add.is_empty() {
        let mut text = old.trim_end().to_string();
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&add.iter().map(|e| e.trim_end().to_string()).collect::<Vec<_>>().join("\n\n"));
        text.push('\n');
        library::write_atomic(&file, text.as_bytes())?;
    }
    Ok(out)
}

// ---- building ------------------------------------------------------------------------------------------------------

/// What a build did.
#[derive(Clone, Debug, Serialize)]
pub struct Built {
    pub root: PathBuf,
    pub ok: bool,
    /// The PDF, when the build made one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf: Option<PathBuf>,
    pub issues: Vec<Issue>,
    pub bib: BibSync,
    /// What Tectonic printed (its last 200 lines).
    pub log: String,
    /// How long it took, in seconds.
    pub secs: f64,
}

impl Built {
    pub fn errors(&self) -> usize {
        self.issues.iter().filter(|i| i.kind == "error").count()
    }
    pub fn warnings(&self) -> usize {
        self.issues.iter().filter(|i| i.kind == "warning").count()
    }
}

/// The errors and warnings in Tectonic's output: `error: main.tex:21: Undefined control sequence.`
pub fn issues(log: &str) -> Vec<Issue> {
    let mut out: Vec<Issue> = vec![];
    for l in log.lines() {
        let (kind, rest) = if let Some(r) = l.strip_prefix("error: ") {
            ("error", r)
        } else if let Some(r) = l.strip_prefix("warning: ") {
            ("warning", r)
        } else {
            continue;
        };
        let mut file = None;
        let mut line = None;
        let mut message = rest.trim().to_string();
        let parts: Vec<&str> = rest.splitn(3, ':').collect();
        if parts.len() == 3 {
            if let Ok(n) = parts[1].trim().parse::<u32>() {
                file = Some(parts[0].trim().to_string());
                line = Some(n);
                message = parts[2].trim().to_string();
            }
        }
        if message.is_empty() {
            continue;
        }
        let i = Issue { kind: kind.into(), file, line, message };
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Papers being built now, so one isn't built twice at once.
static BUILDING: std::sync::Mutex<BTreeSet<PathBuf>> = std::sync::Mutex::new(BTreeSet::new());

/// How a build runs Tectonic: the program and its arguments make the command (the agent's tool runs it in the
/// session's sandbox), and `cancel`, when set, stops it.
pub struct Runner<'a> {
    pub command: &'a dyn Fn(&Path, &[std::ffi::OsString]) -> std::process::Command,
    pub cancel: Option<&'a std::sync::atomic::AtomicBool>,
}

/// Tectonic run as the person, with nothing to stop it but the time limit.
pub fn plain(program: &Path, args: &[std::ffi::OsString]) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    c.args(args);
    c
}

/// Build the paper `file` is part of (see [`root_of`]); `top` is the project folder it is in.
pub fn build(home: &Path, file: &Path, top: &Path, run: &Runner<'_>) -> Result<Built, String> {
    let root = root_of(file, top)?;
    {
        let mut b = BUILDING.lock().map_err(|e| e.to_string())?;
        if !b.insert(root.clone()) {
            return Err(format!("{} is being built already", root.file_name().unwrap_or_default().to_string_lossy()));
        }
    }
    let r = build_root(home, &root, run);
    if let Ok(mut b) = BUILDING.lock() {
        b.remove(&root);
    }
    r
}

fn build_root(home: &Path, root: &Path, run: &Runner<'_>) -> Result<Built, String> {
    let started = Instant::now();
    let bib = sync_bib(home, root)?;
    let tectonic = tectonic(home)?;
    let dir = root.parent().ok_or("the paper has no folder")?;
    let name = root.file_name().ok_or("the paper has no name")?;
    let out_file = tempfile_path(home);
    let log_file = std::fs::File::create(&out_file).map_err(|e| format!("can't start the build: {e}"))?;
    let err_file = log_file.try_clone().map_err(|e| e.to_string())?;
    let args: Vec<std::ffi::OsString> = vec!["--chatter".into(), "minimal".into(), name.to_os_string()];
    let mut child = (run.command)(&tectonic, &args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(log_file)
        .stderr(err_file)
        .spawn()
        .map_err(|e| format!("couldn't run Tectonic: {e}"))?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None)
                if started.elapsed() > BUILD_TIMEOUT
                    || run.cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) =>
            {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("couldn't wait for Tectonic: {e}")),
        }
    };
    let log = String::from_utf8_lossy(&std::fs::read(&out_file).unwrap_or_default()).to_string();
    let _ = std::fs::remove_file(&out_file);
    let mut issues = issues(&log);
    let ok = status.is_some_and(|s| s.success());
    if status.is_none() {
        let why = if started.elapsed() > BUILD_TIMEOUT {
            format!("the build took over {} minutes and was stopped", BUILD_TIMEOUT.as_secs() / 60)
        } else {
            "the build was stopped".into()
        };
        issues.push(Issue { kind: "error".into(), file: None, line: None, message: why });
    } else if !ok && !issues.iter().any(|i| i.kind == "error") {
        issues.push(Issue {
            kind: "error".into(),
            file: None,
            line: None,
            message: last_lines(log.trim(), 1).trim().to_string(),
        });
    }
    for k in &bib.missing {
        issues.push(Issue {
            kind: "warning".into(),
            file: None,
            line: None,
            message: format!("\\cite{{{k}}} is in neither the library nor the .bib file"),
        });
    }
    let pdf = root.with_extension("pdf");
    Ok(Built {
        root: root.to_path_buf(),
        ok,
        pdf: (ok && pdf.is_file()).then_some(pdf),
        issues,
        bib,
        log: last_lines(&log, 200),
        secs: started.elapsed().as_secs_f64(),
    })
}

fn tempfile_path(home: &Path) -> PathBuf {
    let dir = home.join("tmp");
    let _ = std::fs::create_dir_all(&dir);
    let nanos =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    dir.join(format!("tectonic-{}-{nanos:08x}.log", std::process::id()))
}

/// The person's library papers for `\cite{` completion: key, title, short authors and year.
pub fn citable(home: &Path) -> Vec<serde_json::Value> {
    let mut list = library::papers(home);
    list.sort_by(|a, b| a.key.cmp(&b.key));
    list.iter()
        .map(|p| serde_json::json!({"key": p.key, "title": p.title, "authors": library::short_authors(&p.authors), "year": p.year}))
        .collect()
}

// ---- the agent's tool ----------------------------------------------------------------------------------------------

/// The model's tool for papers: `paper_build`.
pub fn tools() -> Vec<std::sync::Arc<dyn leeway_core::tool::Tool>> {
    vec![std::sync::Arc::new(Build)]
}

/// What a build came to, as the tool and the app's status line say it: `Built in 3 s · 1 warning`.
pub fn summary(b: &Built) -> String {
    let (e, w) = (b.errors(), b.warnings());
    let mut out = if b.ok { format!("Built in {:.0} s", b.secs.max(1.0)) } else { "The build failed".to_string() };
    for (n, what) in [(e, "error"), (w, "warning")] {
        if n > 0 {
            out.push_str(&format!(" · {n} {what}{}", if n == 1 { "" } else { "s" }));
        }
    }
    out
}

pub struct Build;

impl leeway_core::tool::Tool for Build {
    fn spec(&self) -> leeway_core::tool::ToolSpec {
        leeway_core::tool::ToolSpec {
            name: "paper_build".into(),
            description: "Build a LaTeX paper in the working folder into a PDF with Tectonic, the way the person's Build button \
                          does. Give any .tex file of the paper; the build starts from its root (the file with \\documentclass). \
                          Before building, the paper's .bib file gets the library's BibTeX for every key it cites that the \
                          library has. Returns whether it built, the errors and warnings with their file and line, where the \
                          PDF is, and the end of Tectonic's output. The first build downloads Tectonic and the TeX files it \
                          needs, which takes a while."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "A .tex file of the paper, relative to the working folder."}},
                "required": ["path"]
            }),
        }
    }

    fn runs_commands(&self) -> bool {
        true
    }

    fn call(&self, args: &serde_json::Value, ctx: &leeway_core::tool::ToolContext<'_>) -> Result<String, String> {
        let rel = args.get("path").and_then(serde_json::Value::as_str).map(str::trim).unwrap_or("");
        if rel.is_empty() {
            return Err("give the path of a .tex file".into());
        }
        let top = ctx.workdir.canonicalize().map_err(|e| format!("can't read the working folder: {e}"))?;
        let file = top.join(rel).canonicalize().map_err(|_| format!("there's no {rel} in the working folder"))?;
        if !file.starts_with(&top) {
            return Err(format!("{rel} isn't in the working folder"));
        }
        if file.extension().is_none_or(|x| !x.eq_ignore_ascii_case("tex")) {
            return Err(format!("{rel} isn't a .tex file"));
        }
        let make = |program: &Path, a: &[std::ffi::OsString]| {
            let mut c = leeway_core::sandbox::command(ctx, program, a);
            for (k, v) in leeway_core::sandbox::env_vars(ctx) {
                c.env(k, v);
            }
            c
        };
        let run = Runner { command: &make, cancel: Some(&ctx.cancel) };
        let b = build(&leeway_core::config::home(), &file, &top, &run)?;
        let shown = |p: &Path| p.strip_prefix(&top).unwrap_or(p).display().to_string();
        let mut out = vec![format!("{} ({}).", summary(&b), shown(&b.root))];
        if let Some(pdf) = &b.pdf {
            out.push(format!("PDF: {}", shown(pdf)));
        }
        if !b.bib.added.is_empty() {
            let f = b.bib.file.as_deref().map(shown).unwrap_or_default();
            out.push(format!("Added to {f} from the library: {}", b.bib.added.join(", ")));
        }
        for i in &b.issues {
            let at = match (&i.file, i.line) {
                (Some(f), Some(l)) => format!("{f}:{l}: "),
                (Some(f), None) => format!("{f}: "),
                _ => String::new(),
            };
            out.push(format!("{}: {at}{}", i.kind, i.message));
        }
        if !b.ok && !b.log.trim().is_empty() {
            out.push(format!("Tectonic's output (end):\n{}", last_lines(b.log.trim(), 40)));
        }
        let text = leeway_core::sandbox::with_notes(ctx, "tectonic", out.join("\n"), !b.ok);
        if b.ok {
            Ok(text)
        } else {
            Err(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cites_includes_and_bibliographies() {
        let t = "\\cite{a, b}\\citep[p.~3]{c} \\textcite*{d}\n% \\cite{hidden}\n50\\% \\nocite{e}\\citeauthor{a}";
        assert_eq!(cited(&uncommented(t)), ["a", "b", "c", "d", "e"]);
        assert_eq!(magic_root("% !TEX root = ../main.tex\n\\section{x}").as_deref(), Some("../main.tex"));
        let d = tempfile::tempdir().unwrap();
        let top = d.path();
        std::fs::create_dir_all(top.join("paper/sections")).unwrap();
        std::fs::write(top.join("paper/main.tex"), "\\documentclass{article}\n\\begin{document}\\input{sections/setup}\\includegraphics{fig}\\bibliographystyle{plain}\\bibliography{references}\\end{document}\n").unwrap();
        std::fs::write(top.join("paper/sections/setup.tex"), "We follow \\cite{vaswani2017attention,known}.\n")
            .unwrap();
        assert_eq!(root_of(&top.join("paper/sections/setup.tex"), top).unwrap(), top.join("paper/main.tex"));
        assert!(root_of(&top.join("paper/sections/setup.tex"), &top.join("paper/sections")).is_err());
        assert_eq!(cited(&paper_text(&top.join("paper/main.tex"))), ["vaswani2017attention", "known"]);

        // The .bib file gets the library's entry for a cited key it lacks, and keeps what it had.
        let home = tempfile::tempdir().unwrap();
        let d = library::Details {
            title: "Attention Is All You Need".into(),
            authors: vec!["Ashish Vaswani".into()],
            year: Some(2017),
            venue: "NeurIPS".into(),
            ..Default::default()
        };
        library::add(home.path(), d, "manual", None, None).unwrap();
        std::fs::write(top.join("paper/references.bib"), "@misc{known,\n  title = {Mine}\n}\n").unwrap();
        let s = sync_bib(home.path(), &top.join("paper/main.tex")).unwrap();
        assert_eq!((s.added.clone(), s.missing.clone()), (vec!["vaswani2017attention".to_string()], vec![]));
        let bib = std::fs::read_to_string(top.join("paper/references.bib")).unwrap();
        assert!(bib.starts_with("@misc{known,") && bib.contains("vaswani2017attention"), "{bib}");
        assert_eq!(bib_keys(&bib).len(), 2);
        assert!(sync_bib(home.path(), &top.join("paper/main.tex")).unwrap().added.is_empty());
    }

    #[test]
    fn reads_tectonic_output() {
        let log = "note: Running TeX ...\nerror: main.tex:21: Undefined control sequence.\nwarning: sections/setup.tex:4: Overfull \\hbox (12.0pt too wide)\nerror: halted on potentially-recoverable error as specified\n";
        let i = issues(log);
        assert_eq!(i.len(), 3);
        assert_eq!(
            (i[0].file.as_deref(), i[0].line, i[0].message.as_str()),
            (Some("main.tex"), Some(21), "Undefined control sequence.")
        );
        assert_eq!((i[1].kind.as_str(), i[1].line), ("warning", Some(4)));
        assert_eq!((i[2].file.as_deref(), i[2].line), (None, None));
    }

    #[test]
    fn checks_downloads() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let home = tempfile::tempdir().unwrap();
        assert!(tectonic_dir(home.path()).ends_with("tools/tectonic/0.17.0"));
    }

    #[cfg(unix)]
    #[test]
    fn builds_with_tectonic() {
        // A stand-in for Tectonic: writes the PDF next to the root and prints a warning, or fails on "fail".
        let bin = tempfile::tempdir().unwrap();
        let fake = bin.path().join("tectonic");
        std::fs::write(&fake, "#!/bin/sh\nfor a; do f=$a; done\nif grep -q fail \"$f\"; then echo 'error: main.tex:3: Undefined control sequence.' >&2; exit 1; fi\necho 'warning: main.tex:2: Overfull \\\\hbox'\nprintf '%%PDF-1.4' > \"${f%.tex}.pdf\"\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("LEEWAY_TECTONIC", &fake);
        let home = tempfile::tempdir().unwrap();
        let w = tempfile::tempdir().unwrap();
        std::fs::write(w.path().join("main.tex"), "\\documentclass{article}\n\\begin{document}Hi\\end{document}\n")
            .unwrap();
        let run = Runner { command: &plain, cancel: None };
        let b = build(home.path(), &w.path().join("main.tex"), w.path(), &run).unwrap();
        assert!(b.ok && b.pdf == Some(w.path().join("main.pdf")), "{b:?}");
        assert_eq!((b.errors(), b.warnings()), (0, 1));
        assert!(summary(&b).ends_with("· 1 warning"), "{}", summary(&b));

        std::fs::write(
            w.path().join("main.tex"),
            "\\documentclass{article}\n\\begin{document}\n\\fail\\end{document}\n",
        )
        .unwrap();
        let b = build(home.path(), &w.path().join("main.tex"), w.path(), &run).unwrap();
        assert!(!b.ok && b.pdf.is_none());
        assert_eq!((b.issues[0].line, summary(&b)), (Some(3), "The build failed · 1 error".to_string()));
        std::env::remove_var("LEEWAY_TECTONIC");
    }
}
