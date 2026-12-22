//! The `browser` command against a pretend Chrome: each run finds the running browser from the profile, acts in the
//! tab in use, and a browser that stops answering costs the run its time limit, not the turn.
#![allow(clippy::unwrap_used)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// A pretend Chrome on a port: answers each connection's CDP commands and keeps them. With `hang`, it never answers.
fn fake_chrome(hang: bool) -> (u16, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let got = Arc::new(Mutex::new(Vec::new()));
    let kept = got.clone();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let s = s.unwrap();
            let kept = kept.clone();
            std::thread::spawn(move || serve(s, kept, hang));
        }
    });
    (port, got)
}

fn serve(s: std::net::TcpStream, kept: Arc<Mutex<Vec<Value>>>, hang: bool) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut w = s;
    let mut key = String::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some(v) = line.strip_prefix("Sec-WebSocket-Key:") {
            key = v.trim().to_string();
        }
    }
    write!(w, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", leeway_browser::ws::accept_for(&key)).unwrap();
    while let Ok((_, op, msg)) = leeway_browser::ws::read_frame(&mut r) {
        if op != 1 {
            continue;
        }
        let v: Value = serde_json::from_slice(&msg).unwrap();
        kept.lock().unwrap().push(v.clone());
        let method = v["method"].as_str().unwrap_or("");
        if hang && method != "Browser.getVersion" {
            continue;
        }
        let expr = v["params"]["expression"].as_str().unwrap_or("");
        let result = match method {
            "Browser.getVersion" => json!({"product": "Chrome/131.0"}),
            "Target.getTargets" => {
                json!({"targetInfos": [{"targetId": "T1", "type": "page", "url": "https://shop.test/", "title": "Shop"}]})
            }
            "Target.attachToTarget" => json!({"sessionId": "S1"}),
            "Runtime.evaluate" if expr.contains(".outline(") => {
                json!({"result": {"type": "string", "value": "- button \"Buy\" [ref=e1]\n"}})
            }
            "Runtime.evaluate" if expr.contains(".point(") => json!({"result": {"type": "object", "value": [55, 20]}}),
            "Runtime.evaluate" if expr.contains(".state(") => {
                json!({"result": {"type": "object", "value": {"url": "https://shop.test/", "title": "Shop"}}})
            }
            "Runtime.evaluate" if expr == "document.readyState" => {
                json!({"result": {"type": "string", "value": "complete"}})
            }
            "Runtime.evaluate" => json!({"result": {"type": "number", "value": 42}}),
            "Page.navigate" => json!({"frameId": "F", "loaderId": "L"}),
            _ => json!({}),
        };
        let b = json!({"id": v["id"], "result": result}).to_string().into_bytes();
        w.write_all(&leeway_browser::ws::frame(1, &b, [0; 4])).unwrap();
    }
}

fn point_at(home: &std::path::Path, port: u16) {
    let dir = home.join("browsers").join("profiles").join("_shared");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("leeway-endpoint.json"),
        json!({"engine": "cdp", "port": port, "path": "/devtools/browser/x"}).to_string(),
    )
    .unwrap();
}

#[test]
fn each_run_finds_the_browser_and_acts_in_the_tab_in_use() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", home.path());
    std::env::remove_var("LEEWAY_SESSION");
    use leeway_browser::cli::main;

    // Nothing running: only `open` starts a browser, and `quit` has nothing to do.
    assert_eq!(main(vec!["snapshot".into()]), 1);
    assert_eq!(main(vec!["quit".into()]), 0);

    let (port, got) = fake_chrome(false);
    point_at(home.path(), port);
    let sent = |m: &str| got.lock().unwrap().iter().filter(|v| v["method"] == m).cloned().collect::<Vec<_>>();

    assert_eq!(main(vec!["open".into(), "shop.test/cart".into()]), 0);
    assert_eq!(sent("Page.navigate")[0]["params"]["url"], "https://shop.test/cart");
    assert_eq!(sent("Page.navigate")[0]["sessionId"], "S1");
    assert_eq!(main(vec!["snapshot".into()]), 0);

    // A click goes in as a real press at the element's middle.
    assert_eq!(main(vec!["click".into(), "e1".into()]), 0);
    let presses: Vec<Value> = sent("Input.dispatchMouseEvent").into_iter().map(|v| v["params"].clone()).collect();
    assert!(presses.iter().any(|p| p["type"] == "mousePressed" && p["x"] == 55.0 && p["y"] == 20.0), "{presses:?}");
    assert!(presses.iter().any(|p| p["type"] == "mouseReleased"));

    assert_eq!(main(vec!["type".into(), "e1".into(), "hello".into(), "--submit".into()]), 0);
    assert_eq!(sent("Input.insertText")[0]["params"]["text"], "hello");
    assert!(sent("Input.dispatchKeyEvent").iter().any(|v| v["params"]["key"] == "Enter"));
    assert_eq!(main(vec!["eval".into(), "6*7".into()]), 0);
    assert_eq!(std::fs::read_to_string(home.path().join("browsers/profiles/_shared/leeway-tab")).unwrap(), "T1");

    // A browser that stops answering: the run gives up at its limit.
    let (port, _) = fake_chrome(true);
    point_at(home.path(), port);
    let start = std::time::Instant::now();
    assert_eq!(main(vec!["snapshot".into(), "--timeout".into(), "2".into()]), 124);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}
