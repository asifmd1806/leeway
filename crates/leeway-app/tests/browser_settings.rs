//! Settings > Browser through the backend the windows share: the window learns which browser this computer has, the
//! settings live in config.json, an older Chrome pick is dropped when they're saved, and turning the browser off and
//! on keeps the site list.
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
fn browser_settings_live_in_config_json() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::remove_var("LEEWAY_CHROME");
    std::env::remove_var("LEEWAY_BROWSER");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.json"),
        r#"{"browser": {"chrome": "download", "sites": {"mode": "block_all", "allowed": ["docs.rs"]}}}"#,
    )
    .unwrap();

    // The window learns whether the browser is on and what this computer has (null when it has no browser).
    let b = backend();
    let info = b.call("get_app_info", json!({})).unwrap();
    assert_eq!(info["browser"]["enabled"], true);
    assert!(info["browser"].get("found").is_some(), "{}", info["browser"]);
    assert!(info["settings"]["browser"].get("chrome").is_none());

    // Saving keeps the site list and drops the older Chrome pick.
    b.call("save_settings", json!({"settings": {"browser": {"sites": {"mode": "block_all", "allowed": ["docs.rs"]}, "javascript": false}}, "keys": {}})).unwrap();
    let c = config(&home);
    assert!(c["browser"].get("chrome").is_none());
    assert_eq!(c["browser"]["sites"]["allowed"], json!(["docs.rs"]));
    assert_eq!(c["browser"]["javascript"], false);

    // Turned off, no tab opens; on again, it is as it was.
    let info = b.call("save_settings", json!({"settings": {"browser": {"enabled": false, "sites": {"mode": "block_all", "allowed": ["docs.rs"]}}}, "keys": {}})).unwrap();
    assert_eq!(info["settings"]["browser"]["enabled"], false);
    assert_eq!(info["browser"]["enabled"], false);
    let e = b.call("browser_open", json!({"key": "draft:1", "project": "p1"})).unwrap_err().to_string();
    assert!(e.contains("turned off"), "{e}");
    b.call("save_settings", json!({"settings": {"browser": {"enabled": true, "sites": {"mode": "block_all", "allowed": ["docs.rs"]}}}, "keys": {}})).unwrap();
    assert!(config(&home)["browser"].get("enabled").is_none());
    assert_eq!(config(&home)["browser"]["sites"]["allowed"], json!(["docs.rs"]));
}
