//! Settings > Logs & telemetry through the backend: the level and days kept are saved and normalized, the window's
//! own errors land in the app log, and the info names the log folder.

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::sync::Arc;

#[test]
fn log_settings_are_saved_and_the_windows_errors_are_logged() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::remove_var("LEEWAY_LOG");
    std::fs::create_dir_all(&home).unwrap();
    leeway_app::settings::DesktopSettings::load(&home).logs.start_log("test", false);

    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let sink: Sink = Arc::new(|_: Value| {});
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    let info = call("get_app_info", json!({})).unwrap();
    assert_eq!(info["settings"]["logs"], json!({"level": "info", "keep_days": 14}));
    assert_eq!(info["logs_dir"], home.join("logs").display().to_string());

    // A level the app doesn't know falls back to info; days are kept within 1..=365.
    let info = call("save_settings", json!({"settings": {"logs": {"level": "loud", "keep_days": 0}}, "keys": {}})).unwrap();
    assert_eq!(info["settings"]["logs"], json!({"level": "info", "keep_days": 1}));
    let info = call("save_settings", json!({"settings": {"logs": {"level": "warn", "keep_days": 30}}, "keys": {}})).unwrap();
    assert_eq!(info["settings"]["logs"], json!({"level": "warn", "keep_days": 30}));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(home.join("desktop.json")).unwrap()).unwrap();
    assert_eq!(saved["logs"]["level"], "warn");

    // At warn, the window's error is kept and its info is not.
    call("log_message", json!({"level": "error", "message": "TypeError: x is undefined", "place": "react"})).unwrap();
    call("log_message", json!({"level": "info", "message": "not kept at warn"})).unwrap();
    let ui = leeway_log::read(&leeway_log::Query { target: Some("ui".into()), ..Default::default() });
    let said: Vec<&str> = ui.iter().map(|e| e.message.as_str()).collect();
    assert_eq!(said, ["TypeError: x is undefined"]);
    assert_eq!(ui[0].fields["place"], "react");
    assert!(call("log_message", json!({"message": "no level"})).is_err());
}
