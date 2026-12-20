//! Settings > Providers: a model is sent one tiny request before it joins the model picker, and a model that
//! doesn't answer comes back with the reason.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, PluginInfo, Sink};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// An OpenAI-compatible chat endpoint that serves `good-1` only, and keeps the bodies it was sent.
fn serve(seen: Arc<Mutex<Vec<String>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut req = Vec::new();
            let mut buf = [0u8; 8192];
            // Read the head, then the body its Content-Length gives.
            loop {
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if req.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let text = String::from_utf8_lossy(&req).to_string();
            let body = text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
            seen.lock().unwrap().push(body.clone());
            let model = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["model"].as_str().map(str::to_string))
                .unwrap_or_default();
            let (status, answer) = if model == "good-1" {
                (
                    "200 OK",
                    json!({"id": "c1", "object": "chat.completion", "model": "good-1",
                        "choices": [{"index": 0, "message": {"role": "assistant", "content": "OK"}, "finish_reason": "stop"}],
                        "usage": {"prompt_tokens": 9, "completion_tokens": 1, "total_tokens": 10}})
                    .to_string(),
                )
            } else {
                ("404 Not Found", json!({"error": {"message": format!("The model `{model}` does not exist"), "type": "invalid_request_error"}}).to_string())
            };
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
        }
    });
    format!("http://{addr}/v1")
}

#[test]
fn a_model_answers_before_it_joins_the_picker() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::env::set_var("LEEWAY_MODELS_DEV_URL", "off");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"anthropic","undo_files":false}"#).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let base = serve(seen.clone());

    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(
        leeway_app::standard_registry(Vec::new),
        vec![PluginInfo { name: "none".into(), description: String::new() }],
        sink,
    );
    let call = |cmd: &str, args: Value| backend.call(cmd, args);
    let entry = json!({"type": "openai-chat", "label": "Acme", "api_base": base, "list_models": false, "models": {"good-1": {}, "gone-2": {}}});
    call("save_provider", json!({"name": "acme", "entry": entry, "key": "k-1"})).unwrap();

    let ok = call("check_model", json!({"provider": "acme", "model": "good-1"})).unwrap();
    assert_eq!(ok["ok"], true, "{ok}");
    // The check is small: no tools, a low output limit.
    let first: Value = serde_json::from_str(&seen.lock().unwrap()[0]).unwrap();
    assert!(first.get("tools").is_none_or(|t| t.as_array().is_some_and(|a| a.is_empty())), "{first}");
    let limit = first["max_tokens"].as_u64().or(first["max_completion_tokens"].as_u64()).unwrap();
    assert!(limit <= 256, "{first}");

    let gone = call("check_model", json!({"provider": "acme", "model": "gone-2"})).unwrap();
    assert_eq!(gone["ok"], false);
    let why = gone["error"].as_str().unwrap();
    assert!(why.contains("doesn't know this model") && why.contains("does not exist"), "{why}");
    // One request each: a failed check isn't retried.
    assert_eq!(seen.lock().unwrap().len(), 2);

    assert!(call("check_model", json!({"provider": "nowhere", "model": "x"}))
        .unwrap_err()
        .contains("unknown provider"));
    assert_eq!(call("check_model", json!({"provider": "acme", "model": " "})).unwrap()["ok"], false);
}
