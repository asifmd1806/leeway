//! Leeway's app log: what the program itself ran into (a server that didn't start, a scheduled run that failed, a
//! crash), as one JSON object per line in `~/.leeway/logs/leeway-YYYY-MM-DD.jsonl`, a file per day.
//!
//! - Code logs with the `tracing` macros, its target naming the part of Leeway (`backend`, `scheduler`, `mcp`,
//!   `workbench`, `hook`, `ui`, `panic`) and fields such as `server` or `session`.
//! - Every line goes through [`redact`] before it is written: saved keys, secret-looking environment variables and
//!   common token shapes are taken out.
//! - The level is `info`, or `debug` when the program is started with `--debug`; `LEEWAY_LOG` (the same syntax as
//!   `RUST_LOG`) wins over both.
//! - Files older than the kept number of days (14 unless set) are removed, and the folder is held under 100 MB.
//! - Warnings and errors are also printed on standard error as `leeway: MESSAGE`, as they were before there was a log.
//!
//! Logging never stops the program: if the folder can't be written, lines are dropped.

pub mod redact;

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use tracing_subscriber::filter::{EnvFilter, LevelFilter};
use tracing_subscriber::fmt::{self, format::Writer, FmtContext, FormatEvent, FormatFields, MakeWriter};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::{reload, Layer, Registry};

/// The levels, quietest first.
pub const LEVELS: [&str; 5] = ["error", "warn", "info", "debug", "trace"];
/// How long log files are kept unless set.
pub const KEEP_DAYS: u32 = 14;
/// The most the logs folder holds; the oldest days go first.
pub const MAX_BYTES: u64 = 100 * 1024 * 1024;

/// What a program starting the log says about itself.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Which program this is: cli, desktop, serve, relay, scheduler. Written on the first line of each start.
    pub app: String,
    /// The level (error, warn, info, debug, trace), `info` unless the program was started with `--debug`;
    /// `LEEWAY_LOG` wins over it.
    pub level: Option<String>,
    /// The saved number of days to keep files.
    pub keep_days: Option<u32>,
    /// Print warnings and errors on standard error too (the CLI and `leeway serve`).
    pub stderr: bool,
}

type Filter = reload::Handle<EnvFilter, Registry>;

static FILTER: OnceLock<Filter> = OnceLock::new();
static KEEP: AtomicU32 = AtomicU32::new(KEEP_DAYS);
static DIR: OnceLock<PathBuf> = OnceLock::new();

/// The folder the log files are in.
pub fn dir() -> PathBuf {
    DIR.get().cloned().unwrap_or_else(|| leeway_core::config::home().join("logs"))
}

/// Start the log for this program. A second call only updates the level and the days kept.
pub fn init(opts: Options) {
    init_in(leeway_core::config::home().join("logs"), opts)
}

/// [`init`], with the files in `dir` (for tests).
pub fn init_in(dir: PathBuf, opts: Options) {
    KEEP.store(opts.keep_days.unwrap_or(KEEP_DAYS).max(1), Ordering::Relaxed);
    if FILTER.get().is_some() {
        if let Some(l) = &opts.level {
            let _ = set_level(l);
        }
        return;
    }
    let _ = DIR.set(dir);
    redact::remember_environment();
    let (filter, handle) = reload::Layer::new(filter_for(opts.level.as_deref()));
    let file = fmt::layer()
        .json()
        .flatten_event(true)
        .with_current_span(false)
        .with_span_list(false)
        .with_timer(Utc)
        .with_writer(FileSink);
    let stderr =
        opts.stderr.then(|| fmt::layer().event_format(Plain).with_writer(StderrSink).with_filter(LevelFilter::WARN));
    let subscriber = Registry::default().with(filter).with(file).with(stderr);
    if tracing::subscriber::set_global_default(subscriber).is_err() {
        return;
    }
    let _ = FILTER.set(handle);
    set_panic_hook();
    std::thread::spawn(prune);
    // A one-off CLI command starts often, so its start is only kept at debug.
    if opts.app == "cli" {
        tracing::debug!(target: "start", app = %opts.app, version = leeway_core::VERSION, os = std::env::consts::OS, "started");
    } else {
        tracing::info!(target: "start", app = %opts.app, version = leeway_core::VERSION, os = std::env::consts::OS, "started");
    }
}

