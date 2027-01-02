//! A provider edit must be visible to a live worker, and selectable without replacing that worker.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, Sink};
use leeway_core::{
    plugin::Registry,
    provider::Provider,
    testing::{reply, ScriptedProvider},
    Config,
};
use serde_json::{json, Value};
use std::sync::{mpsc, Arc};
use std::time::Duration;

fn wait(rx: &mpsc::Receiver<Value>, kind: &str) -> Value {
    loop {
        let event = rx.recv_timeout(Duration::from_secs(30)).expect("worker event");
        if event["kind"] == kind {
            return event;
        }
        if event["kind"] == "error" {
            panic!("worker error: {event}");
        }
    }
}

fn contains(list: &Value, value: &str) -> bool {
    list.as_array().unwrap().iter().any(|m| m["value"] == value)
}

#[test]
fn saved_picker_refreshes_existing_and_new_sessions_and_uses_the_new_provider() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    let space_dir = tmp.path().join("space");
    for p in [&home, &work, &space_dir] {
        std::fs::create_dir_all(p).unwrap();
    }
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::env::set_var("LEEWAY_MODELS_DEV_URL", "off");
    // The registry is built once when the worker starts; the new provider is not in it yet.
    std::fs::write(
        home.join("config.json"),
        json!({
            "provider": "scripted", "model": "base", "undo_files": false, "sandbox": {"enabled": false}
        })
        .to_string(),
    )
    .unwrap();
    let base = ScriptedProvider::new(vec![reply("First")]);
    let fresh = ScriptedProvider::new(vec![reply("Fresh provider answered")]);
    let probe_fresh = fresh.clone();
    let late = ScriptedProvider::new(vec![reply("First message from late provider")]);
    let probe_late = late.clone();
    let registry: BaseRegistry = Arc::new(move |cfg, cwd, _| {
        let mut registry = Registry::core(cfg, cwd);
        let base = base.clone();
        registry.add_provider("scripted", Arc::new(move |_: &Config| Ok(Box::new(base.clone()) as Box<dyn Provider>)));
        if cfg.providers.contains_key("fresh") {
            let fresh = probe_fresh.clone();
            registry.add_provider(
                "fresh",
                Arc::new(move |c: &Config| {
                    assert!(c.providers.contains_key("fresh"), "the worker received the provider's definition");
                    if c.model == "org/broken" {
                        anyhow::bail!("fixture model unavailable");
                    }
                    Ok(Box::new(fresh.clone()) as Box<dyn Provider>)
                }),
            );
        }
        if cfg.providers.contains_key("late") {
            let late = probe_late.clone();
            registry.add_provider("late", Arc::new(move |_: &Config| Ok(Box::new(late.clone()) as Box<dyn Provider>)));
        }
        Ok(registry)
    });
    let (tx, rx) = mpsc::channel();
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.send(v);
    });
    let backend = Backend::new(registry, vec![], sink);
    let call = |cmd, args| backend.call(cmd, args);
    call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}))
        .unwrap();
    let opened = call("new_session", json!({"workdir": work})).unwrap();
    assert_eq!(opened["model"], "base");
    assert!(!contains(&opened["models"], "fresh/org/new"));
    call("send_message", json!({"text": "first turn"})).unwrap();
    let id = wait(&rx, "session")["id"].as_str().unwrap().to_owned();
    wait(&rx, "turn_end");

    // Settings' actual save command adds two chat models, including a provider-prefixed model ID and duplicate
    // picker entry. Catalog reads never cause a turn or change the model selected for this session.
    call(
        "save_provider",
        json!({"name": "fresh", "entry": {
            "type": "openai-chat", "api_base": "http://fixture.invalid/v1", "models": {
                "org/new": {"name": "New Model"}, "org/second": {"name": "Second Model"}
            }, "picker": ["org/new", "org/second", "org/new"]
        }}),
    )
    .unwrap();
    let current = call("session_model_choices", json!({})).unwrap();
    assert_eq!(current["worker"], opened["worker"]);
    let offered = &current["models"];
    assert!(contains(offered, "fresh/org/new") && contains(offered, "fresh/org/second"), "{offered}");
    assert_eq!(offered.as_array().unwrap().iter().filter(|m| m["value"] == "fresh/org/new").count(), 1);
    let named = offered.as_array().unwrap().iter().find(|m| m["value"] == "fresh/org/new").unwrap();
    assert_eq!(named["name"], "New Model");
    // A side tab uses its saved session's directory and the same newly saved catalog.
    let side = call("read_session", json!({"id": id})).unwrap();
    assert_eq!(side["model"], "base");
    assert!(contains(&side["models"], "fresh/org/second"));
    assert!(fresh.requests().is_empty());

    // An explicit switch must really work in this already-running agent, not merely appear in the list.
    call("set_model", json!({"model": "fresh/org/new"})).unwrap();
    let switched = wait(&rx, "model");
    assert_eq!(switched["provider"], "fresh");
    assert_eq!(switched["model"], "org/new");
    wait(&rx, "idle");
    call("send_message", json!({"text": "use the new provider"})).unwrap();
    let reply = wait(&rx, "assistant");
    assert_eq!(reply["text"], "Fresh provider answered");
    wait(&rx, "turn_end");
    assert_eq!(fresh.configs.lock().unwrap()[0].model, "org/new");
    assert_eq!(call("session_model_choices", json!({})).unwrap()["worker"], opened["worker"]);

    // Removing a picked item does not switch the live worker's selection; it is visible as unlisted.
    call("save_provider", json!({"name": "fresh", "original": "fresh", "entry": {"picker": ["org/second"]}})).unwrap();
    assert!(!contains(&call("session_model_choices", json!({})).unwrap()["models"], "fresh/org/new"));
    let side = call("read_session", json!({"id": id})).unwrap();
    assert_eq!(side["model"], "org/new");
    assert!(side["models"].as_array().unwrap().iter().any(|m| m["value"] == "fresh/org/new" && m["unlisted"] == true));
    // A rejected switch emits the real reason and leaves the previous model selected.
    call("set_model", json!({"model": "fresh/org/broken"})).unwrap();
    assert!(wait(&rx, "error")["message"].as_str().unwrap().contains("fixture model unavailable"));
    assert_eq!(wait(&rx, "model")["model"], "org/new");
    wait(&rx, "idle");
    call("set_session_model", json!({"id": id, "model": "fresh/org/second"})).unwrap();
    assert_eq!(wait(&rx, "model")["model"], "org/second");
    wait(&rx, "idle");
    assert_eq!(call("read_session", json!({"id": id})).unwrap()["model"], "org/second");

    // A new Space takes the explicit model override, not the global default or the previously open conversation.
    let space = call(
        "create_space_with_resources",
        json!({"draft": {"name": "Space", "workdir": {"kind": "local", "path": space_dir}}, "plugins": []}),
    )
    .unwrap();
    call("update_space", json!({"id": space["id"], "edit": {"model": "fresh/org/second"}})).unwrap();
    let space_chat = call("new_session", json!({"space": space["id"]})).unwrap();
    assert_eq!(space_chat["model"], "org/second");
    assert_eq!(space_chat["provider"], "fresh");
    assert_eq!(call("session_model_choices", json!({})).unwrap()["worker"], space_chat["worker"]);
    call("remove_provider", json!({"provider": "fresh"})).unwrap();
    let removed = call("session_model_choices", json!({})).unwrap();
    assert!(!contains(&removed["models"], "fresh/org/second"));
    assert!(call("new_session", json!({"space": space["id"]})).unwrap_err().contains("Space Settings"));
    let new = call("new_session", json!({"workdir": work})).unwrap();
    assert_eq!(new["model"], "base");
    assert!(!contains(&new["models"], "fresh/org/second"));

    // The new chat already has a prewarmed tools registry, but the first message has not been sent.
    // Adding another provider after that snapshot and selecting it must work for the first message too.
    call(
        "save_provider",
        json!({"name": "late", "entry": {
            "type": "openai-chat", "api_base": "http://fixture.invalid/v1",
            "models": {"unsent/model": {}}, "picker": ["unsent/model"]
        }}),
    )
    .unwrap();
    let choices = call("session_model_choices", json!({})).unwrap();
    assert_eq!(choices["worker"], new["worker"]);
    assert!(contains(&choices["models"], "late/unsent/model"));
    call("set_model", json!({"model": "late/unsent/model"})).unwrap();
    assert_eq!(wait(&rx, "model")["model"], "unsent/model");
    wait(&rx, "idle");
    assert!(late.requests().is_empty());
    call("send_message", json!({"text": "first message"})).unwrap();
    let _ = wait(&rx, "session");
    assert_eq!(wait(&rx, "assistant")["text"], "First message from late provider");
    wait(&rx, "turn_end");
    assert_eq!(late.configs.lock().unwrap()[0].model, "unsent/model");
    assert_eq!(call("session_model_choices", json!({})).unwrap()["worker"], new["worker"]);
}
