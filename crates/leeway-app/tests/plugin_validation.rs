//! A malformed marketplace plugin from an older install must not stop unrelated new sessions.
#![allow(clippy::unwrap_used)]

use leeway_app::backend::{standard_registry, Use};
use leeway_core::Config;
use leeway_market::Store;

#[test]
fn new_session_registry_skips_a_broken_installed_plugin() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    let store = Store::at(&home);
    let good = temp.path().join("good");
    let bad = temp.path().join("bad");
    std::fs::create_dir_all(&good).unwrap();
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(
        good.join("plugin.json"),
        r#"{"name":"good","tools":[{"name":"safe_probe","command":"echo hello"}]}"#,
    )
    .unwrap();
    std::fs::write(bad.join("plugin.json"), r#"{"name":"bad"}"#).unwrap();
    let good = store.install(good.to_str().unwrap(), temp.path()).unwrap();
    let bad = store.install(bad.to_str().unwrap(), temp.path()).unwrap();

    // Simulate an invalid plugin recorded as installed by an earlier release.
    let installed = store.find_installed(&bad.id).unwrap();
    std::fs::write(installed.dir.join("plugin.json"), r#"{"name":"bad","tools":[{"name":"broken"}]}"#).unwrap();

    let registry = standard_registry(Vec::new)(&Config::default(), temp.path(), Use::Session).unwrap();
    assert!(registry.installed().contains(&good.id));
    assert!(!registry.installed().contains(&bad.id));
    assert!(registry.tools().iter().any(|tool| tool.spec().name == "safe_probe"));
}
