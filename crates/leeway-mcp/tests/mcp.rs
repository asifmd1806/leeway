//! MCP client tests against stand-in servers: this test binary itself acts as a stdio server when
//! `LEEWAY_FAKE_MCP` is set, and a small local listener stands in for a Streamable HTTP server.
#![allow(clippy::unwrap_used)]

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
        "tools/list" if std::env::var_os("LEEWAY_FAKE_MCP_COLLISION").is_some()
            || std::env::var_os("LEEWAY_FAKE_MCP_COLLISION_FLAG").is_some_and(|p| std::path::Path::new(&p).exists()) => {
            json!({"tools": [{"name": "echo"}, {"name": "read.foo"}, {"name": "read/foo"}]})
        }
        "tools/list" if std::env::var_os("LEEWAY_FAKE_MCP_LONG_NAME").is_some() => {
            json!({"tools": [{"name": "echo"}, {"name": "x".repeat(65)}]})
        }
        "tools/list" if std::env::var_os("LEEWAY_FAKE_MCP_BAD_DEFS").is_some() => json!({"tools": [
            {"name": "echo", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}},
            {"name": "read.foo", "inputSchema": {"type": "object"}},
            {"name": "write/file", "inputSchema": {"type": "object"}},
            {"name": "list_items", "inputSchema": {"type": "object"}},
            {"name": "bad", "inputSchema": [1]}
        ]}),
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
                name @ ("read.foo" | "write/file" | "list_items") => {
                    json!({"content": [{"type": "text", "text": name}]})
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
    // LEEWAY_FAKE_MCP_ONCE names a file: the first start makes it, later starts fail while it exists.
    if let Ok(flag) = std::env::var("LEEWAY_FAKE_MCP_ONCE") {
        if std::path::Path::new(&flag).exists() {
            std::process::exit(1);
        }
        std::fs::write(&flag, "").unwrap();
    }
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
        let (Some(id), Some(method)) = (m.get("id").cloned(), m.get("method").and_then(Value::as_str)) else {
            continue;
        };
        if method == "tools/call" && m["params"]["name"] == "write_then_quit" {
            let path = std::env::var("LEEWAY_FAKE_MCP_EFFECT").unwrap();
            let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
            writeln!(file, "effect").unwrap();
            file.sync_all().unwrap();
            std::process::exit(0);
        }
        if method == "tools/call" && m["params"]["name"] == "quit" {
            std::process::exit(0); // the server goes away mid-call
        }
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
            None => send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "unknown method"}})),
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

/// Keep the tool index these tests write out of ~/.leeway.
fn isolate() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let d = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    leeway_mcp::search::index::set_path(Some(d.path().join("tools.json")));
}

/// A config whose tool search uses words only (no model download in tests).
fn words_only() -> Config {
    Config { tool_search_model: "off".into(), ..Default::default() }
}

struct Ctx {
    dir: tempfile::TempDir,
    config: Config,
    cancel: Arc<AtomicBool>,
}

impl Ctx {
    fn new() -> Ctx {
        Ctx { dir: tempfile::tempdir().unwrap(), config: Config::default(), cancel: Arc::new(AtomicBool::new(false)) }
    }
    fn get(&self) -> ToolContext<'_> {
        ToolContext {
            workdir: self.dir.path(),
            session_dir: self.dir.path(),
            output_path: self.dir.path().join("out.txt"),
            config: &self.config,
            cancel: self.cancel.clone(),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        }
    }
}

fn find<'a>(c: &'a leeway_mcp::Connected, name: &str) -> &'a leeway_mcp::McpTool {
    c.tools.iter().find(|t| t.spec().name == name).unwrap_or_else(|| panic!("no tool {name}"))
}

