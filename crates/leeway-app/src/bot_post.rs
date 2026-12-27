//! The app's post office for work between bots on different computers (see [`leeway_core::bot_mail`]). It runs in
//! the app on the person's computer, which reaches every SSH host, and in nothing else: a host's relay never does.
//!
//! * A bot on this computer that sends a bot on a host work gets its answer at once ([`PostOffice::route`]): the
//!   host is handed this computer's settings and makes the thread there, or the bot hears why not (the host isn't
//!   connected, the bot hasn't started).
//! * A bot on a host writes its request to the host's outbox. The host tells the app (a `bot_mail` event), and the
//!   app takes the host's outbox and routes each request as above, to this computer or to another host. A request
//!   that can't be routed goes back to the asking bot as a failed report.
//! * A thread doing such work writes each answer to its own computer's outbox as a report, with where the asking
//!   bot's chat is; the app hands it to that chat, which it wakes. A report stays in its source outbox until the
//!   destination durably accepts it. Disconnected or missing destinations retain reports for retry/diagnosis;
//!   there is no automatic expiry.
//!
//! The outboxes are also looked at every [`EVERY`], in case an event was missed. While the app isn't running, or a
//! host isn't connected, the letters wait in their outbox.

use crate::backend::on_host::{settings_for_host, their_project};
use crate::backend::BaseRegistry;
use crate::onhost::OnHost;
use crate::remote::{Hosts, Relay};
use crate::settings::KeyStore;
use leeway_core::bot_mail::{self, Letter, MailEntry, Request, Route};
use leeway_core::project::{self, Projects};
use leeway_core::thread::{Delivery, ThreadHost};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// How often the outboxes are looked at when nothing says a letter is waiting.
const EVERY: Duration = Duration::from_secs(30);
/// How long a host may take to answer.
const CALL: Duration = Duration::from_secs(60);

/// A report waiting for its host to connect.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Held {
    since: f64,
    route: Route,
    delivery: Delivery,
}

pub struct PostOffice {
    hosts: Hosts,
    on_host: Arc<OnHost>,
    registry: BaseRegistry,
    threads: Arc<dyn ThreadHost>,
    poked: Mutex<bool>,
    wake: Condvar,
}

static RUNNING: Mutex<Option<Arc<PostOffice>>> = Mutex::new(None);

/// The post office of this program, when it is the app.
pub fn running() -> Option<Arc<PostOffice>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Have the post office look at the outboxes now, when one runs.
pub fn poke() {
    if let Some(p) = running() {
        p.poke_now();
    }
}

fn held_path() -> PathBuf {
    leeway_core::config::home().join("bot-mail-held.json")
}

/// Start this program's post office (once: a second call keeps the first).
pub fn start(
    hosts: Hosts,
    on_host: Arc<OnHost>,
    registry: BaseRegistry,
    threads: Arc<dyn ThreadHost>,
) -> Arc<PostOffice> {
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = running.as_ref() {
        return p.clone();
    }
    let p = Arc::new(PostOffice {
        hosts,
        on_host,
        registry,
        threads,
        poked: Mutex::new(true),
        wake: Condvar::new(),
    });
    *running = Some(p.clone());
    let me = p.clone();
    let _ = std::thread::Builder::new().name("leeway-bot-mail".into()).spawn(move || loop {
        me.wait();
        me.round();
    });
    p
}

/// Why a report wasn't handed over.
enum Fail {
    /// Its host isn't connected or didn't answer: kept and tried again.
    Later(String),
    /// Its chat is gone.
    Never(String),
}

impl PostOffice {
    fn poke_now(&self) {
        *self.poked.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.wake.notify_all();
    }

    fn wait(&self) {
        let poked = self.poked.lock().unwrap_or_else(|e| e.into_inner());
        let (mut poked, _) = self.wake.wait_timeout_while(poked, EVERY, |p| !*p).unwrap_or_else(|e| e.into_inner());
        *poked = false;
    }

    /// Read each report without moving it until its destination has durably accepted it. Requests retain the
    /// previous destructive handoff, since retrying a request could repeat a side effect.
    fn round(&self) {
        if let Err(e) = import_held() {
            tracing::warn!(target: "hosts", "bot mail: could not import old held reports: {e:#}");
        } else {
            match bot_mail::take_requests() {
                Ok(letters) => for letter in letters { self.handle_request(letter, None); },
                Err(e) => tracing::warn!(target: "hosts", "bot mail: could not take requests: {e:#}"),
            }
            match bot_mail::peek_reports() {
                Ok(entries) => for entry in entries {
                    if self.report(&entry, None) {
                        if let Err(e) = bot_mail::ack_report(&entry.id) {
                            tracing::warn!(target: "hosts", "bot mail: could not acknowledge report: {e:#}");
                        }
                    }
                },
                Err(e) => tracing::warn!(target: "hosts", "bot mail: could not read reports: {e:#}"),
            }
        }
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        let machines: BTreeSet<String> =
            store.projects.iter().filter(|p| p.is_bot()).filter_map(|p| p.workdir.machine()).collect();
        for (key, relay) in self.hosts.relays() {
            if !machines.contains(&key) {
                continue;
            }
            // No fallback to destructive legacy bot_mail_take: an older relay must be updated.
            match relay.call("bot_mail_take_requests", json!({}), CALL)
                .and_then(|v| serde_json::from_value::<Vec<Letter>>(v).map_err(|e| e.to_string())) {
                Ok(letters) => for letter in letters { self.handle_request(letter, Some(&key)); },
                Err(e) => tracing::warn!(target: "hosts", "{key}: bot mail requests: {e}"),
            }
            let entries = match relay.call("bot_mail_peek_reports", json!({}), CALL)
                .and_then(|v| serde_json::from_value::<Vec<MailEntry>>(v).map_err(|e| e.to_string())) {
                Ok(entries) => entries,
                Err(e) => {
                    tracing::warn!(target: "hosts", "{key}: bot mail reports: {e}");
                    continue;
                }
            };
            for entry in entries {
                if self.report(&entry, Some(&key)) {
                    if let Err(e) = relay.call("bot_mail_ack_report", json!({"id": entry.id}), CALL) {
                        tracing::warn!(target: "hosts", "{key}: could not acknowledge report: {e}");
                    }
                }
            }
        }
    }

