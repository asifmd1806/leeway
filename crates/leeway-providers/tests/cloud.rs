//! The cloud providers against local stand-ins: Bedrock signed and with an API key, Vertex with Google credentials,
//! Azure OpenAI with an API key.
#![allow(clippy::unwrap_used)]

use leeway_core::item::Item;
use leeway_core::provider::{Delta, Provider, Request, StreamSink};
use leeway_core::Config;
use leeway_providers::{azure, bedrock, http, vertex};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

#[derive(Default, Debug)]
struct Seen {
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, k: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
    }
}

/// Answer one request per entry of `replies` (content type, body), in order; returns the base URL and what came in.
fn serve_many(replies: Vec<(&'static str, Vec<u8>)>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(vec![]));
    let seen2 = seen.clone();
    std::thread::spawn(move || {
        for (content_type, body) in replies {
            let (mut s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut got = Seen::default();
            r.read_line(&mut got.line).unwrap();
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let (k, v) = line.trim_end().split_once(':').unwrap();
                if k.eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse().unwrap();
                }
                got.headers.push((k.to_string(), v.trim().to_string()));
            }
            got.body = vec![0; len];
            r.read_exact(&mut got.body).unwrap();
            seen2.lock().unwrap().push(got);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            for piece in body.chunks(11) {
                let _ = s.write_all(piece);
                let _ = s.flush();
            }
        }
    });
    (format!("http://{addr}"), seen)
}

fn serve(content_type: &'static str, body: Vec<u8>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    serve_many(vec![(content_type, body)])
}

fn frame(event: &str, payload: &Value) -> Vec<u8> {
    let mut headers = vec![];
    for (k, v) in [(":event-type", event), (":content-type", "application/json"), (":message-type", "event")] {
        headers.push(k.len() as u8);
        headers.extend(k.as_bytes());
        headers.push(7);
        headers.extend((v.len() as u16).to_be_bytes());
        headers.extend(v.as_bytes());
    }
    let p = payload.to_string().into_bytes();
    let total = 16 + headers.len() + p.len();
    let mut out = vec![];
    out.extend((total as u32).to_be_bytes());
    out.extend((headers.len() as u32).to_be_bytes());
    out.extend([0u8; 4]);
    out.extend(headers);
    out.extend(p);
    out.extend([0u8; 4]);
    out
}

fn config(url: String, key_env: &str) -> Config {
    let mut c = Config { model: "us.anthropic.claude-test-v1:0".into(), api_base: Some(url), ..Config::default() };
    c.extra.insert("bedrock".into(), json!({"region": "eu-west-1", "api_key_env": key_env}));
    c
}

#[test]
fn signed_converse_call() {
    let reply = json!({
        "output": {"message": {"role": "assistant", "content": [{"text": "hi there"}]}},
        "stopReason": "end_turn",
        "usage": {"inputTokens": 3, "outputTokens": 2}
    });
    let (url, seen) = serve("application/json", reply.to_string().into_bytes());
    // Credentials come from the environment; this test binary is the only reader of these variables.
    std::env::set_var("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE");
    std::env::set_var("AWS_SECRET_ACCESS_KEY", "secret");
    std::env::set_var("AWS_SESSION_TOKEN", "token");
    let cfg = config(url, "LEEWAY_TEST_NO_BEDROCK_KEY");
    let items = vec![Item::user_text("hello")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let r = bedrock::Bedrock::new(&cfg).complete(&req).unwrap();
    assert_eq!(r.items, vec![Item::Assistant { text: "hi there".into() }]);
    let all = seen.lock().unwrap();
    let s = &all[0];
    assert!(s.line.starts_with("POST /model/us.anthropic.claude-test-v1%3A0/converse "), "{}", s.line);
    let auth = s.header("authorization").unwrap();
    assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"), "{auth}");
    assert!(auth.contains("/eu-west-1/bedrock/aws4_request"), "{auth}");
    assert_eq!(s.header("x-amz-security-token"), Some("token"));
    let sent: Value = serde_json::from_slice(&s.body).unwrap();
    assert_eq!(sent["messages"][0]["content"][0]["text"], "hello");
    assert!(sent.get("model").is_none());
}

#[test]
fn streamed_call_with_an_api_key() {
    let mut body = vec![];
    body.extend(frame("messageStart", &json!({"role": "assistant"})));
    body.extend(frame("contentBlockDelta", &json!({"contentBlockIndex": 0, "delta": {"text": "Hel"}})));
    body.extend(frame("contentBlockDelta", &json!({"contentBlockIndex": 0, "delta": {"text": "lo"}})));
    body.extend(frame("contentBlockStop", &json!({"contentBlockIndex": 0})));
    body.extend(frame("messageStop", &json!({"stopReason": "end_turn"})));
    body.extend(frame("metadata", &json!({"usage": {"inputTokens": 4, "outputTokens": 1}})));
    let (url, seen) = serve("application/vnd.amazon.eventstream", body);
    http::set_api_key("LEEWAY_TEST_BEDROCK_KEY", Some("bedrock-key".into()));
    let cfg = config(url, "LEEWAY_TEST_BEDROCK_KEY");
    let items = vec![Item::user_text("hello")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let mut deltas = vec![];
    let mut on = |d: Delta| deltas.push(d);
    let cancel = AtomicBool::new(false);
    let mut sink = StreamSink { on_delta: &mut on, cancel: &cancel };
    let r = bedrock::Bedrock::new(&cfg).stream(&req, &mut sink).unwrap();
    assert_eq!(r.items, vec![Item::Assistant { text: "Hello".into() }]);
    assert_eq!(r.usage.output_tokens, 1);
    assert_eq!(deltas, vec![Delta::Text("Hel".into()), Delta::Text("lo".into())]);
    let all = seen.lock().unwrap();
    let s = &all[0];
    assert!(s.line.contains("/converse-stream "), "{}", s.line);
    assert_eq!(s.header("authorization"), Some("Bearer bedrock-key"));
}

fn sse(events: &[Value]) -> Vec<u8> {
    events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap_or("message")))
        .collect::<String>()
        .into_bytes()
}

