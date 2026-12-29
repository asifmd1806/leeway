//! A conversation with a speech-to-speech model, live.
//!
//! [`start`] connects to the model on a thread of its own and sends it the session's settings. Once the model has
//! them, the microphone opens: what it hears, with Leeway's own voice taken out, goes up in pieces of a tenth of a
//! second, and the model's voice plays on the speaker as it comes. The model hears when the person starts and stops
//! talking itself; when they talk over a reply, the reply stops at once and the model is told how much of it was heard.
//!
//! What the caller keeps comes back as [`Event`]s, in the order of the conversation: the person's words for each turn
//! ([`Event::Heard`]), then the reply's ([`Event::Said`]), and the tools the model calls ([`Event::Tool`]), whose
//! results go back with [`Live::tool_result`]. [`Live::status`] says how it is going, for the voice panel.
//!
//! The connection goes through `proxy` when one is given (an `http://` address, as the providers use).
//!
//! When the connection drops, or the provider ends the session because it ran its longest, a new one carries the
//! conversation on: it gets what was said so far, and the microphone stays open. It tries a few times before giving
//! up. When the provider refuses the key or the model, the conversation ends with an error that says which.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tungstenite::{Message, WebSocket};

use crate::audio::{self, Ear, Fault, Mic, Speaker};
use crate::proto::{self, Endpoint, Got, Refused, Setup};
use crate::Kind;

/// What the conversation hands back.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// What the person said in a turn.
    Heard(String),
    /// What the model said back.
    Said(String),
    /// The model calls a tool: its result goes back with [`Live::tool_result`].
    Tool { call_id: String, name: String, arguments: String },
    /// The conversation is over, and why if it didn't end on [`Live::stop`].
    Ended(Option<String>),
}

/// A settled line in the recent live transcript. The persisted chat remains the full record.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TranscriptLine {
    pub speaker: &'static str,
    pub text: String,
}

const RECENT_LINES: usize = 16;
const RECENT_CHARS: usize = 2048;

/// A bounded UTF-8 suffix; prefer a word boundary when it is near the cutoff.
fn recent_speech_tail(text: &str) -> String {
    let start = text.char_indices().rev().nth(RECENT_CHARS - 1).map(|(i, _)| i).unwrap_or(0);
    if start == 0 {
        return text.into();
    }
    let mut tail = &text[start..];
    if !text[..start].ends_with(char::is_whitespace) && !tail.starts_with(char::is_whitespace) {
        if let Some(space) = tail.find(char::is_whitespace) {
            if tail[..space].chars().count() <= 64 {
                tail = tail[space..].trim_start();
            }
        }
    }
    format!("… {}", tail.trim_start())
}

/// How the conversation is going.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    /// Still connecting: nothing is heard yet.
    pub connecting: bool,
    /// The person's words in the turn so far.
    pub hearing: String,
    /// The reply's words so far.
    pub saying: String,
    /// Recent settled speech from the same ordered events sent to the chat.
    pub transcript: Vec<TranscriptLine>,
    /// How loud the microphone is, from 0 to 1.
    pub level: f32,
    /// The model's voice is playing.
    pub speaking: bool,
    pub ended: bool,
    pub error: Option<String>,
    /// What the provider turned down, when it refused the conversation.
    pub refused: Option<Refused>,
}

enum Do {
    ToolResult { call_id: String, name: String, output: String },
    Typed(String),
    Hush,
}

/// A conversation in progress. Dropping it ends the conversation.
pub struct Live {
    status: Arc<Mutex<Status>>,
    tx: Sender<Do>,
    stop: Arc<AtomicBool>,
}

/// How long to wait for the connection and for the model to take the settings.
const CONNECT: Duration = Duration::from_secs(15);
/// How long a read waits for the model, between pieces of sound.
const POLL: Duration = Duration::from_millis(10);
/// How long a reply waits for the person's words to be written down, so the record keeps the conversation's order.
const WORDS_WAIT: Duration = Duration::from_secs(4);

