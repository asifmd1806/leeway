//! The agent acting in a real Chrome: typing, ticking, picking, pressing, dialogs, keys, pictures, scripts, the
//! console and network lists, and who has the tab. Runs only when `LEEWAY_CHROME` names a Chrome; otherwise it says
//! so and passes.
#![allow(clippy::unwrap_used)]

use leeway_browser::{global, Owner};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FORM: &str = r#"<!doctype html><html><head><title>Form</title></head><body style="height:3000px">
<label>Name <input id="name"></label>
<label>Password <input id="pw" type="password"></label>
<label><input type="checkbox" id="agree"> Agree</label>
<label>Size <select id="size"><option value="s">Small</option><option value="m">Medium</option><option value="l">Large</option></select></label>
<button onclick="out.textContent = 'Sent ' + document.getElementById('name').value + ' ' + size.value + ' ' + agree.checked; console.log('sent', document.getElementById('name').value)">Send</button>
<button onclick="out.textContent = confirm('Sure?') ? 'yes' : 'no'">Ask</button>
<p id="out"></p>
<input id="keys" aria-label="Keys" onkeydown="k.textContent += event.key + ','"><p id="k"></p>
<script>fetch('/api/data', {headers: {Authorization: 'Bearer secret-token'}}).then(r => r.text()).then(t => console.log('got', t))</script>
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
                let (body, kind, extra) = if first.contains(" /api/data ") {
                    (r#"{"ok":1}"#, "application/json", "Set-Cookie: sid=abc\r\n")
                } else {
                    (FORM, "text/html", "")
                };
                let mut w = s;
                let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            });
        }
    });
    port
}

/// The ref the outline gives the line that starts with `what`.
fn ref_of(snap: &str, what: &str) -> String {
    let line = snap
        .lines()
        .find(|l| l.trim_start().trim_start_matches("- ").starts_with(what))
        .unwrap_or_else(|| panic!("no {what} in\n{snap}"));
    let i = line.find("[ref=").unwrap() + 5;
    line[i..].split(']').next().unwrap().to_string()
}

fn text(tab: &str) -> String {
    global().text(tab).unwrap()
}

