//! A relay whose app has gone (its input ended, as when the app quits or is upgraded) takes no new work but lets the
//! turn it is running finish, command included, before it ends; a turn that waits for the person's yes is stopped,
//! since nobody is left to answer it.

use leeway_app::relay;
use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Output the test can read while the relay writes it.
#[derive(Clone, Default)]
struct Out(Arc<Mutex<Vec<u8>>>);

impl Write for Out {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Out {
    fn lines(&self) -> Vec<Value> {
        let raw = self.0.lock().unwrap().clone();
        BufReader::new(&raw[..])
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str(&l).ok())
            .collect()
    }
}

/// The relay's input: lines the test sends one at a time; it ends when the sender is dropped.
struct In {
    rx: mpsc::Receiver<String>,
    left: Vec<u8>,
}

impl Read for In {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left.is_empty() {
            match self.rx.recv() {
                Ok(line) => self.left = format!("{line}\n").into_bytes(),
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.left.len());
        buf[..n].copy_from_slice(&self.left[..n]);
        self.left.drain(..n);
        Ok(n)
    }
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A relay with a scripted model: runs `requests` one after another (each answered before the next is sent), then
/// ends its input and returns once the requests are answered, with the backend and what the relay wrote.
fn relay_then_go(script: ScriptedProvider, requests: &[Value]) -> (Arc<Backend>, Out) {
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = script.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let out = Out::default();
    let o = relay::output(Box::new(out.clone()));
    let events = o.clone();
    let sink: Sink = Arc::new(move |v: Value| {
        if let Ok(mut w) = events.lock() {
            let _ = writeln!(w, "{}", json!({ "event": v }));
        }
    });
    let backend = Arc::new(Backend::new(
        registry,
        vec![PluginInfo {
            name: "none".into(),
            description: String::new(),
        }],
        sink,
    ));
    let (tx, rx) = mpsc::channel::<String>();
    let b = backend.clone();
    let serving = std::thread::spawn(move || {
        relay::serve_with(
            b,
            Box::new(BufReader::new(In {
                rx,
                left: Vec::new(),
            })),
            o,
        )
    });
    for r in requests {
        tx.send(r.to_string()).unwrap();
        let id = r["id"].clone();
        eventually(&format!("the answer to {r}"), || {
            out.lines().iter().any(|l| l["id"] == id)
        });
        let answer = out.lines().into_iter().find(|l| l["id"] == id).unwrap();
        assert!(answer.get("error").is_none(), "{answer}");
    }
    drop(tx);
    serving.join().unwrap();
    (backend, out)
}

fn setup(home: &Path) {
    std::env::set_var("LEEWAY_HOME", home);
    std::fs::create_dir_all(home).unwrap();
    std::fs::write(
        home.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
}

fn session(work: &Path, mode: &str, text: &str) -> Vec<Value> {
    vec![
        json!({"id": 1, "cmd": "save_settings", "args": {"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}}),
        json!({"id": 2, "cmd": "new_session", "args": {"workdir": work}}),
        json!({"id": 3, "cmd": "set_permission", "args": {"mode": mode}}),
        json!({"id": 4, "cmd": "send_message", "args": {"text": text}}),
    ]
}

#[test]
fn a_relay_whose_app_goes_finishes_its_turns_first() {
    let tmp = tempfile::tempdir().unwrap();
    setup(&tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    // A turn runs a two-second command when the app goes: the relay waits for the command and the model's reply.
    let marker = work.join("done.txt");
    let script = ScriptedProvider::new(vec![
        call(
            "c1",
            "bash",
            json!({"command": format!("sleep 2 && echo finished > {}", marker.display())}),
        ),
        reply("The long job finished."),
    ]);
    let started = Instant::now();
    let (backend, out) = relay_then_go(script, &session(&work, "bypass", "Run the long job."));
    assert!(
        !marker.exists(),
        "the command is still running when the input ends"
    );
    assert_eq!(backend.turns_running_here(), 1);
    relay::drain(&backend, Duration::from_millis(50));
    assert!(
        started.elapsed() >= Duration::from_millis(1500),
        "the relay waited for the turn"
    );
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "finished\n");
    assert_eq!(backend.turns_running_here(), 0);
    let lines = out.lines();
    assert!(
        lines.iter().any(|l| l["event"]["kind"] == "turn_end"),
        "the turn ended on its own"
    );
    assert!(
        serde_json::to_string(&lines)
            .unwrap()
            .contains("The long job finished."),
        "the reply after the command came"
    );

    // A turn waits for a yes when the app goes: nobody can answer it, so it is stopped and the command doesn't run.
    let marker = work.join("ran.txt");
    let script = ScriptedProvider::new(vec![
        call(
            "c2",
            "bash",
            json!({"command": format!("echo ran > {}", marker.display())}),
        ),
        reply("Stopped."),
    ]);
    let (backend, out) = relay_then_go(script, &session(&work, "ask", "Run it."));
    eventually("the tool call to ask", || {
        out.lines().iter().any(|l| l["event"]["kind"] == "approval")
    });
    let waiter = std::thread::spawn(move || {
        relay::drain(&backend, Duration::from_millis(50));
        backend
    });
    eventually("the relay to stop the turn that waited", || {
        waiter.is_finished()
    });
    assert_eq!(waiter.join().unwrap().turns_running_here(), 0);
    assert!(
        !marker.exists(),
        "the command that waited for a yes didn't run"
    );
}
