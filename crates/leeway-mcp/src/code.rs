//! Code mode: the model calls MCP tools from code instead of with one tool call each.
//!
//! With `"mcp_mode": "code"` (or a server's own `"mode": "code"`), a server's tools are not offered to the model as
//! tools, so their schemas don't fill the context. Instead Leeway starts a small HTTP endpoint on 127.0.0.1 for the
//! session, guarded by a random key, and puts an `mcp` command on bash's `PATH`:
//!
//! ```text
//! mcp servers                       the servers and their instructions
//! mcp tools [SERVER]                tool names and one-line descriptions
//! mcp search WORDS                  the tools that fit, by meaning and words (see [`crate::search`])
//! mcp schema SERVER TOOL            a tool's description and input schema
//! mcp call SERVER TOOL ['JSON'|-]   call a tool and print its text result (--json: the whole result)
//! ```
//!
//! Programs reach the same endpoint at `$LEEWAY_MCP_URL` with `Authorization: Bearer $LEEWAY_MCP_TOKEN`, so a script
//! in any language can make many calls, filter and join the results, and print only what the model needs. The first
//! message tells the model which servers are reachable this way. `"mode": "both"` keeps the direct tools as well.
//!
//! Endpoints (all answer JSON, or plain text with `format=text`):
//! `GET /v1/servers`, `GET /v1/tools[?server=S]`, `GET /v1/search?q=WORDS[&limit=N]`, `GET /v1/tool?server=S&tool=T`,
//! `POST /v1/call?server=S&tool=T` with the arguments object as the body. A call answers 200 with
//! `{"isError": false, "text", "content", "structuredContent"}`, 422 when the tool reports an error, 400 for bad
//! arguments, 404 for an unknown tool, 502 when the server fails and 504 when it does not answer in time.

use crate::client::CallError;
use crate::tool::McpTool;
use leeway_core::eval::Environment;
use leeway_core::tool::{Tool, ToolEnv};
use leeway_providers::chatgpt::{query_params, random_token};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// A server reachable in code mode.
#[derive(Clone, Debug)]
pub struct ServerInfo {
    pub name: String,
    pub instructions: Option<String>,
}

struct Shared {
    /// Each tool, and whether it is also offered directly.
    tools: Vec<(Arc<McpTool>, bool)>,
    servers: Vec<ServerInfo>,
    token: String,
    port: u16,
}

/// The running code-mode endpoint and its `mcp` command. Registered as an [`Environment`]: it describes itself in the
/// first message and gives bash its variables and `PATH` entry. Stops when dropped.
pub struct CodeMode {
    shared: Arc<Shared>,
    dir: PathBuf,
    stop: Arc<AtomicBool>,
}

/// The `mcp` command: a bash script that talks to the endpoint with curl.
pub const SHIM: &str = r#"#!/usr/bin/env bash
# mcp: call the tools of Leeway's MCP servers (MCP code mode). `mcp help` explains.
set -u
if [ -z "${LEEWAY_MCP_URL:-}" ] || [ -z "${LEEWAY_MCP_TOKEN:-}" ]; then
  echo "mcp: MCP code mode is not on in this session (LEEWAY_MCP_URL is not set)" >&2; exit 2
fi
if ! command -v curl >/dev/null 2>&1; then
  echo "mcp: curl is needed; or call \$LEEWAY_MCP_URL over HTTP from a script (see mcp help)" >&2; exit 2
