//! Session traces: what the model and the tools did, step by step, as spans in the session's `log/trace.jsonl`.
//!
//! - One trace per session. Its id is made from the session id, so every run of the session (a resumed one too) adds
//!   to the same trace. A subagent's spans go into the trace of the session that started it, under the tool call that
//!   started it.
//! - Each line is one span in the OTLP/JSON shape, with the OpenTelemetry GenAI attribute names
//!   ([`SEMCONV`]), so exporting is only a matter of wrapping lines in a request.
//! - Spans are written when they end. The session span is written again each time a run stops, with the totals so
//!   far; a reader keeps the last line for each span id ([`read`]).
//! - The trace holds sizes and paths, not the text of messages and tool output (that is in the transcript and
//!   `log/outputs/`). Tool arguments are kept, through the redactor ([`set_redactor`]), cut to [`ARGS_MAX`].
//! - Nothing is written while traces are off ([`set_enabled`], Settings > Session > Logs and telemetry). They are
//!   off until the person turns them on.

use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;

/// The trace's file name, in the session's `log/` folder.
pub const FILE: &str = "trace.jsonl";
/// The OpenTelemetry semantic conventions the attribute names follow (GenAI is still marked "development").
pub const SEMCONV: &str = "1.37.0";
/// Tool arguments kept in a span, in characters.
pub const ARGS_MAX: usize = 1000;
/// OTLP span kinds.
pub const INTERNAL: i64 = 1;
pub const CLIENT: i64 = 3;

static ON: AtomicBool = AtomicBool::new(false);
static REDACT: OnceLock<fn(&str) -> String> = OnceLock::new();
static COUNTER: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The span a tool call runs under, for a subagent the tool starts on this thread (see [`current`]).
    static CURRENT: RefCell<Option<Link>> = const { RefCell::new(None) };
}

/// Turn traces on or off for this process (the saved setting).
pub fn set_enabled(on: bool) {
    ON.store(on, Ordering::SeqCst);
}

pub fn enabled() -> bool {
    ON.load(Ordering::SeqCst)
}

/// What takes secrets out of text before it is written (the app log's redactor). Set once per process.
pub fn set_redactor(f: fn(&str) -> String) {
    let _ = REDACT.set(f);
}

pub fn redact(text: &str) -> String {
    match REDACT.get() {
        Some(f) => f(text),
        None => text.to_string(),
    }
}

/// Where a subagent's spans go: the trace file and id of the session that started it, and the span to hang under.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub file: PathBuf,
    pub trace_id: String,
    pub parent: String,
}

/// The tool call this thread is running, if a session with a trace started it.
pub fn current() -> Option<Link> {
    CURRENT.with(|c| c.borrow().clone())
}

fn set_current(link: Option<Link>) {
    CURRENT.with(|c| *c.borrow_mut() = link);
}

struct Open {
    id: String,
    parent: String,
    name: String,
    kind: i64,
    start: f64,
    attrs: Map<String, Value>,
    events: Vec<Value>,
    error: Option<(String, String)>,
}

/// The spans a session (or a subagent) has open, and where they are written.
pub struct Tracer {
    file: PathBuf,
    trace_id: String,
    /// The span runs hang under: the session span, or for a subagent the tool call that started it.
    root: String,
    /// The session span's id and start time; None for a subagent, whose runs belong to another session's trace.
    session: Option<(String, f64)>,
    stack: Vec<Open>,
}

impl Tracer {
    /// The tracer of a session, writing to `log_dir`/trace.jsonl.
    pub fn for_session(log_dir: &Path, session_id: &str, created: f64) -> Tracer {
        let session_span = hex64(fnv(session_id.as_bytes(), 0x5e55_1015));
        Tracer {
            file: log_dir.join(FILE),
            trace_id: trace_id(session_id),
            root: session_span.clone(),
            session: Some((session_span, created)),
            stack: Vec::new(),
        }
    }

    /// Write into another session's trace, under `link.parent` (a subagent).
    pub fn join(&mut self, link: Link) {
        self.file = link.file;
        self.trace_id = link.trace_id;
        self.root = link.parent;
        self.session = None;
    }

