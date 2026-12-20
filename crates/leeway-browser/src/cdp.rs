//! A Chrome DevTools Protocol connection: JSON commands out, their answers and Chrome's events back. The same
//! connection carries WebDriver BiDi to Firefox (see [`crate::bidi`]), whose messages have the same shape.
//!
//! Chrome speaks CDP over a pipe (`--remote-debugging-pipe`: messages end with a NUL byte, see [`crate::pipe`]) or a
//! WebSocket (`--remote-debugging-port`, see [`crate::ws`]). Either way a [`Conn`] owns a reader thread that hands
//! each answer to the call waiting for it and queues each event for a dispatcher thread, so an event handler may
//! itself call Chrome and wait without holding up the reader.
//!
//! Commands for a page go with its `sessionId` (CDP's flat sessions, from `Target.attachToTarget` or auto-attach);
//! commands for the browser go without one.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a command waits for Chrome's answer unless the caller says otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Sends one whole CDP message to Chrome.
pub trait Sender: Send {
    fn send(&mut self, message: &str) -> io::Result<()>;
}

/// Reads one whole CDP message from Chrome; `Ok(None)` when Chrome has closed its end.
pub trait Receiver: Send {
    fn recv(&mut self) -> io::Result<Option<String>>;
}

/// An event from Chrome: its method, its parameters and the page session it came from (None for the browser).
#[derive(Clone, Debug)]
pub struct Event {
    pub method: String,
    pub params: Value,
    pub session: Option<String>,
}

type Waiter = mpsc::Sender<Result<Value, String>>;

struct Inner {
    sender: Mutex<Box<dyn Sender>>,
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, Waiter>>,
    closed: AtomicBool,
}

/// A connection to one Chrome. Cloning it shares the connection.
#[derive(Clone)]
pub struct Conn {
    inner: Arc<Inner>,
}