fi
enc() { local LC_ALL=C s=$1 o= c i; for ((i=0; i<${#s}; i++)); do c=${s:i:1}
  case $c in [a-zA-Z0-9._~-]) o+=$c ;; *) printf -v c '%%%02X' "'$c"; o+=$c ;; esac; done; printf %s "$o"; }
fmt=text
args=()
for a in "$@"; do case $a in --json) fmt=json ;; *) args+=("$a") ;; esac; done
set -- "${args[@]+"${args[@]}"}"
req() { # METHOD PATH [stdin-body]
  local out code body
  if [ "$1" = POST ]; then
    out=$(curl -sS -X POST -H "Authorization: Bearer $LEEWAY_MCP_TOKEN" -H "Content-Type: application/json" \
      --data-binary @- -w $'\n%{http_code}' "$LEEWAY_MCP_URL$2") || { echo "mcp: could not reach Leeway at $LEEWAY_MCP_URL" >&2; exit 3; }
  else
    out=$(curl -sS -H "Authorization: Bearer $LEEWAY_MCP_TOKEN" -w $'\n%{http_code}' "$LEEWAY_MCP_URL$2") \
      || { echo "mcp: could not reach Leeway at $LEEWAY_MCP_URL" >&2; exit 3; }
  fi
  code=${out##*$'\n'}; body=${out%$'\n'*}
  case $code in
    200) printf '%s\n' "$body" ;;
    422) printf '%s\n' "$body"; exit 1 ;;
    *) printf '%s\n' "$body" >&2; exit 2 ;;
  esac
}
cmd=${1:-help}; shift || true
case $cmd in
  servers) req GET "/v1/servers?format=$fmt" ;;
  tools) if [ $# -ge 1 ]; then req GET "/v1/tools?server=$(enc "$1")&format=$fmt"; else req GET "/v1/tools?format=$fmt"; fi ;;
  search) [ $# -ge 1 ] || { echo "usage: mcp search WORDS" >&2; exit 2; }
    req GET "/v1/search?q=$(enc "$*")&format=$fmt" ;;
  schema) [ $# -ge 2 ] || { echo "usage: mcp schema SERVER TOOL" >&2; exit 2; }
    req GET "/v1/tool?server=$(enc "$1")&tool=$(enc "$2")&format=$fmt" ;;
  call) [ $# -ge 2 ] || { echo "usage: mcp call SERVER TOOL ['{\"arg\": ...}' | -]" >&2; exit 2; }
    path="/v1/call?server=$(enc "$1")&tool=$(enc "$2")&format=$fmt"
    if [ "${3:-}" = - ]; then req POST "$path"; else printf '%s' "${3:-{\}}" | req POST "$path"; fi ;;
  help|-h|--help) cat <<'EOF'
mcp servers                        the MCP servers and their instructions
mcp tools [SERVER]                 tool names and one-line descriptions
mcp search WORDS                   the tools that fit WORDS, by meaning and words, with a match score
mcp schema SERVER TOOL             a tool's description and input schema
mcp call SERVER TOOL ['JSON' | -]  call a tool with a JSON object of arguments (- reads it from stdin);
                                   prints the text result, exit status 1 when the tool reports an error
--json                             print JSON instead of text (for call: content, structuredContent, isError)
From a program: POST $LEEWAY_MCP_URL/v1/call?server=S&tool=T with header
"Authorization: Bearer $LEEWAY_MCP_TOKEN" and the arguments as the JSON body.
EOF
  ;;
  *) echo "mcp: unknown command $cmd (try mcp help)" >&2; exit 2 ;;
esac
"#;

impl CodeMode {
    /// Start the endpoint for `tools` (each with whether it is also a direct tool) and write the `mcp` command.
    pub fn start(tools: Vec<(Arc<McpTool>, bool)>, servers: Vec<ServerInfo>) -> std::io::Result<CodeMode> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let token = random_token().map_err(std::io::Error::other)?;
        let used: Vec<&str> = tools.iter().map(|(t, _)| t.server()).collect();
        let servers = servers.into_iter().filter(|s| used.contains(&s.name.as_str())).collect();
        let dir = std::env::temp_dir().join(format!("leeway-mcp-{}-{port}", std::process::id()));
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin)?;
        let shim = bin.join("mcp");
        std::fs::write(&shim, SHIM)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
            std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))?;
        }
        let shared = Arc::new(Shared { tools, servers, token, port });
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (shared, stop) = (shared.clone(), stop.clone());
            std::thread::Builder::new().name("leeway-mcp-code".into()).spawn(move || {
                for s in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(s) = s else { continue };
                    let shared = shared.clone();
                    let _ = std::thread::Builder::new().name("leeway-mcp-call".into()).spawn(move || serve(s, &shared));
                }
            })?;
        }
        Ok(CodeMode { shared, dir, stop })
    }

    /// The endpoint's address, `http://127.0.0.1:PORT`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.shared.port)
    }

    /// The key requests must carry as `Authorization: Bearer KEY`.
    pub fn token(&self) -> &str {
        &self.shared.token
    }

    /// The folder holding the `mcp` command.
    pub fn bin_dir(&self) -> PathBuf {
        self.dir.join("bin")
    }
}

impl Drop for CodeMode {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.shared.port).into(), Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn first_line(s: &str, max: usize) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.chars().count() > max {
        line.chars().take(max).collect::<String>() + "…"
    } else {
        line.to_string()
    }
}

impl Environment for CodeMode {
    fn name(&self) -> &str {
        "mcp-code"
    }

