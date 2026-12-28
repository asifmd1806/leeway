//! Streaming against a local stand-in server that replays recorded event streams.
#![allow(clippy::unwrap_used)]

use leeway_core::item::Item;
use leeway_core::provider::{Delta, Provider, ProviderError, Request, StreamSink};
use leeway_core::Config;
use leeway_providers::{anthropic, chat, http, responses};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Received {
    body: String,
    headers: Vec<(String, String)>,
}

/// Serve one request with `body` as an event stream; returns the base URL and the request it received.
fn serve(body: &'static str, delay_ms: u64) -> (String, Arc<Mutex<Received>>) {
    serve_as(body, "text/event-stream", delay_ms)
}

fn serve_as(body: &'static str, content_type: &'static str, delay_ms: u64) -> (String, Arc<Mutex<Received>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let got = Arc::new(Mutex::new(Received::default()));
    let got2 = got.clone();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut len = 0usize;
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            assert_ne!(r.read_line(&mut line).unwrap(), 0, "incomplete request headers");
            if line == "\r\n" {
                break;
            }
            if let Some((key, value)) = line.split_once(':') {
                let key = key.trim().to_ascii_lowercase();
                let value = value.trim().to_string();
                if key == "content-length" {
                    len = value.parse().unwrap();
                }
                headers.push((key, value));
            }
        }
        let mut buf = vec![0; len];
        r.read_exact(&mut buf).unwrap();
        *got2.lock().unwrap() = Received { body: String::from_utf8_lossy(&buf).into(), headers };
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n");
        for chunk in body.split_inclusive("\n\n") {
            let _ = s.write_all(chunk.as_bytes());
            let _ = s.flush();
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
    });
    (format!("http://{addr}/v1"), got)
}

fn run(p: &dyn Provider, cfg: &Config) -> (Result<leeway_core::Response, ProviderError>, Vec<Delta>) {
    let items = vec![Item::user_text("hi")];
    let req = Request { system: "sys", items: &items, tools: &[], config: cfg, session_id: "s" };
    let mut seen = vec![];
    let mut on = |d: Delta| seen.push(d);
    let cancel = AtomicBool::new(false);
    let mut sink = StreamSink { on_delta: &mut on, cancel: &cancel };
    let r = p.stream(&req, &mut sink);
    (r, seen)
}

fn texts(d: &[Delta]) -> String {
    d.iter().filter_map(|d| if let Delta::Text(t) = d { Some(t.as_str()) } else { None }).collect()
}

#[test]
fn responses_stream() {
    let (url, got) = serve(
        "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{}}\n\n\
         event: response.reasoning_summary_text.delta\ndata: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"plan\"}\n\n\
         event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Hel\"}\n\n\
         event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"lo\"}\n\n\
         event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hello\"}]},{\"type\":\"function_call\",\"call_id\":\"c1\",\"name\":\"bash\",\"arguments\":\"{}\"}],\"usage\":{\"input_tokens\":10,\"output_tokens\":2}}}\n\n",
        5,
    );
    http::set_api_key("LEEWAY_TEST_STREAM_KEY", Some("k".into()));
    let cfg = Config { api_base: Some(url), api_key_env: Some("LEEWAY_TEST_STREAM_KEY".into()), ..Config::default() };
    let (r, d) = run(&responses::Responses::new(&cfg), &cfg);
    let r = r.unwrap();
    assert_eq!(texts(&d), "Hello");
    assert!(d.contains(&Delta::Reasoning("plan".into())));
    assert_eq!(r.items.len(), 2);
    assert_eq!(r.usage.input_tokens, 10);
    let sent: serde_json::Value = serde_json::from_str(&got.lock().unwrap().body).unwrap();
    assert_eq!(sent["stream"], true);
    let received = got.lock().unwrap();
    assert!(received.headers.iter().any(|(k, v)| k == "session_id" && v == "s"));
    assert!(received.headers.iter().any(|(k, v)| k == "authorization" && v == "Bearer k"));
    http::set_api_key("LEEWAY_TEST_STREAM_KEY", None);
}