impl Conn {
    /// Start reading `receiver` on a thread of its own. Events go to `on_event`, one at a time, on a dispatcher
    /// thread; `on_close` runs once when Chrome's end closes.
    pub fn start(
        sender: Box<dyn Sender>,
        mut receiver: Box<dyn Receiver>,
        on_event: Box<dyn Fn(Event) + Send>,
        on_close: Box<dyn FnOnce() + Send>,
    ) -> Conn {
        let inner = Arc::new(Inner {
            sender: Mutex::new(sender),
            next: AtomicU64::new(0),
            waiting: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
        });
        let (ev_tx, ev_rx) = mpsc::channel::<Event>();
        let _ = std::thread::Builder::new().name("leeway-cdp-events".into()).spawn(move || {
            for ev in ev_rx {
                on_event(ev);
            }
            on_close();
        });
        let reader = inner.clone();
        let _ = std::thread::Builder::new().name("leeway-cdp-reader".into()).spawn(move || {
            while let Ok(Some(msg)) = receiver.recv() {
                let Ok(v) = serde_json::from_str::<Value>(&msg) else { continue };
                if let Some(id) = v.get("id").and_then(Value::as_u64) {
                    let waiter = reader.waiting.lock().ok().and_then(|mut w| w.remove(&id));
                    if let Some(w) = waiter {
                        let answer = match v.get("error") {
                            // CDP: `error: {message}`; WebDriver BiDi (see `bidi`): `error: "code", message`.
                            Some(e) => Err(e
                                .get("message")
                                .or(v.get("message"))
                                .and_then(Value::as_str)
                                .or(e.as_str())
                                .unwrap_or("the browser refused the command")
                                .to_string()),
                            None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                        };
                        let _ = w.send(answer);
                    }
                } else if let Some(method) = v.get("method").and_then(Value::as_str) {
                    let session = v.get("sessionId").and_then(Value::as_str).map(str::to_string);
                    let params = v.get("params").cloned().unwrap_or(Value::Null);
                    if ev_tx.send(Event { method: method.to_string(), params, session }).is_err() {
                        break;
                    }
                }
            }
            reader.closed.store(true, Ordering::SeqCst);
            // Every call still waiting gets an answer now, rather than its timeout.
            if let Ok(mut w) = reader.waiting.lock() {
                for (_, tx) in w.drain() {
                    let _ = tx.send(Err("the browser closed".into()));
                }
            }
        });
        Conn { inner }
    }

    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }

    fn write(&self, id: u64, session: Option<&str>, method: &str, params: Value) -> Result<(), String> {
        if self.is_closed() {
            return Err("the browser closed".into());
        }
        let mut msg = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            msg["sessionId"] = Value::String(s.to_string());
        }
        let text = msg.to_string();
        let mut sender = self.inner.sender.lock().map_err(|e| e.to_string())?;
        sender.send(&text).map_err(|e| format!("couldn't reach Chrome: {e}"))
    }

    /// Send a command and wait for Chrome's answer (its `result`, or the error's message).
    pub fn call(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
        self.call_timeout(session, method, params, DEFAULT_TIMEOUT)
    }

    pub fn call_timeout(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.inner.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.inner.waiting.lock().map_err(|e| e.to_string())?.insert(id, tx);
        if let Err(e) = self.write(id, session, method, params) {
            if let Ok(mut w) = self.inner.waiting.lock() {
                w.remove(&id);
            }
            return Err(e);
        }
        match rx.recv_timeout(timeout) {
            Ok(answer) => answer,
            Err(_) => {
                if let Ok(mut w) = self.inner.waiting.lock() {
                    w.remove(&id);
                }
                Err(format!("the browser didn't answer {method} within {} s", timeout.as_secs()))
            }
        }
    }

    /// Like `call`, but stops waiting once `stop` says so (checked every 50 ms) and answers `Null` then. For input
    /// that may open a dialog: Chrome answers that input only once the dialog closes.
    pub fn call_unless(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
        stop: &dyn Fn() -> bool,
    ) -> Result<Value, String> {
        let id = self.inner.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.inner.waiting.lock().map_err(|e| e.to_string())?.insert(id, tx);
        let forget = || {
            if let Ok(mut w) = self.inner.waiting.lock() {
                w.remove(&id);
            }
        };
        if let Err(e) = self.write(id, session, method, params) {
            forget();
            return Err(e);
        }
        let until = std::time::Instant::now() + DEFAULT_TIMEOUT;
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(answer) => return answer,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("the browser closed".into()),
                Err(mpsc::RecvTimeoutError::Timeout) if stop() => {
                    forget();
                    return Ok(Value::Null);
                }
                Err(mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() >= until => {
                    forget();
                    return Err(format!("the browser didn't answer {method} within {} s", DEFAULT_TIMEOUT.as_secs()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Send a command without waiting for its answer (acknowledging a screencast frame, letting a request through).
    pub fn post(&self, session: Option<&str>, method: &str, params: Value) {
        let id = self.inner.next.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.write(id, session, method, params);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pretend Chrome: answers every command with its own method name, and sends one event first.
    struct Fake {
        out: mpsc::Sender<String>,
    }
    impl Sender for Fake {
        fn send(&mut self, message: &str) -> io::Result<()> {
            let v: Value = serde_json::from_str(message).unwrap();
            let id = v["id"].as_u64().unwrap();
            let reply = if v["method"] == "Fail.me" {
                json!({"id": id, "error": {"message": "no such thing"}})
            } else {
                json!({"id": id, "result": {"method": v["method"], "session": v.get("sessionId")}})
            };
            self.out.send(reply.to_string()).map_err(|_| io::ErrorKind::BrokenPipe.into())
        }
    }
    struct FakeIn {
        rx: mpsc::Receiver<String>,
    }
    impl Receiver for FakeIn {
        fn recv(&mut self) -> io::Result<Option<String>> {
            Ok(self.rx.recv().ok())
        }
    }

    #[test]
    fn calls_get_their_answers_and_events_reach_the_handler() {
        let (tx, rx) = mpsc::channel();
        tx.send(json!({"method": "Page.loadEventFired", "params": {"t": 1}, "sessionId": "S1"}).to_string()).unwrap();
        let (seen_tx, seen_rx) = mpsc::channel();
        let conn = Conn::start(
            Box::new(Fake { out: tx.clone() }),
            Box::new(FakeIn { rx }),
            Box::new(move |e| {
                let _ = seen_tx.send(e);
            }),
            Box::new(|| {}),
        );
        let ev = seen_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((ev.method.as_str(), ev.session.as_deref()), ("Page.loadEventFired", Some("S1")));
        let r = conn.call(Some("S1"), "Page.navigate", json!({"url": "about:blank"})).unwrap();
        assert_eq!(r["method"], "Page.navigate");
        assert_eq!(r["session"], "S1");
        assert_eq!(conn.call(None, "Fail.me", json!({})).unwrap_err(), "no such thing");
        drop(tx);
    }

    #[test]
    fn input_that_opens_a_dialog_stops_waiting_for_its_answer() {
        struct Silent;
        impl Sender for Silent {
            fn send(&mut self, _: &str) -> io::Result<()> {
                Ok(())
            }
        }
        let (_tx, rx) = mpsc::channel::<String>();
        let conn = Conn::start(Box::new(Silent), Box::new(FakeIn { rx }), Box::new(|_| {}), Box::new(|| {}));
        let start = std::time::Instant::now();
        let dialog = || start.elapsed() > Duration::from_millis(150);
        assert_eq!(conn.call_unless(None, "Input.dispatchMouseEvent", json!({}), &dialog).unwrap(), Value::Null);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_closed_chrome_answers_waiting_calls_at_once() {
        struct Silent;
        impl Sender for Silent {
            fn send(&mut self, _: &str) -> io::Result<()> {
                Ok(())
            }
        }
        let (tx, rx) = mpsc::channel::<String>();
        let conn = Conn::start(Box::new(Silent), Box::new(FakeIn { rx }), Box::new(|_| {}), Box::new(|| {}));
        let c = conn.clone();
        let t = std::thread::spawn(move || c.call(None, "Browser.getVersion", json!({})));
        std::thread::sleep(Duration::from_millis(100));
        drop(tx);
        assert_eq!(t.join().unwrap().unwrap_err(), "the browser closed");
        assert!(conn.is_closed());
        assert!(conn.call(None, "Browser.getVersion", json!({})).is_err());
    }
}
