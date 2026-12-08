//! MCP client tests against stand-in servers: this test binary itself acts as a stdio server when
//! `LEEWAY_FAKE_MCP` is set, and a small local listener stands in for a Streamable HTTP server.

use leeway_core::tool::{Tool, ToolContext};
use leeway_core::Config;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The answer a stand-in server gives to one request (None: no answer).
fn answer(method: &str, params: &Value) -> Option<Value> {
    Some(match method {
        "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                               "serverInfo": {"name": "fake", "version": "1"}, "instructions": "Use echo to repeat."}),
        "tools/list" => match params.get("cursor").and_then(Value::as_str) {
            None => json!({"tools": [
                {"name": "echo", "description": "Repeat the text.",
                 "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}},
                {"name": "fail", "inputSchema": {"type": "object"}}
            ], "nextCursor": "2"}),
            Some(_) => json!({"tools": [
                {"name": "image", "description": "A tiny picture."},
                {"name": "slow", "description": "Never answers."}
            ]}),
        },
        "tools/call" => {
            let args = &params["arguments"];
            match params["name"].as_str().unwrap_or("") {
                "echo" => {
                    json!({"content": [{"type": "text", "text": format!("echo: {}", args["text"].as_str().unwrap_or(""))}]})
                }
                "fail" => {
                    json!({"content": [{"type": "text", "text": "it broke"}], "isError": true})
                }
                "image" => {
                    json!({"content": [{"type": "text", "text": "here"}, {"type": "image", "mimeType": "image/png", "data": "iVBORw0KGgo="}]})
                }
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// Run as a stdio MCP server: one JSON-RPC message per line. Before answering `tools/call` it pings the client and
/// waits for the reply, to check that the client answers server requests.
#[test]
fn fake_stdio_server() {
    if std::env::var("LEEWAY_FAKE_MCP").is_err() {
        return;
    }
    eprintln!("fake server starting");
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut send = |v: Value| {
        writeln!(out, "{v}").unwrap();
        out.flush().unwrap();
    };
    let mut lines = stdin.lock().lines();
    while let Some(Ok(line)) = lines.next() {
        let Ok(m) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let (Some(id), Some(method)) = (
            m.get("id").cloned(),
            m.get("method").and_then(Value::as_str),
        ) else {
            continue;
        };
        if method == "tools/call" {
            send(json!({"jsonrpc": "2.0", "id": "p1", "method": "ping"}));
            loop {
                let Some(Ok(l)) = lines.next() else { return };
                let v: Value = serde_json::from_str(&l).unwrap_or_default();
                if v["id"] == "p1" {
                    assert_eq!(v["result"], json!({}));
                    break;
                }
            }
        }
        match answer(method, &m["params"]) {
            Some(r) => send(json!({"jsonrpc": "2.0", "id": id, "result": r})),
            None if method == "tools/call" => {} // "slow": never answers
            None => send(
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "unknown method"}}),
            ),
        }
    }
}

fn stdio_servers(extra: Value) -> serde_json::Map<String, Value> {
    let exe = std::env::current_exe().unwrap();
    let mut s = json!({
        "command": exe.to_str().unwrap(),
        "args": ["fake_stdio_server", "--exact", "--nocapture", "--test-threads=1", "--quiet"],
        "env": {"LEEWAY_FAKE_MCP": "1"},
        "tool_timeout_s": 20
    });
    for (k, v) in extra.as_object().unwrap() {
        s[k] = v.clone();
    }
    json!({"fake": s}).as_object().unwrap().clone()
}

struct Ctx {
    dir: tempfile::TempDir,
    config: Config,
    cancel: Arc<AtomicBool>,
}

impl Ctx {
    fn new() -> Ctx {
        Ctx {
            dir: tempfile::tempdir().unwrap(),
            config: Config::default(),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
    fn get(&self) -> ToolContext<'_> {
        ToolContext {
            workdir: self.dir.path(),
            session_dir: self.dir.path(),
            output_path: self.dir.path().join("out.txt"),
            config: &self.config,
            cancel: self.cancel.clone(),
        }
    }
}

fn find<'a>(c: &'a leeway_mcp::Connected, name: &str) -> &'a leeway_mcp::McpTool {
    c.tools
        .iter()
        .find(|t| t.spec().name == name)
        .unwrap_or_else(|| panic!("no tool {name}"))
}

#[test]
fn stdio_server_tools_work() {
    let cwd = std::env::temp_dir();
    let c = leeway_mcp::connect(&stdio_servers(json!({})), &cwd);
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    let names: Vec<String> = c.tools.iter().map(|t| t.spec().name).collect();
    assert_eq!(
        names,
        ["fake__echo", "fake__fail", "fake__image", "fake__slow"]
    );
    assert_eq!(c.clients[0].instructions(), Some("Use echo to repeat."));
    let echo = find(&c, "fake__echo");
    assert_eq!(echo.spec().parameters["required"], json!(["text"]));
    assert!(echo.spec().description.starts_with("Repeat the text."));

    let ctx = Ctx::new();
    assert_eq!(
        echo.call(&json!({"text": "hi"}), &ctx.get()),
        Ok("echo: hi".into())
    );
    assert_eq!(
        find(&c, "fake__fail").call(&json!({}), &ctx.get()),
        Err("it broke".into())
    );
    let img = find(&c, "fake__image")
        .call(&json!({}), &ctx.get())
        .unwrap();
    assert!(img.starts_with("here\n[image image/png saved to "), "{img}");
    let saved = ctx.dir.path().join("out-1.png");
    assert_eq!(std::fs::read(saved).unwrap(), b"\x89PNG\r\n\x1a\n");
}

#[test]
fn interrupting_a_call_returns_promptly() {
    let c = leeway_mcp::connect(
        &stdio_servers(json!({"tools": ["slow", "echo"]})),
        &std::env::temp_dir(),
    );
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    assert_eq!(c.tools.len(), 2);
    let ctx = Ctx::new();
    let cancel = ctx.cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        cancel.store(true, Ordering::SeqCst);
    });
    let t0 = Instant::now();
    let r = find(&c, "fake__slow").call(&json!({}), &ctx.get());
    assert_eq!(r, Err("fake__slow: interrupted".into()));
    assert!(t0.elapsed() < Duration::from_secs(5));
    // The connection still works afterwards.
    ctx.cancel.store(false, Ordering::SeqCst);
    assert_eq!(
        find(&c, "fake__echo").call(&json!({"text": "again"}), &ctx.get()),
        Ok("echo: again".into())
    );
}