/// How many times in a row a dropped connection is tried again.
const TRIES: u32 = 3;
/// A connection that stayed up this long counts as working: the tries start over when it drops.
const STEADY: Duration = Duration::from_secs(30);

/// Where each connection goes, asked again for every one (a key from a command may have changed).
pub type Connect = Box<dyn FnMut() -> Result<Endpoint, String> + Send>;

/// Start a conversation: `connect` says where to connect, with the provider's key and headers.
pub fn start(setup: Setup, connect: Connect, proxy: Option<String>, events: Sender<Event>) -> Live {
    let status = Arc::new(Mutex::new(Status { connecting: true, ..Status::default() }));
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = channel();
    let (st, halt) = (status.clone(), stop.clone());
    std::thread::spawn(move || {
        let mut setup = setup;
        let mut connect = connect;
        let mut talk = Talk::new(setup.kind, st.clone(), events);
        let end = talk.run(&mut setup, &mut connect, proxy.as_deref(), &rx, &halt);
        audio::hush();
        talk.flush();
        let (error, refused) = match end {
            Ok(()) => (None, None),
            Err(Fail::Dropped(e)) => (Some(e), None),
            Err(Fail::Over(e, r)) => (Some(e), r),
        };
        {
            let mut s = st.lock().unwrap_or_else(|p| p.into_inner());
            s.ended = true;
            s.connecting = false;
            s.speaking = false;
            s.level = 0.0;
            s.error = error.clone();
            s.refused = refused;
        }
        let _ = talk.events.send(Event::Ended(error));
    });
    Live { status, tx, stop }
}

impl Live {
    /// End the conversation: the reply stops, and what was heard and said so far still comes back.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// A tool's result, for the model to go on with.
    pub fn tool_result(&self, call_id: &str, name: &str, output: &str) {
        let _ = self.tx.send(Do::ToolResult { call_id: call_id.into(), name: name.into(), output: output.into() });
    }

    /// A message typed while talking: the model answers it out loud.
    pub fn typed(&self, text: &str) {
        let _ = self.tx.send(Do::Typed(text.into()));
    }

    /// Stop the reply playing now.
    pub fn hush(&self) {
        let _ = self.tx.send(Do::Hush);
    }

    pub fn status(&self) -> Status {
        let mut s = self.status.lock().unwrap_or_else(|p| p.into_inner()).clone();
        s.speaking = !s.ended && audio::playing();
        s
    }

    pub fn ended(&self) -> bool {
        self.status.lock().unwrap_or_else(|p| p.into_inner()).ended
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop();
    }
}

type Socket = WebSocket<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>;

/// Why a connection stopped.
#[derive(Debug, PartialEq)]
enum Fail {
    /// It dropped: a new one can carry the conversation on.
    Dropped(String),
    /// The conversation can't go on, and what the provider turned down if it refused it.
    Over(String, Option<Refused>),
}

impl Fail {
    fn over(e: impl Into<String>) -> Fail {
        Fail::Over(e.into(), None)
    }
}

/// The microphone, open for the whole conversation.
struct Hearing {
    mic: Mic,
    ear: Ear,
    rx: Receiver<Vec<f32>>,
    up: Vec<f32>,
}

/// The conversation's thread.
struct Talk {
    kind: Kind,
    /// The provider's name and the model, for errors.
    provider: String,
    model: String,
    status: Arc<Mutex<Status>>,
    events: Sender<Event>,
    /// The person's words in the turn so far, and the reply's.
    heard: String,
    said: String,
    /// The person stopped talking and their words aren't written down yet: replies wait for them (OpenAI).
    waiting_words: Option<Instant>,
    held: Vec<Event>,
    /// The reply playing, how much of it came (in samples at the model's rate).
    item: String,
    item_samples: usize,
    /// Tools called and not answered yet, and whether the response that called them is over (OpenAI).
    tools_out: usize,
    answer_after_tools: bool,
    /// The tools this connection's model called: results for an earlier connection's have nowhere to go.
    calls: Vec<String>,
    speaker: Option<Speaker>,
    /// What was said in this conversation, for a new connection to carry on from: the words, and whether the
    /// person said them.
    said_so_far: Vec<(bool, String)>,
    /// The provider is ending the session: a new one takes over once the reply is done.
    moving: bool,
}

