//! Test-only home and backend for scripted integration tests. Each caller supplies its sink and model script.

#[path = "../../../test-support/isolated_home.rs"]
mod isolated_home;
pub use isolated_home::enter;

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::ScriptedProvider;
use std::path::PathBuf;
use std::sync::Arc;

pub fn scripted_home() -> PathBuf {
    let root = isolated_home::root();
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    std::fs::create_dir_all(root.join("work")).unwrap();
    root
}

pub fn scripted_backend(model: &ScriptedProvider, sink: Sink) -> Backend {
    let model = model.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink)
}