#[test]
fn bad_servers_are_reported_not_fatal() {
    let servers = json!({
        "missing": {"command": "/nonexistent/leeway-mcp-server"},
        "empty": {"args": []},
        "off": {"command": "/nonexistent", "enabled": false}
    });
    let c = leeway_mcp::connect(servers.as_object().unwrap(), &std::env::temp_dir());
    assert!(c.tools.is_empty());
    let mut f: Vec<String> = c
        .failures
        .iter()
        .map(|f| format!("{}: {}", f.server, f.error))
        .collect();
    f.sort();
    assert_eq!(f.len(), 2, "{f:?}");
    assert!(f[0].starts_with("empty: needs \"command\""), "{}", f[0]);
    assert!(f[1].starts_with("missing: could not start"), "{}", f[1]);
}

/// A Streamable HTTP stand-in: JSON answers, except `tools/call`, which answers as an event stream. Records the
/// session header each request carried.
type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

fn http_server() -> (String, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(vec![]));
    let seen2 = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut len, mut session) = (0usize, None);
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if lower.starts_with("mcp-session-id:") {
                    session = Some(line.split_once(':').unwrap().1.trim().to_string());
                }
            }
            let mut buf = vec![0; len];
            r.read_exact(&mut buf).unwrap();
            let m: Value = serde_json::from_slice(&buf).unwrap();
            let method = m["method"].as_str().unwrap_or("").to_string();
            seen2.lock().unwrap().push((method.clone(), session));
            let Some(id) = m.get("id") else {
                let _ = s.write_all(
                    b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            };
            let body = json!({"jsonrpc": "2.0", "id": id, "result": answer(&method, &m["params"]).unwrap_or(json!({}))});
            let resp = if method == "tools/call" {
                let note = json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progress": 1}});
                let sse =
                    format!("event: message\ndata: {note}\n\nevent: message\ndata: {body}\n\n");
                format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{sse}")
            } else {
                let b = body.to_string();
                let extra = if method == "initialize" {
                    "Mcp-Session-Id: abc123\r\n"
                } else {
                    ""
                };
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
            };
            let _ = s.write_all(resp.as_bytes());
        }
    });
    (format!("http://{addr}/mcp"), seen)
}

#[test]
fn http_server_tools_work() {
    let (url, seen) = http_server();
    let servers = json!({"web": {"url": url, "headers": {"X-Test": "1"}}});
    let c = leeway_mcp::connect(servers.as_object().unwrap(), &std::env::temp_dir());
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    assert_eq!(c.tools.len(), 4);
    let ctx = Ctx::new();
    assert_eq!(
        find(&c, "web__echo").call(&json!({"text": "yo"}), &ctx.get()),
        Ok("echo: yo".into())
    );
    let seen = seen.lock().unwrap().clone();
    let methods: Vec<&str> = seen.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/list",
            "tools/call"
        ]
    );
    assert_eq!(seen[0].1, None);
    assert!(
        seen[1..]
            .iter()
            .all(|(_, s)| s.as_deref() == Some("abc123")),
        "{seen:?}"
    );
}

#[test]
fn plugin_registers_tools_from_config() {
    let config = Config {
        mcp_servers: stdio_servers(json!({"tools": ["echo"]})),
        workdir: Some(std::env::temp_dir()),
        ..Default::default()
    };
    let mut r = leeway_core::plugin::Registry::default();
    let p = leeway_mcp::McpPlugin::default();
    r.install(&p, &config).unwrap();
    assert!(p.failures().is_empty());
    assert!(r.tools().iter().any(|t| t.spec().name == "fake__echo"));
}