impl Talk {
    fn new(kind: Kind, status: Arc<Mutex<Status>>, events: Sender<Event>) -> Talk {
        Talk {
            kind,
            provider: String::new(),
            model: String::new(),
            status,
            events,
            heard: String::new(),
            said: String::new(),
            waiting_words: None,
            held: vec![],
            item: String::new(),
            item_samples: 0,
            tools_out: 0,
            answer_after_tools: false,
            calls: vec![],
            speaker: None,
            said_so_far: vec![],
            moving: false,
        }
    }

    fn set(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap_or_else(|p| p.into_inner()));
    }

    /// Talk until `stop`, connecting again when a connection drops.
    fn run(
        &mut self,
        setup: &mut Setup,
        connect: &mut Connect,
        proxy: Option<&str>,
        rx: &Receiver<Do>,
        stop: &AtomicBool,
    ) -> Result<(), Fail> {
        self.provider = setup.provider.clone();
        self.model = setup.model.clone();
        let history = setup.history.clone();
        let mut hearing: Option<Hearing> = None;
        let mut tries = 0;
        loop {
            setup.history = history.iter().chain(&self.said_so_far).cloned().collect();
            let at = connect().map_err(Fail::over)?;
            let begun = Instant::now();
            let end = match self.open(setup, &at, proxy, stop)? {
                Some(mut ws) => {
                    let end = self.talk(&mut ws, &mut hearing, rx, stop);
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    end
                }
                None => return Ok(()),
            };
            let why = match end {
                Err(Fail::Dropped(why)) if hearing.is_some() => why,
                end => return end,
            };
            if begun.elapsed() > STEADY {
                tries = 0;
            }
            tries += 1;
            if tries > TRIES {
                return Err(Fail::over(format!("{why}. Connecting again didn't work.")));
            }
            self.connection_dropped();
            // A moment before trying again, longer each time.
            let wait = Instant::now();
            while wait.elapsed() < Duration::from_millis(500 * (1 << (tries - 1))) {
                if stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
                std::thread::sleep(POLL);
            }
        }
    }

    /// Connect and send the settings; `None` when the conversation was stopped meanwhile.
    fn open(
        &mut self,
        setup: &Setup,
        at: &Endpoint,
        proxy: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<Option<Socket>, Fail> {
        let mut ws = connect(&at.url, &at.headers, proxy, &setup.provider, &setup.model)?;
        send(&mut ws, &proto::start(setup))?;
        // The model takes the settings.
        let begun = Instant::now();
        loop {
            if stop.load(Ordering::SeqCst) {
                return Ok(None);
            }
            if begun.elapsed() > CONNECT {
                return Err(Fail::Dropped(format!("{} didn't answer", setup.provider)));
            }
            for msg in receive(&mut ws, &setup.provider, &setup.model)? {
                for got in proto::read(self.kind, &msg) {
                    match got {
                        Got::Ready => {
                            ws.get_ref().sock.set_read_timeout(Some(POLL)).map_err(|e| Fail::Dropped(e.to_string()))?;
                            return Ok(Some(ws));
                        }
                        Got::Error(e) => return Err(refusal(&setup.provider, &setup.model, None, &e)),
                        _ => {}
                    }
                }
            }
        }
    }

    /// The conversation over one connection.
    fn talk(
        &mut self,
        ws: &mut Socket,
        hearing: &mut Option<Hearing>,
        rx: &Receiver<Do>,
        stop: &AtomicBool,
    ) -> Result<(), Fail> {
        let in_rate = proto::in_rate(self.kind);
        let h = match hearing {
            Some(h) => {
                // What the microphone heard while connecting again is too old to send.
                while h.rx.try_recv().is_ok() {}
                h.up.clear();
                h
            }
            None => {
                let (tx, rx) = channel();
                let mic = Mic::open(tx).map_err(Fail::over)?;
                let ear = Ear::new(&mic, in_rate);
                hearing.insert(Hearing { mic, ear, rx, up: Vec::with_capacity(in_rate as usize / 5) })
            }
        };
        let piece = in_rate as usize / 10;
        self.set(|s| s.connecting = false);

        while !stop.load(Ordering::SeqCst) {
            // What the microphone heard.
            while let Ok(chunk) = h.rx.try_recv() {
                let heard = h.ear.hear(&chunk);
                let level = audio::loudness(&heard);
                self.set(|s| s.level = level);
                h.up.extend(heard);
            }
            match h.mic.fault() {
                Some((Fault::Lost, _)) => {
                    h.mic.reopen(&h.rx).map_err(|e| Fail::over(format!("The microphone stopped: {e}")))?;
                    h.ear.reopened(&h.mic);
                }
                Some((_, why)) => return Err(Fail::over(format!("The microphone stopped: {why}"))),
                None => {}
            }
            if h.up.len() >= piece {
                send(ws, &proto::audio(self.kind, &audio::to_pcm(&h.up)))?;
                h.up.clear();
            }
            // What the app sends.
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    Do::ToolResult { call_id, name, output } => {
                        // A tool called on a connection that dropped: the new one never asked for it.
                        let Some(at) = self.calls.iter().position(|c| *c == call_id) else { continue };
                        self.calls.remove(at);
                        send(ws, &proto::tool_result(self.kind, &call_id, &name, &output))?;
                        self.tools_out = self.tools_out.saturating_sub(1);
                        self.answer_if_ready(ws)?;
                    }
                    Do::Typed(text) => {
                        self.interrupt(ws)?;
                        for m in proto::typed(self.kind, &text) {
                            send(ws, &m)?;
                        }
                    }
                    Do::Hush => self.interrupt(ws)?,
                }
            }
            // What the model sends.
            let (provider, model) = (self.provider.clone(), self.model.clone());
            for msg in receive(ws, &provider, &model)? {
                for got in proto::read(self.kind, &msg) {
                    self.got(ws, got)?;
                }
            }
            if self.waiting_words.is_some_and(|t| t.elapsed() > WORDS_WAIT) {
                self.release();
            }
            // The provider is ending the session: a new one takes over between replies.
            if self.moving && !audio::playing() && self.tools_out == 0 && self.said.is_empty() {
                return Err(Fail::Dropped(format!("{provider} ended the session")));
            }
        }
        Ok(())
    }

    /// A connection dropped: what was said on it is kept, and the next starts fresh.
    fn connection_dropped(&mut self) {
        audio::hush();
        self.flush();
        self.item.clear();
        self.item_samples = 0;
        self.tools_out = 0;
        self.answer_after_tools = false;
        self.calls.clear();
        self.moving = false;
        self.set(|s| {
            s.connecting = true;
            s.hearing.clear();
            s.saying.clear();
            s.level = 0.0;
        });
    }

    fn got(&mut self, ws: &mut Socket, got: Got) -> Result<(), Fail> {
        match got {
            Got::Ready => {}
            Got::Audio { item, pcm } => {
                if self.kind == Kind::Gemini {
                    self.words_done();
                }
                if item != self.item {
                    self.item = item;
                    self.item_samples = 0;
                }
                self.item_samples += pcm.len();
                let speaker = Speaker::ready(&mut self.speaker).map_err(Fail::over)?;
                speaker.play(&audio::from_pcm(&pcm), proto::OUT_RATE);
            }
            Got::Started => self.interrupt(ws)?,
            Got::Stopped => {
                if self.waiting_words.is_none() {
                    self.waiting_words = Some(Instant::now());
                }
            }
            Got::Heard(t) => {
                self.heard.push_str(&t);
                let h = self.heard.clone();
                self.set(|s| s.hearing = h);
            }
            Got::HeardAll(t) => {
                let t = if t.trim().is_empty() { std::mem::take(&mut self.heard) } else { t };
                self.heard.clear();
                self.emit_now(Event::Heard(t));
                self.release();
            }
            Got::Said(t) => {
                if self.kind == Kind::Gemini {
                    self.words_done();
                }
                self.said.push_str(&t);
                let s2 = self.said.clone();
                self.set(|s| s.saying = s2);
            }
            Got::SaidAll(all) => {
                let text = all.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| self.said.clone());
                self.said.clear();
                self.set(|s| s.saying.clear());
                self.emit(Event::Said(text));
            }
            Got::Interrupted => {
                audio::hush();
                let text = std::mem::take(&mut self.said);
                self.set(|s| s.saying.clear());
                self.words_done();
                self.emit(Event::Said(text));
            }
            Got::Tool { call_id, name, arguments } => {
                if self.kind == Kind::Gemini {
                    self.words_done();
                }
                self.tools_out += 1;
                self.calls.push(call_id.clone());
                self.emit(Event::Tool { call_id, name, arguments });
            }
            Got::Done { tools } => {
                if tools {
                    self.answer_after_tools = true;
                    self.answer_if_ready(ws)?;
                }
            }
            Got::TurnDone => self.words_done(),
            Got::Error(e) => return Err(refusal(&self.provider, &self.model, None, &e)),
            Got::Ending => self.moving = true,
        }
        Ok(())
    }

    /// The person talked over the reply: it stops, and the model hears how much of it was played.
    fn interrupt(&mut self, ws: &mut Socket) -> Result<(), Fail> {
        if !audio::playing() {
            return Ok(());
        }
        let waiting = self.speaker.as_ref().map_or(0.0, Speaker::waiting_secs);
        audio::hush();
        let came = self.item_samples as f64 / proto::OUT_RATE as f64;
        let heard_ms = ((came - waiting).max(0.0) * 1000.0) as u64;
        if let Some(m) = proto::cut_short(self.kind, &self.item, heard_ms) {
            send(ws, &m)?;
        }
        Ok(())
    }

    /// Every tool the model called is answered, and its response is over: it goes on (OpenAI).
    fn answer_if_ready(&mut self, ws: &mut Socket) -> Result<(), Fail> {
        if self.answer_after_tools && self.tools_out == 0 {
            self.answer_after_tools = false;
            if let Some(m) = proto::respond(self.kind) {
                send(ws, &m)?;
            }
        }
        Ok(())
    }

    /// The person's words for the turn are in (Gemini sends them in pieces, ending when the model answers).
    fn words_done(&mut self) {
        let heard = std::mem::take(&mut self.heard);
        if !heard.trim().is_empty() {
            self.emit_now(Event::Heard(heard));
        }
        self.set(|s| s.hearing.clear());
    }

    fn emit_now(&mut self, e: Event) {
        if let Event::Heard(t) | Event::Said(t) = &e {
            if t.trim().is_empty() {
                return;
            }
        }
        if let Event::Heard(t) | Event::Said(t) = &e {
            let heard = matches!(&e, Event::Heard(_));
            self.said_so_far.push((heard, t.clone()));
            // Polling runs frequently. Keep a bounded display history, not another full chat copy.
            let text = recent_speech_tail(t);
            self.set(|s| {
                if heard {
                    s.hearing.clear();
                }
                if s.transcript.len() == RECENT_LINES {
                    s.transcript.remove(0);
                }
                s.transcript.push(TranscriptLine { speaker: if heard { "user" } else { "bot" }, text });
            });
        }
        let _ = self.events.send(e);
    }

    /// Hand back `e`, after the person's words when they are still being written down.
    fn emit(&mut self, e: Event) {
        if self.waiting_words.is_some() {
            self.held.push(e);
        } else {
            self.emit_now(e);
        }
    }

    fn release(&mut self) {
        self.waiting_words = None;
        for e in std::mem::take(&mut self.held) {
            self.emit_now(e);
        }
    }

    /// Hand back whatever is left, as the conversation ends.
    fn flush(&mut self) {
        if !self.heard.trim().is_empty() {
            let h = std::mem::take(&mut self.heard);
            self.emit_now(Event::Heard(h));
        }
        self.release();
        if !self.said.trim().is_empty() {
            let s = std::mem::take(&mut self.said);
            self.emit_now(Event::Said(s));
        }
    }
}