    /// Whether this tracer writes into another session's trace.
    pub fn joined(&self) -> bool {
        self.session.is_none()
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// How many spans are open; [`Tracer::close_to`] closes back to this.
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// Open a span under the innermost open one.
    pub fn open(&mut self, name: impl Into<String>, kind: i64) {
        let parent = self.stack.last().map(|s| s.id.clone()).unwrap_or_else(|| self.root.clone());
        self.stack.push(Open {
            id: span_id(),
            parent,
            name: name.into(),
            kind,
            start: crate::util::now(),
            attrs: Map::new(),
            events: Vec::new(),
            error: None,
        });
    }

    /// Set an attribute on the innermost open span.
    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        if let Some(s) = self.stack.last_mut() {
            s.attrs.insert(key.into(), value.into());
        }
    }

    /// Add a timed event (a retry) to the innermost open span.
    pub fn event(&mut self, name: &str, attrs: Value) {
        if let Some(s) = self.stack.last_mut() {
            s.events.push(
                json!({"timeUnixNano": nanos(crate::util::now()), "name": name, "attributes": otlp_attrs(&attrs)}),
            );
        }
    }

    /// Mark the innermost open span as failed: `kind` from the fixed list of error types, and what went wrong.
    pub fn fail(&mut self, kind: &str, message: &str) {
        if let Some(s) = self.stack.last_mut() {
            s.error = Some((kind.into(), redact(&message.chars().take(500).collect::<String>())));
        }
    }

    /// Whether the innermost open span has failed.
    pub fn failed(&self) -> bool {
        self.stack.last().is_some_and(|s| s.error.is_some())
    }

    /// Close and write the innermost open span.
    pub fn close(&mut self) {
        if let Some(s) = self.stack.pop() {
            let end = crate::util::now();
            self.write(&s.id, &s.parent, &s.name, s.kind, s.start, end, &s.attrs, &s.events, s.error.as_ref());
        }
    }

    /// Close every span opened after `depth` was read (a run that returned early).
    pub fn close_to(&mut self, depth: usize) {
        while self.stack.len() > depth {
            self.close();
        }
    }

    /// Write a span that has already ended (a hook, a wait for the person), under the innermost open one.
    pub fn done(&mut self, name: &str, start: f64, end: f64, attrs: Value) {
        let parent = self.stack.last().map(|s| s.id.clone()).unwrap_or_else(|| self.root.clone());
        let attrs = attrs.as_object().cloned().unwrap_or_default();
        self.write(&span_id(), &parent, name, INTERNAL, start, end, &attrs, &[], None);
    }

    /// Write the session span with the totals so far (a run stopped). A subagent has none.
    pub fn session_done(&mut self, attrs: Value) {
        let Some((id, start)) = self.session.clone() else { return };
        let mut a = attrs.as_object().cloned().unwrap_or_default();
        a.insert("gen_ai.operation.name".into(), "invoke_agent".into());
        a.insert("leeway.semconv".into(), SEMCONV.into());
        self.write(&id, "", "session", INTERNAL, start, crate::util::now(), &a, &[], None);
    }

    /// Where a subagent started by the innermost open span (a tool call) writes.
    pub fn link(&self) -> Link {
        Link {
            file: self.file.clone(),
            trace_id: self.trace_id.clone(),
            parent: self.stack.last().map(|s| s.id.clone()).unwrap_or_else(|| self.root.clone()),
        }
    }

    /// Run `f` with the innermost open span as the thread's current one (a tool call that may start a subagent).
    pub fn with_current<T>(&self, f: impl FnOnce() -> T) -> T {
        let before = current();
        set_current(Some(self.link()));
        let out = f();
        set_current(before);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn write(
        &self,
        id: &str,
        parent: &str,
        name: &str,
        kind: i64,
        start: f64,
        end: f64,
        attrs: &Map<String, Value>,
        events: &[Value],
        error: Option<&(String, String)>,
    ) {
        if !enabled() {
            return;
        }
        let mut attrs = attrs.clone();
        let status = match error {
            Some((kind, message)) => {
                attrs.insert("error.type".into(), kind.clone().into());
                json!({"code": 2, "message": message})
            }
            None => json!({"code": 1}),
        };
        let mut span = json!({
            "traceId": self.trace_id,
            "spanId": id,
            "name": name,
            "kind": kind,
            "startTimeUnixNano": nanos(start),
            "endTimeUnixNano": nanos(end.max(start)),
            "attributes": otlp_attrs(&Value::Object(attrs)),
            "status": status,
        });
        if !parent.is_empty() {
            span["parentSpanId"] = parent.into();
        }
        if !events.is_empty() {
            span["events"] = Value::Array(events.to_vec());
        }
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // One write per line, appended: a subagent on another thread can't interleave inside it.
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) {
            let _ = f.write_all(format!("{span}\n").as_bytes());
        }
    }
}

