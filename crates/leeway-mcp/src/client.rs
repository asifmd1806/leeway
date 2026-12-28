//! A JSON-RPC connection to one MCP server, over stdio or Streamable HTTP.

use crate::auth::{OAuth, OAuthSettings};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How to reach one server, from the `mcp_servers` setting.
#[derive(Clone, Debug)]
pub struct ServerSpec {
    pub name: String,
    pub transport: Transport,
    pub startup_timeout_s: u64,
    pub tool_timeout_s: u64,
    /// Only these tools are offered (None: all).
    pub tools: Option<Vec<String>>,
    /// How this server's tools reach the model; None = the `mcp_mode` setting.
    pub mode: Option<crate::Mode>,
}

#[derive(Clone, Debug)]
pub enum Transport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
        cwd: Option<PathBuf>,
    },
    Http {
        url: String,
        headers: Vec<(String, String)>,
        /// OAuth sign-in (the MCP authorization flow); None when the server's headers carry credentials or
        /// `"auth": "none"` is set.
        oauth: Option<OAuthSettings>,
    },
}

/// Replace `${NAME}` with the key saved in Leeway under NAME, else the environment variable NAME, so secrets can stay
/// out of config.json. `$${` is a literal `${`.
pub fn expand_vars(s: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        if i > 0 && rest.as_bytes()[i - 1] == b'$' {
            out.push_str(&rest[..i - 1]);
            out.push_str("${");
            rest = &rest[i + 2..];
            continue;
        }
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let end = after.find('}').ok_or_else(|| format!("unclosed ${{ in {s:?}"))?;
        let name = &after[..end];
        let v = leeway_providers::http::api_key(name)
            .ok_or_else(|| format!("{name} is neither saved in Leeway nor set in the environment"))?;
        out.push_str(&v);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn expanded(list: Vec<(String, String)>) -> Result<Vec<(String, String)>, String> {
    list.into_iter().map(|(k, v)| expand_vars(&v).map(|v| (k, v))).collect()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

fn pairs(v: Option<&Value>) -> Vec<(String, String)> {
    v.and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())))
        .collect()
}

impl ServerSpec {
    /// Read one entry. `Ok(None)`: the server is turned off with `"enabled": false`.
    pub fn parse(name: &str, v: &Value) -> anyhow::Result<Option<ServerSpec>> {
        if !v.is_object() {
            anyhow::bail!("must be an object with \"command\" or \"url\"");
        }
        if v.get("enabled").and_then(Value::as_bool) == Some(false) {
            return Ok(None);
        }
        let transport = if let Some(url) = v.get("url").and_then(Value::as_str) {
            if !url.starts_with("https://") && !url.starts_with("http://") {
                anyhow::bail!("\"url\" must be an http(s) address");
            }
            let mut headers = expanded(pairs(v.get("headers"))).map_err(anyhow::Error::msg)?;
            if let Some(var) = v.get("bearer_token_env_var").and_then(Value::as_str) {
                let token = leeway_providers::http::api_key(var).ok_or_else(|| {
                    anyhow::anyhow!(
                        "{var} (bearer_token_env_var) is neither saved in Leeway nor set in the environment"
                    )
                })?;
                headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
                headers.push(("Authorization".into(), format!("Bearer {}", token.trim())));
            }
            let has_auth_header = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("authorization"));
            let o = v.get("oauth").cloned().unwrap_or(Value::Null);
            let text = |k: &str| -> anyhow::Result<Option<String>> {
                match o.get(k).and_then(Value::as_str) {
                    Some(s) => Ok(Some(expand_vars(s).map_err(anyhow::Error::msg)?)),
                    None => Ok(None),
                }
            };
            let settings = OAuthSettings {
                client_id: text("client_id")?,
                client_secret: text("client_secret")?,
                scope: text("scope")?,
                redirect_port: o.get("redirect_port").and_then(Value::as_u64).map(|p| p as u16),
            };
            let oauth = match v.get("auth").and_then(Value::as_str) {
                Some("none") => None,
                Some("oauth") => Some(settings),
                Some(other) => {
                    anyhow::bail!("\"auth\" must be \"oauth\" or \"none\", not {other:?}")
                }
                None if has_auth_header => None,
                None => Some(settings),
            };
            Transport::Http { url: url.to_string(), headers, oauth }
        } else if let Some(cmd) = v.get("command").and_then(Value::as_str) {
            Transport::Stdio {
                command: cmd.to_string(),
                args: strings(v.get("args")),
                env: expanded(pairs(v.get("env"))).map_err(anyhow::Error::msg)?,
                cwd: v.get("cwd").and_then(Value::as_str).map(PathBuf::from),
            }
        } else {
            anyhow::bail!(
                "needs \"command\" (a program that speaks MCP on stdio) or \"url\" (a Streamable HTTP endpoint)"
            );
        };
        let n = |k: &str, d: u64| v.get(k).and_then(Value::as_u64).unwrap_or(d);
        let mode = match v.get("mode").and_then(Value::as_str) {
            None => None,
            Some(m) => Some(
                crate::Mode::parse(m)
                    .ok_or_else(|| anyhow::anyhow!("\"mode\" must be \"tools\", \"code\" or \"both\", not {m:?}"))?,
            ),
        };
        Ok(Some(ServerSpec {
            mode,
            name: name.to_string(),
            transport,
            startup_timeout_s: n("startup_timeout_s", 30),
            tool_timeout_s: n("tool_timeout_s", 600),
            tools: v.get("tools").map(|t| strings(Some(t))),
        }))
    }
}

