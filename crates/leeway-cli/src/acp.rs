//! `leeway acp`: the Agent Client Protocol (version 1) over stdio, so an editor that speaks ACP can run Leeway as
//! its agent. JSON-RPC messages, one per line, on stdin and stdout; logs go to stderr.
//!
//! Requests: `initialize`, `authenticate`, `session/new`, `session/load` (replays the transcript), `session/resume`,
//! `session/list`, `session/fork`, `session/close`, `session/delete`, `session/prompt` (text, images, embedded and
//! linked resources), `session/set_config_option` (model, effort, mode), `session/set_mode`, and `_session/steering`
//! (a message for a turn that is still running). Notifications: `session/cancel` and `$/cancel_request`.
//!
//! The editor's MCP servers (stdio and HTTP) are added to the session. Tool calls are reported as they start, run and
//! end; in the "ask" mode each one first asks the editor with `session/request_permission`. After a turn the editor
//! gets the context size and cost (`usage_update`) and the session's title (`session_info_update`). `/compact`,
//! `/undo` and the skills are offered as slash commands.

use leeway_core::hooks::{Hook, ToolEvent};
use leeway_core::item::{Item, Part};
use leeway_core::meter::Meter;
use leeway_core::provider::Provider;
use leeway_core::session::Session;
use leeway_core::skills::Skill;
use leeway_core::{Agent, Config, Event, RunStatus};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

pub const PROTOCOL_VERSION: u64 = 1;
/// The one sign-in method: the settings `leeway login` and config.json set up.
const AUTH_METHOD: &str = "leeway-login";
/// Sessions per `session/list` page.
const PAGE: usize = 50;
const MODE_ASK: &str = "ask";
const MODE_ALLOW_ALL: &str = "allow_all";
const RETRY_META: &str = "leeway/retry";

// JSON-RPC and ACP error codes.
const INVALID_PARAMS: i64 = -32602;
const INTERNAL: i64 = -32603;
const AUTH_REQUIRED: i64 = -32000;

/// What every session starts from.
pub struct Setup {
    /// Settings from config.json and the command's flags. Each session's working directory comes from the editor.
    pub config: Config,
    /// The command's flags as a settings layer: they win over a loaded session's own saved settings.
    pub flags: Value,
    pub plugins: Vec<String>,
    /// Where sessions are kept.
    pub root: PathBuf,
    /// Start sessions in the "ask" mode: ask the editor before each tool call.
    pub ask: bool,
    /// A provider to use instead of the configured one (tests).
    pub provider: Option<Arc<dyn Fn() -> Box<dyn Provider> + Send + Sync>>,
}

type Out = Arc<Mutex<Box<dyn Write + Send>>>;

/// The JSON-RPC connection to the editor.
struct Conn {
    out: Out,
    pending: Mutex<HashMap<u64, Sender<Result<Value, String>>>>,
    next: AtomicU64,
}

impl Conn {
    fn send(&self, v: &Value) {
        if let Ok(mut w) = self.out.lock() {
            let _ = writeln!(w, "{v}");
            let _ = w.flush();
        }
    }
    fn notify(&self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }
    fn respond(&self, id: &Value, result: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }
    fn fail(&self, id: &Value, code: i64, message: &str) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    }
    fn answer(&self, id: &Value, r: Result<Value, Failure>) {
        match r {
            Ok(v) => self.respond(id, v),
            Err(f) => self.fail(id, f.code, &f.message),
        }
    }
    /// Ask the editor something and wait for the answer (None when the connection ends first).
    fn request(&self, method: &str, params: Value) -> Option<Result<Value, String>> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().ok()?.insert(id, tx);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        rx.recv().ok()
    }
    fn update(&self, session: &str, update: Value) {
        self.notify("session/update", json!({"sessionId": session, "update": update}));
    }
}

/// A JSON-RPC error.
#[derive(Debug)]
struct Failure {
    code: i64,
    message: String,
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure { code: INVALID_PARAMS, message: message.into() }
}

fn internal(e: impl std::fmt::Display) -> Failure {
    Failure { code: INTERNAL, message: e.to_string() }
}

fn from_anyhow(e: anyhow::Error) -> Failure {
    match e.downcast::<Failure>() {
        Ok(f) => f,
        Err(e) => internal(format!("{e:#}")),
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}

/// What the editor said it can do, from `initialize`.
#[derive(Clone, Copy, Default)]
struct ClientCaps {
    /// Shows `compaction_update`.
    compaction: bool,
    /// Can run `leeway acp --login` in a terminal to sign in.
    terminal_auth: bool,
}

/// The tool call under way in a session, shared by its observer and its permission hook.
#[derive(Default, Clone)]
struct Current {
    id: Option<String>,
}

/// The model and effort the editor picked; applied to the agent when it is free.
struct Selection {
    provider: String,
    model: String,
    effort: Option<String>,
    /// Picked but not applied yet (a turn was running).
    dirty: bool,
}

/// What a session can switch to and run, for the editor's pickers and slash commands.
struct Catalog {
    /// (value "provider/model", label)
    models: Vec<(String, String)>,
    providers: Vec<String>,
    skills: Vec<Skill>,
    /// The settings the catalog was made from, to look models up in.
    config: Config,
}

struct Live {
    id: String,
    cwd: PathBuf,
    agent: Arc<Mutex<Agent>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    steer: Arc<Mutex<Vec<String>>>,
    /// The mode: ask before tool calls (true) or run them (false).
    ask: Arc<AtomicBool>,
    selection: Mutex<Selection>,
    catalog: Catalog,
    /// A prompt arrived since the session was opened here.
    prompted: AtomicBool,
    /// The title last sent to the editor.
    title: Mutex<Option<String>>,
    /// `/compact` is running and reports its own progress.
    compacting: Arc<AtomicBool>,
    /// MCP connections stay up while the session does.
    _mcp: Vec<Arc<leeway_mcp::Link>>,
}

/// Asks the editor before each tool call in the "ask" mode; "always" answers are kept per tool for the session.
struct AskHook {
    conn: Arc<Conn>,
    session: String,
    cwd: PathBuf,
    current: Arc<Mutex<Current>>,
    ask: Arc<AtomicBool>,
    always: Mutex<HashSet<String>>,
    never: Mutex<HashSet<String>>,
    cancel: Arc<AtomicBool>,
}

impl AskHook {
    fn running(&self, id: &str) {
        self.conn.update(
            &self.session,
            json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "in_progress"}),
        );
    }
}

impl Hook for AskHook {
    fn name(&self) -> String {
        "editor (tool approval)".into()
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        let id = self.current.lock().ok()?.id.clone()?;
        if !self.ask.load(Ordering::SeqCst) || self.always.lock().ok()?.contains(ev.tool) {
            self.running(&id);
            return None;
        }
        if self.never.lock().ok()?.contains(ev.tool) {
            return Some(format!("The person declined {} calls for this session.", ev.tool));
        }
        let options = json!([
            {"optionId": "allow_once", "name": "Allow", "kind": "allow_once"},
            {"optionId": "allow_always", "name": format!("Always allow {}", ev.tool), "kind": "allow_always"},
            {"optionId": "reject_once", "name": "Reject", "kind": "reject_once"},
            {"optionId": "reject_always", "name": format!("Never allow {}", ev.tool), "kind": "reject_always"}
        ]);
        let mut call = tool_call_fields(&id, ev.tool, ev.args, &self.cwd);
        call["status"] = json!("pending");
        let params = json!({"sessionId": self.session, "toolCall": call, "options": options});
        let answer = match self.conn.request("session/request_permission", params) {
            Some(Ok(v)) => v,
            Some(Err(e)) => return Some(format!("The permission request failed ({e}); the call was not run.")),
            None => {
                self.cancel.store(true, Ordering::SeqCst);
                return Some("The editor went away; the call was not run.".into());
            }
        };
        let outcome = &answer["outcome"];
        if outcome["outcome"] != "selected" {
            self.cancel.store(true, Ordering::SeqCst);
            return Some("[interrupted by the user before this ran]".into());
        }
        match outcome["optionId"].as_str().unwrap_or("") {
            "allow_once" => {
                self.running(&id);
                None
            }
            "allow_always" => {
                self.always.lock().ok()?.insert(ev.tool.to_string());
                self.running(&id);
                None
            }
            "reject_always" => {
                self.never.lock().ok()?.insert(ev.tool.to_string());
                Some("The person declined this tool call. Ask them how to go on, or try another way.".into())
            }
            _ => Some("The person declined this tool call. Ask them how to go on, or try another way.".into()),
        }
    }
}

fn tool_kind(name: &str) -> &'static str {
    match name {
        "bash" => "execute",
        _ => "other",
    }
}

fn tool_title(name: &str, args: &Value) -> String {
    if name == "bash" {
        if let Some(c) = args.get("command").and_then(Value::as_str) {
            let first: String = c.lines().next().unwrap_or("").chars().take(120).collect();
            return if c.lines().count() > 1 || first.len() < c.len() { format!("{first} …") } else { first };
        }
    }
    name.to_string()
}

/// The fields every report of a tool call carries: id, title, kind, where it runs and its arguments.
fn tool_call_fields(id: &str, name: &str, args: &Value, cwd: &Path) -> Value {
    let mut raw = args.clone();
    let mut locations = vec![];
    if name == "bash" {
        locations.push(json!({"path": cwd}));
        if let Some(o) = raw.as_object_mut() {
            o.entry("cwd").or_insert(json!(cwd));
        }
    }
    json!({"toolCallId": id, "title": tool_title(name, args), "kind": tool_kind(name), "locations": locations, "rawInput": raw})
}

fn text_content(text: &str) -> Value {
    json!([{"type": "content", "content": {"type": "text", "text": text}}])
}

/// The session's plan as an ACP `plan` update: the whole list each time, empty when the plan was removed.
fn plan_update(plan: Option<&leeway_core::plan::Plan>) -> Value {
    use leeway_core::plan::Status;
    let entries: Vec<Value> = plan
        .map(|p| p.steps.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|s| {
            let status = match s.status {
                Status::Pending => "pending",
                Status::InProgress => "in_progress",
                Status::Done => "completed",
            };
            json!({"content": s.text, "priority": "medium", "status": status})
        })
        .collect();
    json!({"sessionUpdate": "plan", "entries": entries})
}

fn message(conn: &Conn, session: &str, text: &str) {
    conn.update(session, json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}));
}

