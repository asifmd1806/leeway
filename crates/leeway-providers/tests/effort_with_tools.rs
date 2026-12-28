//! Chat Completions with function tools and reasoning effort, against a stand-in server that refuses the pair the
//! way OpenAI's newer models do.
#![allow(clippy::unwrap_used)]

use leeway_core::item::Item;
use leeway_core::provider::{Delta, Provider, ProviderError, Request, StreamSink};
use leeway_core::tool::ToolSpec;
use leeway_core::Config;
use leeway_providers::{azure, chat, http};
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
    /// A non-capability-related Responses failure must not trigger de-escalation.
    ResponsesHttpFailure(u16),
    /// A 200 response carrying a terminal error event rather than a transport-level HTTP status.
    ResponsesSseFailure(&'static str),
    /// An unrelated initial Chat rejection.
    ChatHttpFailure(u16),
    /// The no-effort attempt itself fails; the route must not be cached.
    FailedNoEffort,
    /// A streamed Chat error follows already-emitted text or reasoning.
    ChatLateError { reasoning: bool },
    /// A streamed Responses error follows already-emitted text or reasoning.
    ResponsesLateError { reasoning: bool },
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
            let mut auth = String::new();
            let mut api_key = String::new();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("authorization") {
                        auth = value.trim().to_string();
                    } else if name.eq_ignore_ascii_case("api-key") {
                        api_key = value.trim().to_string();
                    }
                }
            }
            let mut buf = vec![0; len];
            r.read_exact(&mut buf).unwrap();
            let body: Value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
            log2.lock().unwrap().push((path.clone(), body.clone()));
            let stream = body["stream"] == true;
            if path.starts_with("/openai/") {
                assert_eq!(api_key, "k");
                assert!(auth.is_empty());
            } else {
                assert_eq!(auth, "Bearer k");
            }
            if path.ends_with("/chat/completions") {
                if let Gateway::ChatHttpFailure(status) = gateway {
                    reply(&mut s, &format!("{status} Error"), "application/json", "{\"error\":\"unrelated failure\"}");
                } else if body["reasoning_effort"] != "none" && !body["tools"].as_array().unwrap().is_empty() {
                    if let Gateway::ChatLateError { reasoning } = gateway {
                        assert!(stream);
                        let kind = if reasoning { "reasoning_content" } else { "content" };
                        let delta = json!({"choices": [{"delta": {(kind): "partial"}}]});
                        let error = json!({"error": {"type": "invalid_request_error", "message": "reasoning_effort with tools is unsupported"}});
                        reply(&mut s, "200 OK", "text/event-stream", &format!("data: {delta}\n\ndata: {error}\n\n"));
                    } else {
                        reply(&mut s, "400 Bad Request", "application/json", REFUSAL);
                    }
                } else if matches!(gateway, Gateway::FailedNoEffort) {
                    reply(&mut s, "400 Bad Request", "application/json", "{\"error\":\"effort off also failed\"}");
                } else if stream {
                    reply(&mut s, "200 OK", "text/event-stream",
                          "data: {\"choices\":[{\"delta\":{\"content\":\"from chat\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
                } else {
                    reply(&mut s, "200 OK", "application/json",
                          "{\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"from chat\"},\"finish_reason\":\"stop\"}]}");
                }
            } else if path.ends_with("/responses") {
                match gateway {
                    Gateway::ChatOnly | Gateway::FailedNoEffort => reply(&mut s, "404 Not Found", "application/json", "{\"error\":{\"message\":\"invalid url\"}}"),
                    Gateway::ResponsesBusy => reply(&mut s, "429 Too Many Requests", "application/json", "{\"error\":{\"message\":\"slow down\"}}"),
                    Gateway::ResponsesHttpFailure(status) => reply(&mut s, &format!("{status} Error"), "application/json", "{\"error\":\"request failed\"}"),
                    Gateway::ResponsesSseFailure(code) => {
                        assert!(stream);
                        let error = json!({"type": "error", "code": code, "message": "request failed"});
                        reply(&mut s, "200 OK", "text/event-stream", &format!("data: {error}\n\n"));
                    }
                    Gateway::ResponsesLateError { reasoning } => {
                        assert!(stream);
                        let kind = if reasoning { "response.reasoning_text.delta" } else { "response.output_text.delta" };
                        let delta = json!({"type": kind, "delta": "partial"});
                        let error = json!({"type": "error", "code": "invalid_request_error", "message": "invalid response"});
                        reply(&mut s, "200 OK", "text/event-stream", &format!("data: {delta}\n\ndata: {error}\n\n"));
                    }
                    Gateway::ChatLateError { .. } | Gateway::ChatHttpFailure(_) => panic!("must not switch to Responses"),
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

fn azure_config(base: &str, model: &str) -> Config {
    let mut cfg = config(base.trim_end_matches("/v1"), model);
    cfg.extra.insert("azure".into(), json!({"api": "chat"}));
    cfg
}

fn collect_deltas(p: &dyn Provider, req: &Request<'_>) -> (Result<leeway_core::Response, ProviderError>, Vec<Delta>) {
    let mut deltas = vec![];
    let mut on = |d| deltas.push(d);
    let cancel = AtomicBool::new(false);
    let mut sink = StreamSink { on_delta: &mut on, cancel: &cancel };
    let result = p.stream(req, &mut sink);
    (result, deltas)
}

#[test]
fn cache_is_shared_by_both_transports_but_only_for_matching_address_model_and_request() {
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    for (gateway, expected_route, expected_text) in [
        (Gateway::WithResponses, "/responses", "from responses"),
        (Gateway::ChatOnly, "/chat/completions effort=none", "from chat"),
    ] {
        let (base, log) = serve(gateway);
        let cfg = config(&base, "shared");
        let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
        let (result, seen) = stream(&chat::Chat::new(&cfg), &req);
        assert_eq!(text(&result.unwrap()), expected_text);
        assert_eq!(seen, expected_text);
        assert_eq!(take(&log).last().map(String::as_str), Some(expected_route));
        assert_eq!(text(&chat::Chat::new(&cfg).complete(&req).unwrap()), expected_text);
        assert_eq!(take(&log), [expected_route]);

        let no_tools = Request { tools: &[], ..req };
        assert_eq!(text(&chat::Chat::new(&cfg).complete(&no_tools).unwrap()), "from chat");
        assert_eq!(take(&log), ["/chat/completions effort=high"]);
        let mut no_effort = cfg.clone();
        no_effort.reasoning_effort = Some("none".into());
        let no_effort_req = Request { config: &no_effort, ..req };
        let (result, seen) = stream(&chat::Chat::new(&no_effort), &no_effort_req);
        assert_eq!(text(&result.unwrap()), "from chat");
        assert_eq!(seen, "from chat");
        assert_eq!(take(&log), ["/chat/completions effort=none"]);
        let other = config(&base, "different-model");
        let other_req = Request { config: &other, ..req };
        chat::Chat::new(&other).complete(&other_req).unwrap();
        assert_eq!(take(&log).first().map(String::as_str), Some("/chat/completions effort=high"));
        let (other_base, other_log) = serve(gateway);
        let other_address = config(&other_base, "shared");
        let other_req = Request { config: &other_address, ..req };
        chat::Chat::new(&other_address).complete(&other_req).unwrap();
        assert_eq!(take(&other_log).first().map(String::as_str), Some("/chat/completions effort=high"));
    }
}

#[test]
fn authorization_payment_and_retryable_failures_do_not_lower_effort_or_cache_a_route() {
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    for status in [401, 402, 403, 408, 409, 429, 500, 503] {
        let (base, log) = serve(Gateway::ResponsesHttpFailure(status));
        let cfg = config(&base, "errors");
        let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
        let p = chat::Chat::new(&cfg);
        let e = p.complete(&req).unwrap_err();
        assert_eq!(e.status(), Some(status));
        assert_eq!(take(&log), ["/chat/completions effort=high", "/responses"]);
        let (r, deltas) = collect_deltas(&p, &req);
        assert_eq!(r.unwrap_err().status(), Some(status));
        assert!(deltas.is_empty());
        assert_eq!(take(&log), ["/chat/completions effort=high", "/responses"]);
    }
}

#[test]
fn failed_no_effort_attempt_is_terminal_and_not_cached() {
    let (base, log) = serve(Gateway::FailedNoEffort);
    let cfg = config(&base, "no-effort-failed");
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    let p = chat::Chat::new(&cfg);
    for stream_call in [false, true] {
        let result = if stream_call { stream(&p, &req).0 } else { p.complete(&req) };
        assert_eq!(result.unwrap_err().status(), Some(400));
        assert_eq!(take(&log), ["/chat/completions effort=high", "/responses", "/chat/completions effort=none"]);
    }
}

#[test]
fn late_stream_errors_never_replay_text_or_reasoning_through_a_different_route() {
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    for reasoning in [false, true] {
        for (gateway, attempts) in [
            (Gateway::ChatLateError { reasoning }, vec!["/chat/completions effort=high"]),
            (Gateway::ResponsesLateError { reasoning }, vec!["/chat/completions effort=high", "/responses"]),
        ] {
            let (base, log) = serve(gateway);
            let cfg = config(&base, "late");
            let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
            let (result, deltas) = collect_deltas(&chat::Chat::new(&cfg), &req);
            assert_eq!(result.unwrap_err().status(), Some(400));
            let partial = if reasoning { Delta::Reasoning("partial".into()) } else { Delta::Text("partial".into()) };
            assert_eq!(deltas, [partial]);
            assert_eq!(take(&log), attempts);
        }
    }
}

#[test]
fn cancelled_before_streaming_does_not_start_an_attempt() {
    let (base, log) = serve(Gateway::WithResponses);
    let cfg = config(&base, "cancelled");
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    let cancel = AtomicBool::new(true);
    let mut sink = StreamSink { on_delta: &mut |_| panic!("cancelled call emitted"), cancel: &cancel };
    assert!(matches!(chat::Chat::new(&cfg).stream(&req, &mut sink), Err(ProviderError::Cancelled)));
    assert!(take(&log).is_empty());
}

#[test]
fn azure_chat_uses_only_fixed_chat_endpoint_and_never_caches_the_compatibility_route() {
    let (base, log) = serve(Gateway::WithResponses);
    let cfg = azure_config(&base, "blue-azure");
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
    let p = azure::Azure::new(&cfg);
    assert_eq!(text(&p.complete(&req).unwrap()), "from chat");
    assert_eq!(take(&log), ["/openai/v1/chat/completions effort=high", "/openai/v1/chat/completions effort=none"]);
    let (r, seen) = stream(&p, &req);
    assert_eq!(text(&r.unwrap()), "from chat");
    assert_eq!(seen, "from chat");
    assert_eq!(take(&log), ["/openai/v1/chat/completions effort=high", "/openai/v1/chat/completions effort=none"]);
}

#[test]
fn azure_chat_does_not_replay_an_emitted_stream() {
    for reasoning in [false, true] {
        let (base, log) = serve(Gateway::ChatLateError { reasoning });
        let cfg = azure_config(&base, "azure-late");
        let items = vec![Item::user_text("hi")];
        let tools = tools();
        let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
        let (r, deltas) = collect_deltas(&azure::Azure::new(&cfg), &req);
        assert_eq!(r.unwrap_err().status(), Some(400));
        let partial = if reasoning { Delta::Reasoning("partial".into()) } else { Delta::Text("partial".into()) };
        assert_eq!(deltas, [partial]);
        assert_eq!(take(&log), ["/openai/v1/chat/completions effort=high"]);
    }
}

#[test]
fn unrelated_initial_chat_errors_never_trigger_compatibility_fallback() {
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    for status in [400, 401, 429, 503] {
        let (base, log) = serve(Gateway::ChatHttpFailure(status));
        let cfg = config(&base, "unrelated");
        let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
        let p = chat::Chat::new(&cfg);
        assert_eq!(p.complete(&req).unwrap_err().status(), Some(status));
        assert_eq!(take(&log), ["/chat/completions effort=high"]);
        assert_eq!(stream(&p, &req).0.unwrap_err().status(), Some(status));
        assert_eq!(take(&log), ["/chat/completions effort=high"]);
    }
}

#[test]
fn responses_sse_access_and_transient_errors_keep_original_error_without_downgrading() {
    let items = vec![Item::user_text("hi")];
    let tools = tools();
    for code in [
        "authentication_error",
        "permission_error",
        "invalid_api_key",
        "insufficient_quota",
        "rate_limit_exceeded",
        "server_error",
    ] {
        let (base, log) = serve(Gateway::ResponsesSseFailure(code));
        let cfg = config(&base, "sse-error");
        let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s" };
        let (result, deltas) = collect_deltas(&chat::Chat::new(&cfg), &req);
        let error = result.unwrap_err();
        assert!(error.body().contains(code));
        assert!(deltas.is_empty());
        assert_eq!(take(&log), ["/chat/completions effort=high", "/responses"]);
    }
}