type Answer = Result<Value, String>;
type Pending = Arc<Mutex<HashMap<u64, Sender<Answer>>>>;

#[derive(Clone)]
struct HttpTarget {
    url: String,
    headers: Vec<(String, String)>,
    session: Option<String>,
    protocol: Option<String>,
    oauth: Option<Arc<OAuth>>,
}

enum Conn {
    Stdio { child: Mutex<Child>, stdin: Arc<Mutex<ChildStdin>>, pending: Pending, stderr: Arc<Mutex<String>> },
    Http { target: Mutex<HttpTarget> },
}

/// A started, initialized MCP server.
pub struct Client {
    pub name: String,
    conn: Conn,
    next_id: AtomicU64,
    closed: Arc<AtomicBool>,
    /// Set when a stdio server says its tool list changed.
    tools_changed: Arc<AtomicBool>,
    /// What the server said about itself in `initialize` (`serverInfo`, `instructions`...).
    pub server_info: Value,
}

/// Why a request got no result.
#[derive(Debug)]
pub enum CallError {
    Timeout,
    Cancelled,
    Failed(String),
    /// The request was not dispatched (closed connection or cancellation before sending).
    NotSent(String),
    /// A tool call may have executed but no trustworthy result was received. Never replay it automatically.
    OutcomeUnknown(String),
    /// The connection is gone: the server's process ended, or its address can't be reached or forgot the session.
    /// A [`crate::Link`] reconnects on this; nothing else does.
    Lost(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Timeout => write!(f, "the server did not answer in time"),
            CallError::Cancelled => write!(f, "interrupted"),
            CallError::Failed(s) | CallError::Lost(s) => write!(f, "{s}"),
            CallError::NotSent(s) => write!(f, "request not sent: {s}"),
            CallError::OutcomeUnknown(s) => {
                write!(f, "tool outcome unknown: {s}; it may already have executed; check its effects before retrying")
            }
        }
    }
}

impl std::error::Error for CallError {}

fn rpc_error(e: &Value) -> String {
    let msg = e.get("message").and_then(Value::as_str).unwrap_or("error");
    match e.get("code") {
        Some(c) => format!("{msg} (code {c})"),
        None => msg.to_string(),
    }
}

fn answer_of(m: &Value) -> Answer {
    match m.get("error") {
        Some(e) => Err(rpc_error(e)),
        None => Ok(m.get("result").cloned().unwrap_or(Value::Null)),
    }
}

fn write_line(stdin: &Mutex<ChildStdin>, msg: &Value) -> std::io::Result<()> {
    let mut w = stdin.lock().map_err(|_| std::io::Error::other("stdin lock poisoned"))?;
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    w.write_all(&line)?;
    w.flush()
}