// ---- The connection --------------------------------------------------------------------------------------------

fn send(ws: &mut Socket, v: &Value) -> Result<(), Fail> {
    ws.send(Message::text(v.to_string())).map_err(|e| Fail::Dropped(format!("The connection to the model broke: {e}")))
}

/// The provider refused the conversation: why, in words that say what it turned down.
fn refusal(provider: &str, model: &str, status: Option<u16>, said: &str) -> Fail {
    let (refused, text) = proto::explain(provider, model, status, said);
    Fail::Over(text, Some(refused))
}

/// The messages the model sent since the last call, waiting at most one short read for them.
fn receive(ws: &mut Socket, provider: &str, model: &str) -> Result<Vec<Value>, Fail> {
    use tungstenite::protocol::frame::coding::CloseCode;
    let mut out = vec![];
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => out.extend(serde_json::from_str::<Value>(t.as_str()).ok()),
            Ok(Message::Binary(b)) => out.extend(serde_json::from_slice::<Value>(&b).ok()),
            Ok(Message::Close(frame)) => {
                return Err(match frame {
                    // Closed with a reason (Gemini says why it refused the settings this way).
                    Some(f)
                        if !matches!(f.code, CloseCode::Normal | CloseCode::Away) && !f.reason.trim().is_empty() =>
                    {
                        refusal(provider, model, None, &f.reason)
                    }
                    _ => Fail::Dropped(format!("{provider} closed the connection")),
                });
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return Ok(out)
            }
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                return Err(Fail::Dropped(format!("{provider} closed the connection")))
            }
            Err(e) => return Err(Fail::Dropped(format!("The connection to the model broke: {e}"))),
        }
        // The microphone's sound goes up between them.
        if out.len() >= 32 {
            return Ok(out);
        }
    }
}

