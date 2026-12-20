//! Files in and out of a real Chrome, and its profile: uploads into a file field and into a picker a button opens,
//! the person's pick for a picker, downloads into the chat's folder (and one too big), the profile's Chrome in a
//! window and back, and clearing the profile. Runs only when `LEEWAY_CHROME` names a Chrome; otherwise it says so and
//! passes.
#![allow(clippy::unwrap_used)]

use leeway_browser::{global, Owner};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAGE: &str = r#"<!doctype html><html><head><title>Files</title></head><body>
<label>Attach <input type="file" id="attach" multiple onchange="out.textContent = [...this.files].map(f => f.name + ':' + f.size).join(',')"></label>
<input type="file" id="hidden" style="display:none" onchange="out2.textContent = 'picked ' + [...this.files].map(f => f.name).join(',')">
<button onclick="document.getElementById('hidden').click()">Choose a file</button>
<a href="/notes.txt">Get the notes</a>
<p id="out"></p><p id="out2"></p>
</body></html>"#;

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
                let mut w = s;
                if first.contains(" /notes.txt ") {
                    let body = "hello notes";
                    let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=\"notes.txt\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                } else if first.contains(" /big.bin ") {
                    // Says it's 300 MB, then sends a little at a time.
                    let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"big.bin\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", 300u64 << 20);
                    for _ in 0..200 {
                        if w.write_all(&[0u8; 4096]).is_err() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                } else {
                    let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}", PAGE.len());
                }
            });
        }
    });
    port
}

fn ref_of(snap: &str, what: &str) -> String {
    let line = snap
        .lines()
        .find(|l| l.trim_start().trim_start_matches("- ").starts_with(what))
        .unwrap_or_else(|| panic!("no {what} in\n{snap}"));
    let i = line.find("[ref=").unwrap() + 5;
    line[i..].split(']').next().unwrap().to_string()
}

fn until(what: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn files_and_profiles_in_a_real_chrome() {
    if std::env::var_os("LEEWAY_CHROME").is_none() {
        eprintln!("LEEWAY_CHROME isn't set; skipping the Chrome test");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", home.path());
    std::fs::write(home.path().join("config.json"), json!({"browser": {}}).to_string()).unwrap();
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let ev = events.clone();
    global().set_sink(Arc::new(move |v| ev.lock().unwrap().push(v)));
    let b = global();
    let port = serve();
    let project = tempfile::tempdir().unwrap();
    let (a, c) = (project.path().join("a.txt"), project.path().join("b.txt"));
    std::fs::write(&a, "hello").unwrap();
    std::fs::write(&c, "abc").unwrap();
    let owner =
        Owner { session: "f1".into(), project: Some("demo".into()), folders: vec![project.path().to_path_buf()] };
    let none = AtomicBool::new(false);
    let text = |tab: &str| global().text(tab).unwrap();

    let tab = b.open(&owner, None).unwrap().id;
    b.go(&tab, &format!("localhost:{port}/")).unwrap();
    b.wait_loaded(&tab, Duration::from_secs(20), &none);
    let snap = b.snapshot(&tab).unwrap();
    let (attach, choose, link) = (
        ref_of(&snap, "button \"Attach"),
        ref_of(&snap, "button \"Choose a file\""),
        ref_of(&snap, "link \"Get the notes\""),
    );

    // Uploads: into a file field, then into the picker a button opens.
    let said = b.upload(&tab, Some(&attach), &[a.clone(), c.clone()], &none).unwrap();
    assert!(said.contains("a.txt, b.txt"), "{said}");
    assert!(until(|| text(&tab).contains("a.txt:5,b.txt:3")), "{}", text(&tab));
    b.upload(&tab, Some(&choose), std::slice::from_ref(&c), &none).unwrap();
    assert!(until(|| text(&tab).contains("picked b.txt")), "{}", text(&tab));
    // With no picker open and no ref, the agent is told what to give.
    assert!(b.upload(&tab, None, std::slice::from_ref(&a), &none).unwrap_err().to_string().contains("No file picker"));

    // The person's press opens a picker: the panel hears of it, and their pick goes to the page.
    b.click(&tab, &choose, "left", 1, 0).unwrap();
    assert!(until(|| b.tab(&tab).unwrap().info()["chooser"]["multiple"] == false), "{}", b.tab(&tab).unwrap().info());
    assert!(events.lock().unwrap().iter().any(|e| e["kind"] == "browser_tab" && e["tab"]["chooser"].is_object()));
    b.choose_files(&tab, Some(std::slice::from_ref(&a))).unwrap();
    assert!(until(|| text(&tab).contains("picked a.txt")), "{}", text(&tab));
    assert!(b.tab(&tab).unwrap().info()["chooser"].is_null());

    // Downloads land in the chat's folder, under their own names.
    b.click(&tab, &link, "left", 1, 0).unwrap();
    let got = b.new_downloads(&tab, Duration::from_secs(10), Duration::from_secs(15), &none);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].state, "done", "{got:?}");
    let path = got[0].path.clone().unwrap();
    assert_eq!(path, home.path().join("sessions/f1/downloads/notes.txt"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello notes");
    assert!(events.lock().unwrap().iter().any(|e| e["kind"] == "browser_download" && e["download"]["state"] == "done"));
    // An address that downloads leaves the page where it was; a second copy gets a number.
    b.go(&tab, &format!("localhost:{port}/notes.txt")).unwrap();
    let got = b.new_downloads(&tab, Duration::from_secs(10), Duration::from_secs(15), &none);
    assert_eq!(
        got[0].path.as_deref(),
        Some(home.path().join("sessions/f1/downloads/notes (2).txt").as_path()),
        "{got:?}"
    );
    // Too big: stopped, and nothing kept.
    b.go(&tab, &format!("localhost:{port}/big.bin")).unwrap();
    let got = b.new_downloads(&tab, Duration::from_secs(10), Duration::from_secs(15), &none);
    assert_eq!(got[0].state, "too_big", "{got:?}");
    assert!(!home.path().join("sessions/f1/downloads/big.bin").exists());
    assert_eq!(b.downloads("f1").len(), 3);

    // In a window and back: the tab keeps its id and its page. (With no display, the window can't open and the tab
    // stays in the panel.)
    let url = b.tab(&tab).unwrap().url;
    let opened = b.set_window(&tab, true);
    let t = b.tab(&tab).expect("the tab stays open");
    assert_eq!(t.window, opened.is_ok(), "{opened:?}");
    assert!(until(|| b.tab(&tab).is_some_and(|t| t.url == url && !t.loading)), "{:?}", b.tab(&tab).map(|t| t.url));
    assert!(until(|| b.text(&tab).is_ok_and(|t| t.contains("Choose a file"))));
    b.set_window(&tab, false).unwrap();
    assert!(!b.tab(&tab).unwrap().window);
    assert!(until(|| b.text(&tab).is_ok_and(|t| t.contains("Choose a file"))));

    // Clearing the profile closes its tabs and deletes its folder.
    let profile = leeway_browser::chrome::profile_dir("p-demo");
    assert!(profile.exists());
    assert!(leeway_browser::browser::data_size("p-demo") > 0);
    b.clear_data("p-demo").unwrap();
    assert!(b.tab(&tab).is_none());
    assert!(!profile.exists());
    assert_eq!(leeway_browser::browser::data_size("p-demo"), 0);
    // The next tab starts a fresh one.
    let again = b.open(&owner, None).unwrap().id;
    assert!(profile.exists());
    b.close(&again).unwrap();
    global().shutdown();
}
