//! Settings > Default model: when nobody picked a provider and Leeway's own default can't be used, new sessions start
//! with a provider the person added, so Settings never offers one they don't have.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, PluginInfo, Sink};
use serde_json::{json, Value};
use std::sync::Arc;

#[test]
fn an_unpicked_default_follows_the_provider_added() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::env::set_var("LEEWAY_MODELS_DEV_URL", "off");
    std::env::remove_var("OPENAI_API_KEY");
    std::fs::create_dir_all(&home).unwrap();
    let config = json!({"undo_files": false, "providers": {
        "local": {"type": "openai-chat", "label": "Local", "api_base": "http://127.0.0.1:9/v1", "picker": ["coder-30b", "scout"]}
    }});
    std::fs::write(home.join("config.json"), config.to_string()).unwrap();
    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(
        leeway_app::standard_registry(Vec::new),
        vec![PluginInfo { name: "none".into(), description: String::new() }],
        sink,
    );
    let info = backend.call("get_app_info", json!({})).unwrap();
    assert_eq!(info["effective"]["provider"], "local", "{}", info["effective"]);
    assert_eq!(info["effective"]["model"], "coder-30b");

    // Picking the provider with the model left empty starts with its first picker model, not another API's default.
    let mut s: Value = info["settings"].clone();
    s["provider"] = json!("local");
    s["model"] = Value::Null;
    backend.call("save_settings", json!({"settings": s, "keys": {}})).unwrap();
    let info = backend.call("get_app_info", json!({})).unwrap();
    assert_eq!(
        (info["effective"]["provider"].as_str(), info["effective"]["model"].as_str()),
        (Some("local"), Some("coder-30b"))
    );

    // A provider picked in config.json stands, added or not.
    let mut config = config;
    config["provider"] = json!("anthropic");
    std::fs::write(home.join("config.json"), config.to_string()).unwrap();
    backend.call("save_settings", json!({"settings": {}, "keys": {}})).unwrap();
    let info = backend.call("get_app_info", json!({})).unwrap();
    assert_eq!(info["effective"]["provider"], "anthropic", "{}", info["effective"]);
}
