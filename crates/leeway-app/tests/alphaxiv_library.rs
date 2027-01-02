//! The Library's alphaXiv source through the real Backend command: existing settings key,
//! stateless Streamable HTTP and explicit local arXiv import. Everything is synthetic and local.
#![allow(clippy::unwrap_used)]
use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

const KEY: &str = "synthetic-ax-key";
const ID: &str = "2412.09871";
const ORIGINAL: &str = "%PDF-1.7\nsynthetic fixture\n%%EOF\n";
const CUSTOM: &str = "%PDF-1.7\ncustom user's synthetic fixture\n%%EOF\n";

#[derive(Clone, Debug)]
struct Seen {
    target: String,
    method: String,
    name: String,
    arguments: Value,
    authenticated: bool,
}

type Mock = (String, Arc<Mutex<Vec<Seen>>>, Arc<AtomicU8>);

fn mock() -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let mode = Arc::new(AtomicU8::new(0));
    let state = mode.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut request = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            request.read_line(&mut first).unwrap();
            let target = first.split_whitespace().nth(1).unwrap_or("").to_string();
            let mut length = 0;
            let mut auth = false;
            loop {
                let mut line = String::new();
                if request.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if lower.starts_with("content-length:") {
                    length = line.split_once(':').unwrap().1.trim().parse().unwrap();
                }
                if lower.starts_with("authorization:") {
                    auth = line.split_once(':').unwrap().1.trim() == format!("Bearer {KEY}");
                }
            }
            let mut bytes = vec![0; length];
            request.read_exact(&mut bytes).unwrap();
            let rpc: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let method = rpc["method"].as_str().unwrap_or("").to_string();
            let tool = rpc["params"]["name"].as_str().unwrap_or("").to_string();
            log.lock().unwrap().push(Seen {
                target: target.clone(),
                method: method.clone(),
                name: tool.clone(),
                arguments: rpc["params"]["arguments"].clone(),
                authenticated: auth,
            });
            let (status, content_type, body) = if target == "/mcp/v1" {
                if !auth || state.load(Ordering::SeqCst) == 1 {
                    ("401 Unauthorized", "text/plain", format!("refused {KEY}"))
                } else if method == "notifications/initialized" {
                    ("202 Accepted", "text/plain", String::new())
                } else {
                    let payload = if method == "initialize" {
                        json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
                    } else if tool == "list_library" {
                        let folders = if state.load(Ordering::SeqCst) == 2 {
                            json!({"folders":[]})
                        } else if state.load(Ordering::SeqCst) == 3 {
                            json!({"unexpected":"result"})
                        } else {
                            json!({"folders":[{"folder_id":"reading","name":"Reading","paper_count":2,"papers_truncated":false,
                                "papers":[{"id":ID,"title":"Fixture Byte Latent Transformer","publication_date":"2024-12-13","is_public":true},
                                    {"id":"private-id","title":"Private fixture","type":"private"}]}]})
                        };
                        json!({"content":[{"type":"text","text":folders.to_string()}]})
                    } else if tool == "lookup_paper" {
                        let text = if rpc["params"]["arguments"]["query"] == "missing" {
                            "No papers found.".to_string()
                        } else {
                            format!("[ID={ID}] **Fixture Byte Latent Transformer** (https://www.alphaxiv.org/abs/{ID})")
                        };
                        json!({"content":[{"type":"text","text":text}]})
                    } else {
                        json!({"isError":true,"content":[{"type":"text","text":"Unexpected tool"}]})
                    };
                    let message = json!({"jsonrpc":"2.0","id":rpc["id"],"result":payload});
                    ("200 OK", "text/event-stream", format!("event: message\ndata: {message}\n\n"))
                }
            } else if target.starts_with("/api/query?") {
                let (id, doi) = if target.contains("2412.12345") {
                    ("2412.12345", "<arxiv:doi>10.1234/synthetic</arxiv:doi>")
                } else {
                    (ID, "")
                };
                ("200 OK", "application/atom+xml", format!("<feed><entry><id>http://arxiv.org/abs/{id}</id><title>Fixture Byte Latent Transformer</title><author><name>Jane Researcher</name></author><published>2024-12-13T00:00:00Z</published>{doi}</entry></feed>"))
            } else if target == format!("/pdf/{ID}") {
                ("200 OK", "application/pdf", ORIGINAL.into())
            } else {
                ("404 Not Found", "text/plain", String::new())
            };
            let mut stream = stream;
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, seen, mode)
}