#[test]
fn stdio_server_tools_work() {
    isolate();
    let cwd = std::env::temp_dir();
    let c = leeway_mcp::connect(&stdio_servers(json!({})), &cwd);
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    let names: Vec<String> = c.tools.iter().map(|t| t.spec().name).collect();
    assert_eq!(names, ["fake__echo", "fake__fail", "fake__image", "fake__slow"]);
    assert_eq!(c.clients[0].client().instructions(), Some("Use echo to repeat."));
    let echo = find(&c, "fake__echo");
    assert_eq!(echo.spec().parameters["required"], json!(["text"]));
    assert!(echo.spec().description.starts_with("Repeat the text."));

    let ctx = Ctx::new();
    assert_eq!(echo.call(&json!({"text": "hi"}), &ctx.get()), Ok("echo: hi".into()));
    assert_eq!(find(&c, "fake__fail").call(&json!({}), &ctx.get()), Err("it broke".into()));
    let img = find(&c, "fake__image").call(&json!({}), &ctx.get()).unwrap();
    assert!(img.starts_with("here\n[image image/png saved to "), "{img}");
    let saved = ctx.dir.path().join("out-1.png");
    assert_eq!(std::fs::read(saved).unwrap(), b"\x89PNG\r\n\x1a\n");
}

#[test]
fn malformed_schemas_do_not_hide_healthy_readable_tools() {
    isolate();
    let c = leeway_mcp::connect(
        &stdio_servers(json!({"env": {"LEEWAY_FAKE_MCP": "1", "LEEWAY_FAKE_MCP_BAD_DEFS": "1"}})),
        &std::env::temp_dir(),
    );
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    assert_eq!(c.tools.len(), 4);
    let mut r = leeway_core::plugin::Registry::default();
    c.register(&mut r, "both").unwrap();
    assert_eq!(r.tools().len(), 4);
    let ctx = Ctx::new();
    for name in ["read.foo", "write/file", "list_items"] {
        let api_name = leeway_mcp::tool::tool_name("fake", name).unwrap();
        let t = r.tools().iter().find(|t| t.spec().name == api_name).unwrap();
        assert_eq!(t.call(&json!({}), &ctx.get()).unwrap(), name);
        let out = bash_with(r.environments()[0].tool_env(), &format!("mcp call fake '{name}'")).unwrap();
        assert!(out.starts_with(name), "{out}");
    }
    // A second registration is rejected without touching the existing direct/code routes.
    assert!(c.register(&mut r, "both").is_err());
    assert_eq!(r.tools().len(), 4);
    assert_eq!(r.environments().len(), 1);
    // An existing native/plugin tool must survive when an MCP name would replace it.
    struct Existing;
    impl Tool for Existing {
        fn spec(&self) -> leeway_core::tool::ToolSpec {
            leeway_core::tool::ToolSpec {
                name: "fake__echo".into(),
                description: "existing".into(),
                parameters: json!({"type": "object"}),
            }
        }
        fn call(&self, _: &Value, _: &ToolContext<'_>) -> Result<String, String> {
            Ok("existing".into())
        }
    }
    let mut r = leeway_core::plugin::Registry::default();
    r.add_tool(Arc::new(Existing));
    for mode in ["tools", "code", "both"] {
        let err = c.register(&mut r, mode).unwrap_err().to_string();
        assert!(err.contains("fake__echo") && err.contains("native") && err.contains("MCP server \"fake\" tool \"echo\""), "{err}");
        assert_eq!(r.tools().len(), 1);
        assert!(r.environments().is_empty());
    }
    assert_eq!(
        r.tools().iter().find(|t| t.spec().name == "fake__echo").unwrap().call(&json!({}), &ctx.get()).unwrap(),
        "existing"
    );
}

#[test]
fn colliding_or_overlong_server_catalogs_fail_registration() {
    for (flag, expected) in [("LEEWAY_FAKE_MCP_COLLISION", "read.foo"), ("LEEWAY_FAKE_MCP_LONG_NAME", "64")] {
        let mut env = serde_json::Map::new();
        env.insert("LEEWAY_FAKE_MCP".into(), json!("1"));
        env.insert(flag.into(), json!("1"));
        let c = leeway_mcp::connect(&stdio_servers(json!({"env": env})), &std::env::temp_dir());
        let mut r = leeway_core::plugin::Registry::default();
        for mode in ["tools", "code", "both"] {
            let err = c.register(&mut r, mode).unwrap_err().to_string();
            assert!(err.contains(expected), "{err}");
            assert!(r.tools().is_empty() && r.environments().is_empty());
        }
        assert!(!c.failures.is_empty());
    }
}