/// The trace id of a session: 32 hex digits made from its id.
pub fn trace_id(session_id: &str) -> String {
    format!("{}{}", hex64(fnv(session_id.as_bytes(), 0x7ace)), hex64(fnv(session_id.as_bytes(), 0x1ee_ea7)))
}

fn span_id() -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let seed = format!("{}-{}-{n}", std::process::id(), crate::util::now());
    hex64(fnv(seed.as_bytes(), n))
}

fn fnv(bytes: &[u8], seed: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    // Spread the low bits, so ids that differ by one character don't look alike.
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^ (h >> 33)
}

fn hex64(n: u64) -> String {
    format!("{n:016x}")
}

fn nanos(t: f64) -> String {
    format!("{}", (t * 1e9).round() as u128)
}

/// `{"key": value}` as OTLP's `[{"key", "value": {"stringValue"...}}]`.
fn otlp_attrs(v: &Value) -> Value {
    let Some(m) = v.as_object() else { return json!([]) };
    Value::Array(
        m.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| json!({"key": k, "value": any_value(v)})).collect(),
    )
}

fn any_value(v: &Value) -> Value {
    match v {
        Value::Bool(b) => json!({"boolValue": b}),
        Value::Number(n) if n.is_i64() || n.is_u64() => json!({"intValue": n.to_string()}),
        Value::Number(n) => json!({"doubleValue": n.as_f64().unwrap_or(0.0)}),
        Value::String(s) => json!({"stringValue": s}),
        Value::Array(a) => json!({"arrayValue": {"values": a.iter().map(any_value).collect::<Vec<_>>()}}),
        other => json!({"stringValue": other.to_string()}),
    }
}

fn plain_value(v: &Value) -> Value {
    let Some((kind, inner)) = v.as_object().and_then(|m| m.iter().next()) else { return Value::Null };
    match kind.as_str() {
        "intValue" => {
            inner.as_str().and_then(|s| s.parse::<i64>().ok()).map(Value::from).unwrap_or_else(|| inner.clone())
        }
        "arrayValue" => {
            Value::Array(inner["values"].as_array().map(|a| a.iter().map(plain_value).collect()).unwrap_or_default())
        }
        _ => inner.clone(),
    }
}

/// One span as a reader sees it, with times in seconds and plain attributes.
#[derive(Clone, Debug)]
pub struct Span {
    pub id: String,
    pub parent: Option<String>,
    pub name: String,
    pub start: f64,
    pub end: f64,
    pub attrs: Map<String, Value>,
    /// What went wrong, for a failed span (its `error.type` is in `attrs`).
    pub error: Option<String>,
    pub events: Vec<Value>,
}

impl Span {
    fn parse(line: &str) -> Option<Span> {
        let v: Value = serde_json::from_str(line).ok()?;
        let secs = |k: &str| v[k].as_str().and_then(|s| s.parse::<f64>().ok()).map(|n| n / 1e9).unwrap_or(0.0);
        let mut attrs = Map::new();
        for a in v["attributes"].as_array().into_iter().flatten() {
            if let Some(k) = a["key"].as_str() {
                attrs.insert(k.into(), plain_value(&a["value"]));
            }
        }
        let events = v["events"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| {
                let mut m = Map::new();
                for a in e["attributes"].as_array().into_iter().flatten() {
                    if let Some(k) = a["key"].as_str() {
                        m.insert(k.into(), plain_value(&a["value"]));
                    }
                }
                let t = e["timeUnixNano"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) / 1e9;
                json!({"name": e["name"], "time": t, "attrs": m})
            })
            .collect();
        Some(Span {
            id: v["spanId"].as_str()?.into(),
            parent: v["parentSpanId"].as_str().map(String::from),
            name: v["name"].as_str().unwrap_or("").into(),
            start: secs("startTimeUnixNano"),
            end: secs("endTimeUnixNano"),
            attrs,
            error: (v["status"]["code"].as_i64() == Some(2))
                .then(|| v["status"]["message"].as_str().unwrap_or("").to_string()),
            events,
        })
    }