/// Change the level while running. `LEEWAY_LOG`, when set, still wins.
pub fn set_level(level: &str) -> Result<(), String> {
    if !LEVELS.contains(&level) {
        return Err(format!("{level}: the log level is one of {}", LEVELS.join(", ")));
    }
    if let Some(h) = FILTER.get() {
        h.reload(filter_for(Some(level))).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Change how many days of files are kept, and remove those now too old.
pub fn set_keep_days(days: u32) {
    KEEP.store(days.max(1), Ordering::Relaxed);
    std::thread::spawn(prune);
}

/// The level in force, as `LEEWAY_LOG` or `level` give it. Chatty libraries stay at warnings unless named.
fn filter_for(level: Option<&str>) -> EnvFilter {
    let quiet = ",ureq=warn,rustls=warn,zbus=warn,tao=warn,wry=warn,tungstenite=warn";
    let wanted = std::env::var("LEEWAY_LOG").ok().filter(|v| !v.trim().is_empty());
    let text = match wanted {
        Some(v) => v,
        None => format!("{}{quiet}", level.filter(|l| LEVELS.contains(l)).unwrap_or("info")),
    };
    EnvFilter::try_new(&text).unwrap_or_else(|_| EnvFilter::new(format!("info{quiet}")))
}

/// Times in the file are UTC, to the millisecond.
struct Utc;

impl fmt::time::FormatTime for Utc {
    fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
        let now = jiff::Timestamp::now().round(jiff::Unit::Millisecond).unwrap_or_else(|_| jiff::Timestamp::now());
        write!(w, "{now}")
    }
}

/// A line on standard error: `leeway: message (key=value …)`.
struct Plain;

impl<S, N> FormatEvent<S, N> for Plain
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut w: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        let _ = ctx;
        let mut message = Message(String::new());
        event.record(&mut message);
        writeln!(w, "leeway: {}", message.0)
    }
}

/// The `message` field of an event (the text a person reads; the other fields are for the file).
struct Message(String);

impl tracing::field::Visit for Message {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0 = value.to_string();
        }
    }
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

struct StderrSink;

impl<'a> MakeWriter<'a> for StderrSink {
    type Writer = Line<false>;
    fn make_writer(&'a self) -> Self::Writer {
        Line(Vec::new())
    }
}

/// Appends each event's line, with secrets taken out, to the day's file.
struct FileSink;

impl<'a> MakeWriter<'a> for FileSink {
    type Writer = Line<true>;
    fn make_writer(&'a self) -> Self::Writer {
        Line(Vec::new())
    }
}

/// One event's text, written out whole when it is dropped.
pub struct Line<const FILE: bool>(Vec<u8>);

impl<const FILE: bool> Write for Line<FILE> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<const FILE: bool> Drop for Line<FILE> {
    fn drop(&mut self) {
        if self.0.is_empty() {
            return;
        }
        let text = redact::text(&String::from_utf8_lossy(&self.0));
        if FILE {
            append(&text);
        } else {
            let _ = std::io::stderr().write_all(text.as_bytes());
        }
    }
}

/// The open file and the day it is for.
static OPEN: Mutex<Option<(String, std::fs::File)>> = Mutex::new(None);

fn today() -> String {
    jiff::ZonedDateTime::now().date().to_string()
}

/// The file for the day `date` (YYYY-MM-DD).
pub fn file_for(date: &str) -> PathBuf {
    dir().join(format!("leeway-{date}.jsonl"))
}

fn append(text: &str) {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let day = today();
    if open.as_ref().map(|(d, _)| d != &day).unwrap_or(true) {
        let new_day = open.is_some();
        *open = open_file(&file_for(&day)).map(|f| (day, f));
        if new_day {
            std::thread::spawn(prune);
        }
    }
    if let Some((_, f)) = open.as_mut() {
        let _ = f.write_all(text.as_bytes());
    }
}

fn open_file(path: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path).ok()
}

/// The day files in the folder, oldest first, with their dates.
pub fn files() -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let date = name.strip_prefix("leeway-")?.strip_suffix(".jsonl")?.to_string();
            (date.len() == 10).then(|| (date, e.path()))
        })
        .collect();
    out.sort();
    out
}

/// Remove files older than the days kept, then the oldest until the folder is under [`MAX_BYTES`]. Today's file stays.
pub fn prune() {
    prune_at(&today(), KEEP.load(Ordering::Relaxed), MAX_BYTES)
}

fn prune_at(today: &str, keep_days: u32, max_bytes: u64) {
    let Ok(day) = today.parse::<jiff::civil::Date>() else { return };
    let oldest = day.checked_sub(jiff::Span::new().days(keep_days as i64 - 1)).unwrap_or(day).to_string();
    let mut kept = vec![];
    for (date, path) in files() {
        if date.as_str() < oldest.as_str() {
            let _ = std::fs::remove_file(&path);
        } else {
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            kept.push((date, path, size));
        }
    }
    let mut total: u64 = kept.iter().map(|k| k.2).sum();
    for (date, path, size) in kept {
        if total <= max_bytes || date == today {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

/// On a panic, write what and where (with a backtrace) to the log before the program goes on to end.
fn set_panic_hook() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic".into());
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        tracing::error!(target: "panic", at = %at, thread = %thread, backtrace = %backtrace, "{what}");
        before(info);
    }));
}

/// One line of the log, read back.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Entry {
    pub time: String,
    pub level: String,
    pub target: String,
    pub message: String,
    /// The other fields, such as `server` or `session`.
    pub fields: serde_json::Map<String, Value>,
}