    fn prepare(&self, _workdir: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn describes_mcp(&self) -> bool {
        true
    }

    fn describe(&self) -> Option<String> {
        let sh = &self.shared;
        let mut rows = vec![];
        for s in &sh.servers {
            let mine: Vec<&(Arc<McpTool>, bool)> = sh.tools.iter().filter(|(t, _)| t.server() == s.name).collect();
            let direct = mine.iter().any(|(_, d)| *d);
            let mut row = format!(
                "- {} ({} tool{}{})",
                s.name,
                mine.len(),
                if mine.len() == 1 { "" } else { "s" },
                if direct { ", also offered as tools" } else { "" }
            );
            if let Some(i) = s.instructions.as_deref().map(|i| first_line(i, 300)).filter(|i| !i.is_empty()) {
                row.push_str(&format!(": {i}"));
            }
            rows.push(row);
        }
        Some(format!(
            "MCP code mode: call the tools of these MCP servers from bash with the `mcp` command, or over HTTP from a \
             script. When a task takes several calls, write one script that makes them and filters or joins the \
             results: only what it prints comes back to you.\n{}\n  mcp tools [SERVER]               tool names and \
             one-line descriptions\n  mcp search WORDS                 the tools that fit a task, with a match score\n  mcp schema SERVER TOOL           a tool's description and input schema\n  mcp \
             call SERVER TOOL ['JSON'|-]  call it with a JSON object of arguments (- reads stdin); prints the text \
             result, exit status 1 when the tool reports an error; --json prints the whole result\n  From a program: \
             POST $LEEWAY_MCP_URL/v1/call?server=SERVER&tool=TOOL with header \"Authorization: Bearer \
             $LEEWAY_MCP_TOKEN\" and the arguments as the JSON body; the answer is {{\"isError\", \"text\", \
             \"content\", \"structuredContent\"}}.",
            rows.join("\n")
        ))
    }

    fn tool_env(&self) -> ToolEnv {
        ToolEnv {
            vars: vec![("LEEWAY_MCP_URL".into(), self.url()), ("LEEWAY_MCP_TOKEN".into(), self.shared.token.clone())],
            path: vec![self.bin_dir()],
        }
    }
}

// ------------------------------------------------------------------ the endpoint

struct Reply {
    status: u16,
    body: String,
    json: bool,
}

fn text(status: u16, body: impl Into<String>) -> Reply {
    Reply { status, body: body.into(), json: false }
}

fn json_reply(status: u16, v: &Value) -> Reply {
    Reply { status, body: serde_json::to_string_pretty(v).unwrap_or_default(), json: true }
}

/// A failure, as text or as `{"error": ...}`.
fn fail(status: u16, msg: &str, as_text: bool) -> Reply {
    if as_text {
        text(status, format!("mcp: {msg}"))
    } else {
        json_reply(status, &json!({"error": msg}))
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn serve(stream: TcpStream, sh: &Shared) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let mut r = BufReader::new(&stream);
    let mut line = String::new();
    if r.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let (mut len, mut host, mut auth, mut origin) = (0usize, String::new(), String::new(), false);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        let Some((k, v)) = h.split_once(':') else {
            continue;
        };
        let v = v.trim().to_string();
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.parse().unwrap_or(0),
            "host" => host = v,
            "authorization" => auth = v,
            "origin" => origin = true,
            _ => {}
        }
    }
    let q = query_params(&target);
    let as_text = q.get("format").map(String::as_str) == Some("text");
    let reply = if len > 32 << 20 {
        fail(413, "the request is too large", as_text)
    } else if host != format!("127.0.0.1:{}", sh.port) && host != format!("localhost:{}", sh.port) {
        fail(403, "requests must come from this computer", as_text) // a page rebinding a name to 127.0.0.1
    } else if origin {
        fail(403, "browsers may not call this endpoint", as_text)
    } else if !constant_time_eq(auth.strip_prefix("Bearer ").unwrap_or("").as_bytes(), sh.token.as_bytes()) {
        fail(401, "missing or wrong key (Authorization: Bearer $LEEWAY_MCP_TOKEN)", as_text)
    } else {
        let mut body = vec![0u8; len];
        if r.read_exact(&mut body).is_err() {
            return;
        }
        let path = target.split('?').next().unwrap_or("");
        route(sh, &method, path, &q, &body, as_text)
    };
    let ctype = if reply.json { "application/json" } else { "text/plain; charset=utf-8" };
    let reason = match reply.status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        422 => "Unprocessable Content",
        502 => "Bad Gateway",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    let mut w = &stream;
    let _ = w.write_all(
        format!(
            "HTTP/1.1 {} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            reply.status,
            reply.body.len()
        )
        .as_bytes(),
    );
    let _ = w.write_all(reply.body.as_bytes());
    let _ = w.flush();
}

