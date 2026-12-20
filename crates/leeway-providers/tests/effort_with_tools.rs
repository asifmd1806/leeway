//! Chat Completions with function tools and reasoning effort, against a stand-in server that refuses the pair the
//! way OpenAI's newer models do.
#![allow(clippy::unwrap_used)]

use leeway_core::item::Item;
use leeway_core::provider::{Delta, Provider, ProviderError, Request, StreamSink};
use leeway_core::tool::ToolSpec;
use leeway_core::Config;
use leeway_providers::{chat, http};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

const REFUSAL: &str =
    "{\"error\":{\"message\":\"error, status code: 400, status: , message: process error: Function tools \
with reasoning_effort are not supported for gpt-6.1-sol in /v1/chat/completions. To use function tools, use \
/v1/responses or set reasoning_effort to 'none'.\",\"type\":\"invalid_request_error\"}}";

/// What the stand-in server does with each address.
#[derive(Clone, Copy)]
enum Gateway {
    /// Serves the Responses API.
    WithResponses,
    /// Has no Responses API (404 there).
    ChatOnly,
    /// Its Responses API is busy (429).
    ResponsesBusy,
}

/// (path, body) of each request the server received.
type Log = Arc<Mutex<Vec<(String, Value)>>>;

fn reply(s: &mut std::net::TcpStream, status: &str, ctype: &str, body: &str) {
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn serve(gateway: Gateway) -> (String, Log) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let log: Log = Arc::default();
    let log2 = log.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut buf = vec![0; len];
            r.read_exact(&mut buf).unwrap();
            let body: Value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
            log2.lock().unwrap().push((path.clone(), body.clone()));
            let stream = body["stream"] == true;
            if path.ends_with("/chat/completions") {
                if body["reasoning_effort"] != "none" && !body["tools"].as_array().unwrap().is_empty() {
                    reply(&mut s, "400 Bad Request", "application/json", REFUSAL);
                } else if stream {
                    reply(&mut s, "200 OK", "text/event-stream",
                          "data: {\"choices\":[{\"delta\":{\"content\":\"from chat\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
                } else {
                    reply(&mut s, "200 OK", "application/json",
                          "{\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"from chat\"},\"finish_reason\":\"stop\"}]}");
                }
            } else if path.ends_with("/responses") {
                match gateway {
                    Gateway::ChatOnly => reply(&mut s, "404 Not Found", "application/json", "{\"error\":{\"message\":\"invalid url\"}}"),
                    Gateway::ResponsesBusy => reply(&mut s, "429 Too Many Requests", "application/json", "{\"error\":{\"message\":\"slow down\"}}"),
                    Gateway::WithResponses if stream => reply(&mut s, "200 OK", "text/event-stream",
                        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"from responses\"}\n\n\
                         event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"from responses\"}]}]}}\n\n"),
                    Gateway::WithResponses => reply(&mut s, "200 OK", "application/json",
                        "{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"from responses\"}]}]}"),
                }
            } else {
                reply(&mut s, "404 Not Found", "text/plain", "");
            }
        }
    });
    (format!("http://{addr}/v1"), log)
}

fn config(base: &str, model: &str) -> Config {
    http::set_api_key("LEEWAY_TEST_EFFORT_KEY", Some("k".into()));
    Config {
        model: model.into(),
        api_base: Some(base.into()),
        api_key_env: Some("LEEWAY_TEST_EFFORT_KEY".into()),
        reasoning_effort: Some("high".into()),
        request_max_retries: 0,
        ..Config::default()
    }
}

fn tools() -> Vec<ToolSpec> {
    vec![ToolSpec { name: "bash".into(), description: "Run a command".into(), parameters: json!({"type": "object"}) }]
}

fn text(r: &leeway_core::Response) -> String {
    r.items.iter().filter_map(|i| if let Item::Assistant { text } = i { Some(text.as_str()) } else { None }).collect()
}

/// The paths asked for since the last look, with the effort each chat call sent.
fn take(log: &Log) -> Vec<String> {
    log.lock()
        .unwrap()
        .drain(..)
        .map(|(p, b)| match b.get("reasoning_effort").and_then(Value::as_str) {
            Some(e) => format!("{} effort={e}", p.trim_start_matches("/v1")),
            None => p.trim_start_matches("/v1").to_string(),
        })
        .collect()
}