/// Open `url` (wss) with `headers`, through `proxy` when one is given.
/// Refusals say what was turned down; a connection that couldn't be made can be tried again.
fn connect(
    url: &str,
    headers: &[(String, String)],
    proxy: Option<&str>,
    provider: &str,
    model: &str,
) -> Result<Socket, Fail> {
    use tungstenite::client::IntoClientRequest;
    use tungstenite::http::{HeaderName, HeaderValue};

    let rest = url.strip_prefix("wss://").ok_or_else(|| Fail::over("Only secure connections are used"))?;
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| Fail::over(format!("Bad port in {authority}")))?),
        None => (authority.to_string(), 443),
    };
    let tcp = open(&host, port, proxy).map_err(Fail::Dropped)?;
    tcp.set_read_timeout(Some(CONNECT)).map_err(|e| Fail::Dropped(e.to_string()))?;
    tcp.set_write_timeout(Some(CONNECT)).map_err(|e| Fail::Dropped(e.to_string()))?;
    let _ = tcp.set_nodelay(true);

    let name =
        rustls::pki_types::ServerName::try_from(host.clone()).map_err(|e| Fail::over(format!("Bad host name: {e}")))?;
    let conn = rustls::ClientConnection::new(tls(), name)
        .map_err(|e| Fail::over(format!("Couldn't start a secure connection: {e}")))?;
    let stream = rustls::StreamOwned::new(conn, tcp);

    let mut req = url.into_client_request().map_err(|e| Fail::over(format!("Bad address: {e}")))?;
    for (k, v) in headers {
        let bad = |e: String| Fail::over(format!("The provider's header {k} can't be sent: {e}"));
        let name = HeaderName::try_from(k.as_str()).map_err(|e| bad(e.to_string()))?;
        let value = HeaderValue::try_from(v.as_str()).map_err(|e| bad(e.to_string()))?;
        req.headers_mut().insert(name, value);
    }
    let (ws, _) = tungstenite::client::client(req, stream).map_err(|e| match e {
        tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) => {
            let body = r.body().as_ref().map(|b| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
            let why = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    let e = v.get("error")?;
                    e.get("message").or(Some(e)).and_then(Value::as_str).map(str::to_string)
                })
                .unwrap_or_else(|| body.chars().take(300).collect());
            refusal(provider, model, Some(r.status().as_u16()), &why)
        }
        e => Fail::Dropped(format!("Couldn't connect to {provider}: {e}")),
    })?;
    Ok(ws)
}

