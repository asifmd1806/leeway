//! OpenRouter's model list: a long gateway catalog in its own shape, listed on its provider page.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, PluginInfo, Sink};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

// A local stand-in for OpenRouter and models.dev: each request's path picks its answer.
fn serve(route: impl Fn(&str) -> (u16, String) + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (code, body) = route(&path);
            let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://{addr}")
}

fn model(id: &str, i: usize) -> Value {
    json!({
        "id": id, "canonical_slug": id, "hugging_face_id": "", "name": format!("Model {i}"), "created": 1_760_000_000 + i as i64,
        "description": "A model.", "context_length": 128000,
        "architecture": {"modality": "text+image->text", "input_modalities": ["text", "image"], "output_modalities": ["text"], "tokenizer": "Other", "instruct_type": null},
        "pricing": {"prompt": "0.000001", "completion": "0.000002", "request": "0", "image": "0", "web_search": "0", "internal_reasoning": "0", "input_cache_read": "0.0000001"},
        "top_provider": {"context_length": 128000, "max_completion_tokens": 16384, "is_moderated": false},
        "per_request_limits": null,
        "supported_parameters": ["tools", "tool_choice", "reasoning", "include_reasoning", "max_tokens", "temperature"],
        "default_parameters": {}
    })
}

#[test]
fn openrouter_lists_its_catalog() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    let makers =
        ["anthropic", "openai", "google", "x-ai", "deepseek", "qwen", "mistralai", "meta-llama", "cohere", "nvidia"];
    let mut data: Vec<Value> = (0..320).map(|i| model(&format!("{}/model-{i}", makers[i % makers.len()]), i)).collect();
    let mut auto = model("openrouter/auto", 999);
    auto["pricing"] = json!({"prompt": "-1", "completion": "-1"});
    data.push(auto);
    let pages = [
        json!({"data": data[..200], "total_count": 321, "links": {"next": "/api/v1/models?offset=200&limit=200"}})
            .to_string(),
        json!({"data": data[200..], "total_count": 321, "links": {"next": null}}).to_string(),
    ];
    let dev = json!({"openrouter": {"models": {"anthropic/claude-x": {"id": "anthropic/claude-x", "name": "Claude X", "limit": {"context": 200000, "output": 64000}, "cost": {"input": 3, "output": 15}}, "openai/gpt-x": {"id": "openai/gpt-x", "name": "GPT X"}}}}).to_string();
    let keyed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let k = keyed.clone();
    let host = serve(move |path| match path {
        "/models.dev.json" => (200, dev.clone()),
        _ if !k.load(std::sync::atomic::Ordering::SeqCst) => {
            (401, json!({"error": {"message": "No auth credentials found", "code": 401}}).to_string())
        }
        "/api/v1/models" => (200, pages[0].clone()),
        p if p.starts_with("/api/v1/models?offset=200") => (200, pages[1].clone()),
        _ => (404, "{}".into()),
    });
    std::env::set_var("LEEWAY_MODELS_DEV_URL", format!("{host}/models.dev.json"));
    std::env::set_var("OPENROUTER_API_KEY", "test-key");
    std::fs::write(
        home.join("config.json"),
        serde_json::to_string(
            &json!({"provider": "anthropic", "providers": {"openrouter": {"api_base": format!("{host}/api/v1")}}}),
        )
        .unwrap(),
    )
    .unwrap();

    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(
        leeway_app::standard_registry(Vec::new),
        vec![PluginInfo { name: "none".into(), description: String::new() }],
        sink,
    );

    // Without a key OpenRouter won't list its models: the page shows models.dev's list for it, and why.
    keyed.store(false, std::sync::atomic::Ordering::SeqCst);
    let list = backend.call("provider_models", json!({"provider": "openrouter", "refresh": true})).unwrap();
    let ids: Vec<&str> = list["models"].as_array().unwrap().iter().filter_map(|m| m["id"].as_str()).collect();
    assert!(ids.contains(&"anthropic/claude-x") && ids.contains(&"openai/gpt-x"), "{ids:?}");
    assert!(list["error"].as_str().is_some_and(|e| e.contains("401")), "{}", list["error"]);

    // With a key, every page of the catalog.
    keyed.store(true, std::sync::atomic::Ordering::SeqCst);
    let list = backend.call("provider_models", json!({"provider": "openrouter", "refresh": true})).unwrap();
    assert!(list["error"].is_null(), "{}", list["error"]);
    let models = list["models"].as_array().unwrap();
    assert_eq!(models.iter().filter(|m| m["sources"][0] == "api").count(), 321);
    assert!(models.iter().any(|m| m["id"] == "nvidia/model-319"));
}
