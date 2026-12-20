//! A provider whose key a command prints, against a stand-in server that only takes the second key the command
//! prints: the first call is turned down, the command runs again and the call goes through.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use leeway_core::item::Item;
use leeway_core::plugin::Registry;
use leeway_core::provider::Request;
use leeway_core::Config;
use leeway_providers::BuiltinProviders;
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// (path, Authorization, X-Team) of each request the server received.
type Log = Arc<Mutex<Vec<(String, String, String)>>>;

fn serve(good_key: &'static str) -> (String, Log) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let log: Log = Arc::default();
    let log2 = log.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
            let (mut len, mut auth, mut team) = (0usize, String::new(), String::new());
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let (k, v) = line
                    .split_once(':')
                    .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
                    .unwrap_or_default();
                match k.as_str() {
                    "content-length" => len = v.parse().unwrap(),
                    "authorization" => auth = v,
                    "x-team" => team = v,
                    _ => {}
                }
            }
            let mut buf = vec![0; len];
            r.read_exact(&mut buf).unwrap();
            log2.lock().unwrap().push((path.clone(), auth.clone(), team));
            let (status, body) = if auth != format!("Bearer {good_key}") {
                ("401 Unauthorized", "{\"error\":{\"message\":\"expired token\"}}".to_string())
            } else if path.ends_with("/models") {
                ("200 OK", "{\"object\":\"list\",\"data\":[{\"id\":\"m1\",\"object\":\"model\"}]}".to_string())
            } else {
                ("200 OK", "{\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}".to_string())
            };
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (format!("http://{addr}/v1"), log)
}

/// A command that prints `key-N`, N counting its runs (kept in `dir`).
fn counting_command(dir: &std::path::Path) -> String {
    let count = dir.join("runs");
    format!("echo x >> '{0}'; printf 'key-%s' \"$(wc -l < '{0}' | tr -d ' ')\"", count.display())
}

fn registry_config(base: &str, entry: serde_json::Value) -> Config {
    let mut e = json!({"type": "openai-chat", "api_base": base});
    e.as_object_mut().unwrap().extend(entry.as_object().unwrap().clone());
    let mut c = Config::layered(&[json!({"providers": {"gateway": e}})]).unwrap();
    c.provider = "gateway".into();
    c.model = "m1".into();
    c.request_max_retries = 0;
    c.stream = false;
    c
}

fn registry(c: &Config) -> Registry {
    let mut r = Registry::new();
    r.install(&BuiltinProviders, c).unwrap();
    r
}

