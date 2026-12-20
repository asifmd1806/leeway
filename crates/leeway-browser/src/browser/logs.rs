//! What each tab's pages wrote to the console and the requests they made, kept for the agent's console and network
//! tools: the last few hundred of each, from the page and the frames and workers inside it. Cookies and
//! authorization headers are never kept.

use super::Browsers;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::VecDeque;

const MAX_CONSOLE: usize = 300;
const MAX_REQUESTS: usize = 300;
/// The most of a response body the network tool hands back.
const MAX_BODY: usize = 20_000;
/// Headers that carry sign-ins; never kept.
const SECRET_HEADERS: &[&str] = &["cookie", "set-cookie", "authorization", "proxy-authorization", "x-api-key"];

#[derive(Default)]
pub(super) struct Logs {
    console: VecDeque<String>,
    requests: VecDeque<Request>,
}

struct Request {
    id: String,
    /// The CDP session that made it (its body is read there).
    cdp: String,
    method: String,
    url: String,
    kind: String,
    status: Option<i64>,
    mime: String,
    failed: Option<String>,
    sent: Value,
    received: Value,
}

/// A request's or a response's headers, without the ones that carry sign-ins.
fn keep_headers(h: &Value) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(o) = h.as_object() {
        for (k, v) in o {
            if !SECRET_HEADERS.contains(&k.to_lowercase().as_str()) {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// A console message's arguments as one line.
fn console_line(p: &Value) -> String {
    let parts: Vec<String> = p["args"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| match &a["value"] {
            Value::String(s) => s.clone(),
            Value::Null => a["description"]
                .as_str()
                .or(a["unserializableValue"].as_str())
                .or(a["type"].as_str())
                .unwrap_or("")
                .to_string(),
            v => v.to_string(),
        })
        .collect();
    let kind = p["type"].as_str().unwrap_or("log");
    let kind = if kind == "warning" { "warn" } else { kind };
    format!("{kind}: {}", clip(&parts.join(" "), 1000))
}

impl Browsers {
    /// A Runtime, Log or Network event from a tab's page (or a frame or worker in it).
    pub(super) fn on_log(&self, cdp: &str, method: &str, p: &Value) {
        let Some(tab) = self.tab_of_cdp(cdp) else { return };
        let mut st = self.lock();
        let logs = st.logs.entry(tab).or_default();
        let say = |logs: &mut Logs, line: String| {
            if logs.console.len() >= MAX_CONSOLE {
                logs.console.pop_front();
            }
            logs.console.push_back(line);
        };
        match method {
            "Runtime.consoleAPICalled" => say(logs, console_line(p)),
            "Runtime.exceptionThrown" => {
                let d = &p["exceptionDetails"];
                let msg = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or("an error");
                say(logs, format!("error: {}", clip(msg.lines().next().unwrap_or(msg), 1000)));
            }
            "Log.entryAdded" => {
                let e = &p["entry"];
                let level = e["level"].as_str().unwrap_or("info");
                let level = if level == "warning" { "warn" } else { level };
                let url = e["url"].as_str().map(|u| format!(" ({})", clip(u, 200))).unwrap_or_default();
                say(logs, format!("{level}: {}{url}", clip(e["text"].as_str().unwrap_or(""), 1000)));
            }
            "Network.requestWillBeSent" => {
                let r = &p["request"];
                if logs.requests.len() >= MAX_REQUESTS {
                    logs.requests.pop_front();
                }
                let id = p["requestId"].as_str().unwrap_or("").to_string();
                // A redirect comes again under the same id: the new address replaces the old one.
                logs.requests.retain(|q| q.id != id);
                logs.requests.push_back(Request {
                    id,
                    cdp: cdp.to_string(),
                    method: r["method"].as_str().unwrap_or("GET").to_string(),
                    url: r["url"].as_str().unwrap_or("").to_string(),
                    kind: p["type"].as_str().unwrap_or("Other").to_string(),
                    status: None,
                    mime: String::new(),
                    failed: None,
                    sent: keep_headers(&r["headers"]),
                    received: Value::Null,
                });
            }
            "Network.responseReceived" => {
                let id = p["requestId"].as_str().unwrap_or("");
                if let Some(q) = logs.requests.iter_mut().find(|q| q.id == id) {
                    let r = &p["response"];
                    q.status = r["status"].as_i64();
                    q.mime = r["mimeType"].as_str().unwrap_or("").to_string();
                    q.received = keep_headers(&r["headers"]);
                }
            }
            "Network.loadingFailed" => {
                let id = p["requestId"].as_str().unwrap_or("");
                if let Some(q) = logs.requests.iter_mut().find(|q| q.id == id) {
                    let why = p["blockedReason"].as_str().or(p["errorText"].as_str()).unwrap_or("failed");
                    q.failed = Some(if why.contains("BLOCKED_BY_CLIENT") || why == "inspector" {
                        "blocked by the site list".into()
                    } else {
                        why.to_string()
                    });
                }
            }
            _ => {}
        }
    }

    /// The tab's console messages, oldest first (errors and warnings only with `problems`); `clear` empties it.
    pub fn console(&self, tab: &str, problems: bool, clear: bool) -> Vec<String> {
        let mut st = self.lock();
        let logs = st.logs.entry(tab.to_string()).or_default();
        let lines = logs
            .console
            .iter()
            .filter(|l| !problems || l.starts_with("error") || l.starts_with("warn") || l.starts_with("assert"))
            .cloned()
            .collect();
        if clear {
            logs.console.clear();
        }
        lines
    }

    /// The tab's requests, one line each, those whose address contains `filter` (all with an empty one).
    pub fn network(&self, tab: &str, filter: &str) -> Vec<String> {
        let st = self.lock();
        let Some(logs) = st.logs.get(tab) else { return vec![] };
        let f = filter.to_lowercase();
        logs.requests
            .iter()
            .filter(|q| f.is_empty() || q.url.to_lowercase().contains(&f))
            .map(|q| {
                let status = match (&q.failed, q.status) {
                    (Some(why), _) => format!("failed ({why})"),
                    (None, Some(s)) => s.to_string(),
                    (None, None) => "pending".into(),
                };
                format!("[{}] {} {} {} ({})", q.id, q.method, status, clip(&q.url, 300), q.kind.to_lowercase())
            })
            .collect()
    }

    /// One request in full: its headers (without sign-ins) and what came back.
    pub fn request(&self, tab: &str, id: &str) -> Result<String> {
        let id = id.trim().trim_start_matches('[').trim_end_matches(']');
        let (cdp, line, sent, received, mime) = {
            let st = self.lock();
            let q = st
                .logs
                .get(tab)
                .and_then(|l| l.requests.iter().find(|q| q.id == id))
                .ok_or_else(|| anyhow!("No request {id} in this tab's list; see browser_network."))?;
            (
                q.cdp.clone(),
                format!(
                    "{} {} → {}",
                    q.method,
                    q.url,
                    q.status.map(|s| s.to_string()).or(q.failed.clone()).unwrap_or_else(|| "pending".into())
                ),
                q.sent.clone(),
                q.received.clone(),
                q.mime.clone(),
            )
        };
        let mut out = format!(
            "{line}\n\nRequest headers (without cookies and authorization):\n{}\n",
            serde_json::to_string_pretty(&sent).unwrap_or_default()
        );
        if !received.is_null() {
            out.push_str(&format!(
                "\nResponse headers (without cookies):\n{}\n",
                serde_json::to_string_pretty(&received).unwrap_or_default()
            ));
        }
        let conn = {
            let st = self.lock();
            st.tabs.get(tab).and_then(|t| st.chromes.get(&t.chrome)).map(|c| c.conn.clone())
        };
        let Some(conn) = conn else { bail!("That browser tab is closed.") };
        match conn.call(Some(&cdp), "Network.getResponseBody", json!({"requestId": id})) {
            Ok(b) if b["base64Encoded"].as_bool() == Some(true) => {
                out.push_str(&format!(
                    "\nBody: {} bytes of {}, not text.\n",
                    b["body"].as_str().map(|s| s.len() * 3 / 4).unwrap_or(0),
                    if mime.is_empty() { "data" } else { &mime }
                ));
            }
            Ok(b) => {
                let body = b["body"].as_str().unwrap_or("");
                let mut shown = clip(body, MAX_BODY);
                if shown.len() < body.len() {
                    shown.push_str(&format!("\n(cut at {MAX_BODY} characters)"));
                }
                out.push_str(&format!("\nBody:\n{shown}\n"));
            }
            Err(_) => out.push_str(
                "\nBody: not kept (the browser keeps bodies only for a while, and not for every kind of request).\n",
            ),
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_headers_are_dropped() {
        let h =
            keep_headers(&json!({"Cookie": "a=b", "Authorization": "Bearer x", "Accept": "*/*", "set-cookie": "c=d"}));
        assert_eq!(h, json!({"Accept": "*/*"}));
    }

    #[test]
    fn console_lines_read_like_the_console() {
        let p = json!({"type": "warning", "args": [{"type": "string", "value": "low on"}, {"type": "number", "value": 3}, {"type": "object", "description": "Object"}]});
        assert_eq!(console_line(&p), "warn: low on 3 Object");
    }
}
