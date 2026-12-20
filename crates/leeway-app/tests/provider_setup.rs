//! Settings > Providers: adding a custom endpoint with its own address, key and headers, testing it before saving,
//! choosing the models the picker offers, adjusting a built-in, and taking providers off the list.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, PluginInfo, Sink};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

/// An OpenAI-compatible `/models` that answers only requests carrying the key and both headers.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            let allowed = req.contains("authorization: bearer k-123")
                && req.contains("x-team: search")
                && req.contains("x-secret: s3");
            let (status, body) = if allowed {
                (
                    "200 OK",
                    r#"{"object":"list","data":[{"id":"small-1","name":"Small One"},{"id":"big-2","name":"Big Two"}]}"#,
                )
            } else {
                ("401 Unauthorized", r#"{"error":{"message":"missing credentials"}}"#)
            };
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://{addr}/v1")
}

/// An endpoint whose model list lives at its own address, `/catalog/list`, not under the API's `/v1/models`.
fn serve_catalog() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let (status, body) = if req.starts_with("GET /catalog/list ") {
                ("200 OK", r#"{"object":"list","data":[{"id":"cat-1"},{"id":"cat-2"},{"id":"cat-3"}]}"#)
            } else {
                ("404 Not Found", r#"{"error":{"message":"no such path"}}"#)
            };
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://{addr}")
}

#[test]
fn add_test_pick_adjust_and_remove_providers() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::env::set_var("LEEWAY_MODELS_DEV_URL", "off");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"anthropic","undo_files":false}"#).unwrap();
    let base = serve();

    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(
        leeway_app::standard_registry(Vec::new),
        vec![PluginInfo { name: "none".into(), description: String::new() }],
        sink,
    );
    let call = |cmd: &str, args: Value| backend.call(cmd, args);
    let find =
        |info: &Value, name: &str| info["providers"].as_array().unwrap().iter().find(|p| p["name"] == name).cloned();

    // A fresh setup lists no provider, not even the default model's or a cloud one, and the model picker offers only
    // the open session's model.
    let fresh = call("get_app_info", json!({})).unwrap();
    let listed: Vec<&Value> = fresh["providers"].as_array().unwrap().iter().filter(|p| p["listed"] == true).collect();
    assert!(listed.is_empty(), "{listed:?}");

    let entry =
        json!({"type": "openai-chat", "label": "Acme gateway", "api_base": base, "headers": {"X-Team": "search"}});
    // Testing reads the unsaved key and headers, and says why it fails without them.
    let ok = call(
        "test_provider",
        json!({"name": "acme", "entry": entry, "key": "k-123", "secret_headers": {"X-Secret": "s3"}}),
    )
    .unwrap();
    assert_eq!(ok["ok"], true, "{ok}");
    assert_eq!(ok["count"], 2);
    let no_key =
        call("test_provider", json!({"name": "acme", "entry": entry, "secret_headers": {"X-Secret": "s3"}})).unwrap();
    assert_eq!(no_key["ok"], false);
    assert!(no_key["error"].as_str().unwrap().contains("401"), "{no_key}");
    // Nothing was saved by testing.
    assert!(find(&call("get_app_info", json!({})).unwrap(), "acme").is_none());

    // Names, and the API a new endpoint speaks, are checked.
    assert!(call("save_provider", json!({"name": "Bad Name", "entry": entry})).is_err());
    assert!(call("save_provider", json!({"name": "acme", "entry": {"api_base": base}})).unwrap_err().contains("API"));
    assert!(call("save_provider", json!({"name": "acme", "entry": {"type": "bedrock"}})).is_err());

    let mut saved = entry.clone();
    saved["picker"] = json!(["big-2"]);
    let info = call(
        "save_provider",
        json!({"name": "acme", "entry": saved, "key": "k-123", "secret_headers": {"X-Secret": "s3"}}),
    )
    .unwrap();
    let acme = find(&info, "acme").unwrap();
    assert_eq!(acme["custom"], true);
    assert_eq!(acme["added"], true);
    assert_eq!(acme["listed"], true);
    assert_eq!(acme["discover"], true);
    assert_eq!(acme["kind"], "openai-chat");
    assert_eq!(acme["key_env"], "ACME_API_KEY");
    assert_eq!(acme["key"], "saved");
    assert_eq!(acme["headers"]["X-Team"], "search");
    assert_eq!(acme["headers"]["X-Secret"], "$LEEWAY_ACME_X_SECRET");
    assert_eq!(acme["picker"], json!(["big-2"]));
    // The secret header's value stays out of config.json.
    let text = std::fs::read_to_string(home.join("config.json")).unwrap();
    assert!(!text.contains("s3") && !text.contains("k-123"), "{text}");
    assert!(text.contains("\"provider\": \"anthropic\""), "other settings are kept: {text}");

    // Discovery sends the saved key and headers.
    let list = call("provider_models", json!({"provider": "acme", "refresh": true})).unwrap();
    assert!(list["error"].is_null(), "{list}");
    assert_eq!(list["models"].as_array().unwrap().len(), 2);

    // The picker offers the ticked model, with its name, and not the others.
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let opened = call("new_session", json!({"workdir": work.display().to_string()})).unwrap();
    let models = opened["models"].as_array().unwrap();
    let big = models.iter().find(|m| m["value"] == "acme/big-2").unwrap_or_else(|| panic!("{models:?}"));
    assert_eq!(big["name"], "Big Two");
    assert!(!models.iter().any(|m| m["value"] == "acme/small-1"));

    // A provider set up with models entered by hand switches to discovery and back on its own page, as the same
    // provider: an edit names it as the original. Only a new provider is refused a name that's taken.
    let host = serve_catalog();
    let manual = json!({"type": "openai-chat", "label": "Local", "api_base": format!("{host}/v1"), "list_models": false, "models": {"m1": {}}});
    let info = call("save_provider", json!({"name": "local", "entry": manual})).unwrap();
    assert_eq!(find(&info, "local").unwrap()["discover"], false);
    let again = call("save_provider", json!({"name": "local", "entry": {"type": "openai-chat", "list_models": null}}))
        .unwrap_err();
    assert!(again.contains("already a provider named local"), "{again}");
    let info =
        call("save_provider", json!({"name": "local", "original": "local", "entry": {"list_models": null}})).unwrap();
    let local = find(&info, "local").unwrap();
    assert_eq!(local["discover"], true);
    assert_eq!(local["own_models"][0]["id"], "m1", "the models entered by hand are kept: {local}");
    let info =
        call("save_provider", json!({"name": "local", "original": "local", "entry": {"list_models": false}})).unwrap();
    assert_eq!(find(&info, "local").unwrap()["discover"], false);
    // The edit form's Save does the same with every field it shows.
    let form = json!({"label": "Local", "headers": {}, "list_models": null, "models_url": ""});
    let info = call("save_provider", json!({"name": "local", "original": "local", "entry": form})).unwrap();
    assert_eq!(find(&info, "local").unwrap()["discover"], true);

    // A window built before edits named the original sends the provider page's changes without it: ticking a model,
    // adding one by hand and switching to discovery still change the provider in place.
    let info = call("save_provider", json!({"name": "local", "entry": {"list_models": false}})).unwrap();
    assert_eq!(find(&info, "local").unwrap()["discover"], false);
    let info = call(
        "save_provider",
        json!({"name": "local", "entry": {"models": {"m1": {}, "m2": {}}, "picker": ["m1", "m2"]}}),
    )
    .unwrap();
    assert_eq!(find(&info, "local").unwrap()["picker"], json!(["m1", "m2"]));
    let info = call("save_provider", json!({"name": "local", "entry": {"picker": ["m2"]}})).unwrap();
    assert_eq!(find(&info, "local").unwrap()["picker"], json!(["m2"]));
    let info = call(
        "save_provider",
        json!({"name": "local", "entry": {"label": "Local", "headers": {}, "list_models": null}}),
    )
    .unwrap();
    let local = find(&info, "local").unwrap();
    assert_eq!(local["discover"], true);
    assert_eq!(local["kind"], "openai-chat", "{local}");

    // Its list lives at its own address: discovery under the base URL fails until the models URL points there.
    let list = call("provider_models", json!({"provider": "local", "refresh": true})).unwrap();
    assert!(list["error"].as_str().unwrap_or("").contains("404"), "{list}");
    let url = format!("{host}/catalog/list");
    let tried =
        call("test_provider", json!({"name": "local", "original": "local", "entry": {"models_url": url}})).unwrap();
    assert_eq!(tried["count"], 3, "{tried}");
    assert!(call(
        "save_provider",
        json!({"name": "local", "original": "local", "entry": {"models_url": "catalog/list"}})
    )
    .unwrap_err()
    .contains("http"));
    let info =
        call("save_provider", json!({"name": "local", "original": "local", "entry": {"models_url": url}})).unwrap();
    assert_eq!(find(&info, "local").unwrap()["models_url"], url);
    let list = call("provider_models", json!({"provider": "local", "refresh": true})).unwrap();
    assert!(list["error"].is_null(), "{list}");
    let ids: Vec<&str> = list["models"].as_array().unwrap().iter().filter_map(|m| m["id"].as_str()).collect();
    assert!(ids.contains(&"cat-1") && ids.contains(&"cat-3") && ids.contains(&"m1"), "{ids:?}");
    // Emptying the field goes back to the base URL's list.
    let info =
        call("save_provider", json!({"name": "local", "original": "local", "entry": {"models_url": ""}})).unwrap();
    assert!(find(&info, "local").unwrap()["models_url"].is_null());
    assert!(!std::fs::read_to_string(home.join("config.json")).unwrap().contains("models_url"));
    call("remove_provider", json!({"provider": "local"})).unwrap();

    // A built-in keeps its API; its address can change.
    let info = call(
        "save_provider",
        json!({"name": "groq", "entry": {"type": "anthropic", "api_base": "https://gw.example.com/v1"}}),
    )
    .unwrap();
    let groq = find(&info, "groq").unwrap();
    assert_eq!(groq["kind"], "openai-chat");
    assert_eq!(groq["custom"], false);
    assert_eq!(groq["added"], true);
    assert_eq!(groq["api_base"], "https://gw.example.com/v1");

    // Renaming moves the entry; an existing name is refused.
    assert!(call("save_provider", json!({"name": "groq", "original": "acme", "entry": {}})).is_err());
    let info = call("save_provider", json!({"name": "acme-eu", "original": "acme", "entry": {}})).unwrap();
    assert!(find(&info, "acme").is_none());
    assert_eq!(find(&info, "acme-eu").unwrap()["label"], "Acme gateway");

    // Removing an added endpoint deletes it; a built-in is hidden; the default model's provider stays.
    let info = call("remove_provider", json!({"provider": "acme-eu"})).unwrap();
    assert!(find(&info, "acme-eu").is_none());
    let info = call("remove_provider", json!({"provider": "groq"})).unwrap();
    let groq = find(&info, "groq").unwrap();
    assert_eq!(groq["listed"], false);
    assert_eq!(groq["api_base"], "https://api.groq.com/openai/v1");
    assert!(call("remove_provider", json!({"provider": "anthropic"})).unwrap_err().contains("default"));
    // Adding it again brings it back.
    let info = call("save_provider", json!({"name": "groq", "entry": {}})).unwrap();
    assert_eq!(find(&info, "groq").unwrap()["listed"], true);
}