#[test]
fn browse_and_import_use_existing_auth_and_preserve_local_papers() {
    use base64::Engine as _;
    let enc = |p: &str| base64::engine::general_purpose::STANDARD.encode(p);
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "21".repeat(32));
    std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
    std::env::set_var("no_proxy", "127.0.0.1,localhost");
    let (base, seen, mode) = mock();
    std::env::set_var("LEEWAY_ALPHAXIV_URL", format!("{base}/mcp/v1"));
    std::env::set_var("LEEWAY_ARXIV_URL", &base);

    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let sink: Sink = Arc::new(|_| {});
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let lib = |action: &str, args: Value| b.call("library", json!({"action": action, "args": args}));
    b.call("install_workbench", json!({"name":"research"})).unwrap();
    assert!(lib("alphaxiv_folders", json!({})).unwrap_err().contains("Settings > Research"));
    assert!(seen.lock().unwrap().is_empty());

    let auth = b
        .call("workbench_settings", json!({"action":"key","args":{"workbench":"research","name":"alphaxiv","key":KEY}}))
        .unwrap();
    assert_eq!(auth["mcp"][0]["signed_in"], true);
    assert!(!std::fs::read_to_string(home.join("auth/mcp.json")).unwrap().contains(KEY));
    let result = lib("alphaxiv_folders", json!({})).unwrap();
    let rows = &result["folders"][0]["papers"];
    assert_eq!(rows[0]["arxiv"], ID);
    assert_eq!(rows[1]["arxiv"], Value::Null);
    assert_eq!(rows[0]["url"], format!("https://www.alphaxiv.org/abs/{ID}"));
    assert!(!result.to_string().contains(KEY));
    assert!(lib("list", json!({})).unwrap()["papers"].as_array().unwrap().is_empty());
    let r = lib("alphaxiv_search", json!({"query":"Byte Latent Transformer"})).unwrap();
    assert_eq!(r["papers"][0]["arxiv"], ID);
    assert_eq!(lib("alphaxiv_search", json!({"query":"missing"})).unwrap()["papers"], json!([]));

    let first = lib("alphaxiv_import", json!({"id":ID,"project":"lab"})).unwrap();
    assert_eq!(first["added"], true);
    assert_eq!(first["paper"]["pdf"], true);
    assert_eq!(first["paper"]["source"], "alphaxiv");
    let id = first["paper"]["id"].as_str().unwrap();
    assert_eq!(lib("pdf", json!({"id":id})).unwrap()["data"], enc(ORIGINAL));
    lib("edit", json!({"id":id,"title":"Edited local title","authors":["Own author"],"year":2025,"venue":"Lab"}))
        .unwrap();
    lib("set_pdf", json!({"id":id,"data":enc(CUSTOM)})).unwrap();
    lib("add_note", json!({"id":id,"page":1,"text":"Own note"})).unwrap();
    let repeat = lib("alphaxiv_import", json!({"id":ID,"project":"other"})).unwrap();
    assert_eq!(repeat["added"], false);
    assert_eq!(repeat["paper"]["title"], "Edited local title");
    assert_eq!(repeat["paper"]["notes"], 1);
    assert_eq!(repeat["paper"]["pins"], json!(["lab"]));
    assert_eq!(lib("pdf", json!({"id":id})).unwrap()["data"], enc(CUSTOM));
    // A DOI-only record is only discovered after the arXiv lookup. It must be
    // returned unchanged, not gain a new workspace pin or receive a PDF.
    let saved =
        lib("add", json!({"title":"My existing DOI paper","doi":"10.1234/synthetic","project":"doi-lab"})).unwrap();
    let same = lib("alphaxiv_import", json!({"id":"2412.12345","project":"new-lab"})).unwrap();
    assert_eq!(same["added"], false);
    assert_eq!(same["paper"], saved["paper"]);
    assert!(lib("alphaxiv_import", json!({"id":"private-id"})).is_err());
    assert!(lib("alphaxiv_import", json!({"id":"../1234567"})).is_err());
    assert!(lib("alphaxiv_import", json!({"id":"https://evil.invalid/abs/2412.09871"})).is_err());

    mode.store(1, Ordering::SeqCst);
    let error = lib("alphaxiv_folders", json!({})).unwrap_err();
    assert!(error.contains("Settings > Research") && !error.contains(KEY));
    mode.store(2, Ordering::SeqCst);
    assert_eq!(lib("alphaxiv_folders", json!({})).unwrap()["folders"], json!([]));
    mode.store(3, Ordering::SeqCst);
    assert!(lib("alphaxiv_folders", json!({})).unwrap_err().contains("unreadable"));
    let requests = seen.lock().unwrap();
    assert!(requests.iter().filter(|r| r.target == "/mcp/v1").all(|r| r.authenticated));
    assert!(requests.iter().filter(|r| r.target != "/mcp/v1").all(|r| !r.authenticated));
    let calls: Vec<_> = requests.iter().filter(|r| r.method == "tools/call").collect();
    assert!(calls.iter().all(|r| matches!(r.name.as_str(), "list_library" | "lookup_paper")));
    assert!(calls.iter().any(|r| r.name == "list_library" && r.arguments == json!({"include_papers":true})));
    assert_eq!(requests.iter().filter(|r| r.target.starts_with("/api/query?")).count(), 2);
    assert_eq!(requests.iter().filter(|r| r.target.starts_with("/pdf/")).count(), 1);
}