#[test]
fn responses_complete_and_stream_share_case_insensitive_header_overrides() {
    let (complete_url, complete_got) = serve_as(
        r#"{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"ok"}]}]}"#,
        "application/json",
        0,
    );
    let (stream_url, stream_got) = serve(
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n\
         data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"ok\"}]}]}}\n\n",
        0,
    );
    let key = "LEEWAY_TEST_RESPONSES_HEADER_PARITY_KEY";
    http::set_api_key(key, Some("fixture-default".into()));
    let mut cfg = Config {
        api_base: Some(complete_url),
        api_key_env: Some(key.into()),
        request_timeout_s: 30,
        headers: [
            ("authorization".into(), "Bearer fixture-override".into()),
            ("SESSION_ID".into(), "gateway-session".into()),
            ("X-Team".into(), "fixture".into()),
        ]
        .into(),
        ..Config::default()
    };
    let items = vec![Item::user_text("hi")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let complete = responses::Responses::new(&cfg).complete(&req);
    cfg.api_base = Some(stream_url);
    let (stream, deltas) = run(&responses::Responses::new(&cfg), &cfg);
    http::set_api_key(key, None);
    assert_eq!(complete.unwrap().items, stream.unwrap().items);
    assert_eq!(texts(&deltas), "ok");
    for (request, is_stream) in [(complete_got, false), (stream_got, true)] {
        let request = request.lock().unwrap();
        let values =
            |name: &str| request.headers.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str()).collect::<Vec<_>>();
        // Exactly one value survives, even when casing differs.
        assert_eq!(values("authorization"), ["Bearer fixture-override"]);
        assert_eq!(values("session_id"), ["gateway-session"]);
        assert_eq!(values("x-team"), ["fixture"]);
        let body: serde_json::Value = serde_json::from_str(&request.body).unwrap();
        assert_eq!(body["prompt_cache_key"], "s"); // header override is not a body mutation
        assert_eq!(body.get("stream").and_then(serde_json::Value::as_bool), is_stream.then_some(true));
    }
}

#[test]
fn responses_stream_failure_is_reported() {
    let (url, _) = serve(
        "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"rate_limit_exceeded\",\"message\":\"slow\"}}}\n\n",
        0,
    );
    let cfg = Config { api_base: Some(url), ..Config::default() };
    let (r, _) = run(&responses::Responses::new(&cfg), &cfg);
    let e = r.unwrap_err();
    assert!(e.retryable(), "{e}");
}

#[test]
fn chat_stream_with_tool_calls() {
    let (url, got) = serve(
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"Lo\"}}]}\n\n\
         data: {\"choices\":[{\"delta\":{\"content\":\"oking\"}}]}\n\n\
         data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"comm\"}}]}}]}\n\n\
         data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"and\\\":\\\"ls\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n\
         data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3}}\n\n\
         data: [DONE]\n\n",
        5,
    );
    let cfg = Config { api_base: Some(url), provider: "openai-chat".into(), ..Config::default() };
    let (r, d) = run(&chat::Chat::new(&cfg), &cfg);
    let r = r.unwrap();
    assert_eq!(texts(&d), "Looking");
    assert_eq!(r.items[0], Item::Assistant { text: "Looking".into() });
    assert_eq!(
        r.items[1],
        Item::ToolCall { call_id: "call_a".into(), name: "bash".into(), arguments: "{\"command\":\"ls\"}".into() }
    );
    assert_eq!(r.usage.input_tokens, 7);
    let sent: serde_json::Value = serde_json::from_str(&got.lock().unwrap().body).unwrap();
    assert_eq!(sent["stream_options"]["include_usage"], true);
}

#[test]
fn anthropic_stream_with_thinking_and_tools() {
    let (url, _) = serve(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"cache_read_input_tokens\":100,\"output_tokens\":1}}}\n\n\
         event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n\
         event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hmm\"}}\n\n\
         event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig\"}}\n\n\
         event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
         event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n\
         event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"On it.\"}}\n\n\
         event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n\
         event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"bash\",\"input\":{}}}\n\n\
         event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"command\\\": \\\"pwd\"}}\n\n\
         event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"}\"}}\n\n\
         event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}\n\n\
         event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":30}}\n\n\
         event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        2,
    );
    http::set_api_key("LEEWAY_TEST_ANTHROPIC_KEY", Some("k".into()));
    let cfg = Config {
        api_base: Some(url),
        provider: "anthropic".into(),
        api_key_env: Some("LEEWAY_TEST_ANTHROPIC_KEY".into()),
        ..Config::default()
    };
    let (r, d) = run(&anthropic::Anthropic::new(&cfg), &cfg);
    let r = r.unwrap();
    assert_eq!(texts(&d), "On it.");
    assert!(d.contains(&Delta::Reasoning("hmm".into())));
    assert_eq!(r.items.len(), 3);
    assert!(
        matches!(&r.items[0], Item::Reasoning { data, .. } if data["signature"] == "sig" && data["thinking"] == "hmm")
    );
    assert!(matches!(&r.items[2], Item::ToolCall { arguments, .. } if arguments.contains("pwd")));
    assert_eq!(r.usage.output_tokens, 30);
    assert_eq!(r.usage.cached_tokens, 100);
}

#[test]
fn cancel_stops_a_silent_stream() {
    let (url, _) = serve("data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n", 3000);
    let cfg = Config { api_base: Some(url), ..Config::default() };
    let items = vec![Item::user_text("hi")];
    let req = Request { system: "s", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        c2.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let mut on = |_d: Delta| {};
    let mut sink = StreamSink { on_delta: &mut on, cancel: &cancel };
    let t0 = std::time::Instant::now();
    let r = chat::Chat::new(&cfg).stream(&req, &mut sink);
    assert!(matches!(r, Err(ProviderError::Cancelled)));
    assert!(t0.elapsed().as_millis() < 2000);
}