impl Entry {
    pub fn parse(line: &str) -> Option<Entry> {
        let Value::Object(mut m) = serde_json::from_str::<Value>(line).ok()? else { return None };
        let mut take = |k: &str| match m.remove(k) {
            Some(Value::String(s)) => s,
            Some(v) => v.to_string(),
            None => String::new(),
        };
        let time = take("timestamp");
        let level = take("level").to_lowercase();
        let target = take("target");
        let message = take("message");
        Some(Entry { time, level, target, message, fields: m })
    }

    /// How loud it is: 0 for error up to 4 for trace.
    pub fn rank(&self) -> usize {
        LEVELS.iter().position(|l| *l == self.level).unwrap_or(2)
    }

    /// The entry as one line for a terminal.
    pub fn plain(&self) -> String {
        let time = self.time.get(11..19).unwrap_or(&self.time);
        let mut s = format!("{time} {:<5} {}: {}", self.level.to_uppercase(), self.target, self.message);
        for (k, v) in &self.fields {
            if k == "backtrace" {
                continue;
            }
            let v = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
            s.push_str(&format!(" {k}={v}"));
        }
        s
    }
}

/// What [`read`] keeps.
#[derive(Clone, Debug, Default)]
pub struct Query {
    /// The loudest level to show: `warn` shows errors and warnings.
    pub level: Option<String>,
    /// Only entries whose target starts with this.
    pub target: Option<String>,
    /// Only entries about this session (a prefix of its id).
    pub session: Option<String>,
    /// At most this many of the newest.
    pub limit: usize,
}

impl Query {
    pub fn keeps(&self, e: &Entry) -> bool {
        let rank = self.level.as_deref().and_then(|l| LEVELS.iter().position(|x| *x == l)).unwrap_or(4);
        e.rank() <= rank
            && self.target.as_deref().is_none_or(|t| e.target.starts_with(t))
            && self
                .session
                .as_deref()
                .is_none_or(|s| e.fields.get("session").and_then(Value::as_str).is_some_and(|x| x.starts_with(s)))
    }
}

/// The newest entries that `q` keeps, oldest first, reading back from today.
pub fn read(q: &Query) -> Vec<Entry> {
    let limit = if q.limit == 0 { 200 } else { q.limit };
    let mut out: Vec<Entry> = vec![];
    for (_, path) in files().into_iter().rev() {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut day: Vec<Entry> = text.lines().filter_map(Entry::parse).filter(|e| q.keeps(e)).collect();
        day.append(&mut out);
        out = day;
        if out.len() >= limit {
            break;
        }
    }
    let skip = out.len().saturating_sub(limit);
    out.split_off(skip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_days_and_overflow_are_removed_but_never_today() {
        let d = tempfile::tempdir().unwrap();
        let _ = DIR.set(d.path().to_path_buf());
        let dir = dir();
        std::fs::create_dir_all(&dir).unwrap();
        for (date, size) in
            [("2026-11-01", 10), ("2026-11-27", 10), ("2026-11-28", 50), ("2026-12-10", 50), ("2026-12-11", 500)]
        {
            std::fs::write(dir.join(format!("leeway-{date}.jsonl")), "x".repeat(size)).unwrap();
        }
        std::fs::write(dir.join("notes.txt"), "kept").unwrap();
        prune_at("2026-12-11", 14, 10_000);
        let left: Vec<String> = files().into_iter().map(|f| f.0).collect();
        assert_eq!(left, ["2026-11-28", "2026-12-10", "2026-12-11"]);
        prune_at("2026-12-11", 14, 100);
        let left: Vec<String> = files().into_iter().map(|f| f.0).collect();
        assert_eq!(left, ["2026-12-11"], "today stays even over the cap");
        assert!(dir.join("notes.txt").exists());
    }

    #[test]
    fn entries_read_back_and_filter() {
        let line = r#"{"timestamp":"2026-12-11T10:00:00.000Z","level":"WARN","message":"server did not start","target":"mcp","server":"github","session":"abc123"}"#;
        let e = Entry::parse(line).unwrap();
        assert_eq!((e.level.as_str(), e.target.as_str(), e.message.as_str()), ("warn", "mcp", "server did not start"));
        assert_eq!(e.plain(), "10:00:00 WARN  mcp: server did not start server=github session=abc123");
        let q = |level: &str, target: Option<&str>, session: Option<&str>| Query {
            level: Some(level.into()),
            target: target.map(Into::into),
            session: session.map(Into::into),
            limit: 0,
        };
        assert!(q("warn", None, None).keeps(&e));
        assert!(!q("error", None, None).keeps(&e));
        assert!(q("info", Some("mc"), Some("abc")).keeps(&e));
        assert!(!q("info", Some("backend"), None).keeps(&e));
        assert!(!q("info", None, Some("zzz")).keeps(&e));
        assert!(Entry::parse("not json").is_none());
    }
}
