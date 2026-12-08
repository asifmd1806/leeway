//! `leeway acp`: the Agent Client Protocol (version 1) over stdio, so an editor that speaks ACP can run Leeway as
//! its agent. JSON-RPC messages, one per line, on stdin and stdout; logs go to stderr.
//!
//! Supported: `initialize`, `authenticate` (nothing to do), `session/new`, `session/load` (replays the transcript),
//! `session/prompt` (text, images, embedded and linked resources), `session/cancel`, and MCP servers the editor
//! passes (stdio and HTTP). Tool calls are reported as they start and end; unless `--allow-all`, each one first asks
//! the editor for permission with `session/request_permission`.

use leeway_core::hooks::{Hook, ToolEvent};
use leeway_core::item::{Item, Part};
use leeway_core::provider::Provider;
use leeway_core::session::Session;
use leeway_core::{Agent, Config, Event, RunStatus};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

pub const PROTOCOL_VERSION: u64 = 1;

/// What every session starts from.
pub struct Setup {
    /// Settings from config.json and the command's flags. Each session's working directory comes from the editor.
    pub config: Config,
    pub plugins: Vec<String>,
    /// Where sessions are kept.
    pub root: PathBuf,
    /// Ask the editor before each tool call.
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

/// The tool call under way in a session, shared by its observer and its permission hook.
#[derive(Default)]
struct Current {
    tool_call_id: Option<String>,
    next: u64,
}

struct Live {
    agent: Arc<Mutex<Agent>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    /// MCP connections stay up while the session does.
    _mcp: Vec<Arc<leeway_mcp::Client>>,
}

/// Asks the editor before each tool call; "always" answers are kept per tool for the session.
struct AskHook {
    conn: Arc<Conn>,
    session: String,
    current: Arc<Mutex<Current>>,
    always: Mutex<HashSet<String>>,
    never: Mutex<HashSet<String>>,
    cancel: Arc<AtomicBool>,
}

impl Hook for AskHook {
    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        if self.always.lock().ok()?.contains(ev.tool) {
            return None;
        }
        if self.never.lock().ok()?.contains(ev.tool) {
            return Some(format!("The person declined {} calls for this session.", ev.tool));
        }
        let id = self.current.lock().ok()?.tool_call_id.clone()?;
        let options = json!([
            {"optionId": "allow_once", "name": "Allow", "kind": "allow_once"},
            {"optionId": "allow_always", "name": format!("Always allow {}", ev.tool), "kind": "allow_always"},
            {"optionId": "reject_once", "name": "Reject", "kind": "reject_once"},
            {"optionId": "reject_always", "name": format!("Never allow {}", ev.tool), "kind": "reject_always"}
        ]);
        let params = json!({"sessionId": self.session, "toolCall": {"toolCallId": id}, "options": options});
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
            "allow_once" => None,
            "allow_always" => {
                self.always.lock().ok()?.insert(ev.tool.to_string());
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

fn text_content(text: &str) -> Value {
    json!([{"type": "content", "content": {"type": "text", "text": text}}])
}

/// The editor's MCP servers in Leeway's `mcp_servers` form.
fn editor_servers(list: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for s in list.and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = s.get("name").and_then(Value::as_str) else { continue };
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
            Some("http") => json!({"url": s["url"], "headers": pairs("headers")}),
            other => {
                eprintln!("leeway acp: MCP server {name}: transport {other:?} is not supported");
                continue;
            }
        };
        out.insert(name.to_string(), entry);
    }
    out
}

/// The prompt's content blocks as text and images.
fn prompt_parts(blocks: &Value) -> (String, Vec<Part>) {
    let mut text = vec![];
    let mut images = vec![];
    for b in blocks.as_array().into_iter().flatten() {
        match b.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => text.push(b["text"].as_str().unwrap_or("").to_string()),
            "image" => images.push(Part::Image {
                path: None,
                data: b["data"].as_str().map(str::to_string),
                mime: b["mimeType"].as_str().map(str::to_string),
            }),
            "resource" => {
                let r = &b["resource"];
                let uri = r["uri"].as_str().unwrap_or("");
                match r["text"].as_str() {
                    Some(t) => text.push(format!("<resource uri=\"{uri}\">\n{t}\n</resource>")),
                    None => text.push(format!("[attached: {uri}]")),
                }
            }
            "resource_link" => text.push(format!("[{}]({})", b["name"].as_str().unwrap_or("file"), b["uri"].as_str().unwrap_or(""))),
            _ => {}
        }
    }
    (text.join("\n"), images)
}

