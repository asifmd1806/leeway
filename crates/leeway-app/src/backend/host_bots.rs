//! Bots on SSH hosts. A bot made on a host has its own copy there, a bot of the host's, made through the relay: its
//! chat, threads, memory, library and runs are the host's. This computer keeps the bot's entry (a project of kind
//! `bot` whose folder is on the host) with its settings, and hands the host copy each change, with the other bots'
//! names and purposes. Its routines are kept here, as any routine: this computer says when one is due and has the
//! host run it (see [`crate::host_runs`]). The host never starts one by itself.

use super::*;

/// How long a command for a host may take.
const WAIT: Duration = Duration::from_secs(60);
/// How often the window's look for due notifications also asks connected hosts for their bots' new ones.
const PULL_EVERY: Duration = Duration::from_secs(20);

impl Backend {
    /// Make a bot on the SSH host its draft's folder is on. The host must be connected: it makes the bot's folder,
    /// its copy of the bot and its chat, which greets the person there.
    pub(super) fn create_bot_on_host(&self, draft: BotDraft) -> Res<BotRow> {
        let Some(Folder::Ssh { host, path }) = draft.workdir.clone() else {
            return Err("the bot isn't on another computer".into());
        };
        let key = leeway_host::hosts::host_part(&host).to_lowercase();
        let relay = self.relay_of(&key)?;
        let path = path.trim();
        let path = if path.is_empty() { format!("~/leeway-bots/{}", bot::slug(&draft.name)) } else { path.to_string() };
        let path = Backend::host_path(&relay, &path);
        let (workbench, model) = (draft.workbench.clone(), draft.model.clone());
        let (p, mut b) = self.with_projects(|s| {
            bot::create(s, BotDraft { workdir: Some(Folder::Ssh { host: host.clone(), path: path.clone() }), ..draft })
        })?;
        let made = (|| -> Res<Value> {
            self.push_settings(&relay)?;
            relay.call(
                "create_bot",
                json!({"name": p.name, "purpose": b.purpose, "picture": b.picture,
                       "workdir": {"kind": "local", "path": path}, "workbench": workbench, "model": model}),
                WAIT,
            )
        })();
        let made = match made {
            Ok(v) => v,
            Err(e) => {
                let _ = self.with_projects(|s| bot::remove(s, &p.id));
                return Err(format!("{key}: {e}"));
            }
        };
        let theirs = made["id"].as_str().ok_or("the host made no bot")?.to_string();
        self.on_host.note_project(&p.id, &key, &theirs);
        if let Some(chat) = made["chat"].as_str() {
            self.on_host.note_session(chat, &key);
            b.chat = Some(chat.to_string());
            b.save(&p).map_err(err)?;
        }
        self.sync_host_bots();
        self.get_bot(&p.id)
    }

    /// The chat of bot `p`, which is on an SSH host: the host copy's, made there when it has none. While the host
    /// isn't connected, the chat it had.
    pub(super) fn bot_chat_on_host(&self, p: &Project, mut b: bot::Bot) -> Res<String> {
        let key = p.workdir.machine().ok_or("the bot is on this computer")?;
        let Ok(relay) = self.relay_of(&key) else {
            let sid = b.chat.ok_or_else(|| format!("{key} isn't connected."))?;
            self.on_host.note_session(&sid, &key);
            return Ok(sid);
        };
        self.push_settings(&relay)?;
        let theirs = on_host::their_project(&self.on_host, &key, &relay, p)?;
        if let Err(e) = relay.call("update_bot", host_copy(p, &b, &theirs, &roster(&p.id)), WAIT) {
            tracing::warn!(target: "hosts", "{key}: {}: {e}", p.name);
        }
        let sid =
            relay.call("bot_chat", json!({ "id": theirs }), WAIT)?.as_str().ok_or("the host gave no chat")?.to_string();
        self.on_host.note_session(&sid, &key);
        if b.chat.as_deref() != Some(sid.as_str()) {
            b.chat = Some(sid.clone());
            b.save(p).map_err(err)?;
        }
        Ok(sid)
    }

    /// Hand every bot on a connected host its settings as they are here, with the other bots' names and purposes,
    /// in the background. Done after any bot is made, changed or removed here.
    pub(super) fn sync_host_bots(&self) {
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        for p in store.projects.iter().filter(|p| p.is_bot()) {
            let Some(key) = p.workdir.machine() else { continue };
            let Ok(relay) = self.relay_of(&key) else { continue };
            let (p, on_host, others) = (p.clone(), self.on_host.clone(), roster(&p.id));
            std::thread::spawn(move || {
                let b = bot::Bot::load(&p).unwrap_or_default();
                let done = on_host::their_project(&on_host, &key, &relay, &p)
                    .and_then(|theirs| relay.call("update_bot", host_copy(&p, &b, &theirs, &others), WAIT));
                if let Err(e) = done {
                    tracing::warn!(target: "hosts", "{key}: {}: {e}", p.name);
                }
            });
        }
    }