#[test]
fn a_turned_down_key_is_fetched_again_once() {
    let dir = tempfile::tempdir().unwrap();
    let (base, log) = serve("key-2");
    let cfg = registry_config(
        &base,
        json!({"api_key_command": counting_command(dir.path()),
                                            "headers_command": "printf 'X-Team: platform'"}),
    );
    let p = registry(&cfg).provider(&cfg).unwrap();
    let items = vec![Item::user_text("hi")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let r = p.complete(&req).unwrap();
    assert!(matches!(&r.items[..], [Item::Assistant { text }] if text == "hello"));
    let seen: Vec<(String, String)> = log.lock().unwrap().drain(..).map(|(_, a, t)| (a, t)).collect();
    assert_eq!(seen, [("Bearer key-1".into(), "platform".into()), ("Bearer key-2".into(), "platform".into())]);

    // The key is reused while it lasts: no new run, one request.
    p.complete(&req).unwrap();
    assert_eq!(log.lock().unwrap().drain(..).map(|(_, a, _)| a).collect::<Vec<_>>(), ["Bearer key-2"]);
    assert_eq!(std::fs::read_to_string(dir.path().join("runs")).unwrap().lines().count(), 2);
}

#[test]
fn a_key_that_is_still_turned_down_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (base, log) = serve("never");
    let cfg = registry_config(&base, json!({"api_key_command": counting_command(dir.path())}));
    let p = registry(&cfg).provider(&cfg).unwrap();
    let items = vec![Item::user_text("hi")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let e = p.complete(&req).unwrap_err();
    assert_eq!(e.status(), Some(401));
    // Asked twice, not more.
    assert_eq!(log.lock().unwrap().len(), 2);
}

#[test]
fn a_failing_command_says_why() {
    let (base, log) = serve("key-1");
    let cfg =
        registry_config(&base, json!({"api_key_command": "echo 'sign-in needed: approve on your phone' >&2; exit 2"}));
    let p = registry(&cfg).provider(&cfg).unwrap();
    let items = vec![Item::user_text("hi")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let e = p.complete(&req).unwrap_err().to_string();
    assert!(
        e.contains("couldn't get the API key") && e.contains("exit code 2") && e.contains("approve on your phone"),
        "{e}"
    );
    assert!(log.lock().unwrap().is_empty(), "no request without a key");
}

#[test]
fn the_model_list_fetches_the_key_again_too() {
    let dir = tempfile::tempdir().unwrap();
    let (base, log) = serve("key-2");
    let cfg =
        registry_config(&base, json!({"api_key_command": counting_command(dir.path()), "key_command_ttl_s": 600}));
    let r = registry(&cfg);
    let list = r.provider_factory("gateway").unwrap().list_models(&cfg).unwrap();
    assert_eq!(list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m1"]);
    let paths: Vec<String> = log.lock().unwrap().drain(..).map(|(p, a, _)| format!("{p} {a}")).collect();
    assert_eq!(paths, ["/v1/models Bearer key-1", "/v1/models Bearer key-2"]);
}

/// A built-in provider's config with an entry of `providers` that changes it in place, and its own settings.
fn builtin_config(provider: &str, model: &str, entry: serde_json::Value, extra: serde_json::Value) -> Config {
    let mut top = json!({"providers": {provider: entry}});
    top.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let mut c = Config::layered(&[top]).unwrap();
    c.provider = provider.into();
    c.model = model.into();
    c.request_max_retries = 0;
    c.stream = false;
    c
}

fn ask(cfg: &Config) -> Result<String, String> {
    let p = registry(cfg).provider(cfg).map_err(|e| e.to_string())?;
    let items = vec![Item::user_text("hi")];
    let req = Request { system: "sys", items: &items, tools: &[], config: cfg, session_id: "s" };
    match p.complete(&req) {
        Ok(r) => match &r.items[..] {
            [Item::Assistant { text }] => Ok(text.clone()),
            other => Err(format!("{other:?}")),
        },
        Err(e) => Err(e.to_string()),
    }
}

#[test]
fn vertex_takes_its_access_token_from_the_command() {
    let (base, log) = serve("vertex-token");
    let host = base.trim_end_matches("/v1").to_string();
    let cfg = builtin_config(
        "vertex",
        "gemini-x",
        json!({"api_base": host, "api_key_command": "printf vertex-token", "headers_command": "printf '{\"X-Team\": \"maps\"}'"}),
        json!({"vertex": {"project": "demo", "region": "us-east5"}}),
    );
    assert_eq!(ask(&cfg).unwrap(), "hello");
    let seen = log.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].0.ends_with("/v1/projects/demo/locations/us-east5/endpoints/openapi/chat/completions"), "{seen:?}");
    assert_eq!((seen[0].1.as_str(), seen[0].2.as_str()), ("Bearer vertex-token", "maps"));
}

#[test]
fn azure_sends_a_printed_entra_token_as_a_bearer_token() {
    let token = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ4In0.c2lnbmF0dXJl";
    let (base, log) = serve(token);
    let cfg = builtin_config(
        "azure-openai",
        "my-deployment",
        json!({"api_key_command": format!("printf {token}")}),
        json!({"azure": {"endpoint": base.trim_end_matches("/v1"), "api": "chat"}}),
    );
    assert_eq!(ask(&cfg).unwrap(), "hello");
    assert_eq!(log.lock().unwrap()[0].1, format!("Bearer {token}"));
}

#[test]
fn an_error_names_the_provider_and_what_the_command_printed() {
    let (base, _log) = serve("key-1");
    let cfg =
        registry_config(&base, json!({"api_key_command": "echo 'token expired, run the login again' >&2; exit 3"}));
    let e = ask(&cfg).unwrap_err();
    assert!(
        e.contains("couldn't get the API key for gateway") && e.contains("token expired, run the login again"),
        "{e}"
    );
}