fn find<'a>(sh: &'a Shared, server: &str, tool: &str) -> Result<&'a Arc<McpTool>, String> {
    if let Some((t, _)) = sh.tools.iter().find(|(t, _)| t.server() == server && t.remote_name() == tool) {
        return Ok(t);
    }
    if !sh.servers.iter().any(|s| s.name == server) {
        let names: Vec<&str> = sh.servers.iter().map(|s| s.name.as_str()).collect();
        return Err(format!("no MCP server {server:?} in code mode; servers: {}", names.join(", ")));
    }
    Err(format!("{server} has no tool {tool:?}; `mcp tools {server}` lists them"))
}

fn route(
    sh: &Shared,
    method: &str,
    path: &str,
    q: &std::collections::HashMap<String, String>,
    body: &[u8],
    as_text: bool,
) -> Reply {
    let server = q.get("server").map(String::as_str);
    match (method, path) {
        ("GET", "/v1/servers") => {
            if as_text {
                let rows: Vec<String> = sh
                    .servers
                    .iter()
                    .map(|s| {
                        let n = sh.tools.iter().filter(|(t, _)| t.server() == s.name).count();
                        let mut row = format!("{} ({n} tools)", s.name);
                        if let Some(i) = &s.instructions {
                            row.push_str(&format!("\n  {}", i.trim().replace('\n', "\n  ")));
                        }
                        row
                    })
                    .collect();
                text(200, rows.join("\n"))
            } else {
                let list: Vec<Value> = sh
                    .servers
                    .iter()
                    .map(|s| {
                        json!({"name": s.name, "instructions": s.instructions,
                               "tools": sh.tools.iter().filter(|(t, _)| t.server() == s.name).count()})
                    })
                    .collect();
                json_reply(200, &json!(list))
            }
        }
        ("GET", "/v1/tools") => {
            if let Some(s) = server {
                if !sh.servers.iter().any(|x| x.name == s) {
                    return fail(404, &format!("no MCP server {s:?} in code mode"), as_text);
                }
            }
            let mine: Vec<&Arc<McpTool>> =
                sh.tools.iter().map(|(t, _)| t).filter(|t| server.is_none_or(|s| t.server() == s)).collect();
            if as_text {
                let rows: Vec<String> = mine
                    .iter()
                    .map(|t| {
                        let d = t.definition()["description"].as_str().unwrap_or("");
                        let d = first_line(d, 160);
                        if d.is_empty() {
                            format!("{} {}", t.server(), t.remote_name())
                        } else {
                            format!("{} {}: {d}", t.server(), t.remote_name())
                        }
                    })
                    .collect();
                text(200, rows.join("\n"))
            } else {
                let list: Vec<Value> = mine.iter().map(|t| describe_tool(t)).collect();
                json_reply(200, &json!(list))
            }
        }
        ("GET", "/v1/search") => {
            let Some(words) = q.get("q").map(|w| w.trim()).filter(|w| !w.is_empty()) else {
                return fail(400, "give q, the words to search for", as_text);
            };
            let mut settings = crate::search::current_defaults();
            if let Some(l) = q.get("limit").and_then(|l| l.parse::<usize>().ok()) {
                settings.limit = l.clamp(1, 50);
            }
            let entries: Vec<crate::search::Entry> = sh
                .tools
                .iter()
                .filter_map(|(t, _)| crate::search::Entry::of_definition(t.server(), t.definition(), "mcp"))
                .collect();
            let r = crate::search::search(&entries, words, &settings, &crate::search::model(&settings.model));
            if as_text {
                text(200, crate::search::render(&r))
            } else {
                json_reply(200, &serde_json::to_value(&r).unwrap_or_default())
            }
        }
        ("GET", "/v1/tool") => {
            let (Some(s), Some(name)) = (server, q.get("tool")) else {
                return fail(400, "give server and tool", as_text);
            };
            match find(sh, s, name) {
                Err(e) => fail(404, &e, as_text),
                Ok(t) if as_text => {
                    let d = describe_tool(t);
                    let mut out = format!("{} {}", t.server(), t.remote_name());
                    if let Some(desc) = d["description"].as_str().filter(|x| !x.is_empty()) {
                        out.push_str(&format!("\n{}", desc.trim()));
                    }
                    out.push_str(&format!(
                        "\ninput schema:\n{}",
                        serde_json::to_string_pretty(&d["inputSchema"]).unwrap_or_default()
                    ));
                    if !d["outputSchema"].is_null() {
                        out.push_str(&format!(
                            "\noutput schema (structuredContent):\n{}",
                            serde_json::to_string_pretty(&d["outputSchema"]).unwrap_or_default()
                        ));
                    }
                    text(200, out)
                }
                Ok(t) => json_reply(200, &describe_tool(t)),
            }
        }
        ("POST", "/v1/call") => {
            let mut args: Value = if body.iter().all(u8::is_ascii_whitespace) {
                json!({})
            } else {
                match serde_json::from_slice(body) {
                    Ok(v) => v,
                    Err(e) => {
                        return fail(
                            400,
                            &format!("the arguments are not valid JSON ({e}); nothing was called"),
                            as_text,
                        )
                    }
                }
            };
            // The body may also be {"server", "tool", "arguments"}.
            let (s, name) = match (server, q.get("tool")) {
                (Some(s), Some(t)) => (s.to_string(), t.clone()),
                _ => {
                    let s = args["server"].as_str().map(str::to_string);
                    let t = args["tool"].as_str().map(str::to_string);
                    match (s, t) {
                        (Some(s), Some(t)) => {
                            args = args.get("arguments").cloned().unwrap_or(json!({}));
                            (s, t)
                        }
                        _ => return fail(400, "give server and tool", as_text),
                    }
                }
            };
            let t = match find(sh, &s, &name) {
                Ok(t) => t,
                Err(e) => return fail(404, &e, as_text),
            };
            if let Some(problem) = leeway_core::tool::invalid_arguments(&t.spec(), &args) {
                return fail(400, &problem, as_text);
            }
            match t.call_raw(&args, None) {
                Ok(result) => {
                    let is_error = result["isError"].as_bool() == Some(true);
                    let status = if is_error { 422 } else { 200 };
                    let txt = result_text(&result);
                    if as_text {
                        text(status, txt)
                    } else {
                        json_reply(
                            status,
                            &json!({"isError": is_error, "text": txt, "content": result.get("content").cloned().unwrap_or(json!([])),
                                    "structuredContent": result.get("structuredContent").cloned().unwrap_or(Value::Null)}),
                        )
                    }
                }
                Err(CallError::Timeout) => fail(
                    504,
                    &format!("{s} {name}: no answer within {}s; the call was cancelled", t.timeout().as_secs()),
                    as_text,
                ),
                Err(e) => fail(502, &format!("{s} {name}: {e}"), as_text),
            }
        }
        (_, "/v1/servers" | "/v1/tools" | "/v1/tool" | "/v1/call") => fail(405, "wrong method", as_text),
        _ => fail(404, "unknown address; `mcp help` lists what there is", as_text),
    }
}