/// Read the server's stdout: route answers to their waiters, answer `ping`, refuse other server requests.
fn read_stdout(
    stdout: std::process::ChildStdout,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    closed: Arc<AtomicBool>,
    tools_changed: Arc<AtomicBool>,
) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let msgs = match v {
            Value::Array(list) => list,
            v => vec![v],
        };
        for m in msgs {
            let id = m.get("id").cloned();
            match (id, m.get("method").and_then(Value::as_str)) {
                (Some(id), None) => {
                    let Some(id) = id.as_u64() else { continue };
                    if let Some(tx) = pending.lock().ok().and_then(|mut p| p.remove(&id)) {
                        let _ = tx.send(answer_of(&m));
                    }
                }
                (Some(id), Some(method)) => {
                    let reply = if method == "ping" {
                        json!({"jsonrpc": "2.0", "id": id, "result": {}})
                    } else {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("{method} is not supported by this client")}})
                    };
                    let _ = write_line(&stdin, &reply);
                }
                (None, Some("notifications/tools/list_changed")) => tools_changed.store(true, Ordering::SeqCst),
                _ => {} // other notifications (progress, logs) are not used
            }
        }
    }
    closed.store(true, Ordering::SeqCst);
    if let Ok(mut p) = pending.lock() {
        p.clear(); // dropping the senders wakes every waiter
    }
}

/// POST one JSON-RPC message over Streamable HTTP. Returns the answer to request `id` (Null for a notification) and
/// the session id the server gave, if any. With OAuth, the access token is sent, renewed once if the server refuses
/// it, and a server that asks for sign-in gets a message saying how.
fn http_post(t: &HttpTarget, msg: &Value, id: Option<u64>, timeout: Duration) -> (Answer, Option<String>) {
    let (a, session, _) = http_post_lost(t, msg, id, timeout, None);
    (a, session)
}

/// [`http_post`], also saying whether the connection itself failed (no answer from the address, a forgotten session,
/// a stream cut off), as opposed to the server answering with an error.
fn http_post_lost(
    t: &HttpTarget,
    msg: &Value,
    id: Option<u64>,
    timeout: Duration,
    stopped: Option<&AtomicBool>,
) -> (Answer, Option<String>, bool) {
    let deadline = Instant::now() + timeout;
    let mut token = match &t.oauth {
        Some(o) => match o.token() {
            Ok(tok) => tok,
            Err(e) => return (Err(e), None, false),
        },
        None => None,
    };
    let mut renewed = false;
    let resp = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || stopped.is_some_and(|c| c.load(Ordering::SeqCst)) {
            return (Err("the request deadline expired or it was interrupted".into()), None, false);
        }
        match send(t, msg, token.as_deref(), left) {
            Ok(r) => break r,
            Err(ureq::Error::Status(401, r)) => {
                let challenge = r.header("www-authenticate").and_then(crate::auth::parse_challenge);
                match (&t.oauth, &token) {
                    (Some(o), Some(rejected)) if !renewed => match o.renew(rejected) {
                        Ok(n) => {
                            token = Some(n);
                            renewed = true;
                            continue;
                        }
                        Err(e) => return (Err(e), None, false),
                    },
                    (Some(o), _) => {
                        return (
                            Err(format!("{} asks for sign-in: {}", o.name, crate::auth::sign_in_hint(&o.name))),
                            None,
                            false,
                        )
                    }
                    (None, _) => {
                        let why = challenge.and_then(|c| c.error_description.or(c.error)).unwrap_or_default();
                        let how = if t.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("authorization")) {
                            "the server refused the credentials in \"headers\""
                        } else {
                            "the server asks for sign-in, and \"auth\": \"none\" is set"
                        };
                        return (
                            Err(format!(
                                "HTTP 401: {how}{}",
                                if why.is_empty() { String::new() } else { format!(" ({why})") }
                            )),
                            None,
                            false,
                        );
                    }
                }
            }
            Err(ureq::Error::Status(403, r)) => {
                let challenge = r.header("www-authenticate").and_then(crate::auth::parse_challenge);
                if let Some(c) = challenge.filter(|c| c.error.as_deref() == Some("insufficient_scope")) {
                    let scope = c.scope.unwrap_or_default();
                    if let Some(o) = &t.oauth {
                        if !scope.is_empty() {
                            o.want_scope(&scope);
                        }
                        return (
                            Err(format!(
                                "{} needs more access{}: {}",
                                o.name,
                                if scope.is_empty() { String::new() } else { format!(" (scope {scope})") },
                                crate::auth::sign_in_hint(&o.name)
                            )),
                            None,
                            false,
                        );
                    }
                    return (Err(format!("HTTP 403: the credentials lack the scope {scope}")), None, false);
                }
                let body: String = r.into_string().unwrap_or_default().chars().take(800).collect();
                return (Err(format!("HTTP 403: {body}")), None, false);
            }
            Err(ureq::Error::Status(code, r)) => {
                let body: String = r.into_string().unwrap_or_default().chars().take(800).collect();
                // A 404 for a request in a session means the server forgot the session (it restarted).
                let lost = (code == 404 && t.session.is_some()) || code >= 500;
                return (Err(format!("HTTP {code}: {body}")), None, lost);
            }
            Err(e) => return (Err(e.to_string()), None, true),
        }
    };
    let session = resp.header("mcp-session-id").map(str::to_string);
    let Some(id) = id else {
        return (Ok(Value::Null), session, false);
    };
    let pick = |v: &Value| -> Option<Answer> {
        let list = match v {
            Value::Array(l) => l.clone(),
            v => vec![v.clone()],
        };
        list.iter()
            .find(|m| m.get("id").and_then(Value::as_u64) == Some(id) && m.get("method").is_none())
            .map(answer_of)
    };
    let ctype = resp.header("content-type").unwrap_or("").to_ascii_lowercase();
    if ctype.starts_with("text/event-stream") {
        let mut parser = leeway_providers::sse::Parser::default();
        let mut reader = BufReader::new(resp.into_reader());
        loop {
            let mut buf = Vec::new();
            let n = match reader.read_until(b'\n', &mut buf) {
                Ok(n) => n,
                Err(e) => return (Err(e.to_string()), session, true),
            };
            let ev = if n == 0 { parser.flush() } else { parser.line(&buf) };
            if let Some(r) = ev.and_then(|ev| serde_json::from_str::<Value>(&ev.data).ok()).and_then(|v| pick(&v)) {
                return (r, session, false);
            }
            if n == 0 {
                return (Err("the server closed the stream without an answer".into()), session, true);
            }
        }
    }
    match resp.into_json::<Value>() {
        Ok(v) => match pick(&v) {
            Some(r) => (r, session, false),
            None => (Err("the answer did not match the request".into()), session, true),
        },
        Err(e) => (Err(format!("unreadable answer: {e}")), session, true),
    }
}

