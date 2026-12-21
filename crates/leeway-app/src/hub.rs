//! The apps connected to a daemon that runs the backend: the host daemon on an SSH host ([`crate::hostd`]) and the
//! app daemon on this computer ([`crate::daemon`]). Each connection speaks the relay's protocol ([`crate::relay`]):
//! the daemon's hello first, then requests and their answers, and the backend's events, each numbered (`seq`) and
//! kept for a while so an app that connects again gets the ones it missed (`attach`).

use crate::backend::{Backend, Sink};
use crate::relay::{self, Out};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

/// How much of the recent events a daemon keeps for an app that connects again: an app that missed more reads its
/// sessions again instead.
const RING_BYTES: usize = 4 << 20;

/// The apps connected to a daemon, the events kept for apps that connect again, and whether it has stopped taking new
/// apps.
pub struct Hub {
    id: String,
    state: Mutex<HubState>,
    /// What the daemon adds to the relay's hello.
    about: Mutex<serde_json::Map<String, Value>>,
}

struct Client {
    n: u64,
    out: Out,
    /// Gets events: after its `attach`, or its first other request.
    live: bool,
}

#[derive(Default)]
struct HubState {
    next: u64,
    clients: Vec<Client>,
    closing: bool,
    /// The last event's number.
    seq: u64,
    /// Recent events as sent, oldest first, and their size.
    ring: VecDeque<(u64, String)>,
    ring_bytes: usize,
}

/// Write `line` to an app; false when it can't take it (gone, or not reading).
fn write_line(out: &Out, line: &str) -> bool {
    match out.lock() {
        Ok(mut w) => writeln!(w, "{line}").and_then(|_| w.flush()).is_ok(),
        Err(_) => false,
    }
}

impl Hub {
    pub fn new() -> Arc<Hub> {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        Arc::new(Hub {
            id: format!("{:x}-{:x}", std::process::id(), nanos),
            state: Mutex::default(),
            about: Mutex::default(),
        })
    }

    /// This daemon's id, new on each start.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The backend's events: each is numbered (`seq`), kept for apps that connect again, and sent to every app that
    /// gets events. They are written under the hub's lock, so each app gets them in order.
    pub fn sink(self: &Arc<Self>) -> Sink {
        let hub = Arc::downgrade(self);
        Arc::new(move |v: Value| {
            let Some(hub) = hub.upgrade() else { return };
            let Ok(mut s) = hub.state.lock() else { return };
            s.seq += 1;
            let seq = s.seq;
            let line = json!({ "event": v, "seq": seq }).to_string();
            // An app that can't take an event (gone, or not reading) gets no more of them.
            s.clients.retain(|c| !c.live || write_line(&c.out, &line));
            s.ring_bytes += line.len();
            s.ring.push_back((seq, line));
            while s.ring_bytes > RING_BYTES {
                match s.ring.pop_front() {
                    Some((_, l)) => s.ring_bytes -= l.len(),
                    None => break,
                }
            }
        })
    }

    /// The hello an app gets first: the relay's, with this daemon's id.
    pub fn hello(&self) -> Value {
        let mut h = relay::hello();
        h["hello"]["daemon_id"] = json!(self.id);
        if let (Ok(about), Some(o)) = (self.about.lock(), h["hello"].as_object_mut()) {
            o.extend(about.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        h
    }

    /// Add `key` to the hello every app gets from now on.
    pub fn tell(&self, key: &str, value: Value) {
        if let Ok(mut about) = self.about.lock() {
            about.insert(key.to_string(), value);
        }
    }

    /// Say hello on `out` and add it to the connections, unless the daemon is closing. Both happen under the hub's
    /// lock, so a closing daemon sends no hello.
    pub(crate) fn join(&self, out: Out) -> Option<u64> {
        let mut s = self.state.lock().ok()?;
        if s.closing {
            return None;
        }
        relay::send(&out, &self.hello());
        s.next += 1;
        let n = s.next;
        s.clients.push(Client { n, out, live: false });
        Some(n)
    }

    /// `attach {client, last_seq, daemon_id}`: an app (connecting again, or for the first time) says which events it
    /// has. When `daemon_id` is this daemon's and every event after `last_seq` is still kept, those are sent to it
    /// first, in order, and the answer says `replayed: true`; otherwise it says false, and an app that had sessions
    /// open reads them again. From then on the app gets events.
    pub(crate) fn attach(&self, n: u64, args: &Value) -> Value {
        let Ok(mut s) = self.state.lock() else { return json!({"replayed": false}) };
        let last = args.get("last_seq").and_then(Value::as_u64).unwrap_or(0);
        let same = args.get("daemon_id").and_then(Value::as_str) == Some(self.id.as_str());
        let kept_from = s.ring.front().map_or(s.seq + 1, |(q, _)| *q);
        let replayed = same && last <= s.seq && kept_from <= last + 1;
        let HubState { clients, ring, .. } = &mut *s;
        if let Some(c) = clients.iter_mut().find(|c| c.n == n) {
            if replayed {
                for (_, line) in ring.iter().filter(|(q, _)| *q > last) {
                    let _ = write_line(&c.out, line);
                }
            }
            c.live = true;
        }
        // The connection's own window (see crate::relay::view_of), so the app can tell its own messages from others'.
        json!({"replayed": replayed, "daemon_id": self.id, "seq": s.seq, "view": n.to_string()})
    }

    /// An app that asks for anything gets events from then on, whether or not it attached.
    pub(crate) fn live(&self, n: u64) {
        if let Ok(mut s) = self.state.lock() {
            if let Some(c) = s.clients.iter_mut().find(|c| c.n == n && !c.live) {
                c.live = true;
            }
        }
    }

    /// Drop a connection. The daemon carries on with whatever runs.
    pub(crate) fn leave(&self, n: u64) {
        if let Ok(mut s) = self.state.lock() {
            s.clients.retain(|c| c.n != n);
        }
    }

    /// Stop taking apps when none is connected and `idle` says so. True when the daemon closes now.
    pub(crate) fn close_if(&self, idle: impl FnOnce() -> bool) -> bool {
        let Ok(mut s) = self.state.lock() else { return false };
        if s.closing || !s.clients.is_empty() || !idle() {
            return false;
        }
        s.closing = true;
        true
    }

    /// How many apps are connected.
    pub fn connected(&self) -> usize {
        self.state.lock().map(|s| s.clients.len()).unwrap_or(0)
    }
}

/// What a daemon answers itself, before the backend: `attach` here, and what `extra` takes (the app daemon's own
/// commands). Everything else goes to the backend.
pub type Extra<'a> = &'a (dyn Fn(u64, &str, &Value) -> Option<relay::Handled> + Sync);

/// Serve one app: say hello on `out`, then run what it asks from `input` until its input ends and every request is
/// answered. What it started carries on. Returns at once when the daemon is closing.
pub fn serve(hub: &Hub, backend: &Arc<Backend>, input: Box<dyn BufRead + Send>, out: Out, extra: Option<Extra>) {
    let Some(n) = hub.join(out.clone()) else { return };
    let hook = |cmd: &str, args: &Value| {
        if cmd == "attach" {
            return Some(relay::Handled::Now(Ok(hub.attach(n, args))));
        }
        hub.live(n);
        extra.and_then(|f| f(n, cmd, args))
    };
    let conn = n.to_string();
    relay::serve_lines(backend.clone(), input, out, &conn, Some(&hook));
    hub.leave(n);
}