fn describe_tool(t: &McpTool) -> Value {
    let d = t.definition();
    json!({
        "server": t.server(),
        "name": t.remote_name(),
        "title": d.get("title").or_else(|| d.pointer("/annotations/title")).cloned().unwrap_or(Value::Null),
        "description": d.get("description").cloned().unwrap_or(json!("")),
        "inputSchema": d.get("inputSchema").cloned().unwrap_or(json!({"type": "object", "properties": {}})),
        "outputSchema": d.get("outputSchema").cloned().unwrap_or(Value::Null),
    })
}

/// The text of a `tools/call` result: its text parts, resource texts and links; other content is named, not
/// inlined. With no text, the structured content as JSON.
pub fn result_text(result: &Value) -> String {
    let mut parts = vec![];
    for c in result.get("content").and_then(Value::as_array).into_iter().flatten() {
        match c["type"].as_str().unwrap_or("") {
            "text" => parts.push(c["text"].as_str().unwrap_or("").to_string()),
            "resource" => {
                let r = &c["resource"];
                let uri = r["uri"].as_str().unwrap_or("");
                match r["text"].as_str() {
                    Some(t) => parts.push(format!("[resource {uri}]\n{t}")),
                    None => parts.push(format!("[resource {uri}: binary; --json shows it]")),
                }
            }
            "resource_link" => parts.push(format!(
                "[resource link {} {}]",
                c["name"].as_str().unwrap_or(""),
                c["uri"].as_str().unwrap_or("")
            )),
            kind => {
                let mime = c["mimeType"].as_str().unwrap_or("");
                let size = c["data"].as_str().map(|d| d.len() * 3 / 4).unwrap_or(0);
                parts
                    .push(format!("[{kind} {mime}, about {size} bytes; --json shows it as base64]").replace("  ", " "));
            }
        }
    }
    if parts.is_empty() {
        if let Some(s) = result.get("structuredContent").filter(|s| !s.is_null()) {
            return serde_json::to_string_pretty(s).unwrap_or_default();
        }
    }
    parts.join("\n")
}