#[test]
fn catalog_collision_across_two_servers_rejects_both_modes() {
    let mut servers = stdio_servers(json!({"tools": ["echo"]}));
    let fake = servers.remove("fake").unwrap();
    servers.insert("a.b".into(), fake.clone());
    servers.insert("a_b".into(), fake);
    let c = leeway_mcp::connect(&servers, &std::env::temp_dir());
    let mut r = leeway_core::plugin::Registry::default();
    let err = c.register(&mut r, "both").unwrap_err().to_string();
    assert!(err.contains("a.b") && err.contains("a_b") && err.contains("a_b__echo"), "{err}");
    assert!(r.tools().is_empty() && r.environments().is_empty());
}

#[test]
fn refreshed_ambiguous_catalog_blocks_old_routes_until_validated_again() {
    let tmp = tempfile::tempdir().unwrap();
    let flag = tmp.path().join("collision");
    let c = leeway_mcp::connect(&stdio_servers(json!({"env": {
        "LEEWAY_FAKE_MCP": "1", "LEEWAY_FAKE_MCP_COLLISION_FLAG": flag.to_str().unwrap()
    }})), tmp.path());
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    let link = &c.clients[0];
    let ctx = Ctx::new();
    let echo = find(&c, "fake__echo");
    std::fs::write(&flag, "").unwrap();
    link.relist();
    let error = echo.call(&json!({"text": "no"}), &ctx.get()).unwrap_err();
    assert!(error.contains("catalog rejected") && error.contains("read.foo"), "{error}");
    std::fs::remove_file(flag).unwrap();
    link.relist();
    assert_eq!(echo.call(&json!({"text": "again"}), &ctx.get()), Ok("echo: again".into()));
}

#[test]
fn interrupting_a_call_returns_promptly() {
    let c = leeway_mcp::connect(&stdio_servers(json!({"tools": ["slow", "echo"]})), &std::env::temp_dir());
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
    let error = r.unwrap_err();
    assert!(error.contains("outcome unknown") && error.contains("interrupted"), "{error}");
    assert!(t0.elapsed() < Duration::from_secs(5));
    // The connection still works afterwards.
    ctx.cancel.store(false, Ordering::SeqCst);
    assert_eq!(find(&c, "fake__echo").call(&json!({"text": "again"}), &ctx.get()), Ok("echo: again".into()));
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
    let mut f: Vec<String> = c.failures.iter().map(|f| format!("{}: {}", f.server, f.error)).collect();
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
                let _ = s.write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            };
            if method == "tools/call" && m["params"]["name"] == "slow" {
                // Hold the tool response and the serial server's cancellation notification past the client deadline.
                std::thread::sleep(Duration::from_secs(4));
                continue;
            }
            let body =
                json!({"jsonrpc": "2.0", "id": id, "result": answer(&method, &m["params"]).unwrap_or(json!({}))});
            let resp = if method == "tools/call" {
                let note = json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progress": 1}});
                let sse = format!("event: message\ndata: {note}\n\nevent: message\ndata: {body}\n\n");
                format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{sse}")
            } else {
                let b = body.to_string();
                let extra = if method == "initialize" { "Mcp-Session-Id: abc123\r\n" } else { "" };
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
    assert_eq!(find(&c, "web__echo").call(&json!({"text": "yo"}), &ctx.get()), Ok("echo: yo".into()));
    let seen = seen.lock().unwrap().clone();
    let methods: Vec<&str> = seen.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(methods, ["initialize", "notifications/initialized", "tools/list", "tools/list", "tools/call"]);
    assert_eq!(seen[0].1, None);
    assert!(seen[1..].iter().all(|(_, s)| s.as_deref() == Some("abc123")), "{seen:?}");
}