#[test]
fn vertex_claude_with_google_credentials() {
    let token = json!({"access_token": "ya29.test", "expires_in": 3600}).to_string().into_bytes();
    let stream = sse(&[
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 5, "output_tokens": 0}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hi"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 1}}),
        json!({"type": "message_stop"}),
    ]);
    let (url, seen) = serve_many(vec![("application/json", token), ("text/event-stream", stream)]);
    let dir = std::env::temp_dir().join(format!("leeway-vertex-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let adc = dir.join("adc.json");
    let creds = json!({"type": "authorized_user", "client_id": "id", "client_secret": "secret", "refresh_token": "rt",
        "token_uri": format!("{url}/token")});
    std::fs::write(&adc, creds.to_string()).unwrap();
    std::env::set_var("GOOGLE_APPLICATION_CREDENTIALS", &adc);
    let mut cfg = Config { model: "claude-opus-5-5".into(), api_base: Some(url), ..Config::default() };
    cfg.extra.insert("vertex".into(), json!({"project": "proj", "region": "us-east5"}));
    let items = vec![Item::user_text("hello")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let mut deltas = vec![];
    let mut on = |d: Delta| deltas.push(d);
    let cancel = AtomicBool::new(false);
    let mut sink = StreamSink { on_delta: &mut on, cancel: &cancel };
    let r = vertex::Vertex::new(&cfg).stream(&req, &mut sink).unwrap();
    assert_eq!(r.items, vec![Item::Assistant { text: "Hi".into() }]);
    let all = seen.lock().unwrap();
    assert!(String::from_utf8_lossy(&all[0].body).contains("refresh_token=rt"));
    assert!(
        all[1].line.starts_with(
            "POST /v1/projects/proj/locations/us-east5/publishers/anthropic/models/claude-opus-5-5:streamRawPredict "
        ),
        "{}",
        all[1].line
    );
    assert_eq!(all[1].header("authorization"), Some("Bearer ya29.test"));
    let sent: Value = serde_json::from_slice(&all[1].body).unwrap();
    assert_eq!(sent["anthropic_version"], "vertex-2023-10-16");
    assert!(sent.get("model").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn azure_responses_with_an_api_key() {
    let reply = json!({"status": "completed", "output": [{"type": "message", "content": [{"type": "output_text", "text": "ok"}]}],
        "usage": {"input_tokens": 2, "output_tokens": 1}});
    let (url, seen) = serve("application/json", reply.to_string().into_bytes());
    http::set_api_key("LEEWAY_TEST_AZURE_KEY", Some("az-key".into()));
    let mut cfg = Config { model: "my-deployment".into(), ..Config::default() };
    cfg.extra.insert("azure".into(), json!({"endpoint": url, "api_key_env": "LEEWAY_TEST_AZURE_KEY"}));
    let items = vec![Item::user_text("hello")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let r = azure::Azure::new(&cfg).complete(&req).unwrap();
    assert_eq!(r.items, vec![Item::Assistant { text: "ok".into() }]);
    let all = seen.lock().unwrap();
    assert!(all[0].line.starts_with("POST /openai/v1/responses "), "{}", all[0].line);
    assert_eq!(all[0].header("api-key"), Some("az-key"));
    let sent: Value = serde_json::from_slice(&all[0].body).unwrap();
    assert_eq!(sent["model"], "my-deployment");
}