/// The TLS settings: the system's certificates, or the bundled ones where it has none.
fn tls() -> Arc<rustls::ClientConfig> {
    static CONFIG: std::sync::OnceLock<Arc<rustls::ClientConfig>> = std::sync::OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            for cert in rustls_native_certs::load_native_certs().certs {
                let _ = roots.add(cert);
            }
            if roots.is_empty() {
                roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            }
            // ring, as the providers' connections use (it has no post-quantum key exchange yet).
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("ring supports the default TLS versions")
                .with_root_certificates(roots)
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

/// A TCP connection to `host:port`, through an HTTP `proxy` (with CONNECT) when one is given.
fn open(host: &str, port: u16, proxy: Option<&str>) -> Result<TcpStream, String> {
    let Some(proxy) = proxy.map(str::trim).filter(|p| !p.is_empty()) else {
        return TcpStream::connect((host, port)).map_err(|e| format!("Couldn't reach {host}: {e}"));
    };
    let rest = proxy.split_once("://").map_or(proxy, |(_, r)| r);
    let rest = rest.split('/').next().unwrap_or_default();
    let (user, at) = match rest.rsplit_once('@') {
        Some((u, a)) => (Some(u), a),
        None => (None, rest),
    };
    let (phost, pport) = match at.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "Bad proxy port")?),
        None => (at, 80),
    };
    let mut tcp = TcpStream::connect((phost, pport)).map_err(|e| format!("Couldn't reach the proxy: {e}"))?;
    tcp.set_read_timeout(Some(CONNECT)).map_err(|e| e.to_string())?;
    let mut ask = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
    if let Some(user) = user {
        use base64::Engine;
        ask.push_str(&format!(
            "Proxy-Authorization: Basic {}\r\n",
            base64::engine::general_purpose::STANDARD.encode(user)
        ));
    }
    ask.push_str("\r\n");
    tcp.write_all(ask.as_bytes()).map_err(|e| format!("Couldn't reach the proxy: {e}"))?;
    // The proxy's answer, up to the blank line, one byte at a time so nothing after it is read.
    let mut answer = Vec::new();
    let mut byte = [0u8; 1];
    while !answer.ends_with(b"\r\n\r\n") {
        if answer.len() > 8192 {
            return Err("The proxy's answer was too long".into());
        }
        match tcp.read(&mut byte) {
            Ok(0) => return Err("The proxy closed the connection".into()),
            Ok(_) => answer.push(byte[0]),
            Err(e) => return Err(format!("The proxy didn't answer: {e}")),
        }
    }
    let first = String::from_utf8_lossy(&answer).lines().next().unwrap_or_default().to_string();
    if first.split_whitespace().nth(1) != Some("200") {
        return Err(format!("The proxy refused the connection: {first}"));
    }
    Ok(tcp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk(kind: Kind) -> (Talk, Receiver<Event>) {
        let (tx, rx) = channel();
        (Talk::new(kind, Arc::new(Mutex::new(Status::default())), tx), rx)
    }

    #[test]
    fn replies_wait_for_the_persons_words() {
        // OpenAI writes the person's words down after the reply has started: the record keeps them first.
        let (mut t, rx) = talk(Kind::OpenAi);
        t.waiting_words = Some(Instant::now());
        t.emit(Event::Said("Sure.".into()));
        assert!(rx.try_recv().is_err());
        t.emit_now(Event::Heard("Hello".into()));
        t.release();
        assert_eq!(rx.try_recv().unwrap(), Event::Heard("Hello".into()));
        assert_eq!(rx.try_recv().unwrap(), Event::Said("Sure.".into()));
    }

    #[test]
    fn gemini_words_end_when_the_model_answers() {
        let (mut t, rx) = talk(Kind::Gemini);
        t.heard.push_str("What time ");
        t.heard.push_str("is it?");
        t.words_done();
        t.said.push_str("Three.");
        t.flush();
        assert_eq!(rx.try_recv().unwrap(), Event::Heard("What time is it?".into()));
        assert_eq!(rx.try_recv().unwrap(), Event::Said("Three.".into()));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn empty_words_are_not_handed_back() {
        let (mut t, rx) = talk(Kind::OpenAi);
        t.emit_now(Event::Heard("  ".into()));
        t.flush();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn live_transcript_keeps_ordered_settled_speech_and_bounds_only_the_preview() {
        let (mut t, rx) = talk(Kind::OpenAi);
        t.waiting_words = Some(Instant::now());
        t.emit(Event::Said("Reply".into()));
        t.emit_now(Event::Heard("Question".into()));
        t.release();
        assert_eq!(
            t.status.lock().unwrap().transcript,
            vec![
                TranscriptLine { speaker: "user", text: "Question".into() },
                TranscriptLine { speaker: "bot", text: "Reply".into() },
            ]
        );
        for i in 0..RECENT_LINES {
            t.emit_now(Event::Heard(i.to_string()));
        }
        let long = format!("OLD PREFIX {} END marker 🧪", "é".repeat(RECENT_CHARS + 1));
        t.emit_now(Event::Said(long.clone()));
        let status = t.status.lock().unwrap();
        assert_eq!(status.transcript.len(), RECENT_LINES);
        let preview = &status.transcript.last().unwrap().text;
        assert!(preview.chars().count() <= RECENT_CHARS + 2);
        assert!(preview.starts_with("… ") && preview.ends_with("END marker 🧪"));
        assert!(!preview.contains("OLD PREFIX"));
        assert_eq!(rx.try_iter().last().unwrap(), Event::Said(long.clone()));
        assert_eq!(t.said_so_far.last().unwrap(), &(false, long));
        let short = "hello world";
        assert_eq!(recent_speech_tail(short), short);
        let words = format!("{}tail with final words", "abc ".repeat(RECENT_CHARS));
        let preview = recent_speech_tail(&words);
        assert!(preview.starts_with("… abc ") && preview.ends_with("tail with final words"));
    }

    #[test]
    fn a_new_connection_carries_the_conversation_on() {
        let (mut t, rx) = talk(Kind::OpenAi);
        t.emit_now(Event::Heard("Book a table for Friday".into()));
        t.said.push_str("For how many");
        t.tools_out = 1;
        t.calls.push("c1".into());
        t.moving = true;
        t.connection_dropped();
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            vec![Event::Heard("Book a table for Friday".into()), Event::Said("For how many".into())]
        );
        assert_eq!(
            t.said_so_far,
            vec![(true, "Book a table for Friday".to_string()), (false, "For how many".to_string())]
        );
        assert!(t.calls.is_empty() && t.tools_out == 0 && !t.moving);
        assert!(t.status.lock().unwrap().connecting);
    }

    #[test]
    fn a_closed_connection_says_why() {
        assert_eq!(Fail::over("x"), Fail::Over("x".into(), None));
        match refusal("Gemini", "m", None, "API key not valid. Please pass a valid API key.") {
            Fail::Over(text, Some(Refused::Key)) => assert!(text.starts_with("Gemini turned down the API key")),
            f => panic!("{f:?}"),
        }
    }
}
