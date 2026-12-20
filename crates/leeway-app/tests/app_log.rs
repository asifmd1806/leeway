//! Settings > Session > Logs and telemetry through the backend: the days kept and the traces switch are saved and normalized,
//! the log stays at info, the window's own errors land in the app log, and the info names the log folder.
#![allow(clippy::unwrap_used)]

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
    leeway_app::settings::DesktopSettings::load(&home).logs.start_log("test", false, false);

    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let sink: Sink = Arc::new(|_: Value| {});
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    let info = call("get_app_info", json!({})).unwrap();
    assert_eq!(info["settings"]["logs"], json!({"keep_days": 14, "traces": false}));
    assert_eq!(info["logs_dir"], home.join("logs").display().to_string());

    // Days are kept within 1..=365. A level saved by an earlier version is dropped: the log stays at info.
    let info =
        call("save_settings", json!({"settings": {"logs": {"level": "trace", "keep_days": 0}}, "keys": {}})).unwrap();
    assert_eq!(info["settings"]["logs"], json!({"keep_days": 1, "traces": false}));
    let info =
        call("save_settings", json!({"settings": {"logs": {"keep_days": 30, "traces": true}}, "keys": {}})).unwrap();
    assert_eq!(info["settings"]["logs"], json!({"keep_days": 30, "traces": true}));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(home.join("desktop.json")).unwrap()).unwrap();
    assert_eq!(saved["logs"], json!({"keep_days": 30, "traces": true}));

    // At info, the window's error and info are kept and its debug is not.
    call("log_message", json!({"level": "error", "message": "TypeError: x is undefined", "place": "react"})).unwrap();
    call("log_message", json!({"level": "info", "message": "kept at info"})).unwrap();
    call("log_message", json!({"level": "debug", "message": "not kept at info"})).unwrap();
    let ui = leeway_log::read(&leeway_log::Query { target: Some("ui".into()), ..Default::default() });
    let said: Vec<&str> = ui.iter().map(|e| e.message.as_str()).collect();
    assert_eq!(said, ["TypeError: x is undefined", "kept at info"]);
    assert_eq!(ui[0].fields["place"], "react");
    assert!(call("log_message", json!({"message": "no level"})).is_err());
}