#[test]
fn moves_to_the_responses_api_and_keeps_the_effort() {
    let (base, log) = serve(Gateway::WithResponses);
    let cfg = config(&base, "model-a");
    let p = chat::Chat::new(&cfg);
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    let r = p.complete(&req).unwrap();
    assert_eq!(text(&r), "from responses");
    assert_eq!(take(&log), ["/chat/completions effort=high", "/responses"]);

    // The next call, from a new provider for the same address and model, goes straight to the Responses API.
    let r = chat::Chat::new(&cfg).complete(&req).unwrap();
    assert_eq!(text(&r), "from responses");
    assert_eq!(take(&log), ["/responses"]);
}

#[test]
fn the_responses_call_keeps_the_effort() {
    let (base, log) = serve(Gateway::WithResponses);
    let cfg = config(&base, "model-b");
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    chat::Chat::new(&cfg).complete(&req).unwrap();
    let sent = log.lock().unwrap().clone();
    assert_eq!(sent[1].1["reasoning"], json!({"effort": "high"}));
    assert_eq!(sent[1].1["tools"][0]["name"], "bash");
}

#[test]
fn turns_effort_off_where_there_is_no_responses_api() {
    let (base, log) = serve(Gateway::ChatOnly);
    let cfg = config(&base, "model-c");
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    let r = chat::Chat::new(&cfg).complete(&req).unwrap();
    assert_eq!(text(&r), "from chat");
    assert_eq!(take(&log), ["/chat/completions effort=high", "/responses", "/chat/completions effort=none"]);

    let r = chat::Chat::new(&cfg).complete(&req).unwrap();
    assert_eq!(text(&r), "from chat");
    assert_eq!(take(&log), ["/chat/completions effort=none"]);
}

#[test]
fn a_busy_responses_api_is_reported_and_not_remembered() {
    let (base, log) = serve(Gateway::ResponsesBusy);
    let cfg = config(&base, "model-d");
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    let e = chat::Chat::new(&cfg).complete(&req).unwrap_err();
    assert!(matches!(e, ProviderError::Http { status: 429, .. }), "{e:?}");
    assert_eq!(take(&log), ["/chat/completions effort=high", "/responses"]);
    chat::Chat::new(&cfg).complete(&req).unwrap_err();
    assert_eq!(take(&log), ["/chat/completions effort=high", "/responses"]);
}

#[test]
fn without_tools_the_effort_goes_to_chat_completions() {
    let (base, log) = serve(Gateway::WithResponses);
    let cfg = config(&base, "model-e");
    let items = vec![Item::user_text("hi")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let r = chat::Chat::new(&cfg).complete(&req).unwrap();
    assert_eq!(text(&r), "from chat");
    assert_eq!(take(&log), ["/chat/completions effort=high"]);
}

fn stream(p: &dyn Provider, req: &Request<'_>) -> (Result<leeway_core::Response, ProviderError>, String) {
    let mut seen = String::new();
    let mut on = |d: Delta| {
        if let Delta::Text(t) = d {
            seen.push_str(&t);
        }
    };
    let cancel = AtomicBool::new(false);
    let mut sink = StreamSink { on_delta: &mut on, cancel: &cancel };
    let r = p.stream(req, &mut sink);
    (r, seen)
}

#[test]
fn streams_through_the_responses_api() {
    let (base, log) = serve(Gateway::WithResponses);
    let cfg = config(&base, "model-f");
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    let (r, seen) = stream(&chat::Chat::new(&cfg), &req);
    assert_eq!(text(&r.unwrap()), "from responses");
    assert_eq!(seen, "from responses");
    assert_eq!(take(&log), ["/chat/completions effort=high", "/responses"]);
}

#[test]
fn streams_with_effort_off_where_there_is_no_responses_api() {
    let (base, log) = serve(Gateway::ChatOnly);
    let cfg = config(&base, "model-g");
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    let (r, seen) = stream(&chat::Chat::new(&cfg), &req);
    assert_eq!(text(&r.unwrap()), "from chat");
    assert_eq!(seen, "from chat");
    assert_eq!(take(&log), ["/chat/completions effort=high", "/responses", "/chat/completions effort=none"]);
}