fn stop_reason(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Interrupted => "cancelled",
        RunStatus::StoppedMaxTurns => "max_turn_requests",
        RunStatus::ContextFull => "max_tokens",
        _ => "end_turn",
    }
}

/// Send the transcript to the editor, for `session/load`.
fn replay(conn: &Conn, session: &str, items: &[Item]) {
    let mut calls: HashMap<String, (String, Value)> = HashMap::new();
    for it in items {
        match it {
            Item::User { content } => {
                for p in content {
                    if let Part::Text { text } = p {
                        // The first message carries the harness's context block; show only the person's words.
                        let shown = text.rsplit_once("</context>\n\n").map(|(_, t)| t).unwrap_or(text);
                        conn.update(session, json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": shown}}));
                    }
                }
            }
            Item::Assistant { text } => {
                conn.update(session, json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}))
            }
            Item::ToolCall { call_id, name, arguments } => {
                let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
                calls.insert(call_id.clone(), (name.clone(), args));
            }
            Item::ToolResult { call_id, output } => {
                let (name, args) = calls.remove(call_id).unwrap_or_else(|| ("tool".into(), Value::Null));
                conn.update(
                    session,
                    json!({"sessionUpdate": "tool_call", "toolCallId": call_id, "title": tool_title(&name, &args),
                           "kind": tool_kind(&name), "status": "completed", "rawInput": args, "content": text_content(output)}),
                );
            }
            _ => {}
        }
    }
}

struct Server {
    conn: Arc<Conn>,
    setup: Setup,
    sessions: Mutex<HashMap<String, Arc<Live>>>,
}

