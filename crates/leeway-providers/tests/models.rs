//! Model lists from a local stand-in server, through the catalog: fetched, cached, and read back from the cache.
#![allow(clippy::unwrap_used)]

use leeway_core::catalog::{self, Fetch};
use leeway_core::plugin::Registry;
use leeway_core::Config;
use leeway_providers::{http, BuiltinProviders};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// Answer one GET with `body`; returns the base URL and the request's head (request line and headers).
fn serve(body: String) -> (String, Arc<Mutex<String>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let got = Arc::new(Mutex::new(String::new()));
    let got2 = got.clone();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut head = String::new();
        loop {
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            head.push_str(&line);
        }
        *got2.lock().unwrap() = head;
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    });
    (format!("http://{addr}/v1"), got)
}

#[test]
fn a_providers_list_is_fetched_cached_and_merged() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path());
    let body = json!({"data": [
        {"id": "small-1", "context_length": 32000, "supported_parameters": ["tools"], "created": 2},
        {"id": "big-1", "context_length": 200000, "supported_parameters": ["tools", "reasoning"], "created": 3,
         "pricing": {"prompt": "0.000001", "completion": "0.000005"}}
    ]});
    let (base, head) = serve(body.to_string());
    http::set_api_key("LOCAL_LIST_KEY", Some("sk-local".into()));
    let config = Config::layered(&[json!({"providers": {"local": {
        "type": "openai-chat", "api_base": base, "api_key_env": "LOCAL_LIST_KEY",
        "models": {"big-1": {"max_output_tokens": 16000}}
    }}})])
    .unwrap();
    let mut r = Registry::new();
    r.install(&BuiltinProviders, &config).unwrap();

    let list = catalog::models(&r, &config, "local", Fetch::IfStale).unwrap();
    assert!(list.error.is_none(), "{:?}", list.error);
    assert!(list.fetched_at.is_some());
    let h = head.lock().unwrap().clone();
    assert!(h.starts_with("GET /v1/models "), "{h}");
    assert!(h.to_lowercase().contains("authorization: bearer sk-local"), "{h}");
    let ids: Vec<&str> = list.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["big-1", "small-1"]);
    let big = &list.models[0];
    assert_eq!((big.context_window, big.max_output_tokens, big.reasoning), (Some(200_000), Some(16_000), Some(true)));
    assert_eq!(big.sources, vec!["api", "config"]);

    // The list is cached: no server is listening any more, and the cached copy is used.
    let again = catalog::models(&r, &config, "local", Fetch::IfStale).unwrap();
    assert_eq!(again.models.len(), 2);
    assert!(catalog::cache_path("local").is_file());
    // A session on that model is priced from the cached list.
    let info = catalog::lookup(&config, "local", "big-1");
    assert!((info.pricing.unwrap().output - 5e-6).abs() < 1e-15);

    // Asking again when nothing answers keeps the cached list and says why.
    let failed = catalog::models(&r, &config, "local", Fetch::Always).unwrap();
    assert_eq!(failed.models.len(), 2);
    assert!(failed.error.is_some());
}