    pub fn duration(&self) -> f64 {
        (self.end - self.start).max(0.0)
    }
}

/// The spans in a trace file, in the order they started; for a span written more than once (the session span),
/// its last line.
pub fn read(file: &Path) -> Vec<Span> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    let mut spans: Vec<Span> = Vec::new();
    let mut at: std::collections::HashMap<String, usize> = Default::default();
    for s in text.lines().filter_map(Span::parse) {
        match at.get(&s.id) {
            Some(&i) => spans[i] = s,
            None => {
                at.insert(s.id.clone(), spans.len());
                spans.push(s);
            }
        }
    }
    spans.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    spans
}

/// The raw lines of a trace file, for export: OTLP spans, the last line kept for a span written more than once.
pub fn raw(file: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    let mut out: Vec<Value> = Vec::new();
    let mut at: std::collections::HashMap<String, usize> = Default::default();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let id = v["spanId"].as_str().unwrap_or("").to_string();
        match at.get(&id) {
            Some(&i) => out[i] = v,
            None => {
                at.insert(id, out.len());
                out.push(v);
            }
        }
    }
    out
}

/// Where a trace service at `addr` takes traces: OTLP over HTTP's `/v1/traces`, added unless it's there.
pub fn traces_url(addr: &str) -> String {
    let a = addr.trim().trim_end_matches('/');
    if a.ends_with("/v1/traces") {
        a.to_string()
    } else {
        format!("{a}/v1/traces")
    }
}

/// Headers as OpenTelemetry's `OTEL_EXPORTER_OTLP_HEADERS` gives them: `name=value,name=value`, values
/// percent-encoded.
pub fn otlp_headers(text: &str) -> Vec<(String, String)> {
    text.split(',')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), percent_decode(v.trim())))
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

