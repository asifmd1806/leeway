//! The person's own Chrome, through Leeway's extension: the host carries each Leeway's messages to the extension and
//! back, and the browser opens, reads and closes tabs there, and keeps a copy of their downloads, as it does in the
//! Chrome it starts. A pretend extension stands in for Chrome.

use leeway_browser::extension::{self, read_frame, write_frame};
use leeway_browser::{global, Owner};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Two ends of a connection: one for the host (its stdin and stdout), one for the pretend extension.
fn pair() -> (TcpStream, TcpStream) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    let (b, _) = l.accept().unwrap();
    (a, b)
}

fn until(what: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// Start a host for `home` with a pretend extension, which hands each message it gets to `answer` (with a way to send
/// back) and keeps them all.
fn host(home: &Path, answer: impl Fn(&Value, &mut dyn FnMut(Value)) + Send + 'static) -> Arc<Mutex<Vec<Value>>> {
    let (host_end, ext_end) = pair();
    let (input, output) = (host_end.try_clone().unwrap(), host_end);
    let home = home.to_path_buf();
    std::thread::spawn(move || extension::run_host(&home, input, output));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        let mut out = ext_end.try_clone().unwrap();
        write_frame(&mut out, &json!({"hello": {"browser": "Chrome/137.0.1", "version": "0.1.0"}})).unwrap();
        let mut input = BufReader::new(ext_end);
        while let Ok(Some(msg)) = read_frame(&mut input) {
            kept.lock().unwrap().push(msg.clone());
            let c = msg["c"].clone();
            let mut send = |m: Value| {
                let _ = write_frame(&mut out, &json!({"c": c, "m": m}));
            };
            answer(&msg, &mut send);
        }
    });
    seen
}