#[allow(clippy::result_large_err)] // ureq::Error as it comes, matched on by status.
fn send(t: &HttpTarget, msg: &Value, token: Option<&str>, timeout: Duration) -> Result<ureq::Response, ureq::Error> {
    let agent = leeway_providers::http::agent_for(&t.url, None, Some(timeout.as_secs().saturating_add(1)));
    let mut req =
        agent.post(&t.url).set("Content-Type", "application/json").set("Accept", "application/json, text/event-stream");
    for (k, v) in &t.headers {
        req = req.set(k, v);
    }
    if let Some(tok) = token {
        req = req.set("Authorization", &format!("Bearer {tok}"));
    }
    if let Some(s) = &t.session {
        req = req.set("Mcp-Session-Id", s);
    }
    if let Some(p) = &t.protocol {
        req = req.set("MCP-Protocol-Version", p);
    }
    req.send_json(msg.clone())
}

impl Client {
    /// Start (or reach) the server and complete the MCP handshake.
    pub fn start(spec: &ServerSpec, cwd: &Path) -> anyhow::Result<Client> {
        let closed = Arc::new(AtomicBool::new(false));
        let tools_changed = Arc::new(AtomicBool::new(false));
        let conn = match &spec.transport {
            Transport::Stdio { command, args, env, cwd: own } => {
                let dir = match own {
                    Some(d) if d.is_absolute() => d.clone(),
                    Some(d) => cwd.join(d),
                    None => cwd.to_path_buf(),
                };
                let mut cmd = Command::new(command);
                cmd.args(args).envs(env.iter().map(|(k, v)| (k, v))).current_dir(&dir);
                cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    cmd.process_group(0); // a Ctrl-C in the terminal reaches leeway, not the server
                }
                let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("could not start {command}: {e}"))?;
                let stdin = Arc::new(Mutex::new(child.stdin.take().expect("piped stdin")));
                let stdout = child.stdout.take().expect("piped stdout");
                let stderr_pipe = child.stderr.take().expect("piped stderr");
                let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
                let stderr = Arc::new(Mutex::new(String::new()));
                {
                    let stderr = stderr.clone();
                    let server = spec.name.clone();
                    std::thread::spawn(move || {
                        let mut cap = LogCap::default();
                        for line in BufReader::new(stderr_pipe).lines().map_while(Result::ok) {
                            if let Some(line) = cap.admit(&line) {
                                tracing::info!(target: "mcp", server = %server, stream = "stderr", "{line}");
                            }
                            if let Ok(mut s) = stderr.lock() {
                                if s.len() < 8000 {
                                    s.push_str(&line);
                                    s.push('\n');
                                }
                            }
                        }
                    });
                }
                {
                    let (stdin, pending, closed, changed) =
                        (stdin.clone(), pending.clone(), closed.clone(), tools_changed.clone());
                    std::thread::spawn(move || read_stdout(stdout, stdin, pending, closed, changed));
                }
                Conn::Stdio { child: Mutex::new(child), stdin, pending, stderr }
            }
            Transport::Http { url, headers, oauth } => Conn::Http {
                target: Mutex::new(HttpTarget {
                    url: url.clone(),
                    headers: headers.clone(),
                    session: None,
                    protocol: None,
                    oauth: oauth.clone().map(|o| Arc::new(OAuth::new(&spec.name, url, o, crate::auth_path()))),
                }),
            },
        };
        let mut c = Client {
            name: spec.name.clone(),
            conn,
            next_id: AtomicU64::new(1),
            closed,
            tools_changed,
            server_info: Value::Null,
        };
        let params = json!({
            "protocolVersion": crate::PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "leeway", "version": leeway_core::VERSION},
        });
        let init = c
            .request("initialize", params, Duration::from_secs(spec.startup_timeout_s), None)
            .map_err(|e| anyhow::anyhow!("initialize failed: {e}{}", c.stderr_tail()))?;
        if let Conn::Http { target } = &c.conn {
            let v = init.get("protocolVersion").and_then(Value::as_str).unwrap_or(crate::PROTOCOL_VERSION);
            target.lock().expect("lock").protocol = Some(v.to_string());
        }
        c.server_info = init;
        c.notify_with_timeout(
            "notifications/initialized",
            json!({}),
            Duration::from_secs(spec.startup_timeout_s.max(1)),
        )?;
        Ok(c)
    }

    fn stderr_tail(&self) -> String {
        let Conn::Stdio { stderr, .. } = &self.conn else {
            return String::new();
        };
        let s = stderr.lock().map(|s| s.clone()).unwrap_or_default();
        if s.trim().is_empty() {
            String::new()
        } else {
            format!("\nserver stderr:\n{}", s.trim())
        }
    }

    /// Whether the server's process has ended (stdio). A URL server is found gone only when a request fails.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Whether the server said its tool list changed since this was last asked.
    pub fn take_tools_changed(&self) -> bool {
        self.tools_changed.swap(false, Ordering::SeqCst)
    }

    /// Whether the server is reached over HTTP.
    pub fn is_http(&self) -> bool {
        matches!(self.conn, Conn::Http { .. })
    }

    /// Instructions the server gave for using it, if any.
    pub fn instructions(&self) -> Option<&str> {
        self.server_info.get("instructions").and_then(Value::as_str).filter(|s| !s.trim().is_empty())
    }

    /// Send a notification (no answer expected).
    pub fn notify(&self, method: &str, params: Value) -> anyhow::Result<()> {
        self.notify_with_timeout(method, params, Duration::from_secs(30))
    }

    fn notify_with_timeout(&self, method: &str, params: Value, timeout: Duration) -> anyhow::Result<()> {
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": params});
        match &self.conn {
            Conn::Stdio { stdin, .. } => Ok(write_line(stdin, &msg)?),
            Conn::Http { target } => {
                let t = target.lock().expect("lock").clone();
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(http_post(&t, &msg, None, timeout).0);
                });
                rx.recv_timeout(timeout)?.map(|_| ()).map_err(|e| anyhow::anyhow!(e))
            }
        }
    }

    /// Mark a lost connection before the link's background watch replaces it.
    pub(crate) fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Cancellation is best effort, on a separate thread so a stuck server cannot extend the caller's deadline.
    fn cancel_request(&self, id: u64, reason: &str) {
        let msg = json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id, "reason": reason}});
        match &self.conn {
            Conn::Stdio { stdin, .. } => {
                let stdin = stdin.clone();
                std::thread::spawn(move || {
                    let _ = write_line(&stdin, &msg);
                });
            }
            Conn::Http { target } => {
                let t = target.lock().expect("lock").clone();
                std::thread::spawn(move || {
                    let _ = http_post(&t, &msg, None, Duration::from_secs(2));
                });
            }
        }
    }

    /// Send a request and wait for its answer. When `cancel` is set the wait ends and the server is told.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Value, CallError> {
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) || timeout.is_zero() {
            return Err(CallError::NotSent("interrupted or deadline expired before dispatch".into()));
        }
        if self.closed.load(Ordering::SeqCst) {
            return Err(CallError::NotSent(format!("the connection is closed{}", self.stderr_tail())));
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let (tx, rx) = mpsc::channel();
        match &self.conn {
            Conn::Stdio { stdin, pending, .. } => {
                pending.lock().expect("lock").insert(id, tx);
                if let Err(e) = write_line(stdin, &msg) {
                    pending.lock().expect("lock").remove(&id);
                    return Err(CallError::Lost(format!("could not write to the server: {e}{}", self.stderr_tail())));
                }
                let r = self.wait(&rx, id, timeout, cancel);
                pending.lock().expect("lock").remove(&id);
                r
            }
            Conn::Http { target } => {
                // The POST runs on its own thread, so an interruption or a timeout is noticed while it waits.
                let t = target.lock().expect("lock").clone();
                let (stx, srx) = mpsc::channel();
                let stopped = Arc::new(AtomicBool::new(false));
                let worker_stopped = stopped.clone();
                std::thread::spawn(move || {
                    let (r, session, lost) = http_post_lost(&t, &msg, Some(id), timeout, Some(&worker_stopped));
                    let _ = stx.send((session, lost));
                    let _ = tx.send(r);
                });
                let r = self.wait(&rx, id, timeout, cancel);
                stopped.store(true, Ordering::SeqCst);
                let mut lost = false;
                if let Ok((session, l)) = srx.try_recv() {
                    lost = l;
                    if let Some(s) = session {
                        target.lock().expect("lock").session = Some(s);
                    }
                }
                match r {
                    Err(CallError::Failed(e)) if lost => Err(CallError::Lost(e)),
                    r => r,
                }
            }
        }
    }

    fn wait(
        &self,
        rx: &Receiver<Answer>,
        id: u64,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Value, CallError> {
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                self.cancel_request(id, "interrupted");
                return Err(CallError::Cancelled);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.cancel_request(id, "timed out");
                return Err(CallError::Timeout);
            }
            match rx.recv_timeout(left.min(Duration::from_millis(100))) {
                Ok(Ok(v)) => return Ok(v),
                Ok(Err(e)) => return Err(CallError::Failed(e)),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(CallError::Lost(format!("the server has stopped{}", self.stderr_tail())))
                }
            }
        }
    }

    /// Every tool the server lists, following pagination.
    pub fn list_tools(&self, timeout: Duration) -> Result<Vec<Value>, CallError> {
        let mut out = vec![];
        let mut cursor: Option<String> = None;
        for _ in 0..100 {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let r = self.request("tools/list", params, timeout, None)?;
            out.extend(r.get("tools").and_then(Value::as_array).cloned().unwrap_or_default());
            cursor = r.get("nextCursor").and_then(Value::as_str).map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Conn::Stdio { child, .. } = &self.conn {
            if let Ok(mut c) = child.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

/// What of a server's standard error goes to the app log: lines cut to 1,000 characters, and at most 60 a minute,
/// with a note when lines were left out.
#[derive(Default)]
struct LogCap {
    window: Option<std::time::Instant>,
    sent: usize,
    dropped: usize,
}

impl LogCap {
    const PER_MINUTE: usize = 60;
    const LINE: usize = 1000;

    fn admit(&mut self, line: &str) -> Option<String> {
        let now = std::time::Instant::now();
        let mut note = String::new();
        if self.window.is_none_or(|w| now.duration_since(w).as_secs() >= 60) {
            if self.dropped > 0 {
                note = format!("[{} lines left out] ", self.dropped);
            }
            self.window = Some(now);
            self.sent = 0;
            self.dropped = 0;
        }
        if line.trim().is_empty() {
            return None;
        }
        if self.sent >= Self::PER_MINUTE {
            self.dropped += 1;
            return None;
        }
        self.sent += 1;
        let mut text = line.chars().take(Self::LINE).collect::<String>();
        if text.len() < line.len() {
            text.push('…');
        }
        Some(note + &text)
    }
}

#[cfg(test)]
mod log_cap_tests {
    use super::LogCap;

    #[test]
    fn long_lines_are_cut_and_a_flood_is_capped() {
        let mut c = LogCap::default();
        assert_eq!(c.admit("   "), None);
        let long = "x".repeat(1500);
        let cut = c.admit(&long).unwrap();
        assert_eq!(cut.chars().count(), 1001);
        assert!(cut.ends_with('…'));
        let let_in = (0..100).filter(|i| c.admit(&format!("line {i}")).is_some()).count();
        assert_eq!(let_in, 59);
        assert_eq!(c.dropped, 41);
    }
}
