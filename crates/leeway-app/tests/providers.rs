//! Settings > Providers through the backend the windows share: the providers with their services and key
//! variables, a provider's models with their details, and the subagent tiers saved from the app.

use leeway_app::{Backend, PluginInfo, Sink};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

/// Answer every request with `body`, the way an OpenAI-compatible `/models` does.
fn serve(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://{addr}/v1")
}

#[test]
fn providers_models_and_tiers() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_MODELS_DEV_URL", "off");
    std::fs::create_dir_all(&home).unwrap();
    let base = serve(
        r#"{"object":"list","data":[
            {"id":"small-1","context_length":32000,"pricing":{"prompt":"0.0000001","completion":"0.0000004"}},
            {"id":"big-2","context_length":200000,"supported_parameters":["tools","reasoning"]}
        ]}"#,
    );
    std::fs::write(
        home.join("config.json"),
        serde_json::to_string(&json!({
            "provider": "anthropic",
            "providers": {"local": {"type": "openai-chat", "label": "Test server", "api_base": base,
                                    "models": {"big-2": {"max_output_tokens": 8000}}}}
        }))
        .unwrap(),
    )
    .unwrap();

    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(leeway_app::standard_registry(Vec::new), vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);

    let info = call("get_app_info", json!({})).unwrap();
    let find = |name: &str| info["providers"].as_array().unwrap().iter().find(|p| p["name"] == name).cloned().unwrap();
    // Presets carry their own service name and key variable.
    let groq = find("groq");
    assert_eq!(groq["label"], "Groq");
    assert_eq!(groq["key_env"], "GROQ_API_KEY");
    assert_eq!(groq["auth"], "key");
    assert_eq!(groq["lists_models"], true);
    let local = find("local");
    assert_eq!(local["label"], "Test server");
    assert_eq!(local["custom"], true);
    assert_eq!(find("chatgpt")["auth"], "account");
    // No tier is set: each falls back to the session's own model.
    assert_eq!(info["tiers"].as_array().unwrap().len(), 3);
    assert_eq!(info["tiers"][0]["tier"], "fast");
    assert_eq!(info["tiers"][0]["assigned"], false);
    assert_eq!(info["tiers"][2]["label"], "Deep thinking");

    // The custom provider's list comes from its API, merged with what config.json says.
    let list = call("provider_models", json!({"provider": "local"})).unwrap();
    assert!(list["error"].is_null(), "{list}");
    assert!(list["fetched_at"].as_f64().is_some());
    let big = list["models"].as_array().unwrap().iter().find(|m| m["id"] == "big-2").cloned().unwrap();
    assert_eq!(big["context_window"], 200000);
    assert_eq!(big["max_output_tokens"], 8000);
    assert_eq!(big["reasoning"], true);
    let small = list["models"].as_array().unwrap().iter().find(|m| m["id"] == "small-1").cloned().unwrap();
    assert_eq!(small["price_per_million"]["input"], 0.1);

    // Anthropic with no key: the built-in list, and why the fetch didn't happen.
    std::env::remove_var("ANTHROPIC_API_KEY");
    let list = call("provider_models", json!({"provider": "anthropic", "refresh": true})).unwrap();
    assert!(list["error"].as_str().unwrap().contains("ANTHROPIC_API_KEY"));
    assert!(list["models"].as_array().unwrap().iter().any(|m| m["id"] == "claude-opus-5-5" && m["context_window"] == 1_000_000));
    assert!(call("provider_models", json!({"provider": "nowhere"})).unwrap_err().contains("unknown provider"));

    // Tiers picked in the app are saved with the settings and offered in the message box.
    let mut settings = info["settings"].clone();
    settings["model_tiers"] = json!({"fast": "local/small-1", "deep": {"model": "anthropic/claude-opus-5-5", "reasoning_effort": "high"}});
    let info = call("save_settings", json!({"settings": settings})).unwrap();
    assert_eq!(info["tiers"][0]["provider"], "local");
    assert_eq!(info["tiers"][0]["model"], "small-1");
    assert_eq!(info["tiers"][0]["assigned"], true);
    assert_eq!(info["tiers"][1]["assigned"], false);
    assert_eq!(info["effective"]["model_tiers"]["deep"]["reasoning_effort"], "high");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let opened = call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    let values: Vec<&str> = opened["models"].as_array().unwrap().iter().map(|m| m["value"].as_str().unwrap()).collect();
    assert!(values.contains(&"local/small-1"), "{values:?}");

    // A provider the person added themselves can be the default model: Settings saves it.
    let mut settings = info["settings"].clone();
    settings["provider"] = json!("local");
    settings["model"] = json!("big-2");
    let info = call("save_settings", json!({"settings": settings})).unwrap();
    assert_eq!(info["settings"]["provider"], "local");
    assert_eq!(info["settings"]["model"], "big-2");
    assert_eq!(info["effective"]["provider"], "local");
    assert_eq!(info["effective"]["model"], "big-2");
    // A provider nobody added is still refused.
    let mut settings = info["settings"].clone();
    settings["provider"] = json!("nowhere");
    assert!(call("save_settings", json!({"settings": settings})).unwrap_err().contains("unknown provider"));
}