fn percent_decode(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(n) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The OTLP/JSON request body for `spans` (lines from [`raw`]): one resource, Leeway, with one scope.
pub fn otlp_body(spans: &[Value]) -> Value {
    json!({"resourceSpans": [{
        "resource": {"attributes": [
            {"key": "service.name", "value": {"stringValue": "leeway"}},
            {"key": "service.version", "value": {"stringValue": crate::VERSION}},
        ]},
        "scopeSpans": [{"scope": {"name": "leeway", "version": crate::VERSION}, "schemaUrl": format!("https://opentelemetry.io/schemas/{SEMCONV}"), "spans": spans}],
    }]})
}

/// Remove trace files not written to for `keep_days` days, in session folders under `root` (subagents' and threads'
/// folders included). The sessions themselves stay. Returns how many were removed.
pub fn prune(root: &Path, keep_days: u32) -> usize {
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(keep_days as u64 * 86_400);
    let mut removed = 0;
    fn walk(dir: &Path, depth: usize, cutoff: std::time::SystemTime, removed: &mut usize) {
        let file = dir.join("log").join(FILE);
        if let Ok(m) = std::fs::metadata(&file) {
            if m.modified().is_ok_and(|t| t < cutoff) && std::fs::remove_file(&file).is_ok() {
                *removed += 1;
            }
        }
        if depth == 0 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if e.file_type().is_ok_and(|t| t.is_dir()) && !name.starts_with('.') && name != "log" && name != "outputs" {
                walk(&e.path(), depth - 1, cutoff, removed);
            }
        }
    }
    walk(root, 4, cutoff, &mut removed);
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_nest_and_the_session_span_keeps_its_last_line() {
        let d = tempfile::tempdir().unwrap();
        set_enabled(true);
        let mut t = Tracer::for_session(d.path(), "20261211-100000-abc123", 1.0);
        t.open("invoke_agent leeway", INTERNAL);
        t.open("chat m", CLIENT);
        t.set("gen_ai.usage.input_tokens", 1200u64);
        t.set("gen_ai.usage.output_tokens", 30u64);
        t.event("retry", json!({"attempt": 1}));
        t.close();
        t.open("execute_tool bash", INTERNAL);
        t.set("gen_ai.tool.call.arguments", "{\"command\":\"ls\"}");
        let link = t.link();
        t.fail("tool_failed", "exit 1");
        t.close();
        t.close();
        t.session_done(json!({"gen_ai.conversation.id": "x", "leeway.turns": 1}));
        t.session_done(json!({"gen_ai.conversation.id": "x", "leeway.turns": 2}));
        // A subagent writes into the same file, under the tool call.
        let mut sub = Tracer::for_session(&d.path().join("sub"), "other", 2.0);
        sub.join(link.clone());
        assert!(sub.joined());
        sub.open("invoke_agent subagent", INTERNAL);
        sub.close();
        sub.session_done(json!({}));

        let spans = read(&d.path().join(FILE));
        let names: Vec<&str> = spans.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names.len(), 5, "{names:?}");
        let session = spans.iter().find(|s| s.name == "session").unwrap();
        assert_eq!(session.attrs["leeway.turns"], 2);
        assert!(session.parent.is_none());
        let tool = spans.iter().find(|s| s.name == "execute_tool bash").unwrap();
        assert_eq!(tool.error.as_deref(), Some("exit 1"));
        assert_eq!(tool.attrs["error.type"], "tool_failed");
        let sub_run = spans.iter().find(|s| s.name == "invoke_agent subagent").unwrap();
        assert_eq!(sub_run.parent.as_deref(), Some(link.parent.as_str()));
        assert!(spans.iter().all(|s| s.id.len() == 16));
        let chat = spans.iter().find(|s| s.name == "chat m").unwrap();
        assert_eq!(chat.attrs["gen_ai.usage.input_tokens"], 1200);
        assert_eq!(chat.events.len(), 1);
        let body = otlp_body(&raw(&d.path().join(FILE)));
        let sent = body["resourceSpans"][0]["scopeSpans"][0]["spans"].as_array().unwrap();
        assert_eq!(sent.len(), 5);
        assert!(sent.iter().all(|s| s["traceId"] == trace_id("20261211-100000-abc123")));
        assert_eq!(trace_id("20261211-100000-abc123").len(), 32);
        assert_ne!(trace_id("a"), trace_id("b"));

        // Off: nothing is written.
        set_enabled(false);
        let mut quiet = Tracer::for_session(&d.path().join("q"), "q", 1.0);
        quiet.open("x", INTERNAL);
        quiet.close();
        assert!(!d.path().join("q").join(FILE).exists());
    }

    #[test]
    fn addresses_and_headers_for_a_trace_service() {
        assert_eq!(traces_url("http://localhost:4318"), "http://localhost:4318/v1/traces");
        assert_eq!(traces_url("https://a.io/otlp/"), "https://a.io/otlp/v1/traces");
        assert_eq!(traces_url("https://a.io/v1/traces"), "https://a.io/v1/traces");
        assert_eq!(
            otlp_headers("Authorization=Bearer%20k1, x-team = a=b ,bad,=v"),
            vec![("Authorization".into(), "Bearer k1".into()), ("x-team".into(), "a=b".into())]
        );
        assert_eq!(otlp_headers(""), vec![]);
    }

    #[test]
    fn old_trace_files_are_removed_and_sessions_stay() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("s1").join("log");
        std::fs::create_dir_all(&log).unwrap();
        std::fs::write(log.join(FILE), "{}\n").unwrap();
        std::fs::write(log.join("journal.jsonl"), "{}\n").unwrap();
        assert_eq!(prune(d.path(), 1), 0);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
        std::fs::File::options().write(true).open(log.join(FILE)).unwrap().set_modified(old).unwrap();
        assert_eq!(prune(d.path(), 2), 1);
        assert!(!log.join(FILE).exists() && log.join("journal.jsonl").exists());
    }
}
