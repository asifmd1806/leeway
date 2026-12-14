//! Which Chrome the browser runs, through the backend the windows share: nothing is picked on a new install, Settings
//! keeps the pick in config.json beside the site list, and a window that never heard the pick doesn't undo it when
//! it saves.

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
fn the_chrome_pick_lives_in_config_json() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_BROWSER_NO_DOWNLOAD", "1");
    std::env::remove_var("LEEWAY_CHROME");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"browser": {"sites": {"mode": "block_all", "allowed": ["docs.rs"]}}}"#).unwrap();

    // Nothing picked yet: the window learns what this computer has, to show the default in Settings.
    let b = backend();
    let info = b.call("get_app_info", json!({})).unwrap();
    assert_eq!(info["browser"]["choice"], Value::Null);
    assert!(info["browser"].get("system").is_some(), "{}", info["browser"]);
    assert!(info["settings"]["browser"].get("chrome").is_none());

    // Settings > Browser > Chrome saves the pick, and the site list stays as it was.
    let info = b.call("save_settings", json!({"settings": {"browser": {"chrome": "system", "sites": {"mode": "block_all", "allowed": ["docs.rs"]}}}, "keys": {}})).unwrap();
    assert_eq!(info["browser"]["choice"], "system");
    let c = config(&home);
    assert_eq!(c["browser"]["chrome"], "system");
    assert_eq!(c["browser"]["sites"]["allowed"], json!(["docs.rs"]));

    // A Settings window opened before the pick sends no choice: the pick stays.
    b.call("save_settings", json!({"settings": {"browser": {"sites": {"mode": "allow_all"}, "javascript": false}}, "keys": {}})).unwrap();
    let c = config(&home);
    assert_eq!(c["browser"]["chrome"], "system");
    assert_eq!(c["browser"]["javascript"], false);

    // And it can be changed.
    let info = b.call("save_settings", json!({"settings": {"browser": {"chrome": "download"}}, "keys": {}})).unwrap();
    assert_eq!(config(&home)["browser"]["chrome"], "download");
    assert_eq!(info["browser"]["choice"], "download");
    assert_eq!(info["settings"]["browser"]["chrome"], "download");
}
