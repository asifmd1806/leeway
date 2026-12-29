//! Settings > Sandbox through the backend the windows share: the sandbox is off until it is turned on, on a new install
//! as on an existing one, and the policy is kept in config.json, where every session reads it.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::sync::Arc;

fn backend() -> Backend {
    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let sink: Sink = Arc::new(|_| {});
    Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink)
}

fn config(home: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(home.join("config.json")).unwrap_or_else(|_| "{}".into())).unwrap()
}

#[test]
fn sandbox_settings_live_in_config_json() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    let available = leeway_sandbox::backend().is_ok();

    // A new install: nothing in Leeway's folder yet, and the sandbox stays off.
    let b = backend();
    let info = b.call("get_app_info", json!({})).unwrap();
    assert_eq!(info["sandbox"]["status"]["available"], available);
    assert!(config(&home).get("sandbox").is_none());
    assert_eq!(info["sandbox"]["set"], false);
    assert!(info["settings"].get("sandbox").is_none());
    assert_eq!(info["settings_configured"], false);
    // A permissions-only preference (even the default mode) identifies an existing installation.
    std::fs::write(home.join("desktop.json"), r#"{"permissions":"auto"}"#).unwrap();
    assert_eq!(b.call("get_app_info", json!({})).unwrap()["settings_configured"], true);
    std::fs::remove_file(home.join("desktop.json")).unwrap();
    // A sandbox-only setting also counts, even when explicitly off.
    std::fs::write(home.join("config.json"), r#"{"sandbox":{"enabled":false}}"#).unwrap();
    assert_eq!(b.call("get_app_info", json!({})).unwrap()["settings_configured"], true);

    // An existing install keeps running commands as before, and the window shows the policy as not set.
    std::fs::write(home.join("config.json"), r#"{"bash_timeout_s": 60}"#).unwrap();
    let b = backend();
    let info = b.call("get_app_info", json!({})).unwrap();
    assert_eq!(info["sandbox"]["set"], false);
    assert!(info["settings"].get("sandbox").is_none());
    assert_eq!(info["settings_configured"], true, "config-only installation");
    // Saving other settings leaves it unset.
    b.call("save_settings", json!({"settings": {"session": {"titles": false}}, "keys": {}})).unwrap();
    assert!(config(&home).get("sandbox").is_none());

    // Turning it on writes config.json and keeps the rest; the app's own settings file doesn't hold it.
    let policy = json!({"enabled": true, "preset": "read-only", "network": {"mode": "off"}});
    let info = b.call("save_settings", json!({"settings": {"sandbox": policy}, "keys": {}})).unwrap();
    let c = config(&home);
    assert_eq!(c["bash_timeout_s"], 60);
    assert_eq!(c["sandbox"]["preset"], "read-only");
    assert_eq!(c["sandbox"]["enabled"], true);
    assert_eq!(info["sandbox"]["set"], true);
    assert_eq!(info["settings_configured"], true);
    assert_eq!(info["settings"]["sandbox"]["preset"], "read-only");
    let desktop = std::fs::read_to_string(home.join("desktop.json")).unwrap();
    assert!(!desktop.contains("sandbox"), "{desktop}");
}