impl Server {
    /// Build an agent for `session` (new or loaded), wired to report to the editor.
    fn open(&self, session: Session, mut config: Config, servers: Map<String, Value>) -> anyhow::Result<(String, Arc<Live>)> {
        let id = session.load_meta()?.session_id;
        let workdir = config.workdir.clone().unwrap_or_else(|| session.load_meta().map(|m| m.cwd).unwrap_or_default());
        config.workdir = Some(workdir.clone());
        let mut reg = crate::registry(&config, &workdir, &self.setup.plugins)?;
        let mut all = crate::mcp_servers(&config, &workdir, &self.setup.plugins);
        for (k, v) in servers {
            all.insert(k, v);
        }
        let mcp = crate::add_mcp(&mut reg, &all, &workdir, &config.mcp_mode, false);
        let current = Arc::new(Mutex::new(Current::default()));
        let mut agent = match &self.setup.provider {
            Some(make) => Agent::with_provider(config, session, reg, make())?,
            None => Agent::new(config, session, reg)?,
        };
        let cancel = agent.cancel_handle();
        if self.setup.ask {
            agent.registry.add_hook(Arc::new(AskHook {
                conn: self.conn.clone(),
                session: id.clone(),
                current: current.clone(),
                always: Mutex::new(HashSet::new()),
                never: Mutex::new(HashSet::new()),
                cancel: cancel.clone(),
            }));
        }
        let (conn, sid) = (self.conn.clone(), id.clone());
        let mut streamed = false;
        agent.set_observer(move |ev| match ev {
            Event::ModelCall { .. } => streamed = false,
            Event::Delta { text, reasoning } => {
                streamed = true;
                let kind = if *reasoning { "agent_thought_chunk" } else { "agent_message_chunk" };
                conn.update(&sid, json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}));
            }
            Event::Assistant { text } if !streamed => {
                conn.update(&sid, json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}))
            }
            Event::ToolStart { name, args, .. } => {
                let mut c = current.lock().expect("lock");
                c.next += 1;
                let id = format!("call_{}", c.next);
                c.tool_call_id = Some(id.clone());
                conn.update(
                    &sid,
                    json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": tool_title(name, args),
                           "kind": tool_kind(name), "status": "pending", "rawInput": args}),
                );
            }
            Event::ToolEnd { ok, output, .. } => {
                let id = current.lock().expect("lock").tool_call_id.take();
                if let Some(id) = id {
                    let status = if *ok { "completed" } else { "failed" };
                    conn.update(
                        &sid,
                        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status, "content": text_content(output)}),
                    );
                }
            }
            _ => {}
        });
        let live = Arc::new(Live { agent: Arc::new(Mutex::new(agent)), cancel, busy: Arc::new(AtomicBool::new(false)), _mcp: mcp });
        self.sessions.lock().expect("lock").insert(id.clone(), live.clone());
        Ok((id, live))
    }

    fn config_for(&self, cwd: &str) -> anyhow::Result<Config> {
        let p = PathBuf::from(cwd);
        if !p.is_absolute() || !p.is_dir() {
            anyhow::bail!("cwd must be an absolute path to a directory, got {cwd:?}");
        }
        let mut c = self.setup.config.clone();
        c.workdir = Some(p);
        Ok(c)
    }

    fn handle(self: &Arc<Self>, id: Value, method: &str, params: Value) {
        let conn = &self.conn;
        match method {
            "initialize" => conn.respond(
                &id,
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "agentCapabilities": {
                        "loadSession": true,
                        "promptCapabilities": {"image": true, "audio": false, "embeddedContext": true},
                        "mcpCapabilities": {"http": true, "sse": false}
                    },
                    "authMethods": [],
                    "agentInfo": {"name": "leeway", "title": "Leeway", "version": leeway_core::VERSION}
                }),
            ),
            "authenticate" => conn.respond(&id, json!({})),
            "session/new" => {
                let r = self.config_for(params["cwd"].as_str().unwrap_or("")).and_then(|cfg| {
                    let cwd = cfg.workdir.clone().unwrap_or_default();
                    let s = Session::create_with(&self.setup.root, &cwd, &cfg, true)?;
                    self.open(s, cfg, editor_servers(params.get("mcpServers")))
                });
                match r {
                    Ok((sid, _)) => conn.respond(&id, json!({"sessionId": sid})),
                    Err(e) => conn.fail(&id, -32603, &format!("{e:#}")),
                }
            }
            "session/load" => {
                let sid = params["sessionId"].as_str().unwrap_or("");
                let r = Session::find(&self.setup.root, sid).and_then(|s| {
                    let cfg = match params["cwd"].as_str() {
                        Some(c) => self.config_for(c)?,
                        None => self.setup.config.clone(),
                    };
                    self.open(s, cfg, editor_servers(params.get("mcpServers")))
                });
                match r {
                    Ok((sid, live)) => {
                        let items = live.agent.lock().expect("lock").items.clone();
                        replay(conn, &sid, &items);
                        conn.respond(&id, Value::Null);
                    }
                    Err(e) => conn.fail(&id, -32603, &format!("{e:#}")),
                }
            }
            "session/prompt" => {
                let sid = params["sessionId"].as_str().unwrap_or("").to_string();
                let Some(live) = self.sessions.lock().expect("lock").get(&sid).cloned() else {
                    return conn.fail(&id, -32602, &format!("no session {sid:?}; create or load it first"));
                };
                if live.busy.swap(true, Ordering::SeqCst) {
                    return conn.fail(&id, -32603, "this session is already working on a prompt");
                }
                let (text, images) = prompt_parts(&params["prompt"]);
                let conn = self.conn.clone();
                std::thread::spawn(move || {
                    let r = live.agent.lock().expect("lock").submit(&text, images);
                    live.busy.store(false, Ordering::SeqCst);
                    match r {
                        Ok((RunStatus::Error, summary)) => conn.fail(&id, -32603, &summary),
                        Ok((status, summary)) => {
                            if matches!(status, RunStatus::StoppedMaxCost | RunStatus::StoppedMaxTurns | RunStatus::ContextFull) {
                                conn.update(&sid, json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": format!("\n\n{summary}")}}));
                            }
                            conn.respond(&id, json!({"stopReason": stop_reason(status)}))
                        }
                        Err(e) => conn.fail(&id, -32603, &format!("{e:#}")),
                    }
                });
            }
            _ => conn.fail(&id, -32601, &format!("{method} is not supported")),
        }
    }

    fn notification(&self, method: &str, params: &Value) {
        if method == "session/cancel" {
            if let Some(live) = params["sessionId"].as_str().and_then(|s| self.sessions.lock().ok()?.get(s).cloned()) {
                live.cancel.store(true, Ordering::SeqCst);
                // A permission question still open is answered as cancelled by the editor itself.
            }
        }
    }
}