    /// Bring in what bots on connected SSH hosts sent since the last look (the host keeps them while it isn't
    /// connected), at most every [`PULL_EVERY`], in the background. Hosts never show notifications themselves.
    pub(super) fn pull_host_notifications(&self) {
        static LAST: Mutex<f64> = Mutex::new(0.0);
        let now = leeway_core::util::now();
        {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if now - *last < PULL_EVERY.as_secs_f64() {
                return;
            }
            *last = now;
        }
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        let mut by_host: BTreeMap<String, Vec<Project>> = BTreeMap::new();
        for p in store.projects.iter().filter(|p| p.is_bot()) {
            if let Some(key) = p.workdir.machine() {
                by_host.entry(key).or_default().push(p.clone());
            }
        }
        for (key, bots) in by_host {
            let Ok(relay) = self.relay_of(&key) else { continue };
            let on_host = self.on_host.clone();
            std::thread::spawn(move || {
                // Their project id -> ours.
                let ours: BTreeMap<String, String> = bots
                    .iter()
                    .filter_map(|p| on_host::their_project(&on_host, &key, &relay, p).ok().map(|t| (t, p.id.clone())))
                    .collect();
                let items: Vec<crate::notifications::Item> = match relay.call("notifications_take", json!({}), WAIT) {
                    Ok(v) => serde_json::from_value(v).unwrap_or_default(),
                    Err(e) => {
                        tracing::warn!(target: "hosts", "{key}: notifications: {e}");
                        return;
                    }
                };
                if items.is_empty() {
                    return;
                }
                let now = leeway_core::util::now();
                let done = crate::notifications::Store::update(&crate::notifications::default_path(), |s| {
                    let prefs = DesktopSettings::load(&leeway_core::config::home()).notifications.normalized();
                    for i in items {
                        let bot = ours.get(&i.bot).cloned().unwrap_or_else(|| i.bot.clone());
                        s.import(i, &bot, &prefs, now);
                    }
                    Ok(())
                });
                if let Err(e) = done {
                    tracing::warn!(target: "hosts", "{key}: keeping notifications: {e:#}");
                }
            });
        }
    }

    /// Remove bot `p`'s copy on its host, when the host is connected; a host that isn't keeps its copy.
    pub(super) fn remove_bot_on_host(&self, p: &Project) {
        let Some(key) = p.workdir.machine() else { return };
        let Ok(relay) = self.relay_of(&key) else { return };
        let done = on_host::their_project(&self.on_host, &key, &relay, p)
            .and_then(|theirs| relay.call("remove_bot", json!({ "id": theirs }), WAIT));
        if let Err(e) = done {
            tracing::warn!(target: "hosts", "{key}: removing {}: {e}", p.name);
        }
    }

    /// For project `p` on an SSH host that is connected: the host and the host's own id for the project.
    pub(super) fn on_its_host(&self, p: &Project) -> Option<Res<(String, String)>> {
        let key = p.workdir.machine()?;
        Some(self.relay_of(&key).and_then(|relay| {
            let theirs = on_host::their_project(&self.on_host, &key, &relay, p)?;
            Ok((key, theirs))
        }))
    }
}

/// What the host copy of bot `p` is set to: its name, purpose, picture, permission setting, model and whether it is
/// paused, and the other bots.
fn host_copy(p: &Project, b: &bot::Bot, theirs: &str, others: &[bot::Peer]) -> Value {
    json!({"id": theirs, "name": p.name, "purpose": b.purpose, "picture": b.picture, "permissions": b.permissions, "permission_revision": b.permission_revision,
           "paused": b.paused, "primary": b.primary, "model": p.model, "roster": others})
}

/// The bots on this computer but `except`, as a host copy's roster.
fn roster(except: &str) -> Vec<bot::Peer> {
    let store = Projects::load(&project::default_path()).unwrap_or_default();
    store
        .projects
        .iter()
        .filter(|o| o.is_bot() && o.id != except)
        .map(|o| bot::Peer { name: o.name.clone(), purpose: bot::Bot::load(o).map(|b| b.purpose).unwrap_or_default() })
        .collect()
}