fn until(what: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn acting_in_a_real_chrome() {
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
    let owner = Owner { session: "a1".into(), project: Some("demo".into()), folders: vec![] };
    let none = AtomicBool::new(false);

    let tab = b.open(&owner, None).unwrap().id;
    b.go(&tab, &format!("localhost:{port}/")).unwrap();
    b.wait_loaded(&tab, Duration::from_secs(20), &none);
    let snap = b.snapshot(&tab).unwrap();
    let (name, pw, agree, size) = (
        ref_of(&snap, "textbox \"Name\""),
        ref_of(&snap, "textbox \"Password\""),
        ref_of(&snap, "checkbox \"Agree\""),
        ref_of(&snap, "combobox \"Size"),
    );
    let (send, ask, keys) =
        (ref_of(&snap, "button \"Send\""), ref_of(&snap, "button \"Ask\""), ref_of(&snap, "textbox \"Keys\""));

    // Typing, ticking, picking and pressing, as a person would.
    b.type_into(&tab, &name, "Asif", false, false).unwrap();
    b.type_into(&tab, &name, "Asif", false, false).unwrap();
    b.type_into(&tab, &pw, "hunter2", false, false).unwrap();
    assert!(b.set_checked(&tab, &agree, true).unwrap().1);
    assert!(!b.set_checked(&tab, &agree, true).unwrap().1);
    assert_eq!(b.pick(&tab, &size, &["Large".into()]).unwrap().1, vec!["Large".to_string()]);
    assert!(b.pick(&tab, &size, &["Huge".into()]).unwrap_err().to_string().contains("Small, Medium, Large"));
    b.click(&tab, &send, "left", 1, 0).unwrap();
    assert!(until(|| text(&tab).contains("Sent Asif l true")), "{}", text(&tab));
    // The outline never shows what's typed in a password field.
    let snap = b.snapshot(&tab).unwrap();
    assert!(!snap.contains("hunter2"), "{snap}");
    assert!(b.tab(&tab).unwrap().mark.is_some());

    // Keys, with modifiers.
    b.type_into(&tab, &keys, "", false, false).unwrap();
    b.press(&tab, "Shift+a").unwrap();
    b.press(&tab, "Enter").unwrap();
    assert!(until(|| text(&tab).contains("Shift,A,Enter,")), "{}", text(&tab));

    // A confirm waits for an answer, and nothing else acts meanwhile.
    b.click(&tab, &ask, "left", 1, 0).unwrap();
    assert!(until(|| b.tab(&tab).unwrap().pending.is_some()));
    assert_eq!(b.tab(&tab).unwrap().info()["dialog"]["message"], "Sure?");
    assert!(b.ensure_no_dialog(&tab).is_err());
    assert!(b.snapshot(&tab).unwrap().contains("waiting on a confirm"));
    b.answer_dialog(&tab, true, None).unwrap();
    assert!(until(|| text(&tab).contains("yes")));
    assert!(b.tab(&tab).unwrap().pending.is_none());

    // Scripts, with and without an element.
    assert_eq!(b.run_script(&tab, "() => document.title", None).unwrap(), json!("Form"));
    assert_eq!(b.run_script(&tab, "document.title", None).unwrap(), json!("Form"));
    assert_eq!(b.run_script(&tab, "(el) => el.value", Some(&name)).unwrap(), json!("Asif"));

    // The console and the requests, without sign-ins.
    assert!(
        until(|| b.console(&tab, false, false).iter().any(|l| l.contains("got {\"ok\":1}"))),
        "{:?}",
        b.console(&tab, false, false)
    );
    assert!(b.console(&tab, false, false).iter().any(|l| l == "log: sent Asif"));
    let list = b.network(&tab, "/api/data");
    assert!(list.iter().any(|l| l.contains("GET 200")), "{list:?}");
    let id = list[0].trim_start_matches('[').split(']').next().unwrap().to_string();
    let full = b.request(&tab, &id).unwrap();
    assert!(full.contains("{\"ok\":1}"), "{full}");
    assert!(
        !full.contains("secret-token") && !full.to_lowercase().contains("set-cookie") && !full.contains("sid=abc"),
        "{full}"
    );

    // Scrolling, pictures, a phone's size.
    assert!(b.scroll(&tab, None, 0.0, 500.0).unwrap().contains("of the way down"));
    let png = b.screenshot(&tab, None, false).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    assert_eq!(&b.screenshot(&tab, Some(&send), false).unwrap()[1..4], b"PNG");
    let pic = b.preview(&tab, Some(&send)).unwrap();
    assert!(pic["data"].as_str().unwrap().len() > 100 && pic["box"]["w"].as_f64().unwrap() > 10.0, "{pic}");
    b.emulate(&tab, Some(leeway_browser::browser::Emulation::phone()), Some("dark")).unwrap();
    // A page with no viewport tag lays out at 980 px on a phone, as on a real one; the screen is the phone's.
    assert_eq!(b.eval(&tab, "screen.width").unwrap(), json!(390));
    assert_eq!(b.eval(&tab, "matchMedia('(prefers-color-scheme: dark)').matches").unwrap(), json!(true));
    b.emulate(&tab, None, Some("auto")).unwrap();

    // The call in words, for the card that asks the person.
    let words = leeway_browser::tools::describe_text("a1", "browser_click", &json!({"ref": send})).unwrap();
    assert_eq!(words, format!("Click **Send** on localhost:{port}"));

    // While the agent works the panel says so; a press from the person takes control, and the agent waits.
    let busy = b.busy(&tab, "Clicking Send");
    assert_eq!(b.tab(&tab).unwrap().busy.as_deref(), Some("Clicking Send"));
    b.input(&tab, "mouse", json!({"type": "mousePressed", "x": 5, "y": 5, "button": "left", "clickCount": 1})).unwrap();
    b.input(&tab, "mouse", json!({"type": "mouseReleased", "x": 5, "y": 5, "button": "left", "clickCount": 1}))
        .unwrap();
    assert!(b.tab(&tab).unwrap().person);
    let t = tab.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        global().set_control(&t, false).unwrap();
    });
    let start = Instant::now();
    b.wait_control(&tab, &none).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(300));
    drop(busy);
    assert!(until(|| b.tab(&tab).unwrap().busy.is_none()));
    assert!(events.lock().unwrap().iter().any(|e| e["kind"] == "browser_tab" && e["tab"]["person"] == true));

    b.close(&tab).unwrap();
    global().shutdown();
}