/// Serve one editor connection until `input` ends.
pub fn serve(input: impl BufRead, output: Box<dyn Write + Send>, setup: Setup) {
    let conn = Arc::new(Conn { out: Arc::new(Mutex::new(output)), pending: Mutex::new(HashMap::new()), next: AtomicU64::new(1) });
    let server = Arc::new(Server { conn: conn.clone(), setup, sessions: Mutex::new(HashMap::new()) });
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
                // Requests that start or load a session can take a while (MCP servers start); keep reading meanwhile.
                let s = server.clone();
                if method == "session/new" || method == "session/load" {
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

#[cfg(all(test, unix))]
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
        _tmp: tempfile::TempDir,
        work: PathBuf,
    }

    impl Harness {
        fn new(script: Vec<Result<leeway_core::Response, leeway_core::provider::ProviderError>>, ask: bool) -> Harness {
            let tmp = tempfile::tempdir().unwrap();
            let work = tmp.path().join("work");
            std::fs::create_dir_all(&work).unwrap();
            let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
            let out = Arc::new(Mutex::new(Vec::new()));
            let cv = Arc::new(std::sync::Condvar::new());
            let pipe = Pipe(out.clone(), cv.clone());
            let p = ScriptedProvider::new(script);
            let config = Config { load_project_files: false, stream: false, undo_files: false, ..Default::default() };
            let setup = Setup {
                config,
                plugins: vec![],
                root: tmp.path().join("sessions"),
                ask,
                provider: Some(Arc::new(move || Box::new(p.clone()) as Box<dyn Provider>)),
            };
            std::thread::spawn(move || serve(BufReader::new(b), Box::new(pipe), setup));
            Harness { to_agent: a, from_agent: out, cv, read: 0, _tmp: tmp, work }
        }
        fn send(&mut self, v: Value) {
            writeln!(self.to_agent, "{v}").unwrap();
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
        fn new_session(&mut self) -> String {
            self.send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {}}}));
            let init = self.next();
            assert_eq!(init["result"]["protocolVersion"], 1);
            assert_eq!(init["result"]["agentCapabilities"]["loadSession"], true);
            let cwd = self.work.display().to_string();
            self.send(json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": cwd, "mcpServers": []}}));
            self.next()["result"]["sessionId"].as_str().unwrap().to_string()
        }
    }

    fn updates(msgs: &[Value]) -> Vec<String> {
        msgs.iter().filter_map(|m| m["params"]["update"]["sessionUpdate"].as_str().map(str::to_string)).collect()
    }

    #[test]
    fn prompt_runs_tools_and_reports_them() {
        let script = vec![call("c1", "bash", json!({"command": "echo hi > f.txt && cat f.txt"})), reply("Wrote f.txt.")];
        let mut h = Harness::new(script, false);
        let sid = h.new_session();
        h.send(json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt",
                      "params": {"sessionId": sid, "prompt": [{"type": "text", "text": "make f"}]}}));
        let msgs = h.until_answer(3);
        assert_eq!(updates(&msgs), ["tool_call", "tool_call_update", "agent_message_chunk"]);
        assert_eq!(msgs[0]["params"]["update"]["kind"], "execute");
        assert_eq!(msgs[1]["params"]["update"]["status"], "completed");
        assert!(msgs[1]["params"]["update"]["content"][0]["content"]["text"].as_str().unwrap().contains("hi"));
        assert_eq!(msgs[2]["params"]["update"]["content"]["text"], "Wrote f.txt.");
        assert_eq!(msgs[3]["result"]["stopReason"], "end_turn");
        assert!(h.work.join("f.txt").is_file());

        // Loading the session replays it.
        h.send(json!({"jsonrpc": "2.0", "id": 4, "method": "session/load", "params": {"sessionId": sid, "cwd": h.work.display().to_string(), "mcpServers": []}}));
        let msgs = h.until_answer(4);
        assert_eq!(updates(&msgs), ["user_message_chunk", "tool_call", "agent_message_chunk"]);
        assert_eq!(msgs[0]["params"]["update"]["content"]["text"], "make f");
    }

    #[test]
    fn permission_is_asked_and_a_rejection_is_respected() {
        let script = vec![call("c1", "bash", json!({"command": "touch nope"})), reply("OK, I won't.")];
        let mut h = Harness::new(script, true);
        let sid = h.new_session();
        h.send(json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt",
                      "params": {"sessionId": sid, "prompt": [{"type": "text", "text": "touch"}]}}));
        assert_eq!(h.next()["params"]["update"]["sessionUpdate"], "tool_call");
        let ask = h.next();
        assert_eq!(ask["method"], "session/request_permission");
        assert_eq!(ask["params"]["toolCall"]["toolCallId"], "call_1");
        h.send(json!({"jsonrpc": "2.0", "id": ask["id"], "result": {"outcome": {"outcome": "selected", "optionId": "reject_once"}}}));
        let msgs = h.until_answer(3);
        assert_eq!(updates(&msgs), ["tool_call_update", "agent_message_chunk"]);
        assert_eq!(msgs[0]["params"]["update"]["status"], "failed");
        assert!(!h.work.join("nope").exists());
    }

    #[test]
    fn cancel_ends_the_prompt() {
        let script = vec![call("c1", "bash", json!({"command": "sleep 30"})), reply("never")];
        let mut h = Harness::new(script, false);
        let sid = h.new_session();
        h.send(json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt",
                      "params": {"sessionId": sid, "prompt": [{"type": "text", "text": "wait"}]}}));
        assert_eq!(h.next()["params"]["update"]["sessionUpdate"], "tool_call");
        h.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}));
        let msgs = h.until_answer(3);
        assert_eq!(msgs.last().unwrap()["result"]["stopReason"], "cancelled");
    }

    #[test]
    fn unknown_methods_and_sessions_are_errors() {
        let mut h = Harness::new(vec![], false);
        h.send(json!({"jsonrpc": "2.0", "id": 9, "method": "session/set_mode", "params": {}}));
        assert_eq!(h.next()["error"]["code"], -32601);
        h.send(json!({"jsonrpc": "2.0", "id": 10, "method": "session/prompt", "params": {"sessionId": "x", "prompt": []}}));
        assert_eq!(h.next()["error"]["code"], -32602);
        h.send(json!({"jsonrpc": "2.0", "id": 11, "method": "session/new", "params": {"cwd": "relative"}}));
        assert!(h.next()["error"]["message"].as_str().unwrap().contains("absolute"));
    }

    #[test]
    fn editor_servers_are_converted() {
        let s = editor_servers(Some(&json!([
            {"name": "a", "command": "srv", "args": ["-x"], "env": [{"name": "K", "value": "v"}]},
            {"type": "http", "name": "b", "url": "http://h/mcp", "headers": [{"name": "Authorization", "value": "t"}]},
            {"type": "sse", "name": "c", "url": "http://h/sse"}
        ])));
        assert_eq!(s["a"], json!({"command": "srv", "args": ["-x"], "env": {"K": "v"}}));
        assert_eq!(s["b"], json!({"url": "http://h/mcp", "headers": {"Authorization": "t"}}));
        assert!(!s.contains_key("c"));
    }
}