/// The editor's MCP servers in Leeway's `mcp_servers` form.
fn editor_servers(list: Option<&Value>) -> Result<Map<String, Value>, Failure> {
    let mut out = Map::new();
    for s in list.and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = s.get("name").and_then(Value::as_str) else {
            return Err(invalid("an MCP server has no name"));
        };
        let pairs = |k: &str| -> Value {
            let mut m = Map::new();
            for p in s.get(k).and_then(Value::as_array).into_iter().flatten() {
                if let (Some(n), Some(v)) = (p["name"].as_str(), p["value"].as_str()) {
                    m.insert(n.into(), json!(v));
                }
            }
            Value::Object(m)
        };
        let entry = match s.get("type").and_then(Value::as_str) {
            None | Some("stdio") if s.get("command").is_some() => {
                json!({"command": s["command"], "args": s.get("args").cloned().unwrap_or(json!([])), "env": pairs("env")})
            }
            Some("http") if s.get("url").is_some() => json!({"url": s["url"], "headers": pairs("headers")}),
            _ => return Err(invalid(format!("MCP server {name}: only stdio and HTTP MCP servers are supported"))),
        };
        out.insert(name.to_string(), entry);
    }
    Ok(out)
}

/// A local path for a `file://` URI (or Zed's `zed://…?path=`), else None.
fn uri_path(uri: &str) -> Option<String> {
    if let Some(rest) = uri.strip_prefix("file://") {
        let path = rest.split(['#', '?']).next().unwrap_or("");
        let path = percent_decode(path);
        // file://host/path is rare; file:///path is the usual form.
        let path =
            if path.starts_with('/') { path } else { format!("/{}", path.split_once('/').map(|x| x.1).unwrap_or("")) };
        #[cfg(windows)]
        let path = path.trim_start_matches('/').replace('/', "\\");
        return Some(path);
    }
    if uri.starts_with("zed:") {
        let q = uri.split_once('?')?.1;
        for kv in q.split('&') {
            if let Some(v) = kv.strip_prefix("path=") {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The line number in a `#L12` fragment.
fn uri_line(uri: &str) -> Option<String> {
    let frag = uri.split_once('#')?.1;
    let digits: String = frag.strip_prefix('L')?.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

fn file_name(uri: &str) -> String {
    let p = uri_path(uri).unwrap_or_else(|| uri.split(['?', '#']).next().unwrap_or("").to_string());
    p.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or("file").to_string()
}

/// The prompt's content blocks as text and images. Binary attachments are saved under `attachments` so the model can
/// open them with its tools.
fn prompt_parts(blocks: &Value, attachments: &Path) -> Result<(String, Vec<Part>), Failure> {
    use base64::Engine;
    let mut text = vec![];
    let mut images = vec![];
    for b in blocks.as_array().into_iter().flatten() {
        match b.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => {
                // Text meant only for the person's eyes stays out of the model's context.
                let audience = b["annotations"]["audience"].as_array();
                if audience.is_some_and(|a| a.len() == 1 && a[0] == "user") {
                    continue;
                }
                text.push(b["text"].as_str().unwrap_or("").to_string());
            }
            "image" => {
                let mime = b["mimeType"].as_str().map(str::to_string);
                if let Some(data) = b["data"].as_str().filter(|d| !d.is_empty()) {
                    images.push(Part::Image { path: None, data: Some(data.to_string()), mime });
                } else if let Some(uri) = b["uri"].as_str() {
                    match uri_path(uri) {
                        Some(path) => images.push(Part::Image { path: Some(path), data: None, mime: None }),
                        None => text.push(format!("[image]({uri})")),
                    }
                } else {
                    return Err(invalid("image content has no data or uri"));
                }
            }
            "resource" => {
                let r = &b["resource"];
                let uri = r["uri"].as_str().unwrap_or("");
                let shown = match (uri_path(uri), uri_line(uri)) {
                    (Some(p), Some(l)) => format!("{p}:{l}"),
                    (Some(p), None) => p,
                    _ => uri.to_string(),
                };
                if let Some(t) = r["text"].as_str() {
                    text.push(format!("<resource uri=\"{shown}\">\n{t}\n</resource>"));
                } else if let Some(blob) = r["blob"].as_str() {
                    let mime = r["mimeType"].as_str().unwrap_or("application/octet-stream");
                    if mime.starts_with("image/") {
                        images.push(Part::Image {
                            path: None,
                            data: Some(blob.to_string()),
                            mime: Some(mime.to_string()),
                        });
                        continue;
                    }
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(blob)
                        .map_err(|e| invalid(format!("resource {uri}: {e}")))?;
                    std::fs::create_dir_all(attachments).map_err(internal)?;
                    let name = file_name(uri).replace(['/', '\\'], "_");
                    let path = attachments.join(format!("{}-{name}", leeway_core::util::new_session_id()));
                    std::fs::write(&path, bytes).map_err(internal)?;
                    text.push(format!("[attached {shown} ({mime}), saved as {}]", path.display()));
                } else {
                    text.push(format!("[attached: {shown}]"));
                }
            }
            "resource_link" => {
                let uri = b["uri"].as_str().unwrap_or("");
                let name =
                    b["name"].as_str().filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| file_name(uri));
                let target = uri_path(uri).unwrap_or_else(|| uri.to_string());
                text.push(format!("[{name}]({target})"));
            }
            _ => {}
        }
    }
    Ok((text.join("\n"), images))
}

fn stop_reason(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Interrupted => "cancelled",
        RunStatus::StoppedMaxTurns => "max_turn_requests",
        RunStatus::ContextFull => "max_tokens",
        _ => "end_turn",
    }
}

/// Seconds since 1970 as an ISO 8601 time.
fn iso(secs: f64) -> String {
    let (y, mo, d, h, mi, s) = leeway_core::util::civil(secs.max(0.0) as u64);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let c = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    c(a) == c(b)
}

/// The editor's additional directories, checked: absolute, no wildcards, not the working directory itself.
fn parse_dirs(cwd: &Path, list: Option<&Value>) -> Result<Vec<String>, Failure> {
    let mut out: Vec<String> = vec![];
    for d in list.and_then(Value::as_array).into_iter().flatten() {
        let Some(s) = d.as_str() else { return Err(invalid("additionalDirectories must be strings")) };
        if !Path::new(s).is_absolute() || s.contains(['*', '?']) {
            return Err(invalid(format!("additional directory must be an absolute path without wildcards: {s:?}")));
        }
        if !same_dir(Path::new(s), cwd) && !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    Ok(out)
}

/// The additional directories saved with a session.
fn saved_dirs(s: &Session) -> Vec<String> {
    std::fs::read_to_string(s.state_dir().join("acp.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["additionalDirectories"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// Send the transcript to the editor, for `session/load`.
fn replay(conn: &Conn, session: &str, cwd: &Path, items: &[Item]) {
    let mut calls: HashMap<String, (String, Value)> = HashMap::new();
    let mut used: HashSet<String> = HashSet::new();
    for it in items {
        match it {
            Item::User { content } => {
                for p in content {
                    let content = match p {
                        // The first message carries the harness's context block; show only the person's words.
                        Part::Text { text } => {
                            json!({"type": "text", "text": text.rsplit_once("</context>\n\n").map(|(_, t)| t).unwrap_or(text)})
                        }
                        Part::Image { data: Some(data), mime, .. } => {
                            json!({"type": "image", "data": data, "mimeType": mime.as_deref().unwrap_or("image/png")})
                        }
                        Part::Image { path: Some(path), .. } => {
                            let abs = if Path::new(path).is_absolute() { PathBuf::from(path) } else { cwd.join(path) };
                            json!({"type": "resource_link", "uri": format!("file://{}", abs.display()), "name": file_name(path)})
                        }
                        Part::Image { .. } => continue,
                    };
                    conn.update(session, json!({"sessionUpdate": "user_message_chunk", "content": content}));
                }
            }
            Item::Assistant { text } => message(conn, session, text),
            Item::ToolCall { call_id, name, arguments } => {
                let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
                calls.insert(call_id.clone(), (name.clone(), args));
            }
            Item::ToolResult { call_id, output, .. } => {
                let (name, args) = calls.remove(call_id).unwrap_or_else(|| ("tool".into(), Value::Null));
                // Each report needs its own id, even where a provider reused one.
                let mut id = call_id.clone();
                let mut n = 1;
                while !used.insert(id.clone()) {
                    n += 1;
                    id = format!("{call_id}_{n}");
                }
                let mut u = tool_call_fields(&id, &name, &args, cwd);
                u["sessionUpdate"] = json!("tool_call");
                u["status"] = json!("completed");
                u["content"] = text_content(leeway_core::util::strip_output_header(output));
                conn.update(session, u);
            }
            _ => {}
        }
    }
}

/// A slash command at the start of a prompt.
fn slash(text: &str) -> Option<(String, String)> {
    let t = text.trim();
    let rest = t.strip_prefix('/')?;
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    (!name.is_empty()).then(|| (name.to_string(), args.trim().to_string()))
}

/// Whether a failed model call looks like missing or rejected credentials.
fn auth_failure(summary: &str) -> bool {
    ["HTTP 401", "HTTP 403", "no API key", "not signed in", "API key is not set"].iter().any(|p| summary.contains(p))
}

struct Server {
    conn: Arc<Conn>,
    setup: Setup,
    sessions: Mutex<HashMap<String, Arc<Live>>>,
    caps: Arc<Mutex<ClientCaps>>,
    /// Running `session/prompt` requests (their JSON-RPC id) and their session, for `$/cancel_request`.
    prompts: Mutex<HashMap<String, String>>,
    compactions: Arc<AtomicU64>,
}

impl Server {
    fn caps(&self) -> ClientCaps {
        self.caps.lock().map(|c| *c).unwrap_or_default()
    }

    fn live(&self, sid: &str) -> Result<Arc<Live>, Failure> {
        self.sessions
            .lock()
            .expect("lock")
            .get(sid)
            .cloned()
            .ok_or_else(|| invalid(format!("session not found: {sid:?}; create, load or resume it first")))
    }

    /// Build an agent for `session` (new, loaded, resumed or forked), wired to report to the editor.
    fn open(
        &self,
        session: Session,
        mut config: Config,
        servers: Map<String, Value>,
        dirs: Vec<String>,
    ) -> anyhow::Result<Arc<Live>> {
        let meta = session.load_meta()?;
        let id = meta.session_id.clone();
        if let Some(old) = self.sessions.lock().expect("lock").get(&id) {
            if old.busy.load(Ordering::SeqCst) {
                return Err(invalid(format!("session {id} is working on a prompt; cancel it first")).into());
            }
        }
        let workdir = config.workdir.clone().unwrap_or_else(|| meta.cwd.clone());
        config.workdir = Some(workdir.clone());
        let mut reg = crate::registry(&config, &workdir, &self.setup.plugins)?;
        let mut all = crate::mcp_servers(&config, &workdir, &self.setup.plugins);
        for (k, v) in servers {
            all.insert(k, v);
        }
        leeway_mcp::search::skills::add_find_skills(&mut reg, &workdir, &config);
        let mcp = crate::add_mcp(&mut reg, &all, &workdir, &config, true);
        let catalog = self.catalog(&config, &reg, &workdir);
        let selection = Selection {
            provider: config.provider.clone(),
            model: config.model.clone(),
            effort: config.reasoning_effort.clone(),
            dirty: false,
        };
        let mut agent = match &self.setup.provider {
            Some(make) => Agent::with_provider(config, session, reg, make())?,
            None => {
                let mut a = Agent::new(config, session, reg)?;
                // The spend limits set in the app apply to editor sessions too.
                a.set_spend_book(leeway_core::spend::SpendBook::default_book());
                a
            }
        };
        let before = saved_dirs(&agent.session);
        if before != dirs {
            std::fs::write(
                agent.session.state_dir().join("acp.json"),
                json!({"additionalDirectories": dirs}).to_string(),
            )?;
            if !dirs.is_empty() {
                agent.add_note(leeway_prompts::render(
                    "session/acp-directories.md.jinja",
                    leeway_prompts::context! { dirs => dirs.join(", ") },
                ));
            }
        }
        let cancel = agent.cancel_handle();
        let ask = Arc::new(AtomicBool::new(self.setup.ask));
        let current = Arc::new(Mutex::new(Current::default()));
        agent.registry.add_hook(Arc::new(AskHook {
            conn: self.conn.clone(),
            session: id.clone(),
            cwd: workdir.clone(),
            current: current.clone(),
            ask: ask.clone(),
            always: Mutex::new(HashSet::new()),
            never: Mutex::new(HashSet::new()),
            cancel: cancel.clone(),
        }));
        let (conn, sid, cwd) = (self.conn.clone(), id.clone(), workdir.clone());
        let (caps, compactions) = (self.caps.clone(), self.compactions.clone());
        let compacting = Arc::new(AtomicBool::new(false));
        let manual = compacting.clone();
        let mut streamed = false;
        let mut retrying = false;
        agent.set_observer(move |ev| match ev {
            Event::ModelCall { .. } => {
                streamed = false;
                if std::mem::take(&mut retrying) {
                    conn.update(&sid, json!({"sessionUpdate": "session_info_update", "_meta": {RETRY_META: null}}));
                }
            }
            Event::Delta { text, reasoning } => {
                streamed = true;
                let kind = if *reasoning { "agent_thought_chunk" } else { "agent_message_chunk" };
                conn.update(&sid, json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}));
            }
            Event::Assistant { text } if !streamed => message(&conn, &sid, text),
            Event::ToolStart { name, args, output_path, .. } => {
                // The output file's name (t003_c1) is unique within the session, across connections.
                let id = output_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "call".into());
                *current.lock().expect("lock") = Current { id: Some(id.clone()) };
                let mut u = tool_call_fields(&id, name, args, &cwd);
                u["sessionUpdate"] = json!("tool_call");
                u["status"] = json!("pending");
                conn.update(&sid, u);
            }
            Event::ToolEnd { ok, output, .. } => {
                let id = current.lock().expect("lock").id.take();
                if let Some(id) = id {
                    let status = if *ok { "completed" } else { "failed" };
                    conn.update(
                        &sid,
                        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status, "content": text_content(output)}),
                    );
                }
            }
            Event::Note { text } if text.starts_with(leeway_core::agent::COMPACTED_NOTE) => {
                // Automatic compaction, reported once it is done.
                if !manual.load(Ordering::SeqCst) && caps.lock().map(|c| c.compaction).unwrap_or(false) {
                    let cid = format!("compaction_{}", compactions.fetch_add(1, Ordering::SeqCst) + 1);
                    conn.update(&sid, json!({"sessionUpdate": "compaction_update", "compactionId": cid, "status": "in_progress"}));
                    conn.update(&sid, json!({"sessionUpdate": "compaction_update", "compactionId": cid, "status": "completed", "summary": null}));
                }
            }
            Event::Retry { reason, wait_s, attempt } => {
                retrying = true;
                conn.update(
                    &sid,
                    json!({"sessionUpdate": "session_info_update",
                           "_meta": {RETRY_META: {"attempt": attempt, "waitSeconds": wait_s, "reason": reason}}}),
                );
            }
            Event::Plan { plan } => conn.update(&sid, plan_update(plan.as_ref())),
            _ => {}
        });
        let steer = agent.steer_handle();
        let title = agent.meta.title.clone();
        let live = Arc::new(Live {
            id: id.clone(),
            cwd: workdir,
            agent: Arc::new(Mutex::new(agent)),
            cancel,
            busy: Arc::new(AtomicBool::new(false)),
            steer,
            ask,
            selection: Mutex::new(selection),
            catalog,
            prompted: AtomicBool::new(false),
            title: Mutex::new(title),
            compacting,
            _mcp: mcp,
        });
        if let Some(old) = self.sessions.lock().expect("lock").insert(id, live.clone()) {
            old.cancel.store(true, Ordering::SeqCst);
        }
        Ok(live)
    }

    /// The models the editor can pick: the current one, `models` from config.json ("provider/model" strings), and
    /// each provider's default model.
    fn catalog(&self, config: &Config, reg: &leeway_core::plugin::Registry, workdir: &Path) -> Catalog {
        let providers = reg.provider_names();
        let mut models: Vec<String> = vec![format!("{}/{}", config.provider, config.model)];
        if let Some(list) = config.extra.get("models").and_then(Value::as_array) {
            models.extend(list.iter().filter_map(Value::as_str).map(str::to_string));
        }
        for p in &providers {
            if let Some(m) = reg.provider_factory(p).and_then(|f| f.default_model().map(str::to_string)) {
                models.push(format!("{p}/{m}"));
            }
        }
        let mut seen = HashSet::new();
        models.retain(|m| {
            m.split_once('/').is_some_and(|(p, m)| providers.iter().any(|x| x == p) && !m.is_empty())
                && seen.insert(m.clone())
        });
        models.sort();
        let models = models
            .into_iter()
            .map(|v| {
                let (p, m) = v.split_once('/').expect("checked");
                let label = format!("{p} / {m}");
                (v, label)
            })
            .collect();
        Catalog { models, providers, skills: reg.skills(workdir), config: config.clone() }
    }

    fn config_options(&self, live: &Live) -> Value {
        let sel = live.selection.lock().expect("lock");
        let current = format!("{}/{}", sel.provider, sel.model);
        let mut models: Vec<Value> = live.catalog.models.iter().map(|(v, n)| json!({"value": v, "name": n})).collect();
        if !live.catalog.models.iter().any(|(v, _)| *v == current) {
            models.insert(0, json!({"value": current, "name": format!("{} / {}", sel.provider, sel.model)}));
        }
        let effort = sel.effort.clone().unwrap_or_else(|| "default".into());
        // "default" leaves it to the model; the rest are the levels the picked model takes.
        let info = leeway_core::catalog::lookup(&live.catalog.config, &sel.provider, &sel.model);
        let mut efforts: Vec<String> = vec!["default".into()];
        efforts.extend(leeway_core::catalog::effort_levels(&info));
        if !efforts.contains(&effort) {
            efforts.push(effort.clone());
        }
        let cap = |s: &str| {
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        };
        json!([
            {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": current, "options": models},
            {"id": "effort", "name": "Effort", "description": "How much the model reasons before it answers",
             "category": "thought_level", "type": "select", "currentValue": effort,
             "options": efforts.iter().map(|e| json!({"value": e, "name": cap(e)})).collect::<Vec<_>>()},
            {"id": "mode", "name": "Session Mode", "category": "mode", "type": "select", "currentValue": mode_id(live),
             "options": modes_list()}
        ])
    }

    fn modes(&self, live: &Live) -> Value {
        json!({"currentModeId": mode_id(live), "availableModes": modes_list()})
    }

    /// What `session/new`, `load`, `resume` and `fork` answer besides the id.
    fn session_state(&self, live: &Live) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("configOptions".into(), self.config_options(live));
        m.insert("modes".into(), self.modes(live));
        m
    }

    fn send_commands(&self, live: &Live) {
        let mut cmds = vec![
            json!({"name": "compact", "description": "Replace the older part of the conversation with a summary"}),
            json!({"name": "undo", "description": "Take back your last message, and the file changes after it when snapshots are on"}),
        ];
        for s in &live.catalog.skills {
            if s.name == "compact" || s.name == "undo" {
                continue;
            }
            cmds.push(json!({"name": s.name, "description": s.description, "input": {"hint": "what to use it for (optional)"}}));
        }
        self.conn.update(&live.id, json!({"sessionUpdate": "available_commands_update", "availableCommands": cmds}));
    }

    /// Apply a picked model or effort to the agent.
    fn apply_selection(&self, live: &Live, agent: &mut Agent) -> anyhow::Result<()> {
        let (provider, model, effort) = {
            let sel = live.selection.lock().expect("lock");
            if !sel.dirty {
                return Ok(());
            }
            (sel.provider.clone(), sel.model.clone(), sel.effort.clone())
        };
        let mut cfg = agent.config.clone();
        cfg.select_provider(&provider);
        cfg.model = model;
        cfg.reasoning_effort = effort;
        let built = match &self.setup.provider {
            Some(make) => Ok(make()),
            None => agent.registry.provider(&cfg),
        };
        let r = built.and_then(|p| agent.reconfigure_from(cfg, p, "sdk"));
        let mut sel = live.selection.lock().expect("lock");
        if r.is_err() {
            sel.provider = agent.config.provider.clone();
            sel.model = agent.config.model.clone();
            sel.effort = agent.config.reasoning_effort.clone();
        }
        sel.dirty = false;
        r
    }

    /// Settings for a session from an editor's `cwd`.
    fn config_for(&self, cwd: &str) -> Result<Config, Failure> {
        let p = PathBuf::from(cwd);
        if !p.is_absolute() || !p.is_dir() {
            return Err(invalid(format!("cwd must be an absolute path to a directory, got {cwd:?}")));
        }
        let mut c = self.setup.config.clone();
        c.workdir = Some(p);
        // A connected editor's session belongs to no project, so it gets no workbench.
        c.workbenches = Some(vec![]);
        Ok(c)
    }

    /// An existing session and its settings: its own saved settings, under the command's flags. The editor's `cwd`
    /// must be the session's directory.
    fn existing(&self, params: &Value) -> Result<(Session, Config, Vec<String>), Failure> {
        let sid = params["sessionId"].as_str().unwrap_or("");
        let s =
            Session::find_exact(&self.setup.root, sid).ok_or_else(|| invalid(format!("session not found: {sid:?}")))?;
        let meta = s.load_meta().map_err(internal)?;
        if let Some(cwd) = params["cwd"].as_str() {
            if !Path::new(cwd).is_absolute() {
                return Err(invalid(format!("cwd must be an absolute path, got {cwd:?}")));
            }
            if !same_dir(Path::new(cwd), &meta.cwd) {
                return Err(invalid(format!("session {sid} belongs to {}, not {cwd}", meta.cwd.display())));
            }
        }
        let dirs = parse_dirs(&meta.cwd, params.get("additionalDirectories"))?;
        let own = Config::read_layer(&s.config_path()).map_err(internal)?;
        let mut own = match own {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        if let Value::Object(flags) = &self.setup.flags {
            // Flags pick the destination before saved settings are overlaid. Never let a saved layer from
            // another provider reintroduce its connection overrides when its provider key is removed below.
            if flags
                .get("provider")
                .and_then(Value::as_str)
                .is_some_and(|p| own.get("provider").and_then(Value::as_str) != Some(p))
            {
                Config::clear_layer_provider_overrides(&mut own);
            }
            for k in flags.keys() {
                own.remove(k);
            }
        }
        let base = serde_json::to_value(&self.setup.config).map_err(internal)?;
        let mut cfg = Config::layered(&[base, Value::Object(own), self.setup.flags.clone()]).map_err(internal)?;
        cfg.workdir = Some(meta.cwd.clone());
        super::apply_saved_project_context(&mut cfg, &meta).map_err(internal)?;
        Ok((s, cfg, dirs))
    }

    fn handle(self: &Arc<Self>, id: Value, method: &str, params: Value) {
        let conn = &self.conn;
        match method {
            "initialize" => {
                let cc = &params["clientCapabilities"];
                let caps = ClientCaps {
                    compaction: cc["session"]["compaction"].is_object(),
                    terminal_auth: cc["auth"]["terminal"] == true,
                };
                *self.caps.lock().expect("lock") = caps;
                let mut auth = json!({
                    "id": AUTH_METHOD,
                    "name": "Leeway sign-in",
                    "description": "Leeway uses the API key named in config.json or its environment, or the ChatGPT \
                                    account signed in with `leeway login`."
                });
                if caps.terminal_auth {
                    auth["type"] = json!("terminal");
                    auth["name"] = json!("Sign in with ChatGPT");
                    auth["args"] = json!(["--login"]);
                }
                conn.respond(
                    &id,
                    json!({
                        "protocolVersion": PROTOCOL_VERSION,
                        "agentCapabilities": {
                            "loadSession": true,
                            "promptCapabilities": {"image": true, "audio": false, "embeddedContext": true},
                            "mcpCapabilities": {"http": true, "sse": false},
                            "sessionCapabilities": {"list": {}, "delete": {}, "resume": {}, "close": {}, "fork": {}, "additionalDirectories": {}}
                        },
                        "authMethods": [auth],
                        "agentInfo": {"name": "leeway", "title": "Leeway", "version": leeway_core::VERSION},
                        "_meta": {"steering": {"supported": true}}
                    }),
                )
            }
            "authenticate" => match params["methodId"].as_str() {
                Some(AUTH_METHOD) | None => conn.respond(&id, json!({})),
                Some(other) => conn.fail(&id, INVALID_PARAMS, &format!("unknown auth method: {other}")),
            },
            "session/new" => {
                let r = (|| {
                    let cfg = self.config_for(params["cwd"].as_str().unwrap_or(""))?;
                    let cwd = cfg.workdir.clone().unwrap_or_default();
                    let dirs = parse_dirs(&cwd, params.get("additionalDirectories"))?;
                    let servers = editor_servers(params.get("mcpServers"))?;
                    let s = Session::create_with(&self.setup.root, &cwd, &cfg, true).map_err(internal)?;
                    let dir = s.dir.clone();
                    let live = self.open(s, cfg, servers, dirs).map_err(|e| {
                        let _ = std::fs::remove_dir_all(&dir);
                        from_anyhow(e)
                    })?;
                    Ok::<_, Failure>(live)
                })();
                match r {
                    Ok(live) => {
                        let mut res = self.session_state(&live);
                        res.insert("sessionId".into(), json!(live.id));
                        conn.respond(&id, Value::Object(res));
                        self.send_commands(&live);
                    }
                    Err(f) => conn.fail(&id, f.code, &f.message),
                }
            }
            "session/load" | "session/resume" => {
                let r = self.existing(&params).and_then(|(s, cfg, dirs)| {
                    let servers = editor_servers(params.get("mcpServers"))?;
                    self.open(s, cfg, servers, dirs).map_err(from_anyhow)
                });
                match r {
                    Ok(live) => {
                        if method == "session/load" {
                            let items = live.agent.lock().expect("lock").items.clone();
                            replay(conn, &live.id, &live.cwd, &items);
                        }
                        conn.respond(&id, Value::Object(self.session_state(&live)));
                        self.send_commands(&live);
                    }
                    Err(f) => conn.fail(&id, f.code, &f.message),
                }
            }
            "session/fork" => {
                let r = self.existing(&params).and_then(|(s, cfg, dirs)| {
                    let servers = editor_servers(params.get("mcpServers"))?;
                    let forked = s.fork(&self.setup.root).map_err(internal)?;
                    let dir = forked.dir.clone();
                    self.open(forked, cfg, servers, dirs).map_err(|e| {
                        let _ = std::fs::remove_dir_all(&dir);
                        from_anyhow(e)
                    })
                });
                match r {
                    Ok(live) => {
                        let mut res = self.session_state(&live);
                        res.insert("sessionId".into(), json!(live.id));
                        conn.respond(&id, Value::Object(res));
                        self.send_commands(&live);
                    }
                    Err(f) => conn.fail(&id, f.code, &f.message),
                }
            }
            "session/list" => conn.answer(&id, self.list(&params)),
            "session/close" => {
                let sid = params["sessionId"].as_str().unwrap_or("");
                let live = self.sessions.lock().expect("lock").remove(sid);
                if let Some(live) = live {
                    live.cancel.store(true, Ordering::SeqCst);
                    // Editors often open a session and close it unused; don't keep an empty one.
                    if !live.prompted.load(Ordering::SeqCst) && !live.busy.load(Ordering::SeqCst) {
                        let agent = live.agent.lock().expect("lock");
                        if agent.items.is_empty() && !agent.meta.is_space_primary() {
                            let _ = std::fs::remove_dir_all(&agent.session.dir);
                        }
                    }
                }
                conn.respond(&id, json!({}));
            }
            "session/delete" => {
                let sid = params["sessionId"].as_str().unwrap_or("");
                match Session::find_exact(&self.setup.root, sid) {
                    Some(s) => {
                        if s.load_meta().is_ok_and(|m| m.is_space_primary())
                            && leeway_core::space::Spaces::load(&leeway_core::space::default_path())
                                .map_or(true, |spaces| spaces.is_primary(sid))
                        {
                            conn.fail(
                                &id,
                                INVALID_PARAMS,
                                "The Space's Primary conversation cannot be deleted while the Space exists.",
                            );
                        } else {
                            if let Some(live) = self.sessions.lock().expect("lock").remove(sid) {
                                live.cancel.store(true, Ordering::SeqCst);
                            }
                            match std::fs::remove_dir_all(&s.dir) {
                                Ok(()) => conn.respond(&id, json!({})),
                                Err(e) => conn.fail(&id, INTERNAL, &format!("could not delete session {sid}: {e}")),
                            }
                        }
                    }
                    None => {
                        if let Some(live) = self.sessions.lock().expect("lock").remove(sid) {
                            live.cancel.store(true, Ordering::SeqCst);
                        }
                        conn.respond(&id, json!({}));
                    }
                }
            }
            "session/set_config_option" => conn.answer(&id, self.set_option(&params)),
            "session/set_mode" => {
                let r = self.live(params["sessionId"].as_str().unwrap_or("")).and_then(|live| {
                    set_mode(&live, params["modeId"].as_str().unwrap_or(""))?;
                    Ok(live)
                });
                match r {
                    Ok(live) => {
                        conn.respond(&id, json!({}));
                        conn.update(&live.id, json!({"sessionUpdate": "config_option_update", "configOptions": self.config_options(&live)}));
                    }
                    Err(f) => conn.fail(&id, f.code, &f.message),
                }
            }
            "session/prompt" => self.prompt(id, params),
            "_session/steering" => conn.answer(&id, self.steer(&params)),
            _ => conn.fail(&id, -32601, &format!("{method} is not supported")),
        }
    }

    fn list(&self, params: &Value) -> Result<Value, Failure> {
        let cwd = match params["cwd"].as_str() {
            Some(c) if !Path::new(c).is_absolute() => {
                return Err(invalid(format!("cwd must be an absolute path, got {c:?}")))
            }
            Some(c) => Some(PathBuf::from(c)),
            None => None,
        };
        let start: usize = match params["cursor"].as_str() {
            Some(c) => c.parse().map_err(|_| invalid(format!("invalid cursor {c:?}")))?,
            None => 0,
        };
        let all: Vec<(Session, leeway_core::session::Meta)> = Session::list(&self.setup.root)
            .into_iter()
            .filter(|(s, m)| s.transcript_path().is_file() && cwd.as_deref().is_none_or(|c| same_dir(c, &m.cwd)))
            .collect();
        let sessions: Vec<Value> = all
            .iter()
            .skip(start)
            .take(PAGE)
            .map(|(s, m)| {
                let mut info = json!({
                    "sessionId": m.session_id,
                    "cwd": m.cwd,
                    "title": m.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| format!("Session from {}", iso(m.created))),
                    "updatedAt": iso(m.updated),
                });
                let dirs = saved_dirs(s);
                if !dirs.is_empty() {
                    info["additionalDirectories"] = json!(dirs);
                }
                info
            })
            .collect();
        let mut res = json!({"sessions": sessions});
        if start + PAGE < all.len() {
            res["nextCursor"] = json!((start + PAGE).to_string());
        }
        Ok(res)
    }

    fn set_option(&self, params: &Value) -> Result<Value, Failure> {
        let live = self.live(params["sessionId"].as_str().unwrap_or(""))?;
        let config_id = params["configId"].as_str().unwrap_or("");
        let Some(value) = params["value"].as_str() else {
            return Err(invalid(format!("config option {config_id}: the value must be a string")));
        };
        match config_id {
            "mode" => {
                set_mode(&live, value)?;
                let options = self.config_options(&live);
                self.conn.update(&live.id, json!({"sessionUpdate": "current_mode_update", "currentModeId": value}));
                return Ok(json!({"configOptions": options}));
            }
            "model" => {
                let ok = value
                    .split_once('/')
                    .filter(|(p, m)| !m.is_empty() && live.catalog.providers.iter().any(|x| x == p));
                let Some((p, m)) = ok else {
                    return Err(invalid(format!(
                        "model not found: {value:?}; use provider/model with a provider from `leeway providers`"
                    )));
                };
                let mut sel = live.selection.lock().expect("lock");
                if sel.provider != p || sel.model != m {
                    sel.provider = p.to_string();
                    sel.model = m.to_string();
                    sel.dirty = true;
                }
            }
            "effort" => {
                if value.is_empty() || value.contains(char::is_whitespace) {
                    return Err(invalid(format!("effort not found: {value:?}")));
                }
                let effort = (value != "default").then(|| value.to_string());
                let mut sel = live.selection.lock().expect("lock");
                if sel.effort != effort {
                    sel.effort = effort;
                    sel.dirty = true;
                }
            }
            other => return Err(invalid(format!("unknown config option: {other}"))),
        }
        // A turn that is running keeps its settings; the next prompt applies the change.
        if !live.busy.load(Ordering::SeqCst) {
            let mut agent = live.agent.lock().expect("lock");
            self.apply_selection(&live, &mut agent).map_err(|e| invalid(format!("could not switch: {e:#}")))?;
        }
        Ok(json!({"configOptions": self.config_options(&live)}))
    }

    fn steer(&self, params: &Value) -> Result<Value, Failure> {
        let live = self.live(params["sessionId"].as_str().unwrap_or(""))?;
        if !live.busy.load(Ordering::SeqCst) {
            return Ok(json!({"outcome": "promptRequired", "reason": "noRunningTurn"}));
        }
        let (text, _) = prompt_parts(&params["prompt"], &live.agent_attachments())?;
        if text.trim().is_empty() {
            return Err(invalid("the steering prompt has no text"));
        }
        live.steer.lock().expect("lock").push(text);
        Ok(json!({"outcome": "injected"}))
    }

    fn prompt(self: &Arc<Self>, id: Value, params: Value) {
        let conn = self.conn.clone();
        let sid = params["sessionId"].as_str().unwrap_or("").to_string();
        let live = match self.live(&sid) {
            Ok(l) => l,
            Err(f) => return conn.fail(&id, f.code, &f.message),
        };
        if live.busy.swap(true, Ordering::SeqCst) {
            return conn.fail(&id, INTERNAL, "this session is already working on a prompt");
        }
        let parsed = prompt_parts(&params["prompt"], &live.agent_attachments());
        let (text, images) = match parsed {
            Ok(p) => p,
            Err(f) => {
                live.busy.store(false, Ordering::SeqCst);
                return conn.fail(&id, f.code, &f.message);
            }
        };
        live.prompted.store(true, Ordering::SeqCst);
        let key = id.to_string();
        self.prompts.lock().expect("lock").insert(key.clone(), sid.clone());
        let server = self.clone();
        std::thread::spawn(move || {
            let r = server.run_prompt(&live, text, images);
            live.busy.store(false, Ordering::SeqCst);
            server.prompts.lock().expect("lock").remove(&key);
            conn.answer(&id, r);
        });
    }

    /// One prompt: a slash command, or a turn of the agent.
    fn run_prompt(&self, live: &Live, text: String, images: Vec<Part>) -> Result<Value, Failure> {
        let conn = &self.conn;
        let sid = &live.id;
        let mut agent = live.agent.lock().expect("lock");
        if let Err(e) = self.apply_selection(live, &mut agent) {
            message(conn, sid, &format!("Could not switch the model: {e:#}. The previous one is used.\n\n"));
            conn.update(
                sid,
                json!({"sessionUpdate": "config_option_update", "configOptions": self.config_options(live)}),
            );
        }
        if images.is_empty() {
            if let Some((name, _)) = slash(&text) {
                match name.as_str() {
                    "compact" => return Ok(self.compact(live, &mut agent)),
                    "undo" => return Ok(undo(conn, sid, &mut agent)),
                    _ => {}
                }
                // Agent::submit turns `/skill args` into the skill's prompt.
            }
        }
        let before: Meter = agent.meta.meter.clone();
        let r = agent.submit(&text, images);
        let after = agent.meta.meter.clone();
        let window = agent.config.context_window;
        let title = agent.meta.title.clone();
        drop(agent);
        let (status, summary) = r.map_err(|e| internal(format!("{e:#}")))?;
        if status == RunStatus::Error {
            if auth_failure(&summary) {
                return Err(Failure { code: AUTH_REQUIRED, message: format!("authentication required: {summary}") });
            }
            return Err(internal(summary));
        }
        if matches!(status, RunStatus::StoppedMaxCost | RunStatus::StoppedMaxTurns | RunStatus::ContextFull) {
            message(conn, sid, &format!("\n\n{summary}"));
        }
        if let Some(size) = window {
            let mut u = json!({"sessionUpdate": "usage_update", "used": after.last_context_tokens, "size": size});
            if after.cost_known {
                u["cost"] = json!({"amount": (after.cost_usd * 1e6).round() / 1e6, "currency": "USD"});
            }
            conn.update(sid, u);
        }
        let mut shown = live.title.lock().expect("lock");
        if title.is_some() && *shown != title {
            conn.update(sid, json!({"sessionUpdate": "session_info_update", "title": title, "updatedAt": iso(leeway_core::util::now())}));
            *shown = title;
        }
        let input = after.input_tokens.saturating_sub(before.input_tokens);
        let output = after.output_tokens.saturating_sub(before.output_tokens);
        let cached = after.cached_tokens.saturating_sub(before.cached_tokens);
        let mut usage = json!({"inputTokens": input, "outputTokens": output, "totalTokens": input + output});
        if cached > 0 {
            usage["cachedReadTokens"] = json!(cached);
        }
        Ok(json!({"stopReason": stop_reason(status), "usage": usage}))
    }

    fn compact(&self, live: &Live, agent: &mut Agent) -> Value {
        let (conn, sid) = (&self.conn, &live.id);
        let standard = self.caps().compaction;
        let cid = format!("compaction_{}", self.compactions.fetch_add(1, Ordering::SeqCst) + 1);
        if standard {
            conn.update(
                sid,
                json!({"sessionUpdate": "compaction_update", "compactionId": cid, "status": "in_progress"}),
            );
        }
        live.compacting.store(true, Ordering::SeqCst);
        let done = agent.compact();
        live.compacting.store(false, Ordering::SeqCst);
        let (status, error, text) = match done {
            Ok(Some((b, a))) => ("completed", None, format!("Compacted the conversation: {b} → {a} items.")),
            Ok(None) => {
                ("failed", Some("There is too little to compact yet."), "There is too little to compact yet.".into())
            }
            Err(e) => ("failed", Some("Compaction failed"), format!("{e:#}")),
        };
        if standard {
            let mut u =
                json!({"sessionUpdate": "compaction_update", "compactionId": cid, "status": status, "summary": null});
            if let Some(e) = error {
                u["error"] = json!(e);
            }
            conn.update(sid, u);
        }
        message(conn, sid, &text);
        json!({"stopReason": "end_turn"})
    }

    fn notification(&self, method: &str, params: &Value) {
        let sid = match method {
            "session/cancel" => params["sessionId"].as_str().map(str::to_string),
            // Cancelling a `session/prompt` request cancels its turn, which then answers with `cancelled`.
            "$/cancel_request" => {
                self.prompts.lock().ok().and_then(|p| p.get(&params["requestId"].to_string()).cloned())
            }
            _ => None,
        };
        if let Some(live) = sid.and_then(|s| self.sessions.lock().ok()?.get(&s).cloned()) {
            live.cancel.store(true, Ordering::SeqCst);
            // A permission question still open is answered as cancelled by the editor itself.
        }
    }
}

impl Live {
    /// Where files attached to prompts are saved.
    fn agent_attachments(&self) -> PathBuf {
        // The session directory is fixed for the session's life; read it without waiting for a running turn.
        self.agent
            .try_lock()
            .map(|a| a.session.dir.join("attachments"))
            .unwrap_or_else(|_| std::env::temp_dir().join("leeway-attachments").join(&self.id))
    }
}

fn mode_id(live: &Live) -> &'static str {
    if live.ask.load(Ordering::SeqCst) {
        MODE_ASK
    } else {
        MODE_ALLOW_ALL
    }
}

