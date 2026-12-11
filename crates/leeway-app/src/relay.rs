//! `leeway relay`: the backend on another computer, spoken to over SSH.
//!
//! A project whose folder is on an SSH host runs its sessions there: the agent, its tools, commands, the sandbox,
//! memory and transcripts are all on that computer. The app on this computer starts `leeway relay` there through
//! `ssh` (see [`crate::remote`]) and sends it the same commands the window sends the local backend ([`Backend::call`]);
//! the relay runs them with its own backend and sends back the answers and the backend's events.
//!
//! The protocol is JSON, one message per line, on the relay's standard input and output:
//!
//! * First the relay says who it is: `{"hello": {"protocol": 1, "version": "0.1.20", "home": "/home/me", "os":
//!   "linux", "arch": "x86_64"}}`.
//! * A request: `{"id": 7, "cmd": "list_sessions", "args": {...}}`. Each runs on its own thread, so a slow one never
//!   holds up the others.
//! * Its answer: `{"id": 7, "ok": ...}` or `{"id": 7, "error": "..."}`, in whatever order they finish.
//! * An event from the backend, at any time: `{"event": {...}}`.
//!
//! The relay ends when its input ends: when the connection drops or the app stops it.

use crate::backend::{Backend, BaseRegistry, PluginInfo, Sink};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

/// The protocol's version, in the hello. A change that an older app can't follow bumps it.
pub const PROTOCOL: u64 = 1;

/// What the relay says first.
pub fn hello() -> Value {
    json!({"hello": {
        "protocol": PROTOCOL,
        "version": leeway_host::install::release().unwrap_or(leeway_core::VERSION),
        "home": leeway_host::home_dir().display().to_string(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
    }})
}

type Out = Arc<Mutex<Box<dyn Write + Send>>>;

fn send(out: &Out, v: &Value) {
    if let Ok(mut w) = out.lock() {
        let _ = writeln!(w, "{v}");
        let _ = w.flush();
    }
}

/// Run the relay: a backend with `registry` and `plugins`, requests read from `input` and everything written to
/// `output`, until `input` ends.
pub fn serve(
    registry: BaseRegistry,
    plugins: Vec<PluginInfo>,
    input: Box<dyn BufRead + Send>,
    output: Box<dyn Write + Send>,
) {
    let out: Out = Arc::new(Mutex::new(output));
    let o = out.clone();
    let sink: Sink = Arc::new(move |v: Value| send(&o, &json!({ "event": v })));
    let backend = Arc::new(Backend::new(registry, plugins, sink));
    serve_with(backend, input, out);
}

/// [`serve`] with a backend already made (tests).
pub fn serve_with(backend: Arc<Backend>, input: Box<dyn BufRead + Send>, out: Out) {
    send(&out, &hello());
    let mut running: Vec<std::thread::JoinHandle<()>> = Vec::new();
    for line in input.lines() {
        running.retain(|h| !h.is_finished());
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                send(
                    &out,
                    &json!({"id": null, "error": format!("not JSON: {e}")}),
                );
                continue;
            }
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let Some(cmd) = req.get("cmd").and_then(Value::as_str).map(str::to_string) else {
            send(&out, &json!({"id": id, "error": "no cmd"}));
            continue;
        };
        let args = req.get("args").cloned().unwrap_or(Value::Null);
        let (b, o) = (backend.clone(), out.clone());
        let spawned = std::thread::Builder::new()
            .name("leeway-relay".into())
            .spawn(move || {
                let answer = match cmd.as_str() {
                    "ping" => Ok(json!("pong")),
                    _ => b.call(&cmd, args),
                };
                match answer {
                    Ok(v) => send(&o, &json!({"id": id, "ok": v})),
                    Err(e) => send(&o, &json!({"id": id, "error": e})),
                }
            });
        if let Ok(h) = spawned {
            running.push(h);
        }
    }
    // Answer what was asked before the input ended.
    for h in running {
        let _ = h.join();
    }
}

/// Make the output handle [`serve_with`] takes.
pub fn output(w: Box<dyn Write + Send>) -> Out {
    Arc::new(Mutex::new(w))
}
