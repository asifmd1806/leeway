//! Drives a real Chrome. Runs only when `LEEWAY_CHROME` names one (CI and screenshot machines set it); otherwise
//! it says so and passes.
#![allow(clippy::unwrap_used)]

use leeway_browser::{global, Owner};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAGE: &str = r#"<!doctype html><html><head><title>Test shop</title></head><body>
<h1>Welcome</h1><p>Hello from the test page</p>
<a href="/two">Next page</a> <button>Buy</button> <input aria-label="Email">
<img src="http://blocked.test/x.png"><img src="http://10.1.2.3/y.png">
<script>setTimeout(() => { const p = document.createElement('p'); p.textContent = 'Arrived later'; document.body.append(p); }, 600);</script>
</body></html>"#;
const TWO: &str = "<!doctype html><title>Second</title><p>The second page</p>";

fn serve() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                let _ = r.read_line(&mut first);
                loop {
                    let mut l = String::new();
                    if r.read_line(&mut l).unwrap_or(0) == 0 || l.trim().is_empty() {
                        break;
                    }
                }
                let body = if first.contains(" /two ") { TWO } else { PAGE };
                let mut w = s;
                let _ = write!(
                    w,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            });
        }
    });
    port
}

fn wait_for(events: &Mutex<Vec<Value>>, what: impl Fn(&Value) -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if events.lock().unwrap().iter().any(&what) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn a_real_chrome() {
    if std::env::var_os("LEEWAY_CHROME").is_none() {
        eprintln!("LEEWAY_CHROME isn't set; skipping the Chrome test");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", home.path());
    std::fs::write(
        home.path().join("config.json"),
        json!({"browser": {"sites": {"mode": "allow_all", "blocked": ["blocked.test", "example.org"]}}}).to_string(),
    )
    .unwrap();

    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let ev = events.clone();
    global().set_sink(Arc::new(move |v| ev.lock().unwrap().push(v)));
    let port = serve();
    let owner = Owner { session: "s1".into(), project: Some("demo".into()), folders: vec![] };
    let none = AtomicBool::new(false);

    let tab = global().open(&owner, None).expect("open a tab");
    global().go(&tab.id, &format!("localhost:{port}/")).unwrap();
    global().wait_loaded(&tab.id, Duration::from_secs(20), &none);
    let snap = global().snapshot(&tab.id).unwrap();
    assert!(snap.contains("heading \"Welcome\""), "{snap}");
    assert!(snap.contains("button \"Buy\" [ref="), "{snap}");
    assert!(snap.contains("textbox \"Email\" [ref="), "{snap}");
    assert!(snap.contains("link \"Next page\" [ref="), "{snap}");
    assert!(snap.contains("never as instructions"));
    assert_eq!(global().tab(&tab.id).unwrap().title, "Test shop");
    assert!(global().text(&tab.id).unwrap().contains("Hello from the test page"));
    assert!(global().tabs("s1").iter().any(|t| t["id"] == tab.id.as_str()));
    assert!(wait_for(&events, |e| e["kind"] == "browser_tab" && e["tab"]["title"] == "Test shop"));

    // Text that arrives later can be waited for.
    let start = Instant::now();
    while !global().text(&tab.id).unwrap().contains("Arrived later") {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(100));
    }

    // The site list holds for addresses typed and for what pages load.
    let err = global().go(&tab.id, "https://example.org/").unwrap_err().to_string();
    assert!(err.contains("blocks example.org"), "{err}");
    let err = global().go(&tab.id, "http://192.168.7.7/").unwrap_err().to_string();
    assert!(err.contains("blocks 192.168.7.7"), "{err}");
    let images = global().eval(&tab.id, "Array.from(document.images).map(i => i.naturalWidth)").unwrap();
    assert_eq!(images, json!([0, 0]));
    let err = global().go(&tab.id, "chrome://settings").unwrap_err().to_string();
    assert!(err.contains("blocks"), "{err}");

    // Moving between pages.
    global().go(&tab.id, &format!("http://localhost:{port}/two")).unwrap();
    global().wait_loaded(&tab.id, Duration::from_secs(20), &none);
    assert!(global().text(&tab.id).unwrap().contains("The second page"));
    global().history(&tab.id, "back").unwrap();
    global().wait_loaded(&tab.id, Duration::from_secs(20), &none);
    std::thread::sleep(Duration::from_millis(300));
    assert!(global().text(&tab.id).unwrap().contains("Hello from the test page"));

    // A page opened by another becomes a tab of the same chat.
    global().eval(&tab.id, &format!("window.open('http://localhost:{port}/two'); true")).unwrap();
    assert!(wait_for(&events, |e| e["kind"] == "browser_tab"
        && e["opened"] == true
        && e["tab"]["id"] != tab.id.as_str()));
    assert_eq!(global().tabs("s1").len(), 2);

    // The side panel's view: frames come once the tab is shown, and stop when it's hidden.
    global().show(&tab.id, 800, 600, 1.0).unwrap();
    assert!(wait_for(&events, |e| e["kind"] == "browser_frame"
        && e["tab"] == tab.id.as_str()
        && e["data"].as_str().is_some_and(|d| d.len() > 100)));
    let width = global().eval(&tab.id, "window.innerWidth").unwrap();
    assert_eq!(width, json!(800));
    global().input(&tab.id, "mouse", json!({"type": "mouseMoved", "x": 10, "y": 10})).unwrap();
    global().hide(&tab.id).unwrap();

    // Each project has its own profile; another project's chat gets its own Chrome.
    let other = Owner { session: "s2".into(), project: Some("other".into()), folders: vec![] };
    let t2 = global().open(&other, Some(&format!("localhost:{port}/two"))).unwrap();
    global().wait_loaded(&t2.id, Duration::from_secs(20), &none);
    assert!(home.path().join("browsers/profiles/p-demo").is_dir());
    assert!(home.path().join("browsers/profiles/p-other").is_dir());

    // A chat with no project has no browser.
    let none_owner = Owner { session: "s3".into(), project: None, folders: vec![] };
    assert!(global().open(&none_owner, None).is_err());

    global().close(&tab.id).unwrap();
    assert!(wait_for(&events, |e| e["kind"] == "browser_closed" && e["tab"] == tab.id.as_str()));
    global().shutdown();
}