fn modes_list() -> Value {
    json!([
        {"id": MODE_ASK, "name": "Ask", "description": "Ask before each tool call"},
        {"id": MODE_ALLOW_ALL, "name": "Allow all", "description": "Run tool calls without asking"}
    ])
}

fn set_mode(live: &Live, mode: &str) -> Result<(), Failure> {
    match mode {
        MODE_ASK => live.ask.store(true, Ordering::SeqCst),
        MODE_ALLOW_ALL => live.ask.store(false, Ordering::SeqCst),
        other => return Err(invalid(format!("mode not found: {other:?}"))),
    }
    Ok(())
}

fn undo(conn: &Conn, sid: &str, agent: &mut Agent) -> Value {
    let text = match agent.undo() {
        Ok(Some(u)) => {
            let files = match (&u.files, &u.files_note) {
                (Some(f), _) if f.is_empty() => " No files had changed.".to_string(),
                (Some(f), _) => format!(" {} file(s) were put back.", f.len()),
                (None, Some(n)) => format!(" ({n})"),
                (None, None) => String::new(),
            };
            let shown: String = u.text.chars().take(80).collect();
            format!(
                "Took back your last message (\"{shown}\") and what followed it.{files} The editor may still show them; \
                 the conversation no longer includes them."
            )
        }
        Ok(None) => "There is nothing to undo.".into(),
        Err(e) => format!("Undo failed: {e:#}"),
    };
    message(conn, sid, &text);
    json!({"stopReason": "end_turn"})
}