#[test]
fn the_host_keeps_each_leeway_apart_and_checks_its_token() {
    let home = tempfile::tempdir().unwrap();
    let seen = host(home.path(), |msg, send| {
        if let Some(m) = msg.get("m") {
            send(json!({"id": m["id"], "result": {"echo": m["method"], "from": msg["c"]}}));
        }
    });
    let file = home.path().join("run/chrome-extension.json");
    assert!(until(|| file.exists()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(until(|| extension::ping(home.path()).is_ok_and(|r| r["browser"] == "Chrome/137.0.1")));

    // A wrong token gets nothing.
    let port = serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap()["port"].as_u64().unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    s.write_all(b"{\"token\":\"nope\"}\n").unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "{\"ok\":false}");

    // Two Leeways, each hearing only its own answers.
    let a = extension::connect(home.path(), Box::new(|_| {}), Box::new(|| {})).unwrap();
    let b = extension::connect(home.path(), Box::new(|_| {}), Box::new(|| {})).unwrap();
    let ra = a.call(None, "Browser.getVersion", json!({})).unwrap();
    let rb = b.call(Some("tab-1"), "Page.navigate", json!({"url": "about:blank"})).unwrap();
    assert_eq!(ra["echo"], "Browser.getVersion");
    assert_eq!(rb["echo"], "Page.navigate");
    assert_ne!(ra["from"], rb["from"]);
    // The session goes along to the extension.
    assert!(seen.lock().unwrap().iter().any(|m| m["m"]["sessionId"] == "tab-1"));

    // A command over Chrome's 1 MB limit is refused here, and the connection carries on.
    let big = "x".repeat(extension::MAX_TO_EXTENSION);
    assert!(a.call(None, "Runtime.evaluate", json!({"expression": big})).unwrap_err().contains("too big"));
    assert!(a.call(None, "Browser.getVersion", json!({})).is_ok());

    // Closing one tells the extension, which lets go of that Leeway's tabs.
    a.close();
    assert!(until(|| seen.lock().unwrap().iter().any(|m| m["close"] == true && m["c"] == ra["from"])));
    assert!(b.call(None, "Browser.getVersion", json!({})).is_ok());
}

/// A pretend Chrome behind the extension: one tab, T1, that loads a page with a heading and a button and downloads a
/// file the extension says it saved at `saved`.
fn pretend_chrome(saved: PathBuf) -> impl Fn(&Value, &mut dyn FnMut(Value)) + Send + 'static {
    move |msg, send| {
        let Some(m) = msg.get("m") else { return };
        let (id, method) = (m["id"].clone(), m["method"].as_str().unwrap_or(""));
        let tab = json!({"targetId": "T1", "type": "page", "title": "Notes", "url": "http://localhost:5173/"});
        let result = match method {
            "Browser.getVersion" => json!({"product": "Chrome/137.0.1"}),
            "Target.getTargets" => json!({"targetInfos": []}),
            "Target.createTarget" => {
                send(json!({"method": "Target.attachedToTarget", "params": {"sessionId": "tab-1", "targetInfo": {"targetId": "T1", "type": "page", "url": "about:blank"}, "waitingForDebugger": false}}));
                json!({"targetId": "T1"})
            }
            "Page.navigate" => {
                send(json!({"id": id, "result": {"frameId": "T1", "loaderId": "L1"}}));
                send(json!({"method": "Page.frameStartedLoading", "params": {"frameId": "T1"}, "sessionId": "tab-1"}));
                send(json!({"method": "Target.targetInfoChanged", "params": {"targetInfo": tab}}));
                send(json!({"method": "Page.frameStoppedLoading", "params": {"frameId": "T1"}, "sessionId": "tab-1"}));
                return;
            }
            "Target.getTargetInfo" => json!({"targetInfo": tab}),
            "Accessibility.getFullAXTree" => json!({"nodes": [
                {"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "Notes"}, "childIds": ["2", "3"]},
                {"nodeId": "2", "parentId": "1", "role": {"value": "heading"}, "name": {"value": "Your notes"}, "properties": [{"name": "level", "value": {"value": 1}}], "childIds": []},
                {"nodeId": "3", "parentId": "1", "role": {"value": "button"}, "name": {"value": "Get the notes"}, "backendDOMNodeId": 7, "childIds": []}
            ]}),
            "Runtime.evaluate" => {
                // The page starts a download, which Chrome saves in the person's downloads folder.
                send(json!({"method": "Browser.downloadWillBegin", "params": {"guid": "g1", "url": "http://localhost:5173/notes.txt", "suggestedFilename": "notes.txt", "frameId": "T1"}}));
                send(json!({"method": "Browser.downloadProgress", "params": {"guid": "g1", "state": "completed", "receivedBytes": 11, "totalBytes": 11, "filePath": saved.display().to_string()}}));
                json!({"result": {"type": "string", "value": "ok"}})
            }
            "Target.closeTarget" => {
                send(json!({"method": "Target.targetDestroyed", "params": {"targetId": "T1"}}));
                json!({"success": true})
            }
            _ => json!({}),
        };
        send(json!({"id": id, "result": result}));
    }
}

#[test]
fn the_browser_works_in_the_persons_own_chrome() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_BROWSER_NO_DOWNLOAD", "1");
    std::env::remove_var("LEEWAY_CHROME");
    let owner = Owner { session: "s1".into(), project: Some("demo".into()), folders: vec![] };

    // Picked, but no Chrome has the extension connected: the browser says how to fix it.
    std::fs::write(home.join("config.json"), json!({"browser": {"chrome": "extension"}}).to_string()).unwrap();
    assert!(extension::in_use());
    let err = global().open(&owner, None).unwrap_err().to_string();
    assert!(err.contains("extension isn't connected"), "{err}");

    let saved = tmp.path().join("Downloads/notes.txt");
    std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
    std::fs::write(&saved, "hello notes").unwrap();
    let seen = host(&home, pretend_chrome(saved.clone()));
    assert!(until(|| extension::ping(&home).is_ok()));

    let b = global();
    let tab = b.open(&owner, None).unwrap();
    assert_eq!(tab.info()["yours"], true);
    // Its page keeps the size of the person's window: the panel shows it scaled.
    assert!(tab.window);
    b.go(&tab.id, "localhost:5173").unwrap();
    b.wait_loaded(&tab.id, Duration::from_secs(5), &AtomicBool::new(false));
    let snap = b.snapshot(&tab.id).unwrap();
    assert!(snap.contains("Your notes") && snap.contains("button \"Get the notes\""), "{snap}");
    assert_eq!(b.tab(&tab.id).unwrap().title, "Notes");
    // The site list is in place in the person's Chrome too.
    let sent = || seen.lock().unwrap().iter().filter_map(|m| m["m"]["method"].as_str().map(|s| format!("{s} {}", m["m"]["sessionId"].as_str().unwrap_or("-")))).collect::<Vec<_>>();
    assert!(sent().contains(&"Fetch.enable tab-1".to_string()), "{:?}", sent());

    // Downloads: Leeway keeps a copy for the chat; the person's own file stays where their Chrome put it.
    b.eval(&tab.id, "document.querySelector('a').click()").unwrap();
    let got = b.new_downloads(&tab.id, Duration::from_secs(5), Duration::from_secs(5), &AtomicBool::new(false));
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].state, "done", "{got:?}");
    assert_eq!(std::fs::read_to_string(got[0].path.as_ref().unwrap()).unwrap(), "hello notes");
    assert!(saved.exists());

    // No window to go back from, and no data of the person's to clear.
    assert!(b.set_window(&tab.id, false).is_err());
    assert!(b.clear_data(extension::KEY).is_err());

    b.close(&tab.id).unwrap();
    assert!(b.tab(&tab.id).is_none());
    // Done with it: Leeway lets go of the person's Chrome and disconnects, and Chrome stays open.
    global().shutdown();
    assert!(until(|| seen.lock().unwrap().iter().any(|m| m["close"] == true)));
    assert!(sent().contains(&"Browser.close -".to_string()));
}

/// The extension's own worker, against a pretend Chrome (extension/test), with Node.js where it's installed.
#[test]
fn the_extensions_worker_passes_its_tests() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("extension").join("test");
    let files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".test.js")).collect();
    assert!(!files.is_empty());
    let Ok(out) = std::process::Command::new("node").arg("--test").args(&files).output() else {
        eprintln!("node isn't installed; skipping the extension's worker tests");
        return;
    };
    assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}
