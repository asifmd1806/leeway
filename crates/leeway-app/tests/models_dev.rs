//! Prices and sizes a provider's own list leaves out (OpenAI's gives none) come from models.dev's public catalog,
//! for the provider's own models and for a gateway serving a maker's model under its usual name.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, PluginInfo, Sink};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

const CATALOG: &str = r#"{
  "openai": {"id": "openai", "models": {
    "gpt-test-1": {"id": "gpt-test-1", "name": "GPT Test 1", "reasoning": true, "tool_call": true,
                   "modalities": {"input": ["text", "image"], "output": ["text"]},
                   "cost": {"input": 1.25, "output": 10, "cache_read": 0.125}, "limit": {"context": 400000, "output": 128000}}}},
  "anthropic": {"id": "anthropic", "models": {
    "claude-test-2": {"id": "claude-test-2", "name": "Claude Test 2", "tool_call": true,
                      "cost": {"input": 3, "output": 15, "cache_read": 0.3, "cache_write": 3.75}, "limit": {"context": 200000, "output": 64000}}}}
}"#;

/// `/api.json` is the catalog; `/v1/models` is a gateway that lists models by id only, as OpenAI's API does.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = if req.starts_with("GET /api.json") {
                CATALOG.to_string()
            } else {
                r#"{"object":"list","data":[{"id":"gpt-test-1"},{"id":"anthropic/claude-test-2"},{"id":"house-model"}]}"#.to_string()
            };
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://{addr}")
}

#[test]
fn prices_come_from_models_dev() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"anthropic","undo_files":false}"#).unwrap();
    std::env::set_var("LEEWAY_HOME", &home);
    let addr = serve();
    std::env::set_var("LEEWAY_MODELS_DEV_URL", format!("{addr}/api.json"));

    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(
        leeway_app::standard_registry(Vec::new),
        vec![PluginInfo { name: "none".into(), description: String::new() }],
        sink,
    );
    let call = |cmd: &str, args: Value| backend.call(cmd, args);
    call("save_provider", json!({"name": "gw", "entry": {"type": "openai-chat", "api_base": format!("{addr}/v1")}}))
        .unwrap();
    let list = call("provider_models", json!({"provider": "gw", "refresh": true})).unwrap();
    assert!(home.join("cache").join("models.dev.json").exists());
    let find = |id: &str| list["models"].as_array().unwrap().iter().find(|m| m["id"] == id).cloned().unwrap();

    // The maker's model under its own name, and under a gateway's maker/model name.
    let gpt = find("gpt-test-1");
    assert_eq!(gpt["price_per_million"]["input"], 1.25, "{gpt}");
    assert_eq!(gpt["price_per_million"]["output"], 10.0);
    assert_eq!(gpt["context_window"], 400000);
    assert_eq!(gpt["vision"], true);
    let claude = find("anthropic/claude-test-2");
    assert_eq!(claude["price_per_million"]["output"], 15.0, "{claude}");
    assert_eq!(claude["max_output_tokens"], 64000);
    assert!(claude["sources"].as_array().unwrap().iter().any(|s| s == "models.dev"));
    // A model nobody lists stays unpriced.
    assert!(find("house-model")["price_per_million"].is_null());
}