/// Serve one editor connection until `input` ends.
pub fn serve(input: impl BufRead, output: Box<dyn Write + Send>, setup: Setup) {
    let conn = Arc::new(Conn {
        out: Arc::new(Mutex::new(output)),
        pending: Mutex::new(HashMap::new()),
        next: AtomicU64::new(1),
    });
    let server = Arc::new(Server {
        conn: conn.clone(),
        setup,
        sessions: Mutex::new(HashMap::new()),
        caps: Arc::new(Mutex::new(ClientCaps::default())),
        prompts: Mutex::new(HashMap::new()),
        compactions: Arc::new(AtomicU64::new(0)),
    });
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let m: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                conn.send(&json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}}));
                continue;
            }
        };
        let method = m.get("method").and_then(Value::as_str).map(str::to_string);
        match (m.get("id").cloned(), method) {
            (Some(id), Some(method)) => {
                let params = m.get("params").cloned().unwrap_or(Value::Null);
                // Requests that open a session can take a while (MCP servers start); keep reading meanwhile.
                let s = server.clone();
                if matches!(method.as_str(), "session/new" | "session/load" | "session/resume" | "session/fork") {
                    std::thread::spawn(move || s.handle(id, &method, params));
                } else {
                    s.handle(id, &method, params);
                }
            }
            (None, Some(method)) => server.notification(&method, m.get("params").unwrap_or(&Value::Null)),
            (Some(id), None) => {
                let tx = id.as_u64().and_then(|n| conn.pending.lock().ok()?.remove(&n));
                if let Some(tx) = tx {
                    let r = match m.get("error") {
                        Some(e) => Err(e["message"].as_str().unwrap_or("error").to_string()),
                        None => Ok(m.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = tx.send(r);
                }
            }
            _ => {}
        }
    }
    // The editor closed the connection: stop work under way and wake anything waiting on it.
    for live in server.sessions.lock().expect("lock").values() {
        live.cancel.store(true, Ordering::SeqCst);
    }
    conn.pending.lock().expect("lock").clear();
}
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use leeway_core::testing::{call, reply, ScriptedProvider};
    use std::io::BufReader;

    /// A pipe pair: what the test writes reaches `serve`, what `serve` writes comes back as lines.
    struct Pipe(Arc<Mutex<Vec<u8>>>, Arc<std::sync::Condvar>);
    impl Write for Pipe {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            self.1.notify_all();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Harness {
        to_agent: std::os::unix::net::UnixStream,
        from_agent: Arc<Mutex<Vec<u8>>>,
        cv: Arc<std::sync::Condvar>,
        read: usize,
        tmp: tempfile::TempDir,
        work: PathBuf,
        provider: ScriptedProvider,
        next_id: u64,
    }

    fn script_config() -> Config {
        Config { load_project_files: false, stream: false, undo_files: false, ..Default::default() }
    }

    impl Harness {
        fn new(script: Vec<Result<leeway_core::Response, leeway_core::provider::ProviderError>>, ask: bool) -> Harness {
            Harness::with(script, ask, script_config(), Value::Null)
        }
        fn with(
            script: Vec<Result<leeway_core::Response, leeway_core::provider::ProviderError>>,
            ask: bool,
            config: Config,
            flags: Value,
        ) -> Harness {
            let tmp = tempfile::tempdir().unwrap();
            let work = tmp.path().join("work");
            std::fs::create_dir_all(&work).unwrap();
            let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
            let out = Arc::new(Mutex::new(Vec::new()));
            let cv = Arc::new(std::sync::Condvar::new());
            let pipe = Pipe(out.clone(), cv.clone());
            let p = ScriptedProvider::new(script);
            let p2 = p.clone();
            let setup = Setup {
                config,
                flags,
                plugins: vec![],
                root: tmp.path().join("sessions"),
                ask,
                provider: Some(Arc::new(move || Box::new(p2.clone()) as Box<dyn Provider>)),
            };
            std::thread::spawn(move || serve(BufReader::new(b), Box::new(pipe), setup));
            Harness { to_agent: a, from_agent: out, cv, read: 0, tmp, work, provider: p, next_id: 100 }
        }
        fn send(&mut self, v: Value) {
            writeln!(self.to_agent, "{v}").unwrap();
        }
        /// Send a request; returns its id.
        fn request(&mut self, method: &str, params: Value) -> u64 {
            self.next_id += 1;
            let id = self.next_id;
            self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
            id
        }
        /// Send a request and return everything up to and including its answer.
        fn call(&mut self, method: &str, params: Value) -> Vec<Value> {
            let id = self.request(method, params);
            self.until_answer(id)
        }
        /// The next message from the agent.
        fn next(&mut self) -> Value {
            let mut buf = self.from_agent.lock().unwrap();
            loop {
                if let Some(nl) = buf[self.read..].iter().position(|&c| c == b'\n') {
                    let line = String::from_utf8_lossy(&buf[self.read..self.read + nl]).to_string();
                    self.read += nl + 1;
                    return serde_json::from_str(&line).unwrap();
                }
                let (b, t) = self.cv.wait_timeout(buf, std::time::Duration::from_secs(20)).unwrap();
                assert!(!t.timed_out(), "no message from the agent");
                buf = b;
            }
        }
        /// Messages up to and including the answer to request `id`.
        fn until_answer(&mut self, id: u64) -> Vec<Value> {
            let mut seen = vec![];
            loop {
                let m = self.next();
                let done = m.get("id") == Some(&json!(id)) && m.get("method").is_none();
                seen.push(m);
                if done {
                    return seen;
                }
            }
        }
        fn init(&mut self, caps: Value) -> Value {
            let r = self.call("initialize", json!({"protocolVersion": 1, "clientCapabilities": caps}));
            r.last().unwrap()["result"].clone()
        }
        fn cwd(&self) -> String {
            self.work.display().to_string()
        }
        /// Open a session; returns its id and the `session/new` result. The commands update that follows is read too.
        fn open(&mut self) -> (String, Value) {
            let cwd = self.cwd();
            let r = self.call("session/new", json!({"cwd": cwd, "mcpServers": []}));
            let res = r.last().unwrap()["result"].clone();
            assert_eq!(self.next()["params"]["update"]["sessionUpdate"], "available_commands_update");
            (res["sessionId"].as_str().unwrap().to_string(), res)
        }
        fn new_session(&mut self) -> String {
            let init = self.init(json!({}));
            assert_eq!(init["protocolVersion"], 1);
            assert_eq!(init["agentCapabilities"]["loadSession"], true);
            self.open().0
        }
        fn prompt(&mut self, sid: &str, text: &str) -> Vec<Value> {
            self.call("session/prompt", json!({"sessionId": sid, "prompt": [{"type": "text", "text": text}]}))
        }
    }

    fn updates(msgs: &[Value]) -> Vec<String> {
        msgs.iter().filter_map(|m| m["params"]["update"]["sessionUpdate"].as_str().map(str::to_string)).collect()
    }

    fn find<'a>(msgs: &'a [Value], kind: &str) -> &'a Value {
        &msgs
            .iter()
            .find(|m| m["params"]["update"]["sessionUpdate"] == kind)
            .unwrap_or_else(|| panic!("no {kind} in {msgs:?}"))["params"]["update"]
    }

    #[test]
    fn initialize_lists_what_the_agent_can_do() {
        let mut h = Harness::new(vec![], true);
        let r = h.init(json!({}));
        let caps = &r["agentCapabilities"];
        assert_eq!(caps["promptCapabilities"], json!({"image": true, "audio": false, "embeddedContext": true}));
        assert_eq!(caps["mcpCapabilities"], json!({"http": true, "sse": false}));
        for k in ["list", "delete", "resume", "close", "fork", "additionalDirectories"] {
            assert!(caps["sessionCapabilities"][k].is_object(), "{k}");
        }
        assert_eq!(r["authMethods"][0]["id"], AUTH_METHOD);
        assert!(r["authMethods"][0].get("type").is_none());
        assert_eq!(r["agentInfo"]["name"], "leeway");
        // A client that can run a terminal gets the terminal sign-in.
        let mut h = Harness::new(vec![], true);
        let r = h.init(json!({"auth": {"terminal": true}}));
        assert_eq!(r["authMethods"][0]["type"], "terminal");
        assert_eq!(r["authMethods"][0]["args"], json!(["--login"]));
        let ok = h.call("authenticate", json!({"methodId": AUTH_METHOD}));
        assert_eq!(ok.last().unwrap()["result"], json!({}));
        let bad = h.call("authenticate", json!({"methodId": "other"}));
        assert_eq!(bad.last().unwrap()["error"]["code"], -32602);
    }

    #[test]
    fn prompt_runs_tools_and_reports_them() {
        let script =
            vec![call("c1", "bash", json!({"command": "echo hi > f.txt && cat f.txt"})), reply("Wrote f.txt.")];
        let mut cfg = script_config();
        cfg.context_window = Some(100_000);
        let mut h = Harness::with(script, false, cfg, Value::Null);
        let sid = h.new_session();
        let msgs = h.prompt(&sid, "make f");
        assert_eq!(
            updates(&msgs),
            [
                "tool_call",
                "tool_call_update",
                "tool_call_update",
                "agent_message_chunk",
                "usage_update",
                "session_info_update"
            ]
        );
        let start = &msgs[0]["params"]["update"];
        assert_eq!(start["kind"], "execute");
        assert_eq!(start["status"], "pending");
        assert_eq!(start["title"], "echo hi > f.txt && cat f.txt");
        assert_eq!(start["rawInput"]["cwd"], json!(h.work));
        assert_eq!(start["locations"][0]["path"], json!(h.work));
        let id = start["toolCallId"].clone();
        assert_eq!(
            msgs[1]["params"]["update"],
            json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "in_progress"})
        );
        assert_eq!(msgs[2]["params"]["update"]["status"], "completed");
        assert!(msgs[2]["params"]["update"]["content"][0]["content"]["text"].as_str().unwrap().contains("hi"));
        assert_eq!(msgs[3]["params"]["update"]["content"]["text"], "Wrote f.txt.");
        assert_eq!(msgs[4]["params"]["update"]["size"], 100_000);
        assert!(msgs[4]["params"]["update"]["used"].as_u64().unwrap() > 0);
        assert_eq!(msgs[5]["params"]["update"]["title"], "make f");
        let res = &msgs[6]["result"];
        assert_eq!(res["stopReason"], "end_turn");
        assert_eq!(res["usage"]["inputTokens"], 2000);
        assert_eq!(res["usage"]["outputTokens"], 200);
        assert_eq!(res["usage"]["totalTokens"], 2200);
        assert!(h.work.join("f.txt").is_file());

        // Loading the session replays it, and answers with the session's state.
        let cwd = h.cwd();
        let msgs = h.call("session/load", json!({"sessionId": sid, "cwd": cwd, "mcpServers": []}));
        assert_eq!(updates(&msgs), ["user_message_chunk", "tool_call", "agent_message_chunk"]);
        assert_eq!(msgs[0]["params"]["update"]["content"]["text"], "make f");
        assert_eq!(msgs[1]["params"]["update"]["toolCallId"], "c1");
        assert_eq!(msgs[1]["params"]["update"]["status"], "completed");
        assert_eq!(msgs[1]["params"]["update"]["rawInput"]["command"], "echo hi > f.txt && cat f.txt");
        let res = &msgs[3]["result"];
        assert!(res.is_object());
        assert_eq!(res["modes"]["currentModeId"], "allow_all");
        assert!(res["configOptions"].is_array());
        assert_eq!(h.next()["params"]["update"]["sessionUpdate"], "available_commands_update");
    }

    #[test]
    fn permission_is_asked_and_a_rejection_is_respected() {
        let script = vec![call("c1", "bash", json!({"command": "touch nope"})), reply("OK, I won't.")];
        let mut h = Harness::new(script, true);
        let sid = h.new_session();
        let id = h.request("session/prompt", json!({"sessionId": sid, "prompt": [{"type": "text", "text": "touch"}]}));
        let start = h.next();
        assert_eq!(start["params"]["update"]["sessionUpdate"], "tool_call");
        let ask = h.next();
        assert_eq!(ask["method"], "session/request_permission");
        let tc = &ask["params"]["toolCall"];
        assert_eq!(tc["toolCallId"], start["params"]["update"]["toolCallId"]);
        assert_eq!(tc["title"], "touch nope");
        assert_eq!(tc["kind"], "execute");
        assert_eq!(tc["rawInput"]["command"], "touch nope");
        h.send(json!({"jsonrpc": "2.0", "id": ask["id"], "result": {"outcome": {"outcome": "selected", "optionId": "reject_once"}}}));
        let msgs = h.until_answer(id);
        assert_eq!(updates(&msgs), ["tool_call_update", "agent_message_chunk", "session_info_update"]);
        assert_eq!(msgs[0]["params"]["update"]["status"], "failed");
        assert!(!h.work.join("nope").exists());
    }

    #[test]
    fn modes_switch_asking_on_and_off() {
        let script = vec![call("c1", "bash", json!({"command": "touch yes"})), reply("done")];
        let mut h = Harness::new(script, true);
        let sid = h.new_session();
        let r = h.call("session/set_mode", json!({"sessionId": sid, "modeId": "allow_all"}));
        assert_eq!(r[0]["result"], json!({}));
        let u = &h.next()["params"]["update"];
        assert_eq!(u["sessionUpdate"], "config_option_update");
        assert_eq!(u["configOptions"][2]["currentValue"], "allow_all");
        // No permission request now.
        let msgs = h.prompt(&sid, "touch");
        assert!(msgs.iter().all(|m| m["method"] != "session/request_permission"));
        assert!(h.work.join("yes").exists());
        // And back, through the config option.
        let r = h.call("session/set_config_option", json!({"sessionId": sid, "configId": "mode", "value": "ask"}));
        assert_eq!(r[0]["params"]["update"], json!({"sessionUpdate": "current_mode_update", "currentModeId": "ask"}));
        assert_eq!(r[1]["result"]["configOptions"][2]["currentValue"], "ask");
        let bad = h.call("session/set_mode", json!({"sessionId": sid, "modeId": "plan"}));
        assert_eq!(bad[0]["error"]["code"], -32602);
    }

    #[test]
    fn config_options_switch_model_and_effort() {
        let mut cfg = script_config();
        cfg.headers.insert("X-Old-Provider".into(), "fake-old".into());
        cfg.request_extra = Some(json!({"old": true}));
        let mut h = Harness::with(vec![reply("hi")], true, cfg, Value::Null);
        let sid = h.new_session();
        let (_, res) = h.open();
        let opts = res["configOptions"].as_array().unwrap();
        let ids: Vec<&str> = opts.iter().map(|o| o["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["model", "effort", "mode"]);
        assert_eq!(opts[0]["category"], "model");
        assert_eq!(opts[1]["category"], "thought_level");
        assert!(opts[1]["options"].as_array().unwrap().iter().any(|o| o["value"] == "default"));
        let current = opts[0]["currentValue"].as_str().unwrap();
        assert!(opts[0]["options"].as_array().unwrap().iter().any(|o| o["value"] == current));
        assert_eq!(res["modes"]["currentModeId"], "ask");

        let r = h.call("session/set_config_option", json!({"sessionId": sid, "configId": "effort", "value": "low"}));
        assert_eq!(r[0]["result"]["configOptions"][1]["currentValue"], "low");
        let r = h.call(
            "session/set_config_option",
            json!({"sessionId": sid, "configId": "model", "value": "anthropic/claude-test"}),
        );
        assert_eq!(r[0]["result"]["configOptions"][0]["currentValue"], "anthropic/claude-test");
        // The switch is saved with the session.
        let saved = leeway_core::session::Session::find_exact(&h.tmp.path().join("sessions"), &sid).unwrap();
        let cfg: Value = serde_json::from_str(&std::fs::read_to_string(saved.config_path()).unwrap()).unwrap();
        assert_eq!(cfg["model"], "claude-test");
        assert_eq!(cfg["provider"], "anthropic");
        assert_eq!(cfg["reasoning_effort"], "low");
        assert!(cfg.get("headers").is_none());
        assert!(cfg["request_extra"].is_null());
        let r =
            h.call("session/set_config_option", json!({"sessionId": sid, "configId": "effort", "value": "default"}));
        assert_eq!(r[0]["result"]["configOptions"][1]["currentValue"], "default");

        for (id, v) in [("model", "nope/x"), ("model", "no-slash"), ("colour", "red")] {
            let r = h.call("session/set_config_option", json!({"sessionId": sid, "configId": id, "value": v}));
            assert_eq!(r[0]["error"]["code"], -32602, "{id}={v}");
        }
    }

    #[test]
    fn resume_provider_flag_does_not_inherit_saved_provider_overrides() {
        let mut destination = script_config();
        destination.provider = "anthropic".into();
        destination.model = "claude-test".into();
        destination.headers.insert("X-New-Provider".into(), "fake-new".into());
        let mut h = Harness::with(vec![], false, destination, json!({"provider": "anthropic", "model": "claude-test"}));
        let root = h.tmp.path().join("sessions");
        let mut old = script_config();
        old.headers.insert("X-Old-Provider".into(), "fake-old".into());
        old.request_extra = Some(json!({"old": true}));
        let s = Session::create_with(&root, &h.work, &old, true).unwrap();
        let sid = s.load_meta().unwrap().session_id;
        let cwd = h.cwd();
        let r = h.call("session/resume", json!({"sessionId": sid, "cwd": cwd, "mcpServers": []}));
        assert!(r.last().unwrap()["result"]["configOptions"].is_array());
        let _ = h.next();
        let r = h.call("session/set_config_option", json!({"sessionId": sid, "configId": "effort", "value": "low"}));
        assert!(r.last().unwrap()["result"]["configOptions"].is_array());
        let saved: Config = serde_json::from_str(&std::fs::read_to_string(s.config_path()).unwrap()).unwrap();
        assert_eq!(saved.provider, "anthropic");
        assert_eq!(saved.headers.get("X-New-Provider").map(String::as_str), Some("fake-new"));
        assert!(!saved.headers.contains_key("X-Old-Provider"));
        assert!(saved.request_extra.is_none());
    }

    #[test]
    fn editor_treats_retired_internal_interactions_as_unavailable() {
        let mut h = Harness::new(vec![], false);
        let root = h.tmp.path().join("sessions");
        let hidden = Session::create_with(&root, &h.work, &script_config(), true).unwrap();
        let meta = hidden.load_meta().unwrap();
        let mut old = serde_json::to_value(&meta).unwrap();
        old["channel_interaction"] = json!(true);
        let raw = serde_json::to_vec(&old).unwrap();
        std::fs::write(hidden.meta_path(), &raw).unwrap();
        let transcript = br#"{"items":[{"type":"user","content":[{"type":"text","text":"Retired interaction"}]}]}"#;
        std::fs::write(hidden.transcript_path(), transcript).unwrap();
        let sid = meta.session_id;
        let cwd = h.cwd();
        let r = h.call("session/list", json!({"cwd": cwd}));
        assert_eq!(r.last().unwrap()["result"]["sessions"], json!([]));
        for method in ["session/resume", "session/load", "session/fork"] {
            let r = h.call(method, json!({"sessionId": sid, "cwd": cwd, "mcpServers": []}));
            assert_eq!(r.last().unwrap()["error"]["code"], INVALID_PARAMS, "{method}");
        }
        // ACP deletion is idempotent for an unavailable session, not a successful disk deletion.
        let missing = h.call("session/delete", json!({"sessionId": "nonexistent"}));
        let retired = h.call("session/delete", json!({"sessionId": sid}));
        assert_eq!(missing.last().unwrap()["result"], json!({}));
        assert_eq!(retired.last().unwrap()["result"], missing.last().unwrap()["result"]);
        assert_eq!(std::fs::read(hidden.meta_path()).unwrap(), raw);
        assert_eq!(std::fs::read(hidden.transcript_path()).unwrap(), transcript);
    }

    #[test]
    fn sessions_list_resume_fork_close_and_delete() {
        let mut h = Harness::new(vec![reply("one"), reply("two")], false);
        let sid = h.new_session();
        // An unused session is not listed, and closing it removes it.
        let (unused, _) = h.open();
        h.prompt(&sid, "first task");
        let cwd = h.cwd();
        let list = h.call("session/list", json!({"cwd": cwd}));
        let sessions = list[0]["result"]["sessions"].as_array().unwrap().clone();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["sessionId"], json!(sid));
        assert_eq!(sessions[0]["title"], "first task");
        assert!(sessions[0]["updatedAt"].as_str().unwrap().ends_with('Z'));
        let other = h.call("session/list", json!({"cwd": "/somewhere/else"}));
        assert_eq!(other[0]["result"]["sessions"], json!([]));
        h.call("session/close", json!({"sessionId": unused}));
        let root = h.tmp.path().join("sessions");
        assert!(Session::find_exact(&root, &unused).is_none());

        // Resume opens without replaying; a wrong cwd is refused.
        let bad = h.call("session/resume", json!({"sessionId": sid, "cwd": "/tmp", "mcpServers": []}));
        assert_eq!(bad[0]["error"]["code"], -32602);
        let r = h.call("session/resume", json!({"sessionId": sid, "cwd": cwd, "mcpServers": []}));
        assert_eq!(updates(&r), Vec::<String>::new());
        assert!(r[0]["result"]["configOptions"].is_array());
        assert_eq!(h.next()["params"]["update"]["sessionUpdate"], "available_commands_update");

        // A fork is a new session with the same history.
        let f = h.call("session/fork", json!({"sessionId": sid, "cwd": cwd, "mcpServers": []}));
        let fid = f[0]["result"]["sessionId"].as_str().unwrap().to_string();
        assert_ne!(fid, sid);
        assert_eq!(h.next()["params"]["update"]["sessionUpdate"], "available_commands_update");
        h.prompt(&fid, "second");
        let sent = h.provider.requests();
        let last = sent.last().unwrap();
        assert!(last.iter().any(|i| i.text().contains("first task")));
        assert!(last.iter().any(|i| i.text() == "one"));
        let list = h.call("session/list", json!({}));
        assert_eq!(list[0]["result"]["sessions"].as_array().unwrap().len(), 2);

        // Delete removes it for good.
        let d = h.call("session/delete", json!({"sessionId": fid}));
        assert_eq!(d[0]["result"], json!({}));
        assert!(Session::find_exact(&root, &fid).is_none());
        let p = h.call("session/prompt", json!({"sessionId": fid, "prompt": [{"type": "text", "text": "x"}]}));
        assert_eq!(p[0]["error"]["code"], -32602);
        assert!(Session::find_exact(&root, &sid).is_some());
    }

    #[test]
    fn additional_directories_are_checked_kept_and_told_to_the_model() {
        let mut h = Harness::new(vec![reply("ok")], false);
        h.init(json!({}));
        let cwd = h.cwd();
        let bad = h.call("session/new", json!({"cwd": cwd, "mcpServers": [], "additionalDirectories": ["rel/dir"]}));
        assert_eq!(bad[0]["error"]["code"], -32602);
        let extra = h.tmp.path().join("extra").display().to_string();
        let r = h.call("session/new", json!({"cwd": cwd, "mcpServers": [], "additionalDirectories": [extra]}));
        let sid = r[0]["result"]["sessionId"].as_str().unwrap().to_string();
        h.next();
        h.prompt(&sid, "go");
        let sent = h.provider.requests();
        assert!(sent[0].iter().any(|i| i.text().contains(&extra)));
        let list = h.call("session/list", json!({}));
        assert_eq!(list[0]["result"]["sessions"][0]["additionalDirectories"], json!([extra]));
    }

    #[test]
    fn steering_adds_to_a_running_turn() {
        let script = vec![call("c1", "bash", json!({"command": "sleep 1"})), reply("done")];
        let mut h = Harness::new(script, false);
        let sid = h.new_session();
        let r = h.call("_session/steering", json!({"sessionId": sid, "prompt": [{"type": "text", "text": "early"}]}));
        assert_eq!(r[0]["result"], json!({"outcome": "promptRequired", "reason": "noRunningTurn"}));
        let id = h.request("session/prompt", json!({"sessionId": sid, "prompt": [{"type": "text", "text": "wait"}]}));
        assert_eq!(h.next()["params"]["update"]["sessionUpdate"], "tool_call");
        let sid2 = sid.clone();
        let sid_req = h.request(
            "_session/steering",
            json!({"sessionId": sid2, "prompt": [{"type": "text", "text": "also say hello"}]}),
        );
        let msgs = h.until_answer(sid_req);
        assert_eq!(msgs.last().unwrap()["result"], json!({"outcome": "injected"}));
        let msgs = h.until_answer(id);
        assert_eq!(msgs.last().unwrap()["result"]["stopReason"], "end_turn");
        let sent = h.provider.requests();
        assert!(sent[1].iter().any(|i| i.text() == "also say hello"), "{:?}", sent[1]);
    }

    #[test]
    fn cancel_ends_the_prompt() {
        let script = vec![call("c1", "bash", json!({"command": "sleep 30"})), reply("never")];
        let mut h = Harness::new(script, false);
        let sid = h.new_session();
        let id = h.request("session/prompt", json!({"sessionId": sid, "prompt": [{"type": "text", "text": "wait"}]}));
        assert_eq!(h.next()["params"]["update"]["sessionUpdate"], "tool_call");
        h.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}));
        let msgs = h.until_answer(id);
        assert_eq!(msgs.last().unwrap()["result"]["stopReason"], "cancelled");
    }

    #[test]
    fn cancel_request_ends_the_prompt() {
        let script = vec![call("c1", "bash", json!({"command": "sleep 30"})), reply("never")];
        let mut h = Harness::new(script, false);
        let sid = h.new_session();
        let id = h.request("session/prompt", json!({"sessionId": sid, "prompt": [{"type": "text", "text": "wait"}]}));
        assert_eq!(h.next()["params"]["update"]["sessionUpdate"], "tool_call");
        h.send(json!({"jsonrpc": "2.0", "method": "$/cancel_request", "params": {"requestId": id}}));
        let msgs = h.until_answer(id);
        assert_eq!(msgs.last().unwrap()["result"]["stopReason"], "cancelled");
    }

    #[test]
    fn slash_commands_compact_undo_and_skills() {
        let mut h = Harness::new(vec![reply("a"), reply("b"), reply("summary of a")], false);
        h.init(json!({"session": {"compaction": {}}}));
        let cwd = h.cwd();
        let r = h.call("session/new", json!({"cwd": cwd, "mcpServers": []}));
        let sid = r[0]["result"]["sessionId"].as_str().unwrap().to_string();
        let cmds = h.next();
        let names: Vec<&str> = cmds["params"]["update"]["availableCommands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        assert!(names.starts_with(&["compact", "undo"]), "{names:?}");

        let msgs = h.prompt(&sid, "/compact");
        assert_eq!(updates(&msgs), ["compaction_update", "compaction_update", "agent_message_chunk"]);
        assert_eq!(msgs[1]["params"]["update"]["status"], "failed");
        h.prompt(&sid, "task a");
        h.prompt(&sid, "task b");
        let msgs = h.prompt(&sid, "/compact");
        assert_eq!(updates(&msgs), ["compaction_update", "compaction_update", "agent_message_chunk"]);
        assert_eq!(msgs[0]["params"]["update"]["status"], "in_progress");
        assert_eq!(msgs[1]["params"]["update"]["status"], "completed");
        assert_eq!(msgs[0]["params"]["update"]["compactionId"], msgs[1]["params"]["update"]["compactionId"]);

        let msgs = h.prompt(&sid, "/undo");
        assert!(find(&msgs, "agent_message_chunk")["content"]["text"].as_str().unwrap().starts_with("Took back"));
    }

    #[test]
    fn prompt_content_is_converted() {
        use base64::Engine;
        let tmp = tempfile::tempdir().unwrap();
        let (text, images) = prompt_parts(
            &json!([
                {"type": "text", "text": "hello"},
                {"type": "text", "text": "for the person", "annotations": {"audience": ["user"]}},
                {"type": "image", "mimeType": "image/png", "data": "AAAA"},
                {"type": "image", "uri": "file:///tmp/shot%20one.png"},
                {"type": "resource", "resource": {"uri": "file:///src/main.rs#L12", "text": "fn main() {}"}},
                {"type": "resource", "resource": {"uri": "file:///data/a.bin", "mimeType": "application/zip",
                                                   "blob": base64::engine::general_purpose::STANDARD.encode(b"zip!")}},
                {"type": "resource_link", "uri": "file:///repo/README.md", "name": "README.md"},
                {"type": "resource_link", "uri": "zed:///agent/file?path=/repo/x.rs", "name": ""}
            ]),
            tmp.path(),
        )
        .unwrap();
        assert!(text.starts_with("hello\n"));
        assert!(!text.contains("for the person"));
        assert!(text.contains("<resource uri=\"/src/main.rs:12\">\nfn main() {}\n</resource>"));
        assert!(text.contains("[README.md](/repo/README.md)"));
        assert!(text.contains("[x.rs](/repo/x.rs)"));
        let saved = std::fs::read_dir(tmp.path()).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read(&saved).unwrap(), b"zip!");
        assert!(text.contains(&saved.display().to_string()));
        assert_eq!(images.len(), 2);
        assert!(matches!(&images[1], Part::Image { path: Some(p), .. } if p == "/tmp/shot one.png"));
        assert!(prompt_parts(&json!([{"type": "image", "mimeType": "image/png"}]), tmp.path()).is_err());
    }

    #[test]
    fn unknown_methods_and_sessions_are_errors() {
        let mut h = Harness::new(vec![], false);
        h.send(json!({"jsonrpc": "2.0", "id": 9, "method": "session/teleport", "params": {}}));
        assert_eq!(h.next()["error"]["code"], -32601);
        h.send(
            json!({"jsonrpc": "2.0", "id": 10, "method": "session/prompt", "params": {"sessionId": "x", "prompt": []}}),
        );
        assert_eq!(h.next()["error"]["code"], -32602);
        h.send(json!({"jsonrpc": "2.0", "id": 11, "method": "session/new", "params": {"cwd": "relative"}}));
        assert!(h.next()["error"]["message"].as_str().unwrap().contains("absolute"));
        h.send(json!({"jsonrpc": "2.0", "id": 12, "method": "session/load", "params": {"sessionId": "../x", "cwd": "/", "mcpServers": []}}));
        assert_eq!(h.next()["error"]["code"], -32602);
    }

    #[test]
    fn rejected_credentials_are_auth_required() {
        let script = vec![Err(leeway_core::provider::ProviderError::Http {
            status: 401,
            body: "bad key".into(),
            retry_after: None,
        })];
        let mut h = Harness::new(script, false);
        let sid = h.new_session();
        let msgs = h.prompt(&sid, "hi");
        assert_eq!(msgs.last().unwrap()["error"]["code"], AUTH_REQUIRED, "{msgs:?}");
    }

    #[test]
    fn editor_servers_are_converted() {
        let s = editor_servers(Some(&json!([
            {"name": "a", "command": "srv", "args": ["-x"], "env": [{"name": "K", "value": "v"}]},
            {"type": "http", "name": "b", "url": "http://h/mcp", "headers": [{"name": "Authorization", "value": "t"}]}
        ])))
        .unwrap();
        assert_eq!(s["a"], json!({"command": "srv", "args": ["-x"], "env": {"K": "v"}}));
        assert_eq!(s["b"], json!({"url": "http://h/mcp", "headers": {"Authorization": "t"}}));
        let e = editor_servers(Some(&json!([{"type": "sse", "name": "c", "url": "http://h/sse"}]))).unwrap_err();
        assert_eq!(e.code, -32602);
    }

    #[test]
    fn uris_become_paths() {
        assert_eq!(uri_path("file:///a/b%20c.rs#L3").as_deref(), Some("/a/b c.rs"));
        assert_eq!(uri_path("zed:///agent/file?path=/x/y.rs").as_deref(), Some("/x/y.rs"));
        assert_eq!(uri_path("https://example.com/a"), None);
        assert_eq!(uri_line("file:///a#L42").as_deref(), Some("42"));
        assert_eq!(slash("/compact"), Some(("compact".into(), String::new())));
        assert_eq!(slash("  /review the diff "), Some(("review".into(), "the diff".into())));
        assert_eq!(slash("not / a command"), None);
    }
}