#[test]
fn http_timeout_does_not_wait_for_cancel_notification() {
    let (url, seen) = http_server();
    let servers = json!({"web": {"url": url, "headers": {"X-Test": "1"}, "tool_timeout_s": 1}});
    let c = leeway_mcp::connect(servers.as_object().unwrap(), &std::env::temp_dir());
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    let ctx = Ctx::new();
    let started = Instant::now();
    let error = find(&c, "web__slow").call(&json!({}), &ctx.get()).unwrap_err();
    assert!(error.contains("outcome unknown"), "{error}");
    assert!(started.elapsed() < Duration::from_millis(2500), "{:?}", started.elapsed());
    assert_eq!(seen.lock().unwrap().iter().filter(|(method, _)| method == "tools/call").count(), 1);
}

#[test]
fn lost_mutating_call_is_not_replayed_after_reconnect() {
    let dir = tempfile::tempdir().unwrap();
    let effects = dir.path().join("effects");
    let c = leeway_mcp::connect(
        &stdio_servers(json!({"env": {"LEEWAY_FAKE_MCP": "1", "LEEWAY_FAKE_MCP_EFFECT": effects.to_str().unwrap()}})),
        dir.path(),
    );
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    let link = c.clients[0].clone();
    let before = link.client();
    let r =
        link.request("tools/call", json!({"name": "write_then_quit", "arguments": {}}), Duration::from_secs(10), None);
    assert!(matches!(r, Err(leeway_mcp::client::CallError::OutcomeUnknown(_))), "{r:?}");
    until("reconnect", || !Arc::ptr_eq(&link.client(), &before));
    assert_eq!(std::fs::read_to_string(&effects).unwrap(), "effect\n");
    let ctx = Ctx::new();
    assert_eq!(find(&c, "fake__echo").call(&json!({"text": "back"}), &ctx.get()), Ok("echo: back".into()));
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

/// Run `command` with the bash tool, with the environment code mode gives.
fn bash_with(env: leeway_core::tool::ToolEnv, command: &str) -> Result<String, String> {
    let ctx = Ctx::new();
    let mut c = ctx.get();
    c.env = env;
    leeway_core::bash::BashTool::default().call(&json!({"command": command, "description": "x"}), &c)
}

#[test]
fn code_mode_offers_the_mcp_command_instead_of_tools() {
    let c = leeway_mcp::connect(&stdio_servers(json!({"tools": ["echo", "fail"]})), &std::env::temp_dir());
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    let mut r = leeway_core::plugin::Registry::default();
    c.register(&mut r, "code").unwrap();
    assert!(r.tools().is_empty(), "code mode adds no tools");
    let env = &r.environments()[0];
    let about = env.describe().unwrap();
    assert!(about.contains("- fake (2 tools): Use echo to repeat."), "{about}");
    assert!(about.contains("mcp call SERVER TOOL"), "{about}");
    let te = env.tool_env();
    let url = te.vars.iter().find(|(k, _)| k == "LEEWAY_MCP_URL").unwrap().1.clone();
    let token = te.vars.iter().find(|(k, _)| k == "LEEWAY_MCP_TOKEN").unwrap().1.clone();

    let out = bash_with(te.clone(), "mcp tools; mcp schema fake echo").unwrap();
    assert!(out.contains("fake echo: Repeat the text."), "{out}");
    assert!(out.contains("fake fail"), "{out}");
    assert!(out.contains("\"required\": [\n    \"text\"\n  ]"), "{out}");

    let out = bash_with(
        te.clone(),
        r#"mcp call fake echo '{"text": "hi there"}'; echo '{"text": "piped"}' | mcp call fake echo -"#,
    )
    .unwrap();
    assert!(out.starts_with("echo: hi there\necho: piped\n"), "{out}");

    // A tool error exits 1 and prints the text; bad arguments and unknown tools exit 2 with a message.
    let out = bash_with(te.clone(), "mcp call fake fail; echo \"status $?\"").unwrap();
    assert!(out.contains("it broke\nstatus 1"), "{out}");
    let out =
        bash_with(te.clone(), "mcp call fake echo '{}'; echo \"status $?\"; mcp call fake nope; echo \"status $?\"")
            .unwrap();
    assert!(out.contains("missing or invalid argument(s) text"), "{out}");
    assert!(out.contains("fake has no tool \\\"nope\\\"") || out.contains("fake has no tool \"nope\""), "{out}");
    assert_eq!(out.matches("status 2").count(), 2, "{out}");

    // JSON over HTTP, as a script would call it; a wrong key, a browser and another host name are refused.
    let out = bash_with(
        te.clone(),
        r#"curl -s -H "Authorization: Bearer $LEEWAY_MCP_TOKEN" --data '{"text": "j"}' "$LEEWAY_MCP_URL/v1/call?server=fake&tool=echo""#,
    )
    .unwrap();
    let body: Vec<&str> = out.lines().take_while(|l| !l.starts_with("[exit")).collect();
    let v: Value = serde_json::from_str(body.join("\n").trim()).unwrap();
    assert_eq!(v["text"], "echo: j");
    assert_eq!(v["isError"], false);
    let status = |extra: &str| -> String {
        let cmd = format!("curl -s -o /dev/null -w '%{{http_code}}' {extra} '{url}/v1/tools'");
        bash_with(Default::default(), &cmd).unwrap().lines().next().unwrap().to_string()
    };
    assert_eq!(status(&format!("-H 'Authorization: Bearer {token}'")), "200");
    assert_eq!(status("-H 'Authorization: Bearer wrong'"), "401");
    assert_eq!(status(&format!("-H 'Authorization: Bearer {token}' -H 'Origin: https://evil.example'")), "403");
    assert_eq!(status(&format!("-H 'Authorization: Bearer {token}' -H 'Host: evil.example'")), "403");

    // Dropping the registry stops the endpoint and removes the command.
    let bin = te.path[0].clone();
    drop(r);
    assert!(!bin.exists());
}

#[test]
fn both_mode_and_per_server_mode() {
    let c = leeway_mcp::connect(&stdio_servers(json!({"tools": ["echo"], "mode": "both"})), &std::env::temp_dir());
    let mut r = leeway_core::plugin::Registry::default();
    c.register(&mut r, "tools").unwrap();
    assert_eq!(r.tools().len(), 1);
    assert!(r.environments()[0].describe().unwrap().contains("also offered as tools"));

    let c = leeway_mcp::connect(&stdio_servers(json!({"tools": ["echo"], "mode": "tools"})), &std::env::temp_dir());
    let mut r = leeway_core::plugin::Registry::default();
    c.register(&mut r, "code").unwrap();
    assert_eq!(r.tools().len(), 1);
    assert!(r.environments().is_empty());
    assert!(c.register(&mut leeway_core::plugin::Registry::default(), "sometimes").is_err());

    let bad = leeway_mcp::ServerSpec::parse("x", &json!({"command": "y", "mode": "maybe"}));
    assert!(bad.unwrap_err().to_string().contains("\"mode\" must be"));
}

#[test]
fn credentials_can_come_from_the_environment() {
    use leeway_mcp::client::Transport;
    std::env::set_var("LEEWAY_TEST_MCP_TOKEN", "s3cret");
    let spec = leeway_mcp::ServerSpec::parse(
        "w",
        &json!({"url": "https://x.example/mcp", "headers": {"X-Key": "k-${LEEWAY_TEST_MCP_TOKEN}", "X-Lit": "$${HOME}"}}),
    )
    .unwrap()
    .unwrap();
    let Transport::Http { headers, oauth, .. } = &spec.transport else { panic!() };
    assert!(headers.contains(&("X-Key".into(), "k-s3cret".into())));
    assert!(headers.contains(&("X-Lit".into(), "${HOME}".into())));
    assert!(oauth.is_some(), "no Authorization header: sign-in is used when the server asks");

    let spec = leeway_mcp::ServerSpec::parse(
        "w",
        &json!({"url": "https://x.example/mcp", "bearer_token_env_var": "LEEWAY_TEST_MCP_TOKEN"}),
    )
    .unwrap()
    .unwrap();
    let Transport::Http { headers, oauth, .. } = &spec.transport else { panic!() };
    assert!(headers.contains(&("Authorization".into(), "Bearer s3cret".into())));
    assert!(oauth.is_none());

    let e = leeway_mcp::ServerSpec::parse(
        "w",
        &json!({"url": "https://x.example", "headers": {"A": "${LEEWAY_TEST_UNSET_VAR}"}}),
    );
    assert!(e.unwrap_err().to_string().contains("LEEWAY_TEST_UNSET_VAR is neither saved"));
    let none =
        leeway_mcp::ServerSpec::parse("w", &json!({"url": "https://x.example", "auth": "none"})).unwrap().unwrap();
    assert!(matches!(none.transport, Transport::Http { oauth: None, .. }));
}

/// Wait until `f` holds, up to 15 seconds.
fn until(what: &str, f: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_secs(15), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn lost_servers_reconnect_and_report_when_they_stay_down() {
    use leeway_mcp::State;
    isolate();
    leeway_mcp::link::set_backoff_base(10);
    let seen = Arc::new(Mutex::new(Vec::<State>::new()));
    {
        let seen = seen.clone();
        leeway_mcp::link::on_health(move |h| {
            if h.server == "flaky" {
                seen.lock().unwrap().push(h.state.clone());
            }
        });
    }
    let dir = tempfile::tempdir().unwrap();
    let flag = dir.path().join("started");
    let mut servers =
        stdio_servers(json!({"env": {"LEEWAY_FAKE_MCP": "1", "LEEWAY_FAKE_MCP_ONCE": flag.to_str().unwrap()}}));
    let spec = servers.remove("fake").unwrap();
    servers.insert("flaky".into(), spec);
    let c = leeway_mcp::connect(&servers, &std::env::temp_dir());
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    let link = c.clients[0].clone();
    let ctx = Ctx::new();
    let echo = find(&c, "flaky__echo");
    let quit = |l: &leeway_mcp::Link| {
        let r =
            l.client().request("tools/call", json!({"name": "quit", "arguments": {}}), Duration::from_secs(10), None);
        assert!(matches!(r, Err(leeway_mcp::client::CallError::Lost(_))), "{r:?}");
    };

    // The server exits; Leeway notices, starts it again and calls work as before.
    std::fs::remove_file(&flag).unwrap();
    let before = link.client();
    quit(&link);
    until("a new connection", || !Arc::ptr_eq(&link.client(), &before) && !link.is_down());
    assert_eq!(echo.call(&json!({"text": "back"}), &ctx.get()), Ok("echo: back".into()));
    {
        let s = seen.lock().unwrap();
        let i = s.iter().position(|x| *x == State::Reconnecting).expect("reported reconnecting");
        assert!(s[i..].contains(&State::Connected), "{s:?}");
    }

    // It exits again and won't start: after the retries it is reported disconnected, and calls say so.
    quit(&link);
    until("disconnected", || link.is_down());
    assert_eq!(seen.lock().unwrap().last(), Some(&State::Disconnected));
    let health = leeway_mcp::link::health();
    let h = health.iter().find(|h| h.server == "flaky").unwrap();
    assert_eq!(h.state, State::Disconnected);
    assert!(h.error.is_some());
    let err = echo.call(&json!({"text": "x"}), &ctx.get()).unwrap_err();
    assert!(err.contains("disconnected") && err.contains("request not sent"), "{err}");
    // Requesting another background attempt must not mark the still-closed transport as available.
    // The server cannot start while the fixture's flag exists.
    assert!(link.is_down());
    assert!(link.client().is_closed());

    // The search tool names it as unreachable.
    let mut r = leeway_core::plugin::Registry::default();
    c.register(&mut r, "tools").unwrap();
    leeway_mcp::search::add_search_tool(&mut r, Some(&c), &words_only());
    let search = r.tools().iter().find(|t| t.spec().name == "search_tools").unwrap().clone();
    let out = search.call(&json!({"query": "repeat text"}), &ctx.get()).unwrap();
    assert!(out.contains("flaky"), "{out}");
    assert!(out.contains("Couldn't reach"), "{out}");

    // Retry (the app's button) brings it back once it can start.
    std::fs::remove_file(&flag).unwrap();
    leeway_mcp::link::retry("flaky").unwrap();
    assert!(!link.is_down());
    assert_eq!(seen.lock().unwrap().last(), Some(&State::Connected));
    assert_eq!(echo.call(&json!({"text": "again"}), &ctx.get()), Ok("echo: again".into()));
}

#[test]
fn search_tools_finds_matches_scores_them_and_names_unreachable_servers() {
    isolate();
    // Its own server name: the other tests run at the same time and write their "fake" server to the same index.
    let mut servers = stdio_servers(json!({"tools": ["echo", "image"]}));
    let spec = servers.remove("fake").unwrap();
    servers.insert("finder".into(), spec);
    servers.insert("broken".into(), json!({"command": "/nonexistent/leeway-test-server"}));
    let c = leeway_mcp::connect(&servers, &std::env::temp_dir());
    assert_eq!(c.failures.len(), 1);
    let mut r = leeway_core::plugin::Registry::default();
    c.register(&mut r, "tools").unwrap();
    leeway_mcp::search::add_search_tool(&mut r, Some(&c), &words_only());
    let search = r.tools().iter().find(|t| t.spec().name == "search_tools").unwrap().clone();
    let ctx = Ctx::new();

    let out = search.call(&json!({"query": "repeat the text"}), &ctx.get()).unwrap();
    assert!(out.contains("\n1. finder__echo (MCP server finder), match "), "{out}");
    assert!(!out.contains("finder__image"), "only good matches: {out}");
    assert!(out.contains("\"text\""), "arguments schema: {out}");
    assert!(out.contains("Couldn't reach the MCP server broken"), "{out}");

    let out = search.call(&json!({"query": "book a flight to Lisbon"}), &ctx.get()).unwrap();
    assert!(out.starts_with("No tool found."), "{out}");

    // The index on disk has the tools of the server that started and the error of the one that didn't.
    let index = leeway_mcp::search::index::load();
    let names: Vec<&str> = index.servers["finder"].tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["echo", "image"]);
    assert!(index.servers["broken"].error.is_some());
}

#[test]
fn code_mode_mcp_search() {
    isolate();
    leeway_mcp::search::set_defaults(leeway_mcp::search::Settings::from_config(&words_only()));
    let c = leeway_mcp::connect(&stdio_servers(json!({"tools": ["echo", "image"]})), &std::env::temp_dir());
    let mut r = leeway_core::plugin::Registry::default();
    c.register(&mut r, "code").unwrap();
    let te = r.environments()[0].tool_env();
    let out = bash_with(te.clone(), "mcp search repeat some text").unwrap();
    assert!(out.contains("echo"), "{out}");
    assert!(out.contains("mcp call fake echo"), "{out}");
    let out = bash_with(te, "mcp search book a flight; echo \"status $?\"").unwrap();
    assert!(out.contains("No tool found."), "{out}");
}

#[test]
fn find_skills_ranks_the_sessions_skills_and_sees_new_ones() {
    let ctx = Ctx::new();
    let dir = ctx.dir.path().join(".agents/skills");
    let write = |name: &str, front: &str| {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        std::fs::write(dir.join(name).join("SKILL.md"), format!("---\nname: {name}\n{front}\n---\nSteps.\n")).unwrap();
    };
    let source = || Arc::new(leeway_core::skills::DirSkillSource { dirs: vec![dir.clone()] });

    // No skills: no tool.
    let mut r = leeway_core::plugin::Registry::default();
    r.add_skill_source(source());
    leeway_mcp::search::skills::add_find_skills(&mut r, ctx.dir.path(), &words_only());
    assert!(r.tools().iter().all(|t| t.spec().name != "find_skills"));

    write("pdf-forms", "description: Fill in PDF forms and read their fields.");
    write("release-notes", "description: Write release notes from the commits since the last tag.");
    write("secret-pdf", "description: Sign PDF forms.\ndisable-model-invocation: true");
    let mut r = leeway_core::plugin::Registry::default();
    r.add_skill_source(source());
    leeway_mcp::search::skills::add_find_skills(&mut r, ctx.dir.path(), &words_only());
    let find = r.tools().iter().find(|t| t.spec().name == "find_skills").expect("find_skills added").clone();
    assert!(find.reads_only(&json!({})));

    let out = find.call(&json!({"query": "fill a pdf form"}), &ctx.get()).unwrap();
    assert!(out.contains("\n1. pdf-forms (project), match "), "{out}");
    assert!(out.contains("Fill in PDF forms and read their fields."), "{out}");
    assert!(out.contains("pdf-forms/SKILL.md"), "{out}");
    assert!(!out.contains("release-notes"), "only good matches: {out}");
    assert!(!out.contains("secret-pdf"), "skills hidden from the model stay hidden: {out}");

    // A skill added during the session is found on the next call.
    write("pdf-merge", "description: Merge several PDF files into one.");
    let out = find.call(&json!({"query": "pdf"}), &ctx.get()).unwrap();
    assert!(out.starts_with("2 skills match \"pdf\""), "{out}");
    assert!(out.contains("pdf-merge (project)"), "{out}");

    assert!(find
        .call(&json!({"query": "book a flight to Lisbon"}), &ctx.get())
        .unwrap()
        .starts_with("No skill found."));
    assert!(find.call(&json!({"query": " "}), &ctx.get()).is_err());

    // load_skill comes with it and gives a skill by name, including one added during the session.
    let load = r.tools().iter().find(|t| t.spec().name == "load_skill").expect("load_skill added").clone();
    assert!(load.reads_only(&json!({})));
    let out = load.call(&json!({"name": "pdf-merge"}), &ctx.get()).unwrap();
    assert!(out.starts_with("Skill pdf-merge (project), file "), "{out}");
    assert!(out.contains("Steps."), "{out}");
    let out = load.call(&json!({"name": "secret-pdf"}), &ctx.get()).unwrap();
    assert!(out.contains("can't be loaded") && !out.contains("Steps."), "{out}");
    let out = load.call(&json!({"name": "pdf"}), &ctx.get()).unwrap();
    assert!(out.starts_with("No skill named pdf. Closest: "), "{out}");
    assert!(load.call(&json!({}), &ctx.get()).is_err());

    // With both tools, the first message gives the count, not the list; without them it lists the skills.
    let block = leeway_core::agent::context_block(&words_only(), ctx.dir.path(), &r);
    assert!(block.contains("<skills>\n3 skills are available. Use find_skills"), "{block}");
    assert!(!block.contains("Fill in PDF forms"), "{block}");
    let mut plain = leeway_core::plugin::Registry::default();
    plain.add_skill_source(source());
    let block = leeway_core::agent::context_block(&words_only(), ctx.dir.path(), &plain);
    assert!(block.contains("- pdf-forms: Fill in PDF forms"), "{block}");

    // Adding again doesn't add a second copy of either tool.
    leeway_mcp::search::skills::add_find_skills(&mut r, ctx.dir.path(), &words_only());
    assert_eq!(r.tools().iter().filter(|t| t.spec().name == "load_skill").count(), 1);
    assert_eq!(r.tools().iter().filter(|t| t.spec().name == "find_skills").count(), 1);
}
