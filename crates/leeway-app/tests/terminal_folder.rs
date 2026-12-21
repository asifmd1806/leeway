//! A new terminal opens in the folder the window names (the one the terminal in front said its shell is in), when that
//! is a folder on the computer; otherwise where terminals open.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[test]
fn a_new_terminal_opens_in_the_folder_asked_for() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("SHELL", "/bin/sh");
    std::fs::create_dir_all(&home).unwrap();
    let work = tmp.path().join("work");
    let inner = work.join("src").join("deep");
    std::fs::create_dir_all(&inner).unwrap();

    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    b.call("new_session", json!({"workdir": work.display().to_string()})).unwrap();

    let mut printed: std::collections::HashMap<u64, String> = Default::default();
    let mut pwd = |folder: Value| -> (Value, String) {
        let t = b.call("terminal_open", json!({"folder": folder, "cols": 200, "rows": 24})).unwrap();
        let id = t["id"].as_u64().unwrap();
        b.call("terminal_write", json!({"id": id, "data": "echo \"at:$(pwd -P):end\"\n"})).unwrap();
        let start = Instant::now();
        loop {
            let text = printed.get(&id).cloned().unwrap_or_default();
            if let Some(at) = text.rfind("at:/") {
                let rest = &text[at + 3..];
                if let Some(end) = rest.find(":end") {
                    let _ = b.call("terminal_close", json!({"id": id}));
                    return (t, rest[..end].to_string());
                }
            }
            assert!(start.elapsed() < Duration::from_secs(15), "no pwd in {text:?}");
            if let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) {
                if ev["kind"] == "terminal_output" {
                    let bytes = base64_decode(ev["data"].as_str().unwrap());
                    printed
                        .entry(ev["terminal"].as_u64().unwrap())
                        .or_default()
                        .push_str(&String::from_utf8_lossy(&bytes));
                }
            }
        }
    };

    let real = |p: &std::path::Path| p.canonicalize().unwrap().display().to_string();
    let (t, at) = pwd(json!(inner.display().to_string()));
    assert_eq!(at, real(&inner));
    assert_eq!(t["title"], "deep", "a terminal outside a project is named for its folder");

    // A folder that isn't one, or a relative path, leaves the terminal where terminals open.
    let (_, at) = pwd(json!(tmp.path().join("gone").display().to_string()));
    assert_eq!(at, real(&work));
    let (_, at) = pwd(json!("src/deep"));
    assert_eq!(at, real(&work));
    let (_, at) = pwd(Value::Null);
    assert_eq!(at, real(&work));
}

fn base64_decode(s: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}