    fn handle_request(&self, letter: Letter, from: Option<&str>) {
        if let Letter::Request(req) = letter {
            if let Err(e) = self.route(&req, from) {
                let back = Route { machine: from.map(str::to_string), session: req.session.clone() };
                let d = Delivery {
                    t: leeway_core::util::now(),
                    thread: req.ticket.clone(),
                    title: format!("{}: {}", req.to, crate::bot_messages::work_title(&req.title, &req.message)),
                    kind: "report".into(),
                    state: "failed".into(),
                    text: format!("Delivery to {} could not be confirmed: {e}.", req.to),
                };
                if let Err(e) = bot_mail::post(&Letter::Report { route: back, delivery: d }) {
                    tracing::warn!(target: "hosts", "bot mail: could not retain failed request report: {e:#}");
                }
            }
        }
    }

    /// Return true only for a confirmed recipient receipt; missing chats are retained for diagnosis, not discarded.
    fn report(&self, entry: &MailEntry, source: Option<&str>) -> bool {
        let Letter::Report { route, delivery } = &entry.letter else { return false };
        // A report ID is local to its source computer. Include the stable relay key to avoid cross-host collisions.
        let id = json!([source, entry.id]).to_string();
        match self.deliver(route, delivery, &id) {
            Ok(()) => true,
            Err(Fail::Later(e)) => {
                tracing::info!(target: "hosts", "bot mail: report retained for retry: {e}");
                false
            }
            Err(Fail::Never(e)) => {
                tracing::warn!(target: "hosts", "bot mail: undeliverable report retained: {e}");
                false
            }
        }
    }

    fn deliver(&self, route: &Route, d: &Delivery, id: &str) -> Result<(), Fail> {
        let Some(key) = &route.machine else {
            return match crate::bot_messages::deliver_report_with_id(&*self.threads, &route.session, d, id) {
                Ok(true) => Ok(()),
                Ok(false) => Err(Fail::Never(format!("no chat {} for a report", route.session))),
                Err(e) => Err(Fail::Later(e)),
            };
        };
        let relay = self.hosts.relay(key).ok_or_else(|| Fail::Later(format!("{key} isn't connected")))?;
        hand_settings(&relay).map_err(Fail::Later)?;
        match relay.call("bot_mail_deliver_report", json!({"session": route.session, "delivery": d, "id": id}), CALL) {
            Ok(Value::Bool(true)) => Ok(()),
            Ok(Value::Bool(false)) => Err(Fail::Never(format!("{key} has no chat {} for a report", route.session))),
            Ok(_) => Err(Fail::Later(format!("{key}: invalid report receipt"))),
            Err(e) => Err(Fail::Later(format!("{key}: {e}"))),
        }
    }

    /// Start the work `req` asks for, sent from host `from` (None: this computer), on the computer of the bot it
    /// names: this one, or a host. Returns the thread's id there; an error says why nothing was sent.
    pub fn route(&self, req: &Request, from: Option<&str>) -> Result<String, String> {
        let back = Route { machine: from.map(str::to_string), session: req.session.clone() };
        let store = Projects::load(&project::default_path()).map_err(|e| format!("{e:#}"))?;
        let wanted = req.to.trim().to_lowercase();
        let to = store
            .projects
            .iter()
            .find(|p| p.is_bot() && p.name.to_lowercase() == wanted && p.name != req.from)
            .ok_or_else(|| format!("there's no bot named {:?}", req.to))?
            .clone();
        let Some(key) = to.workdir.machine() else {
            return crate::bot_messages::take_request(&self.registry, &*self.threads, req, back);
        };
        let relay = self
            .hosts
            .relay(&key)
            .ok_or_else(|| format!("{} runs on {key}, which isn't connected now, so nothing was sent", to.name))?;
        hand_settings(&relay)?;
        let theirs = their_project(&self.on_host, &key, &relay, &to)?;
        let req = Request { to: theirs, ..req.clone() };
        let v = relay.call("bot_mail_request", json!({"request": req, "route": back}), CALL)?;
        let id = v.as_str().unwrap_or_default().to_string();
        // So the window opens the thread there, from the asking bot's chat.
        self.on_host.note_session(&id, &key);
        Ok(id)
    }
}

/// Import the previous held-report store before delivering imported entries. A deterministic ID makes an
/// interrupted import safe to repeat; only remove the old file after all entries are persisted.
fn import_held() -> anyhow::Result<()> {
    let path = held_path();
    let raw = match std::fs::read(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let held: Vec<Held> = serde_json::from_slice(&raw)?;
    for (index, h) in held.into_iter().enumerate() {
        let id = format!("held:{index}:{}", serde_json::to_string(&h)?);
        bot_mail::import(&MailEntry { id, letter: Letter::Report { route: h.route, delivery: h.delivery } })?;
    }
    std::fs::remove_file(path)?;
    Ok(())
}

/// Hand a host's relay this computer's settings and keys, which it keeps in memory only.
fn hand_settings(relay: &Relay) -> Result<(), String> {
    let keys = KeyStore::load(&leeway_core::config::home());
    relay.call("use_settings", settings_for_host(keys.keys())?, CALL).map(|_| ())
}
